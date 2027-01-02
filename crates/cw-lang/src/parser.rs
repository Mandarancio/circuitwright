//! Recursive-descent parser for the `.ecl` DSL.
//!
//! Consumes tokens from [`crate::lexer`] and produces [`crate::ast::Document`]
//! plus diagnostics with spans. Never panics on bad input: errors are
//! collected and parsing goes on in the next line.
//!
//! The words of the language are reserved only where they begin a
//! statement: `param = 10k` and `test -- R1` are about things so named.

use crate::ast::*;
use crate::diagnostic::Diagnostic;
use crate::lexer::{self, Token, lex_file};
use crate::span::{LineMap, Span, span_text};
use crate::units::{self, Value};

#[derive(Debug, Default)]
struct Parser {
    tokens: Vec<Token>,
    pos: usize,
    diagnostics: Vec<Diagnostic>,
    src: String,
    file: u32,
}

/// Parse `src` into a Document. Diagnostics are returned alongside the AST.
pub fn parse(src: &str) -> (Document, Vec<Diagnostic>, LineMap) {
    parse_file(src, 0)
}

/// [`parse`], with the spans in the project's file number `file`.
pub fn parse_file(src: &str, file: u32) -> (Document, Vec<Diagnostic>, LineMap) {
    let (mut tokens, lex_errors) = lex_file(src, file);
    let mut diagnostics: Vec<Diagnostic> =
        lex_errors.into_iter().map(|e| Diagnostic::error(e.span, e.message)).collect();
    if let Some(at) = lexer::too_deep(&tokens) {
        let span = tokens[..at].iter().rev().find_map(Token::span).unwrap_or(Span::new(0, 0).in_file(file));
        diagnostics.push(Diagnostic::error(span, "too many brackets within brackets"));
        tokens.truncate(at);
        tokens.push(Token::Eof);
    }
    let mut parser = Parser { tokens, pos: 0, diagnostics, src: src.to_string(), file };
    let document = parser.parse_document();
    (document, parser.diagnostics, LineMap::new(src))
}

impl Parser {
    // ---------------------------------------------------------- helpers

    fn peek(&self) -> Token {
        self.peek_at(0)
    }

    fn peek_at(&self, n: usize) -> Token {
        self.tokens.get(self.pos + n).cloned().unwrap_or(Token::Eof)
    }

    /// The identifier at the cursor without consuming it, else `None`.
    fn peek_word(&self) -> Option<String> {
        match self.peek() {
            Token::Ident { name, .. } => Some(name),
            _ => None,
        }
    }

    fn advance(&mut self) {
        self.pos = (self.pos + 1).min(self.tokens.len());
    }

    fn at(&self, token: &Token) -> bool {
        std::mem::discriminant(&self.peek()) == std::mem::discriminant(token)
    }

    /// Consumes `token` if it is next.
    fn eat(&mut self, token: &Token) -> bool {
        let there = self.at(token);
        if there {
            self.advance();
        }
        there
    }

    /// Consumes the word `word` if it is next.
    fn eat_word(&mut self, word: &str) -> bool {
        let there = self.peek_word().as_deref() == Some(word);
        if there {
            self.advance();
        }
        there
    }

    fn skip_newlines(&mut self) {
        while self.eat(&Token::Newline) {}
    }

    /// Consume a specific token if present, else record an error.
    fn expect(&mut self, token: &Token) -> bool {
        self.eat(token) || {
            self.expected(&token.describe());
            false
        }
    }

    /// Records that `what` should have been here.
    fn expected(&mut self, what: &str) {
        let found = self.peek().describe();
        self.error_here(format!("expected {what}, found {found}"));
    }

    /// Record an error at the current token, or, for one that has no place
    /// of its own, at what is before it.
    fn error_here(&mut self, message: String) {
        let span = self.peek().span().unwrap_or_else(|| self.last_span());
        self.error(span, message);
    }

    fn error(&mut self, span: Span, message: String) {
        self.diagnostics.push(Diagnostic::error(span, message));
    }

    /// The last consumed token that has a span.
    fn last_span(&self) -> Span {
        let before = &self.tokens[..self.pos.min(self.tokens.len())];
        let last = before.iter().rev().find_map(Token::span);
        last.unwrap_or_else(|| Span::new(0, 0).in_file(self.file))
    }

    /// From `start` to the end of the last consumed token.
    fn since(&self, start: Span) -> Span {
        start.to(self.last_span().end)
    }

    fn eat_ident(&mut self) -> Option<Ident> {
        let Token::Ident { name, span } = self.peek() else { return None };
        self.advance();
        Some(Ident { name, span })
    }

    fn expect_ident(&mut self) -> Option<Ident> {
        let id = self.eat_ident();
        if id.is_none() {
            self.expected("a name");
        }
        id
    }

    /// A name or a path, `U1.R2`; its last step may be a pin's number.
    fn expect_path(&mut self) -> Option<Ident> {
        let mut path = self.expect_ident()?;
        while self.at(&Token::Dot) {
            self.advance();
            match self.peek() {
                Token::Ident { name, span } => {
                    path.name = format!("{}.{name}", path.name);
                    path.span = path.span.to(span.end);
                }
                Token::Number { span } => {
                    path.name = format!("{}.{}", path.name, span_text(&self.src, span));
                    path.span = path.span.to(span.end);
                }
                _ => {
                    self.expected(&format!("a pin or a part after `{}.`", path.name));
                    return None;
                }
            }
            self.advance();
        }
        Some(path)
    }

    /// Names with commas between them.
    fn expect_names(&mut self) -> Option<Vec<Ident>> {
        let mut names = vec![self.expect_ident()?];
        while self.eat(&Token::Comma) {
            self.skip_newlines();
            names.push(self.expect_ident()?);
        }
        Some(names)
    }

    fn expect_str(&mut self, what: &str) -> Option<(String, Span)> {
        if let Token::Str { value, span } = self.peek() {
            self.advance();
            return Some((value, span));
        }
        self.expected(what);
        None
    }

    /// The name of a block, which it may do without.
    fn optional_name(&mut self) -> (String, Span) {
        match self.peek() {
            Token::Str { value, span } => {
                self.advance();
                (value, span)
            }
            _ => (String::new(), self.last_span()),
        }
    }

    /// Parse a numeric literal (with units) or record an error.
    fn expect_number(&mut self, what: &str) -> Option<Value> {
        let Token::Number { span } = self.peek() else {
            self.expected(what);
            return None;
        };
        self.advance();
        let text = span_text(&self.src, span).to_string();
        let value = units::parse_value(&text, span);
        if value.is_none() {
            self.error(span, format!("invalid number or unit `{text}`"));
        }
        value
    }

    /// Goes to the end of a line that made no sense, or of its block.
    fn skip_line(&mut self) {
        while !matches!(self.peek(), Token::Newline | Token::RBrace | Token::Eof) {
            self.advance();
        }
    }

    /// The items of a block, `{` to `}`. `item` parses one, and returns
    /// whether it could.
    fn block(&mut self, what: &str, mut item: impl FnMut(&mut Self) -> bool) -> bool {
        self.skip_newlines();
        let open = self.last_span();
        if !self.expect(&Token::LBrace) {
            return false;
        }
        loop {
            self.skip_newlines();
            if self.eat(&Token::RBrace) {
                return true;
            }
            if self.at(&Token::Eof) {
                self.error(open, format!("this {what} is not closed: `}}` is missing"));
                return true;
            }
            let before = self.pos;
            if !item(self) {
                self.skip_line();
            }
            if self.pos == before {
                self.advance();
            }
        }
    }

    // ---------------------------------------------------------- document

    fn parse_document(&mut self) -> Document {
        let mut items = Vec::new();
        loop {
            self.skip_newlines();
            if self.at(&Token::Eof) {
                return Document { items, kicad_rules: None };
            }
            let before = self.pos;
            if !self.parse_item(&mut items) {
                self.skip_line();
                if self.pos == before {
                    self.advance();
                }
            }
        }
    }

    /// One statement, which may be several items: `R1, R2 = 10k`.
    fn parse_item(&mut self, items: &mut Vec<Item>) -> bool {
        // A name is what `=`, `--`, `.` or `,` follow, whatever word it is.
        let named =
            matches!(self.peek_at(1), Token::Eq | Token::DashDash | Token::Dot | Token::Comma);
        let word = self.peek_word().unwrap_or_default();
        let item = match word.as_str() {
            _ if named => return self.parse_assign_or_connect(items).is_some(),
            "import" => self.parse_import().map(Item::Import),
            "project" => self.parse_project().map(Item::Project),
            "board" => self.parse_board().map(Item::Board),
            "circuit" => self.parse_circuit().map(Item::Circuit),
            "part" => return self.parse_part(items),
            "net" => self.parse_net_decl().map(Item::NetDecl),
            "interface" => self.parse_interface().map(Item::Interface),
            "sheet" if self.begins_sheet() => self.parse_sheet().map(Item::Sheet),
            "test" => self.parse_test().map(Item::Test),
            "firmware" => self.parse_firmware().map(Item::Firmware),
            "behaviour" if self.begins_fpga() => self.parse_behaviour().map(Item::Behaviour),
            "fpga" if self.begins_fpga() => self.parse_fpga().map(Item::Fpga),
            "param" => self.parse_param().map(Item::Param),
            "simulate" => self.parse_sim().map(Item::Simulate),
            _ => return self.parse_assign_or_connect(items).is_some(),
        };
        let parsed = item.is_some();
        items.extend(item);
        parsed
    }

    // ---------------------------------------------------------- project

    fn parse_project(&mut self) -> Option<ProjectBlock> {
        let start = self.peek().span()?;
        self.advance(); // 'project'
        let (name, name_span) = self.expect_str("the project's name, in quotes")?;
        let mut body = Vec::new();
        let done = self.block("project", |parser| {
            if parser.peek_word().as_deref() == Some("simulate") {
                let sim = parser.parse_sim();
                let parsed = sim.is_some();
                body.extend(sim.map(ProjectItem::Sim));
                return parsed;
            }
            parser.expected("`simulate` or `}` in project");
            false
        });
        done.then(|| ProjectBlock { name, name_span, body, span: self.since(start) })
    }

    // ---------------------------------------------------------- import

    /// `import "power.ecl"`, `import "filters.ecl" as filters` or
    /// `import lowpass, highpass from "filters.ecl"`.
    fn parse_import(&mut self) -> Option<Import> {
        let start = self.peek().span()?;
        self.advance(); // 'import'
        if self.peek_word().is_some() {
            let names = self.expect_names()?;
            if !self.eat_word("from") {
                self.expected("`from` and the file");
                return None;
            }
            let (path, span) = self.expect_str("the file to import, in quotes")?;
            return Some(Import { path, names: ImportNames::Only(names), span: start.to(span.end) });
        }
        let (path, _) = self.expect_str("the file to import, in quotes")?;
        let names = match self.eat_word("as") {
            true => ImportNames::As(self.expect_ident()?),
            false => ImportNames::All,
        };
        Some(Import { path, names, span: self.since(start) })
    }

    // ---------------------------------------------------------- param

    fn parse_param(&mut self) -> Option<Param> {
        let start = self.peek().span()?;
        self.advance(); // 'param'
        let name = self.expect_ident()?;
        if !self.expect(&Token::Eq) {
            return None;
        }
        let value = self.parse_param_value()?;
        Some(Param { name, value, span: self.since(start) })
    }

    // ---------------------------------------------------------- firmware

    /// `firmware U3 "build/app.elf"`.
    fn parse_firmware(&mut self) -> Option<Firmware> {
        let start = self.peek().span()?;
        self.advance(); // 'firmware'
        let part = self.expect_path()?;
        let (path, place) = self.expect_str("the file of the program, in quotes")?;
        let clock = match self.eat_word("clock") {
            true => Some(self.expect_of(units::BaseUnit::Hertz, "the frequency, such as `16MHz`")?),
            false => None,
        };
        Some(Firmware { part, file: path.clone().into(), path, place, clock, span: self.since(start) })
    }

    /// `behaviour U8 "models/tmp.toml"`.
    fn parse_behaviour(&mut self) -> Option<Behaviour> {
        let start = self.peek().span()?;
        self.advance(); // 'behaviour'
        let part = self.expect_path()?;
        let (path, place) = self.expect_str("the file of the model, in quotes")?;
        Some(Behaviour { part, file: path.clone().into(), path, place, span: self.since(start) })
    }

    /// Whether `fpga` or `behaviour` is the word, and not a part or a net of that name.
    fn begins_fpga(&self) -> bool {
        matches!(self.tokens.get(self.pos + 1), Some(Token::Ident { .. }))
    }

    /// `fpga U5 { … }`, with one source, port or clock a line.
    fn parse_fpga(&mut self) -> Option<Fpga> {
        let start = self.peek().span()?;
        self.advance(); // 'fpga'
        let part = self.expect_path()?;
        let (mut top, mut sources, mut ports) = (None, Vec::new(), Vec::new());
        let done = self.block("fpga", |parser| {
            let Some(start) = parser.peek().span() else { return false };
            match parser.peek_word().as_deref() {
                Some("source") => {
                    parser.advance();
                    let file = parser.expect_str("a file of the design, in quotes");
                    let Some((path, span)) = file else { return false };
                    sources.push(Source { file: path.clone().into(), path, span });
                    true
                }
                Some("top") => {
                    parser.advance();
                    top = parser.expect_ident();
                    top.is_some()
                }
                Some(word @ ("port" | "clock")) => {
                    parser.advance();
                    let port = parser.parse_fpga_port(start, word == "clock");
                    let parsed = port.is_some();
                    ports.extend(port);
                    parsed
                }
                _ => {
                    parser.expected("`source`, `top`, `port`, `clock` or `}` in fpga");
                    false
                }
            }
        });
        done.then(|| Fpga { part, top, sources, ports, span: self.since(start) })
    }

    fn parse_fpga_port(&mut self, start: Span, is_clock: bool) -> Option<FpgaPort> {
        let name = match self.peek() {
            Token::Str { value, span } => {
                self.advance();
                Ident { name: value, span }
            }
            _ => self.expect_ident()?,
        };
        // It goes as it is into a file for other tools.
        if name.name.is_empty() || !name.name.chars().all(|c| c.is_ascii_alphanumeric() || "_[].$".contains(c)) {
            self.error(name.span, format!("`{}` is no name of a port", name.name));
        }
        if !self.expect(&Token::Eq) {
            return None;
        }
        let net = self.expect_path()?;
        let clock = if is_clock { Some(self.expect_of(units::BaseUnit::Hertz, "the frequency, such as `12MHz`")?) } else { None };
        let (mut pull, mut drive) = (None, None);
        loop {
            if self.eat_word("pull") {
                pull = Some(match () {
                    () if self.eat_word("up") => Pull::Up,
                    () if self.eat_word("down") => Pull::Down,
                    () => {
                        self.expected("`up` or `down`");
                        return None;
                    }
                });
            } else if self.eat_word("drive") {
                drive = Some(self.expect_of(units::BaseUnit::Ampere, "a current, such as `8mA`")?);
            } else {
                break;
            }
        }
        Some(FpgaPort { name, net, pull, drive, clock, span: self.since(start) })
    }

    // ---------------------------------------------------------- test

    /// `test "name" { … }`, with one step a line; see [`Step`].
    fn parse_test(&mut self) -> Option<TestBlock> {
        let start = self.peek().span()?;
        self.advance(); // 'test'
        let (name, _) = self.expect_str("the test's name, in quotes")?;
        let mut test = TestBlock { name, steps: Vec::new(), repeat: None, seed: None, span: start };
        let done = self.block("test", |parser| parser.parse_step(&mut test).is_some());
        test.span = self.since(start);
        done.then_some(test)
    }

    fn parse_step(&mut self, test: &mut TestBlock) -> Option<()> {
        const STEPS: &str = "a step, such as `run`, `press`, `voltage` or `level`";
        let Some(id) = self.eat_ident() else {
            self.expected(STEPS);
            return None;
        };
        let word = id.name.as_str();
        if let Some((_, kind)) = TestKind::WORDS.iter().find(|known| known.0 == word) {
            test.steps.push(Step::Check(self.parse_check(id.span, *kind)?));
            return Some(());
        }
        let kind = match word {
            "when" => {
                let event = self.parse_event(id.span)?;
                test.steps.push(Step::Await(event));
                return Some(());
            }
            "repeat" | "seed" => {
                let value = self.expect_number("a whole number")?;
                let whole = value.scaled();
                let least = if word == "repeat" { 1.0 } else { 0.0 };
                if whole.fract() != 0.0 || whole < least || whole > 10_000.0 {
                    self.error(value.span, format!("`{word}` takes a whole number, {least} to 10000"));
                    return None;
                }
                let place = if word == "repeat" { &mut test.repeat } else { &mut test.seed };
                *place = Some(whole as u32);
                return Some(());
            }
            "run" => ActionKind::Run(self.expect_time("how long, as `50ms`")?),
            "press" | "release" => {
                let part = self.expect_path()?;
                let bounce = match self.eat_word("bounce") {
                    true => Some(self.expect_time("how long it bounces, as `5ms`")?),
                    false => None,
                };
                ActionKind::Contact { part, closed: word == "press", bounce }
            }
            "set" => {
                let part = self.expect_path()?;
                let input = match self.peek() {
                    Token::Ident { .. } => Some(self.expect_ident()?),
                    _ => None,
                };
                self.eat(&Token::Eq);
                ActionKind::Set { part, input, value: self.expect_number("a value, as `30%` or `2k`")? }
            }
            "drive" => {
                let net = self.expect_path()?;
                self.eat(&Token::Eq);
                ActionKind::Drive { net, wave: self.parse_wave()? }
            }
            "send" => {
                let part = self.expect_path()?;
                let (text, _) = self.expect_str("what to send, in quotes")?;
                ActionKind::Send { part, text }
            }
            "open" => ActionKind::Open(self.expect_path()?),
            "short" => ActionKind::Short(self.expect_path()?),
            other => {
                self.error(id.span, format!("unknown step `{other}`: a test takes {STEPS}"));
                return None;
            }
        };
        test.steps.push(Step::Act(Action { kind, span: self.since(id.span) }));
        Some(())
    }

    /// `when console U3 contains "ready" { press SW1 }`.
    fn parse_event(&mut self, start: Span) -> Option<Event> {
        let word = self.eat_ident();
        let kind = match word.as_ref().map(|word| word.name.as_str()) {
            Some("console") => TestKind::Console,
            Some("bus") => TestKind::Bus,
            Some("level") => TestKind::Level,
            _ => {
                let span = word.map_or(start, |word| word.span);
                self.error(span, "`when` waits for a `console`, a `bus` or a `level`".into());
                return None;
            }
        };
        let check = self.parse_check(word?.span, kind)?;
        if check.when != When::Now {
            self.error(check.span, "`when` waits as long as the test takes: leave out the time".into());
            return None;
        }
        // The steps of a test, but none in which time passes.
        let mut inner = TestBlock { name: String::new(), steps: Vec::new(), repeat: None, seed: None, span: start };
        let done = self.block("when", |parser| parser.parse_step(&mut inner).is_some());
        let mut actions = Vec::new();
        for step in inner.steps {
            match step {
                Step::Act(action) if !matches!(action.kind, ActionKind::Run(_)) => actions.push(action),
                Step::Act(Action { span, .. }) | Step::Check(Check { span, .. }) | Step::Await(Event { span, .. }) => {
                    self.error(span, "`when` does something at once: put what takes time, and checks, after it".into());
                }
            }
        }
        done.then(|| Event { check, actions, span: self.since(start) })
    }

    /// A number of the unit `base`, or of none.
    fn expect_of(&mut self, base: units::BaseUnit, what: &str) -> Option<Value> {
        let value = self.expect_number(what)?;
        if value.base.is_some_and(|unit| unit != base) || value.prefix == Some(units::SiPrefix::Percent) {
            self.error(value.span, format!("expected {what}, not `{}`", value.text));
            return None;
        }
        Some(value)
    }

    fn expect_time(&mut self, what: &str) -> Option<Value> {
        let value = self.expect_of(units::BaseUnit::Second, what)?;
        if value.scaled() <= 0.0 || value.base.is_none() {
            self.error(value.span, format!("expected {what}, not `{}`", value.text));
            return None;
        }
        Some(value)
    }

    fn parse_wave(&mut self) -> Option<Wave> {
        use units::BaseUnit::{Hertz, Volt};
        const WAVES: &str = "a voltage, or `pwm`, `square`, `sine`, `pulse`, `ramp` or `file`";
        // What has no place, such as a `=`, is no signal either, and is told.
        let start = self.peek().span().unwrap_or_else(|| self.last_span());
        let Some(word) = self.eat_ident() else {
            return self.expect_of(Volt, WAVES).map(Wave::Level);
        };
        let volts = |parser: &mut Self| parser.expect_of(Volt, "a voltage, as `3.3V`");
        let hertz = |parser: &mut Self| {
            let value = parser.expect_of(Hertz, "a frequency, as `1kHz`")?;
            if value.scaled() <= 0.0 {
                parser.error(value.span, "a frequency is above zero".into());
                return None;
            }
            Some(value)
        };
        Some(match word.name.as_str() {
            "pwm" => {
                let frequency = hertz(self)?;
                let duty = self.expect_number("the part of the time that it is high, as `40%`")?;
                if duty.prefix != Some(units::SiPrefix::Percent) || !(0.0..=1.0).contains(&duty.scaled()) {
                    self.error(duty.span, format!("expected 0% to 100%, not `{}`", duty.text));
                    return None;
                }
                Wave::Pwm { frequency, duty: duty.scaled(), high: volts(self)? }
            }
            "square" => Wave::Pwm { frequency: hertz(self)?, duty: 0.5, high: volts(self)? },
            "sine" => {
                let (frequency, amplitude) = (hertz(self)?, volts(self)?);
                let offset = if self.eat_word("offset") { Some(volts(self)?) } else { None };
                Wave::Sine { frequency, amplitude, offset }
            }
            "pulse" | "ramp" => {
                let from = volts(self)?;
                if !self.eat_word("to") {
                    self.expected("`to` and a voltage");
                    return None;
                }
                let to = volts(self)?;
                if !self.eat_word("for") {
                    self.expected("`for` and how long");
                    return None;
                }
                let length = self.expect_time("how long, as `10ms`")?;
                match word.name.as_str() {
                    "pulse" => Wave::Pulse { from, to, length },
                    _ => Wave::Ramp { from, to, length },
                }
            }
            "file" => {
                let (path, _) = self.expect_str("the file, in quotes")?;
                Wave::File { path, text: None, span: self.since(start) }
            }
            other => {
                self.error(word.span, format!("unknown signal `{other}`: write {WAVES}"));
                return None;
            }
        })
    }

    fn parse_edge(&mut self) -> Option<Edge> {
        if self.eat_word("rising") {
            return Some(Edge::Rising);
        }
        if self.eat_word("falling") {
            return Some(Edge::Falling);
        }
        self.expected("`rising` or `falling`");
        None
    }

    fn parse_check(&mut self, start: Span, kind: TestKind) -> Option<Check> {
        let target = self.expect_path()?;
        if matches!(kind, TestKind::Console | TestKind::Bus | TestKind::Running) {
            return self.parse_check_of_firmware(start, kind, target);
        }
        let (mut edge, mut second) = (None, None);
        if matches!(kind, TestKind::Count | TestKind::Delay) {
            edge = Some(self.parse_edge()?);
        }
        if kind == TestKind::Delay {
            if !self.eat_word("to") {
                self.expected("`to` and the second net");
                return None;
            }
            second = Some((self.expect_path()?, self.parse_edge()?));
        }
        let mut threshold = None;
        let digital = kind.needs_time() || kind == TestKind::Level;
        if digital && self.eat_word("at") {
            threshold = Some(self.expect_of(units::BaseUnit::Volt, "a voltage, as `1.5V`")?);
        }
        let comparison = match self.peek() {
            Token::Eq => Comparison::Equal,
            Token::Less if kind != TestKind::Level => Comparison::Below,
            Token::Greater if kind != TestKind::Level => Comparison::Above,
            _ => {
                self.expected(if kind == TestKind::Level { "`=`" } else { "`=`, `<` or `>`" });
                return None;
            }
        };
        self.advance();
        let expected = match kind {
            TestKind::Level => {
                let Some(word) = self.eat_ident().filter(|word| ["high", "low"].contains(&word.name.as_str())) else {
                    self.expected("`high` or `low`");
                    return None;
                };
                let magnitude = f64::from(u8::from(word.name == "high"));
                Value { magnitude, prefix: None, base: None, text: word.name, span: word.span }
            }
            _ => self.expect_number("a number")?,
        };
        let right = match kind {
            TestKind::Node => Some(units::BaseUnit::Volt),
            TestKind::Current => Some(units::BaseUnit::Ampere),
            TestKind::Power => Some(units::BaseUnit::Watt),
            TestKind::Temperature => Some(units::BaseUnit::Celsius),
            TestKind::Frequency => Some(units::BaseUnit::Hertz),
            TestKind::Delay => Some(units::BaseUnit::Second),
            _ => None,
        };
        if let (Some(right), Some(unit)) = (right, expected.base)
            && right != unit
        {
            let message = format!("a {} is told in {}, not as `{}`", kind.word(), kind.unit(), expected.text);
            self.error(expected.span, message);
            return None;
        }
        let mut tolerance = None;
        // On a line of its own, in older code.
        let line_end = self.pos;
        self.skip_newlines();
        let relative = |value: Value| Tolerance::Relative(value.scaled());
        if self.eat(&Token::PlusMinus) {
            let value = self.expect_number("a tolerance, as `5%` or `10mV`")?;
            tolerance = Some(match value.prefix {
                // A duty is in percent itself: 50% +- 1% is 49% to 51%.
                Some(units::SiPrefix::Percent) if kind != TestKind::Duty => relative(value),
                _ => Tolerance::Absolute(value.scaled()),
            });
        } else if self.eat_word("tolerance") {
            if !self.expect(&Token::Eq) {
                return None;
            }
            tolerance = Some(relative(self.expect_number("a tolerance, as `5%`")?));
        } else {
            self.pos = line_end;
        }
        let word = self.peek_word().unwrap_or_default();
        let mut when = When::Now;
        match word.as_str() {
            "within" | "for" => {
                use TestKind::*;
                if !matches!(kind, Node | Current | Level | Frequency | Duty) {
                    let message = format!("a {} has no `{word}`: let the time pass with `run`", kind.word());
                    self.error_here(message);
                    return None;
                }
                self.advance();
                let time = self.expect_time("how long, as `10ms`")?;
                when = if word == "within" { When::Within(time) } else { When::For(time) };
            }
            // The only temperature there is.
            "settled" if kind == TestKind::Temperature => self.advance(),
            _ => {}
        }
        let span = self.since(start);
        let (place, target) = (target.span, target.name);
        Some(Check { kind, target, place, edge, second, threshold, comparison, expected, text: None, tolerance, when, span })
    }

    /// `console U3 contains "ready" within 1s`, or `running U3`.
    fn parse_check_of_firmware(&mut self, start: Span, kind: TestKind, target: Ident) -> Option<Check> {
        let mut text = None;
        let mut when = When::Now;
        if kind != TestKind::Running {
            if !self.eat_word("contains") {
                self.expected("`contains` and a text");
                return None;
            }
            text = Some(self.expect_str("a text, in quotes")?.0);
            if self.eat_word("within") {
                when = When::Within(self.expect_time("how long, as `10ms`")?);
            }
        }
        let span = self.since(start);
        let expected = Value { magnitude: 1.0, prefix: None, base: None, text: String::new(), span };
        Some(Check {
            kind,
            target: target.name,
            place: target.span,
            edge: None,
            second: None,
            threshold: None,
            comparison: Comparison::Equal,
            expected,
            text,
            tolerance: None,
            when,
            span,
        })
    }

    // ---------------------------------------------------------- simulate

    fn parse_sim(&mut self) -> Option<SimBlock> {
        let start = self.peek().span()?;
        self.advance(); // 'simulate'
        let mut analyses = Vec::new();
        let mut analog = Vec::new();
        let done = self.block("simulate", |parser| {
            if parser.eat_word("analog") {
                let nets = parser.expect_names();
                let parsed = nets.is_some();
                analog.extend(nets.into_iter().flatten());
                return parsed;
            }
            parser.eat_word("analysis");
            let analysis = parser.parse_analysis();
            let parsed = analysis.is_some();
            analyses.extend(analysis);
            parsed
        });
        done.then(|| SimBlock { analyses, analog, span: self.since(start) })
    }

    fn parse_analysis(&mut self) -> Option<Analysis> {
        let kind = self.eat_ident().and_then(|mut kind| {
            if kind.name == "transient" {
                kind.name = "tran".into();
            }
            let known = ["op", "dc", "ac", "tran", "noise", "sp", "temp"];
            if known.contains(&kind.name.as_str()) {
                return Some(kind);
            }
            self.pos -= 1;
            None
        });
        let Some(kind) = kind else {
            self.expected("an analysis (op, dc, ac, tran)");
            return None;
        };
        let mut params = Vec::new();
        if self.at(&Token::LBrace) {
            self.block("analysis", |parser| {
                let param = parser.parse_analysis_param();
                let parsed = param.is_some();
                params.extend(param);
                parsed
            });
        } else {
            while !matches!(self.peek(), Token::Newline | Token::RBrace | Token::Eof) {
                match self.parse_analysis_param() {
                    Some(param) => params.push(param),
                    None => self.skip_line(),
                }
            }
            params = self.spoken_analysis(&kind, params);
        }
        let span = self.since(kind.span);
        Some(Analysis { kind, params, span })
    }

    /// `key = value…`, `key value…` or only values, which get an empty key.
    fn parse_analysis_param(&mut self) -> Option<AnalysisParam> {
        let start = self.peek().span();
        let key = self.eat_ident();
        if key.is_some() {
            self.eat(&Token::Eq);
        }
        let mut values = Vec::new();
        while matches!(self.peek(), Token::Number { .. } | Token::Str { .. } | Token::Ident { .. })
        {
            // `from = 0  to = 3`: the next key.
            if matches!(self.peek_at(1), Token::Eq) {
                break;
            }
            values.push(self.parse_param_value()?);
        }
        let (Some(span), false) = (start, key.is_none() && values.is_empty()) else {
            self.expected("a value");
            return None;
        };
        let key = key.unwrap_or(Ident { name: String::new(), span });
        Some(AnalysisParam { key, values, span })
    }

    /// An analysis in words, `ac 1Hz to 1MHz points 20`, `tran 10ms` or
    /// `dc VCC 0V to 5V step 100mV`, in the order its positional form has.
    fn spoken_analysis(&mut self, kind: &Ident, params: Vec<AnalysisParam>) -> Vec<AnalysisParam> {
        let mut words = Vec::new();
        for param in &params {
            if !param.key.name.is_empty() {
                words.push(ParamValue::Word(param.key.name.clone()));
            }
            words.extend(param.values.iter().cloned());
        }
        let role = |word: &str| ["from", "to", "for", "step", "points"].contains(&word);
        let spoken = words.iter().any(|w| matches!(w, ParamValue::Word(w) if role(w)));
        let named = matches!(words.first(), Some(ParamValue::Word(w)) if w != "src" && !role(w));
        if !(spoken || kind.name == "dc" && named) {
            return params;
        }
        let mut roles: Vec<(String, Value)> = Vec::new();
        let mut source = None;
        let mut current = "from".to_string();
        for word in words {
            match word {
                ParamValue::Word(word) if role(&word) => current = word,
                ParamValue::Word(word) | ParamValue::Str(word) => source = Some(word),
                ParamValue::Num(value) => roles.push((current.clone(), value)),
            }
        }
        if !spoken {
            // `dc VCC 0 5 0.1`: only the source is told by a word.
            let key = |name: &str| Ident { name: name.into(), span: kind.span };
            let source = source.map(ParamValue::Word).into_iter().collect();
            let values = roles.into_iter().map(|(_, value)| ParamValue::Num(value)).collect();
            return vec![
                AnalysisParam { key: key("src"), values: source, span: kind.span },
                AnalysisParam { key: key(""), values, span: kind.span },
            ];
        }
        let find = |name: &str| roles.iter().find(|role| role.0 == name).map(|role| role.1.clone());
        let plain = |number: f64| Value {
            magnitude: number,
            prefix: None,
            base: None,
            text: format!("{number:e}"),
            span: kind.span,
        };
        let (from, to, step) = (find("from"), find("to"), find("step"));
        let values = match kind.name.as_str() {
            "ac" => {
                let (Some(from), Some(to)) = (from, to) else {
                    self.error(kind.span, "say from where to where: `ac 1Hz to 1MHz`".into());
                    return params;
                };
                vec![find("points").unwrap_or_else(|| plain(20.0)), from, to]
            }
            "tran" => {
                let Some(stop) = to.or_else(|| find("for")).or(from) else {
                    self.error(kind.span, "say for how long: `tran 10ms`".into());
                    return params;
                };
                step.into_iter().chain([stop]).collect()
            }
            _ => {
                let (Some(from), Some(to)) = (from, to) else {
                    let example = format!("`{} VCC 0V to 5V step 100mV`", kind.name);
                    self.error(kind.span, format!("say from where to where: {example}"));
                    return params;
                };
                let step = step.unwrap_or_else(|| plain((to.scaled() - from.scaled()) / 100.0));
                vec![from, to, step]
            }
        };
        let param = |name: &str, values: Vec<ParamValue>| AnalysisParam {
            key: Ident { name: name.into(), span: kind.span },
            values,
            span: kind.span,
        };
        let source = source.map(|source| param("src", vec![ParamValue::Word(source)]));
        let values = param("", values.into_iter().map(ParamValue::Num).collect());
        source.into_iter().chain([values]).collect()
    }

    // ---------------------------------------------------------- board

    fn parse_board(&mut self) -> Option<BoardBlock> {
        let start = self.peek().span()?;
        self.advance(); // 'board'
        let (name, name_span) = self.optional_name();
        let mut items = Vec::new();
        let done = self.block("board", |parser| {
            let item = match parser.peek_word().as_deref() {
                Some("stackup") => parser.parse_stackup().map(BoardItem::Stackup),
                Some("rules") => parser.parse_rules().map(BoardItem::Rules),
                Some("place") => parser.parse_place().map(|place| BoardItem::Place(Box::new(place))),
                Some("route") => parser.parse_route().map(BoardItem::Route),
                Some("layers") => parser.parse_layers().map(BoardItem::Layers),
                Some("plane") => parser.parse_plane().map(BoardItem::Plane),
                Some("keepout") => parser.parse_keepout().map(BoardItem::Keepout),
                Some("area") => parser.parse_area().map(BoardItem::Area),
                Some("pair") => parser.parse_pair().map(BoardItem::Pair),
                Some("match") => parser.parse_match().map(BoardItem::Match),
                Some("size" | "format" | "outline") => parser.parse_shape().map(BoardItem::Shape),
                Some("hole" | "holes") => parser.parse_holes().map(BoardItem::Holes),
                Some("track") => parser.parse_track().map(BoardItem::Track),
                Some("via") => parser.parse_via().map(BoardItem::Via),
                Some("text") => parser.parse_text().map(BoardItem::Text),
                Some("label") => parser.parse_label().map(BoardItem::Label),
                _ => {
                    parser.expected("`place`, `route`, `track`, `via`, `plane`, `keepout`, `area`, `pair`, `match`, `text`, `label`, `size`, `format`, `outline`, `holes`, `layers`, `rules` or `}` in board");
                    None
                }
            };
            let parsed = item.is_some();
            items.extend(item);
            parsed
        });
        done.then(|| BoardBlock { name, name_span, items, span: self.since(start) })
    }

    /// `layers 4`, `layers auto`
    fn parse_layers(&mut self) -> Option<Layers> {
        let start = self.peek().span()?;
        self.advance(); // 'layers'
        self.eat(&Token::Eq);
        let count = match self.eat_word("auto") {
            true => None,
            false => Some(self.expect_number("how many layers of copper, as in `layers 4`, or `auto`")?),
        };
        Some(Layers { count, span: self.since(start) })
    }

    /// Names with commas between them.
    fn parse_nets(&mut self) -> Option<Vec<Ident>> {
        let mut nets = vec![self.expect_path()?];
        while self.eat(&Token::Comma) {
            self.skip_newlines();
            nets.push(self.expect_path()?);
        }
        Some(nets)
    }

    /// `10, 5`
    fn parse_point(&mut self) -> Option<[Value; 2]> {
        let x = self.expect_number("a position in millimetres, as in `10, 5`")?;
        if !self.expect(&Token::Comma) {
            return None;
        }
        Some([x, self.expect_number("the y position in millimetres")?])
    }

    /// `0, 0 to 50, 0 to 50, 30`, which may go on in the next line after a
    /// `to`.
    fn parse_corners(&mut self) -> Option<Vec<[Value; 2]>> {
        let mut corners = vec![self.parse_point()?];
        while self.eat_word("to") {
            self.skip_newlines();
            corners.push(self.parse_point()?);
        }
        if corners.len() < 2 {
            self.expected("`to` and another corner, as in `0, 0 to 50, 30`");
            return None;
        }
        Some(corners)
    }

    /// `size 100, 80 corner 3`, `format din_4 rotated 90`,
    /// `outline 0, 0 to 50, 0 to 50, 30`
    fn parse_shape(&mut self) -> Option<Shape> {
        let start = self.peek().span()?;
        let word = self.peek_word()?;
        self.advance(); // the word
        let mut kind = match word.as_str() {
            "size" => ShapeKind::Size { size: self.parse_point()?, corner: None },
            "outline" => ShapeKind::Outline(self.parse_corners()?),
            _ => ShapeKind::Format { name: self.expect_ident()?, length: None },
        };
        let (mut at, mut rot) = (None, None);
        loop {
            match &mut kind {
                ShapeKind::Size { corner, .. } if self.eat_word("corner") => {
                    *corner = Some(self.expect_number("what the corners are rounded by, as `3mm`")?);
                }
                ShapeKind::Format { length, .. } if self.eat_word("length") => {
                    *length = Some(self.expect_number("how long the board is, as `120mm`")?);
                }
                ShapeKind::Format { .. } if self.eat_word("rotated") || self.eat_word("rot") => {
                    rot = Some(self.expect_number("a quarter of a turn or more, as `90`")?);
                }
                ShapeKind::Size { .. } | ShapeKind::Format { .. } if self.eat_word("at") => {
                    at = Some(self.parse_point()?);
                }
                _ => break,
            }
        }
        Some(Shape { kind, at, rot, span: self.since(start) })
    }

    /// `hole 5, 5 m3`, `holes 3.2mm inset 4`
    fn parse_holes(&mut self) -> Option<Holes> {
        let start = self.peek().span()?;
        let one = self.eat_word("hole");
        if !one {
            self.advance(); // 'holes'
        }
        let at = match one {
            true => {
                self.eat_word("at");
                Some(self.parse_point()?)
            }
            false => None,
        };
        let size = match self.peek() {
            Token::Ident { .. } => HoleSize::Screw(self.expect_path()?),
            _ => HoleSize::Wide(self.expect_number("a screw or a diameter, as `m3` or `3.2mm`")?),
        };
        let inset = match !one && self.eat_word("inset") {
            true => Some(self.expect_number("how far from the edges, as `4mm`")?),
            false => None,
        };
        Some(Holes { at, size, inset, span: self.since(start) })
    }

    /// `plane GND`, `plane GND on inner1 within 0, 0 to 48, 80`
    fn parse_plane(&mut self) -> Option<Plane> {
        let start = self.peek().span()?;
        self.advance(); // 'plane'
        let nets = self.parse_nets()?;
        let layer = match self.eat_word("on") {
            true => Some(self.expect_path()?),
            false => None,
        };
        let within = match self.eat_word("within") {
            true => Some(self.parse_corners()?),
            false => None,
        };
        Some(Plane { nets, layer, within, span: self.since(start) })
    }

    /// `keepout tracks, vias 40, 0 to 60, 12 on top`
    fn parse_keepout(&mut self) -> Option<Keepout> {
        let start = self.peek().span()?;
        self.advance(); // 'keepout'
        let mut what = Vec::new();
        while let Some(word) = self.peek_word() {
            if !["tracks", "vias", "planes"].contains(&word.as_str()) {
                self.expected("`tracks`, `vias`, `planes` or the first corner, as in `keepout 40, 0 to 60, 12`");
                return None;
            }
            what.push(self.expect_ident()?);
            if !self.eat(&Token::Comma) {
                break;
            }
        }
        let within = self.parse_corners()?;
        let mut layers = Vec::new();
        if self.eat_word("on") {
            layers = self.parse_nets()?;
        }
        Some(Keepout { what, within, layers, span: self.since(start) })
    }

    /// `area HV 40, 0 to 60, 12 on top clearance 0.6mm`
    fn parse_area(&mut self) -> Option<Area> {
        let start = self.peek().span()?;
        self.advance(); // 'area'
        let name = self.expect_title()?;
        let within = self.parse_corners()?;
        let (mut layers, mut clearance) = (Vec::new(), None);
        if self.eat_word("on") {
            layers = self.parse_nets()?;
        }
        if self.eat_word("clearance") {
            self.eat(&Token::Eq);
            clearance = Some(self.expect_number("the distance between nets, as `0.6mm`")?);
        }
        Some(Area { name, within, layers, clearance, span: self.since(start) })
    }

    /// A name, in quotes where it is not a word: KiCad's may have spaces.
    fn expect_title(&mut self) -> Option<Ident> {
        if let Token::Str { value, span } = self.peek() {
            self.advance();
            return Some(Ident { name: value, span });
        }
        self.expect_path()
    }

    /// `clearance 0.6mm class HV`, both of which may be missing.
    fn parse_keeps(&mut self) -> Option<(Option<Value>, Option<Ident>)> {
        let (mut clearance, mut class) = (None, None);
        loop {
            if self.eat_word("clearance") {
                self.eat(&Token::Eq);
                clearance = Some(self.expect_number("what it keeps from other nets, as `0.3mm`")?);
            } else if self.eat_word("class") {
                class = Some(self.expect_title()?);
            } else {
                return Some((clearance, class));
            }
        }
    }

    /// `pair USB_P, USB_N 0.2mm gap 0.15mm`
    fn parse_pair(&mut self) -> Option<Pair> {
        let start = self.peek().span()?;
        self.advance(); // 'pair'
        let first = self.expect_path()?;
        if !self.eat(&Token::Comma) {
            self.expected(&format!("`,` and the other net, as in `pair {}, other`", first.name));
            return None;
        }
        self.skip_newlines();
        let nets = [first, self.expect_path()?];
        let mut ohms = None;
        if let Token::Number { span } = self.peek()
            && units::parse_value(span_text(&self.src, span), span).is_some_and(|value| value.base == Some(units::BaseUnit::Ohm))
        {
            ohms = Some(self.expect_number("an impedance, as `90ohm`")?);
        }
        let width = match self.eat_word("width") || matches!(self.peek(), Token::Number { .. }) {
            true => {
                self.eat(&Token::Eq);
                Some(self.expect_number("the width of each track, as `0.2mm`")?)
            }
            false => None,
        };
        let gap = match self.eat_word("gap") {
            true => {
                self.eat(&Token::Eq);
                Some(self.expect_number("what is between the tracks, as `0.15mm`")?)
            }
            false => None,
        };
        let (clearance, class) = self.parse_keeps()?;
        let off = self.eat_word("off");
        Some(Pair { nets, ohms, width, gap, clearance, class, off, span: self.since(start) })
    }

    /// `match CLK, D0, D1 within 0.5mm`
    fn parse_match(&mut self) -> Option<Match> {
        let start = self.peek().span()?;
        self.advance(); // 'match'
        let nets = self.parse_nets()?;
        let within = match self.eat_word("within") {
            true => Some(self.expect_number("how much they may differ, as `0.5mm`")?),
            false => None,
        };
        Some(Match { nets, within, span: self.since(start) })
    }

    fn parse_stackup(&mut self) -> Option<Stackup> {
        let start = self.peek().span()?;
        self.advance(); // 'stackup'
        let mut count = None;
        let mut name = None;
        match self.peek() {
            Token::Number { .. } => count = Some(self.expect_number("how many layers")?),
            Token::Ident { .. } => {
                let mut said = self.expect_ident()?;
                // As makers write it: `JLC04161H-7628`.
                if let Token::Number { span } = self.peek()
                    && span.start == said.span.end
                {
                    self.advance();
                    said = Ident { name: format!("{}{}", said.name, span_text(&self.src, span)), span: said.span.to(span.end) };
                }
                name = Some(said);
            }
            Token::Str { .. } => {
                let (said, span) = self.expect_str("the name of a stackup")?;
                name = Some(Ident { name: said, span });
            }
            _ => {}
        }
        if name.is_some() && !matches!(self.peek(), Token::LBrace) {
            return Some(Stackup { name, file: None, sheets: Vec::new(), count, layers: Vec::new(), span: self.since(start) });
        }
        let (mut layers, mut sheets) = (Vec::new(), Vec::new());
        let done = self.block("stackup", |parser| {
            if matches!(parser.peek_word().as_deref(), Some("copper" | "prepreg" | "core")) {
                let Some(kind) = parser.expect_ident() else { return false };
                let example = format!("how thick it is, as `{} {}`", kind.name, if kind.name == "copper" { "35um" } else { "0.2mm 4.4" });
                let Some(thickness) = parser.expect_number(&example) else { return false };
                let mut er = None;
                if kind.name != "copper" && (parser.eat_word("er") || matches!(parser.peek(), Token::Number { .. })) {
                    let Some(value) = parser.expect_number("its dielectric constant, as `4.4`") else { return false };
                    er = Some(value);
                }
                sheets.push(StackSheet { span: parser.since(kind.span), kind, thickness, er });
                return true;
            }
            // `layer F.Cu { … }`, or only `F.Cu { … }`.
            parser.eat_word("layer");
            let Some(name) = parser.expect_path() else { return false };
            let mut props = Vec::new();
            let done = parser.block("layer", |parser| {
                let Some(key) = parser.expect_ident() else { return false };
                parser.eat(&Token::Eq);
                let Some(value) = parser.parse_param_value() else { return false };
                props.push(LayerProp { span: key.span, key, value });
                true
            });
            let span = parser.since(name.span);
            layers.push(Layer { name: name.name, name_span: name.span, props, span });
            done
        });
        done.then(|| Stackup { name, file: None, sheets, count, layers, span: self.since(start) })
    }

    fn parse_rules(&mut self) -> Option<Rules> {
        let start = self.peek().span()?;
        self.advance(); // 'rules'
        let mut rules = Vec::new();
        let done = self.block("rules", |parser| {
            let Some(name) = parser.expect_ident() else { return false };
            parser.eat(&Token::Eq);
            // `min = 150um default = 250um`
            let mut values = Vec::new();
            while matches!(parser.peek(), Token::Number { .. } | Token::Ident { .. }) {
                let Some(value) = parser.parse_param_value() else { return false };
                values.push(value);
                parser.eat(&Token::Eq);
            }
            rules.push(Rule { span: name.span, name, values });
            true
        });
        done.then(|| Rules { rules, span: self.since(start) })
    }

    /// `place R1 at 10, 5 on bottom rotated 90`; also `at (10, 5) on B.Cu
    /// rot = 90`.
    fn parse_place(&mut self) -> Option<Place> {
        let start = self.peek().span()?;
        self.advance(); // 'place'
        let part = self.expect_path()?;
        self.skip_newlines();
        if !self.eat_word("at") {
            self.expected(&format!("`at` and a position, as in `place {} at 10, 5`", part.name));
            return None;
        }
        self.skip_newlines();
        let bracket = self.eat(&Token::LParen);
        let x = self.expect_number("the x position in millimetres")?;
        if !self.expect(&Token::Comma) {
            return None;
        }
        let y = self.expect_number("the y position in millimetres")?;
        if bracket && !self.expect(&Token::RParen) {
            return None;
        }
        let mut layer = None;
        let mut rot = None;
        loop {
            // The rest may be in the next line.
            let mut next = 0;
            while matches!(self.peek_at(next), Token::Newline) {
                next += 1;
            }
            match self.peek_at(next) {
                Token::Ident { name, .. } if name == "on" => {
                    self.pos += next + 1;
                    layer = Some(self.expect_path()?.name);
                }
                Token::Ident { name, .. } if name == "rot" || name == "rotated" => {
                    self.pos += next + 1;
                    self.eat(&Token::Eq);
                    rot = Some(self.expect_number("an angle in degrees")?);
                }
                _ => break,
            }
        }
        Some(Place { part, x, y, layer, rot, span: self.since(start) })
    }

    /// `track R1.2 to 15, 8 on bottom to C1.1 width 0.5mm`. The net may be
    /// named first, and has to be where no pin tells it.
    fn parse_track(&mut self) -> Option<Track> {
        let start = self.peek().span()?;
        self.advance(); // 'track'
        let mut net = None;
        let mut corners = Vec::new();
        if self.peek_word().is_some() {
            let name = self.expect_path()?;
            let goes_on = match self.peek() {
                Token::Number { .. } => true,
                Token::Ident { name, .. } => !["to", "on", "width"].contains(&name.as_str()),
                _ => false,
            };
            match goes_on {
                true => net = Some(name),
                false => corners.push(self.parse_corner_at(name.span, Spot::Pin(name))?),
            }
        }
        if corners.is_empty() {
            corners.push(self.parse_corner()?);
        }
        while self.eat_word("to") {
            self.skip_newlines();
            corners.push(self.parse_corner()?);
        }
        if corners.len() < 2 {
            self.expected("`to` and where the track goes, as in `track R1.2 to 15, 8 to C1.1`");
            return None;
        }
        let width = self.parse_width()?;
        if net.is_none() && corners.iter().all(|corner| matches!(corner.at, Spot::Point(_))) {
            let span = self.since(start);
            let message = "which net is it? Name it first, as in `track GND 10, 5 to 20, 5`";
            self.diagnostics.push(Diagnostic::error(span, message.to_string()));
            return None;
        }
        Some(Track { net, corners, width, span: self.since(start) })
    }

    /// `15, 8`, `C1.1`, either with `on bottom`.
    fn parse_corner(&mut self) -> Option<Corner> {
        let start = self.peek().span().unwrap_or_else(|| self.last_span());
        let at = match self.peek_word() {
            Some(_) => Spot::Pin(self.expect_path()?),
            None => Spot::Point(self.parse_point()?),
        };
        self.parse_corner_at(start, at)
    }

    fn parse_corner_at(&mut self, start: Span, at: Spot) -> Option<Corner> {
        let layer = match self.eat_word("on") {
            true => Some(self.expect_path()?),
            false => None,
        };
        Some(Corner { at, layer, span: self.since(start) })
    }

    /// `width 0.3mm`, or only `0.3mm`, where there is one. `None` when what
    /// is there is wrong.
    fn parse_width(&mut self) -> Option<Option<Value>> {
        if self.eat_word("width") {
            self.eat(&Token::Eq);
        } else if !matches!(self.peek(), Token::Number { .. }) {
            return Some(None);
        }
        self.expect_number("the width, as `0.3mm`").map(Some)
    }

    /// `via GND at 10, 5`, or `via GND at 10, 5 0.8mm 0.4mm`
    fn parse_via(&mut self) -> Option<Via> {
        let start = self.peek().span()?;
        self.advance(); // 'via'
        let net = self.expect_path()?;
        self.eat_word("at");
        let at = self.parse_point()?;
        let size = match self.peek() {
            Token::Number { .. } => {
                Some([self.expect_number("the size, as `0.8mm`")?, self.expect_number("the drill, as `0.4mm`")?])
            }
            _ => None,
        };
        Some(Via { net, at, size, span: self.since(start) })
    }

    /// `text "v1.2" at 10, 5 on bottom rotated 90 size 1.5`
    fn parse_text(&mut self) -> Option<BoardText> {
        let start = self.peek().span()?;
        self.advance(); // 'text'
        let (text, _) = self.expect_str("the text in quotes, as in `text \"v1.2\" at 10, 5`")?;
        if !self.eat_word("at") {
            self.expected("`at` and a position, as in `text \"v1.2\" at 10, 5`");
            return None;
        }
        let at = self.parse_point()?;
        let mut layer = None;
        let (mut rot, mut size) = (None, None);
        loop {
            if self.eat_word("on") {
                layer = Some(self.expect_path()?);
            } else if !self.parse_lettering(&mut rot, &mut size)? {
                break;
            }
        }
        Some(BoardText { text, at, layer, rot, size, span: self.since(start) })
    }

    /// `label R1 at 0, -2 rotated 90 size 0.8`, `label R1 off`
    fn parse_label(&mut self) -> Option<PartLabel> {
        let start = self.peek().span()?;
        self.advance(); // 'label'
        let part = self.expect_path()?;
        let shown = !self.eat_word("off");
        let at = if shown && self.eat_word("at") { Some(self.parse_point()?) } else { None };
        let (mut rot, mut size) = (None, None);
        while shown && self.parse_lettering(&mut rot, &mut size)? {}
        if shown && at.is_none() && rot.is_none() && size.is_none() {
            self.expected(&format!("`at`, `rotated`, `size` or `off`, as in `label {} at 0, -2`", part.name));
            return None;
        }
        Some(PartLabel { part, shown, at, rot, size, span: self.since(start) })
    }

    /// `rotated 90` or `size 1.5`, if there is either. `None` when what
    /// follows is wrong.
    fn parse_lettering(&mut self, rot: &mut Option<Value>, size: &mut Option<Value>) -> Option<bool> {
        if self.eat_word("rotated") {
            *rot = Some(self.expect_number("an angle in degrees")?);
        } else if self.eat_word("size") {
            *size = Some(self.expect_number("the height of the letters in millimetres")?);
        } else {
            return Some(false);
        }
        Some(true)
    }

    /// `route out, VCC 0.3mm`, or a block of such lines.
    fn parse_route(&mut self) -> Option<Route> {
        let start = self.peek().span()?;
        self.advance(); // 'route'
        let mut entries = Vec::new();
        let done = if self.peek_word().is_some() {
            self.parse_route_entry(&mut entries)
        } else {
            self.block("route", |parser| parser.parse_route_entry(&mut entries))
        };
        done.then(|| Route { entries, span: self.since(start) })
    }

    fn parse_route_entry(&mut self, entries: &mut Vec<RouteEntry>) -> bool {
        let mut nets = Vec::new();
        loop {
            let Some(net) = self.expect_path() else { return false };
            nets.push(net);
            if !self.eat(&Token::Comma) {
                break;
            }
            self.skip_newlines();
        }
        let off = self.eat_word("off");
        let Some(width) = (if off { Some(None) } else { self.parse_width() }) else { return false };
        // `route RF 50ohm`
        let (ohms, width) = match width {
            Some(value) if value.base == Some(units::BaseUnit::Ohm) => (Some(value), None),
            width => (None, width),
        };
        let Some((clearance, class)) = self.parse_keeps() else { return false };
        // `route all 0.15mm at U3`
        let mut near = Vec::new();
        if width.is_some() && self.eat_word("at") {
            loop {
                let Some(place) = self.expect_title() else { return false };
                near.push(place);
                if !self.eat(&Token::Comma) {
                    break;
                }
                self.skip_newlines();
            }
        }
        // `route SDA off`, or at the end of what holds for it all the same.
        let off = off || near.is_empty() && self.eat_word("off");
        let entry = |net: Ident| RouteEntry {
            span: net.span, net, width: width.clone(), ohms: ohms.clone(),
            clearance: clearance.clone(), class: class.clone(), off, near: near.clone() };
        entries.extend(nets.into_iter().map(entry));
        true
    }

    // ---------------------------------------------------------- circuit / net

    fn parse_circuit(&mut self) -> Option<CircuitDef> {
        let start = self.peek().span()?;
        self.advance(); // 'circuit'
        let name = self.expect_ident()?;
        let mut pins = Vec::new();
        let mut body = Vec::new();
        let done = self.block("circuit", |parser| {
            let direction = match parser.peek_word().as_deref() {
                Some("input") => PinDirection::Input,
                Some("output") => PinDirection::Output,
                Some("bidir") => PinDirection::Bidir,
                _ => return parser.parse_item(&mut body),
            };
            if !matches!(parser.peek_at(1), Token::Ident { .. }) {
                return parser.parse_item(&mut body);
            }
            parser.advance();
            let Some(names) = parser.expect_names() else { return false };
            pins.extend(names.into_iter().map(|name| PinDecl { direction, span: name.span, name }));
            true
        });
        done.then(|| CircuitDef { name, pins, body, span: self.since(start) })
    }

    /// `part ne555 { left 2 TRIG, 6 THRES  … }`.
    /// A model file named in it becomes an import before it.
    fn parse_part(&mut self, items: &mut Vec<Item>) -> bool {
        let Some(start) = self.peek().span() else { return false };
        self.advance(); // 'part'
        let Some(name) = self.expect_ident() else { return false };
        let mut pins = Vec::new();
        let mut model = None;
        let mut footprint = None;
        let mut symbol = None;
        let done = self.block("part", |parser| {
            let side = match parser.peek_word().as_deref() {
                Some("left") => Some(Side::Left),
                Some("right") => Some(Side::Right),
                Some("top") => Some(Side::Top),
                Some("bottom") => Some(Side::Bottom),
                Some("pin" | "pins") => None,
                Some("symbol") => {
                    parser.advance();
                    symbol = parser.expect_str("the symbol's name, as in `symbol \"Timer:NE555P\"`");
                    return symbol.is_some();
                }
                Some("footprint") => {
                    parser.advance();
                    let name = parser.expect_str("the footprint's name, in quotes");
                    footprint = name.map(|name| name.0);
                    return footprint.is_some();
                }
                Some("model") => {
                    model = parser.parse_model(items);
                    return model.is_some();
                }
                _ => {
                    let known = "`left`, `right`, `top`, `bottom`, `pins`, `symbol`, `footprint` or `model`";
                    parser.expected(known);
                    return false;
                }
            };
            parser.advance();
            loop {
                let Some(pin) = parser.parse_part_pin(side) else { return false };
                pins.push(pin);
                if !parser.eat(&Token::Comma) {
                    return true;
                }
                parser.skip_newlines();
            }
        });
        if done {
            let span = self.since(start);
            items.push(Item::Part(PartDef { name, pins, symbol, footprint, model, span }));
        }
        done
    }

    /// `model "lm358.lib" LM358 (3, 2, 8, 4, 1)`.
    fn parse_model(&mut self, items: &mut Vec<Item>) -> Option<ModelRef> {
        let start = self.peek().span()?;
        self.advance(); // 'model'
        let mut file = None;
        if let Token::Str { value, span } = self.peek()
            && is_model_file(&value)
        {
            self.advance();
            items.push(Item::Import(Import { path: value.clone(), names: ImportNames::All, span }));
            file = Some(value);
        }
        let name = self.eat_name();
        if file.is_none() && name.is_none() {
            self.expected("the model's file or name, as in `model \"lm358.lib\"`");
            return None;
        }
        let mut pins = Vec::new();
        if self.eat(&Token::LParen) {
            loop {
                self.skip_newlines();
                match self.eat_name() {
                    Some(pin) => pins.push(pin),
                    None => {
                        self.expected("the pins in the order of the model's connections");
                        return None;
                    }
                }
                self.eat(&Token::Comma);
                self.skip_newlines();
                if self.eat(&Token::RParen) {
                    break;
                }
            }
        }
        Some(ModelRef { file, name, pins, span: self.since(start) })
    }

    /// A name that may begin with a digit or be in quotes: `2N3904`.
    fn eat_name(&mut self) -> Option<String> {
        let name = match self.peek() {
            Token::Ident { name, .. } => name,
            Token::Str { value, .. } => value,
            Token::Number { span } => span_text(&self.src, span).to_string(),
            _ => return None,
        };
        self.advance();
        Some(name)
    }

    /// A pin's number, `8` or `A1`, and its name, if it has one.
    fn parse_part_pin(&mut self, side: Option<Side>) -> Option<PartPin> {
        let (Token::Number { span } | Token::Ident { span, .. }) = self.peek() else {
            self.expected("a pin's number, as in `1 VCC`");
            return None;
        };
        self.advance();
        let number = span_text(&self.src, span).to_string();
        let name = match self.peek() {
            Token::Ident { name, .. } | Token::Str { value: name, .. } => {
                self.advance();
                Some(name)
            }
            _ => None,
        };
        Some(PartPin { number, name, side, span: self.since(span) })
    }

    fn parse_net_decl(&mut self) -> Option<NetDecl> {
        let start = self.peek().span()?;
        self.advance(); // 'net'
        let name = self.expect_ident()?;
        let mut terms = Vec::new();
        let done = self.block("net", |parser| {
            let term = parser.parse_term();
            let parsed = term.is_some();
            terms.extend(term);
            parser.eat(&Token::Comma);
            parsed
        });
        done.then(|| NetDecl { name, terms, span: self.since(start) })
    }

    fn parse_interface(&mut self) -> Option<Interface> {
        let start = self.peek().span()?;
        self.advance(); // 'interface'
        let name = self.expect_ident()?;
        let nets = self.parse_nets()?;
        Some(Interface { name, nets, span: self.since(start) })
    }

    // ---------------------------------------------------------- sheet

    /// Whether this is a block, and `sheet` not the name of something.
    fn begins_sheet(&self) -> bool {
        match self.peek_at(1) {
            Token::LBrace | Token::Str { .. } => true,
            Token::Ident { .. } => {
                (2..).map(|n| self.peek_at(n)).find(|token| {
                    !matches!(token, Token::Dot | Token::Ident { .. } | Token::Number { .. })
                }) == Some(Token::LBrace)
            }
            _ => false,
        }
    }

    /// `sheet { … }`, `sheet "power.ecl" { … }`, `sheet F1 { … }`
    fn parse_sheet(&mut self) -> Option<SheetBlock> {
        let start = self.peek().span()?;
        self.advance(); // 'sheet'
        let of = match self.peek() {
            Token::Str { value, span } => {
                self.advance();
                SheetOf::File { name: value, number: None, span }
            }
            Token::Ident { .. } => SheetOf::Use(self.expect_path()?),
            _ => SheetOf::Whole,
        };
        let mut items = Vec::new();
        let done = self.block("sheet", |parser| {
            let item = match parser.peek_word().as_deref() {
                Some("place") => parser.parse_sheet_place().map(|place| SheetItem::Place(Box::new(place))),
                Some(word @ ("tag" | "wire")) => {
                    let start = parser.peek().span();
                    parser.advance();
                    let nets = parser.parse_nets();
                    start.zip(nets).map(|(start, nets)| match word {
                        "tag" => SheetItem::Tag(nets, parser.since(start)),
                        _ => SheetItem::Wire(nets, parser.since(start)),
                    })
                }
                _ => {
                    parser.expected("`place`, `tag`, `wire` or `}` in sheet");
                    None
                }
            };
            let parsed = item.is_some();
            items.extend(item);
            parsed
        });
        done.then(|| SheetBlock { of, items, span: self.since(start) })
    }

    /// `place U1 at 20, 10 rotated 90 mirrored`
    fn parse_sheet_place(&mut self) -> Option<SheetPlace> {
        let start = self.peek().span()?;
        self.advance(); // 'place'
        let part = self.expect_path()?;
        if !self.eat_word("at") {
            self.expected(&format!("`at` and a position, as in `place {} at 20, 10`", part.name));
            return None;
        }
        let x = self.expect_number("a position in steps of the grid, as in `20, 10`")?;
        if !self.expect(&Token::Comma) {
            return None;
        }
        let at = [x, self.expect_number("the y position in steps of the grid")?];
        let (mut rot, mut mirrored) = (None, false);
        loop {
            if self.eat_word("rotated") {
                rot = Some(self.expect_number("an angle in degrees")?);
            } else if self.eat_word("mirrored") {
                mirrored = true;
            } else {
                break;
            }
        }
        Some(SheetPlace { part, at, rot, mirrored, span: self.since(start) })
    }

    // ---------------------------------------------------------- assign / connect

    /// `R1 = 10k`, `R1, R2 = 10k` or `VCC -- R1 -- GND`.
    fn parse_assign_or_connect(&mut self, items: &mut Vec<Item>) -> Option<()> {
        if !matches!(self.peek(), Token::Ident { .. } | Token::LParen) {
            self.expected("a part, a connection or a block");
            return None;
        }
        let first = self.parse_term()?;
        match (&first, self.peek()) {
            (Term::Net(name), Token::Eq | Token::Comma) => {
                let mut names = vec![name.clone()];
                while self.eat(&Token::Comma) {
                    self.skip_newlines();
                    names.push(self.expect_ident()?);
                }
                if !self.expect(&Token::Eq) {
                    return None;
                }
                let value = self.parse_value_expr()?;
                if let Token::Number { span } | Token::Str { span, .. } = self.peek() {
                    let text = span_text(&self.src, span).to_string();
                    let message = format!("`{text}` needs a name, as in `voltage={text}`");
                    self.error(span, message);
                    return None;
                }
                items.extend(names.into_iter().map(|name| {
                    let span = name.span.to(value.span().end);
                    Item::Assign(Assign { name, value: value.clone(), span })
                }));
                Some(())
            }
            (_, Token::Eq) => {
                let name = span_text(&self.src, first.span());
                let message = format!("`{name}` cannot be assigned to; `--` connects");
                self.error(first.span(), message);
                None
            }
            _ => {
                let chain = self.parse_chain(first)?;
                if let [only] = chain.as_slice() {
                    let name = span_text(&self.src, only.span()).to_string();
                    self.expected(&format!("`=` or `--` after `{name}`"));
                    return None;
                }
                let span = self.since(chain[0].span());
                items.push(Item::Connect(Connect { chain, span }));
                Some(())
            }
        }
    }

    fn parse_value_expr(&mut self) -> Option<ValueExpr> {
        let start = self.peek().span();
        // A symbol of a library, by its name: `"Timer:NE555P"`.
        if let Token::Str { value: name, span } = self.peek()
            && is_library_id(&name)
        {
            self.advance();
            let kind = Ident { name, span };
            let named = matches!(self.peek(), Token::Ident { .. });
            let (value, label) = match self.peek() {
                Token::Ident { .. } if matches!(self.peek_at(1), Token::Eq) => (None, None),
                _ if !named && !matches!(self.peek(), Token::Number { .. } | Token::Str { .. }) => {
                    (None, None)
                }
                _ => match self.parse_part_value()? {
                    ParamValue::Num(value) => (Some(value), None),
                    label => (None, Some(label)),
                },
            };
            let props = self.parse_props()?;
            return Some(ValueExpr::Part { kind, value, label, props, span: self.since(span) });
        }
        if let (Token::Number { .. } | Token::Str { .. }, Some(start)) = (self.peek(), start) {
            let value = self.parse_part_value()?;
            let props = self.parse_props()?;
            return Some(ValueExpr::Value { value, props, span: self.since(start) });
        }
        if start.is_none() {
            self.expected("a value or a part, as `10k` or `led red`");
            return None;
        }
        let id = self.expect_path()?;
        let start = id.span;
        match self.peek() {
            Token::LParen => {
                let args = self.parse_call_args()?;
                Some(ValueExpr::Call { name: id, args, span: self.since(start) })
            }
            Token::LBrace => {
                let mut args = Vec::new();
                let done = self.block("instance", |parser| {
                    let Some(name) = parser.expect_ident() else { return false };
                    if !parser.expect(&Token::Eq) {
                        return false;
                    }
                    let Some(value) = parser.parse_param_value() else { return false };
                    args.push(Prop { span: parser.since(name.span), name, value });
                    parser.eat(&Token::Comma);
                    true
                });
                done.then(|| ValueExpr::Instance { circuit: id, args, span: self.since(start) })
            }
            // `led pkg=0805` has properties and no value.
            Token::Ident { .. } if matches!(self.peek_at(1), Token::Eq) => {
                let props = self.parse_props()?;
                let span = self.since(start);
                Some(ValueExpr::Part { kind: id, value: None, label: None, props, span })
            }
            Token::Number { .. } | Token::Str { .. } | Token::Ident { .. } => {
                let (value, label) = match self.parse_part_value()? {
                    ParamValue::Num(value) => (Some(value), None),
                    label => (None, Some(label)),
                };
                let props = self.parse_props()?;
                Some(ValueExpr::Part { kind: id, value, label, props, span: self.since(start) })
            }
            _ => Some(ValueExpr::Ref { name: id, span: start }),
        }
    }

    /// A part's value: a number, in quotes or not, or a name such as
    /// `red` or `1N4148`.
    fn parse_part_value(&mut self) -> Option<ParamValue> {
        let (text, span) = match self.peek() {
            Token::Number { span } => (span_text(&self.src, span).to_string(), span),
            Token::Str { value, span } => (value, span),
            _ => return Some(ParamValue::Word(self.expect_path()?.name)),
        };
        self.advance();
        Some(units::parse_value(&text, span).map_or(ParamValue::Str(text), ParamValue::Num))
    }

    /// `key = value` or `key value` pairs until the end of the line.
    fn parse_props(&mut self) -> Option<Vec<Prop>> {
        let mut props = Vec::new();
        while let Some(name) = self.eat_ident() {
            self.eat(&Token::Eq);
            // The name of a model may begin with a digit: `model=1N4148`.
            let value = match self.peek() {
                Token::Number { .. } if name.name == "model" => ParamValue::Str(self.eat_name()?),
                _ => self.parse_param_value()?,
            };
            props.push(Prop { span: self.since(name.span), name, value });
        }
        Some(props)
    }

    fn parse_param_value(&mut self) -> Option<ParamValue> {
        match self.peek() {
            Token::Number { .. } => self.expect_number("a value").map(ParamValue::Num),
            Token::Str { value, .. } => {
                self.advance();
                Some(ParamValue::Str(value))
            }
            Token::Ident { .. } => self.expect_path().map(|path| ParamValue::Word(path.name)),
            _ => {
                self.expected("a value");
                None
            }
        }
    }

    /// The rest of a chain that begins with `first`. It may go on in the
    /// next line, before or after a `--`.
    fn parse_chain(&mut self, first: Term) -> Option<Vec<Term>> {
        let mut chain = vec![first];
        loop {
            let mut next = 0;
            while matches!(self.peek_at(next), Token::Newline) {
                next += 1;
            }
            if !matches!(self.peek_at(next), Token::DashDash) {
                return Some(chain);
            }
            self.pos += next + 1;
            self.skip_newlines();
            chain.push(self.parse_term()?);
        }
    }

    fn parse_term(&mut self) -> Option<Term> {
        if self.at(&Token::LParen) {
            // A bracket has no span: the group is told by what is in it.
            self.advance();
            let mut branches = Vec::new();
            loop {
                self.skip_newlines();
                let first = self.parse_term()?;
                branches.push(self.parse_chain(first)?);
                self.skip_newlines();
                if !self.eat(&Token::Comma) {
                    break;
                }
            }
            let start = branches[0][0].span();
            if !self.expect(&Token::RParen) {
                return None;
            }
            return Some(Term::Group { branches, span: self.since(start) });
        }
        let path = self.expect_path()?;
        if self.at(&Token::LParen) {
            let args = self.parse_call_args()?;
            let span = self.since(path.span);
            return Some(Term::Call { name: path, args, span });
        }
        let Some((owner, pin)) = path.name.rsplit_once('.') else { return Some(Term::Net(path)) };
        let (start, end) = (path.span.start, path.span.end);
        let span = path.span;
        Some(Term::Pin {
            owner: Ident {
                name: owner.to_string(),
                span: Span { end: end - pin.len() - 1, start, ..span },
            },
            pin: Ident { name: pin.to_string(), span: Span { start: end - pin.len(), ..span } },
            span,
        })
    }

    /// `(` [param (`,` param)*] `)`.
    fn parse_call_args(&mut self) -> Option<Vec<ParamValue>> {
        self.advance(); // '('
        let mut args = Vec::new();
        loop {
            self.skip_newlines();
            if self.eat(&Token::RParen) {
                return Some(args);
            }
            args.push(self.parse_param_value()?);
            self.skip_newlines();
            if !self.eat(&Token::Comma) && !self.at(&Token::RParen) {
                self.expected("`,` or `)`");
                return None;
            }
        }
    }
}

/// Whether `text` is the name of something in a library, `library:name`.
pub fn is_library_id(text: &str) -> bool {
    text.split_once(':').is_some_and(|(library, name)| !library.is_empty() && !name.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_empty() {
        let (doc, diags, _lm) = parse("");
        assert!(doc.items.is_empty());
        assert!(diags.is_empty());
    }

    #[test]
    fn parse_simple_assign() {
        let (doc, diags, _lm) = parse("R1 = res \"10k\"");
        assert!(diags.is_empty(), "{diags:?}");
        assert_eq!(doc.items.len(), 1);
        match &doc.items[0] {
            Item::Assign(a) => {
                assert_eq!(a.name.name, "R1");
                match &a.value {
                    ValueExpr::Part { kind, value, props, .. } => {
                        assert_eq!(kind.name, "res");
                        assert_eq!(value.as_ref().unwrap().text, "10k");
                        assert!(props.is_empty());
                    }
                    _ => panic!("expected Part"),
                }
            }
            _ => panic!("expected Assign"),
        }
    }

    #[test]
    fn parse_props() {
        let (doc, diags, _lm) = parse("R1 = res \"10k\" ref=R1 pkg=R_0402");
        assert!(diags.is_empty(), "{diags:?}");
        match &doc.items[0] {
            Item::Assign(a) => match &a.value {
                ValueExpr::Part { props, .. } => {
                    assert_eq!(props.len(), 2);
                    assert_eq!(props[0].name.name, "ref");
                    assert_eq!(props[1].name.name, "pkg");
                }
                _ => panic!(),
            },
            _ => panic!(),
        }
    }

    #[test]
    fn parse_connect_chain() {
        let (doc, diags, _lm) = parse("VCC -- R1.pin1");
        assert!(diags.is_empty(), "{diags:?}");
        match &doc.items[0] {
            Item::Connect(c) => {
                assert_eq!(c.chain.len(), 2);
                assert!(matches!(&c.chain[0], Term::Net(n) if n.name == "VCC"));
                assert!(matches!(&c.chain[1], Term::Pin { owner, pin, .. } if owner.name == "R1" && pin.name == "pin1"));
            }
            _ => panic!(),
        }
    }

    #[test]
    fn parse_rail_call() {
        let (doc, diags, _lm) = parse("VCC = rail(\"VCC\", 5V)");
        assert!(diags.is_empty(), "{diags:?}");
        match &doc.items[0] {
            Item::Assign(a) => match &a.value {
                ValueExpr::Call { name, args, .. } => {
                    assert_eq!(name.name, "rail");
                    assert_eq!(args.len(), 2);
                }
                _ => panic!(),
            },
            _ => panic!(),
        }
    }

    #[test]
    fn parse_net_decl() {
        let (doc, diags, _lm) = parse("net N1 { R1.pin2  R2.pin1 }");
        assert!(diags.is_empty(), "{diags:?}");
        match &doc.items[0] {
            Item::NetDecl(n) => {
                assert_eq!(n.name.name, "N1");
                assert_eq!(n.terms.len(), 2);
            }
            _ => panic!(),
        }
    }

    #[test]
    fn parse_interface() {
        let (doc, diags, _lm) = parse("interface i2c data, F1.clock\ninterface = 10k\n");
        assert!(diags.is_empty(), "{diags:?}");
        let Item::Interface(interface) = &doc.items[0] else { panic!() };
        assert_eq!(interface.name.name, "i2c");
        let nets: Vec<&str> = interface.nets.iter().map(|net| net.name.as_str()).collect();
        assert_eq!(nets, ["data", "F1.clock"]);
        // It is a name like any other where one is wanted.
        assert!(matches!(&doc.items[1], Item::Assign(_)));
        assert!(!parse("interface i2c\n").1.is_empty());
    }

    #[test]
    fn parse_circuit_def() {
        let src = "circuit divider_stage {\n  input in\n  output out\n  R1 = res \"10k\"\n  in -- R1.pin1\n}\n";
        let (doc, diags, _lm) = parse(src);
        assert!(diags.is_empty(), "{diags:?}");
        match &doc.items[0] {
            Item::Circuit(c) => {
                assert_eq!(c.name.name, "divider_stage");
                assert_eq!(c.pins.len(), 2);
                assert_eq!(c.body.len(), 2);
            }
            _ => panic!(),
        }
    }

    #[test]
    fn parse_error_span() {
        let (doc, diags, lm) = parse("R1 = res\nR2 = ");
        assert!(!diags.is_empty());
        // second assignment missing value → error
        let has_error = diags.iter().any(|d| d.message.contains("expected"));
        assert!(has_error, "{diags:?}");
        let _ = doc;
        let _ = lm;
    }

    #[test]
    fn parse_import() {
        let (doc, diags, _lm) = parse("import \"blocks.ecl\"\nR1 = res \"10k\"\n");
        assert!(diags.is_empty(), "{diags:?}");
        match &doc.items[0] {
            Item::Import(i) => assert_eq!(i.path, "blocks.ecl"),
            _ => panic!(),
        }
    }

    #[test]
    fn parse_test_node_with_tolerance() {
        let src = "test \"divider output\" {\n  node Vout = 2.5 tolerance = 0.1\n}\n";
        let (doc, diags, _lm) = parse(src);
        assert!(diags.is_empty(), "{diags:?}");
        match &doc.items[0] {
            Item::Test(t) => {
                assert_eq!(t.name, "divider output");
                let checks: Vec<_> = t.checks().collect();
                let [check] = checks.as_slice() else { panic!("{checks:?}") };
                assert_eq!(check.kind, TestKind::Node);
                assert_eq!(check.target, "Vout");
                assert!((check.expected.scaled() - 2.5).abs() < 1e-12);
                assert_eq!(check.tolerance, Some(Tolerance::Relative(0.1)));
            }
            _ => panic!(),
        }
    }

    #[test]
    fn parse_test_value_and_current() {
        let src = "test \"R1 value\" { value R1 = 10k }\ntest \"supply\" { current Vs = -0.005 }\n";
        let (doc, diags, _lm) = parse(src);
        assert!(diags.is_empty(), "{diags:?}");
        match &doc.items[0] {
            Item::Test(t) => {
                assert_eq!(t.checks().next().unwrap().kind, TestKind::Value);
                assert_eq!(t.checks().next().unwrap().target, "R1");
                assert!((t.checks().next().unwrap().expected.scaled() - 1e4).abs() < 1e-6);
                assert_eq!(t.checks().next().unwrap().tolerance, None);
            }
            _ => panic!(),
        }
        match &doc.items[1] {
            Item::Test(t) => {
                assert_eq!(t.checks().next().unwrap().kind, TestKind::Current);
                assert!((t.checks().next().unwrap().expected.scaled() + 0.005).abs() < 1e-12);
            }
            _ => panic!(),
        }
    }

    #[test]
    fn parse_test_unknown_kind_errors() {
        let (doc, diags, _lm) = parse("test \"bad\" { strength Vcc = 5 }\n");
        assert!(!diags.is_empty(), "{diags:?}");
        assert!(diags[0].message.contains("unknown step `strength`"), "{:?}", diags[0]);
        let _ = doc;
    }

    fn clean(src: &str) -> Vec<Item> {
        let (doc, diags, _) = parse(src);
        assert!(diags.is_empty(), "{diags:?}");
        doc.items
    }

    /// The place and the message of the only problem of `src`.
    fn problem(src: &str) -> (&str, String) {
        let (_, diags, _) = parse(src);
        let [problem] = diags.as_slice() else { panic!("{diags:?}") };
        (&src[problem.span.start..problem.span.end], problem.message.clone())
    }

    #[test]
    fn a_test_reads_like_a_data_sheet() {
        let items = clean(
            "test \"supply\" {\n  voltage U1.out = 3.3V +- 5%\n  voltage out = 1V ± 10mV\n  current D1 < 20mA\n  voltage out > 0\n}\n",
        );
        let Item::Test(test) = &items[0] else { panic!() };
        let checks: Vec<_> = test.checks().collect();
        let [a, b, c, d] = checks.as_slice() else { panic!("{checks:?}") };
        assert_eq!((a.target.as_str(), a.tolerance), ("U1.out", Some(Tolerance::Relative(0.05))));
        assert_eq!(b.tolerance, Some(Tolerance::Absolute(0.01)));
        assert_eq!((c.kind, c.comparison), (TestKind::Current, Comparison::Below));
        assert_eq!((d.comparison, d.tolerance), (Comparison::Above, None));
    }

    #[test]
    fn a_test_is_a_list_of_steps() {
        let items = clean(
            "test \"button\" {\n repeat 20\n seed 7\n run 100ms\n press SW1 bounce 5ms\n \
             level out = high within 30ms\n release SW1\n set RV1 30%\n drive in pwm 25kHz 40% 3.3V\n \
             drive VCC pulse 5V to 4V for 10ms\n open R4\n short C2\n count out rising = 1\n \
             duty out at 1.5V = 50% +- 1%\n delay in rising to out falling < 5us\n \
             voltage vm > 11.5V for 10ms\n temperature Q1 < 80C settled\n}\n",
        );
        let Item::Test(test) = &items[0] else { panic!() };
        assert_eq!((test.repeat, test.seed, test.steps.len()), (Some(20), Some(7), 14));
        assert!(test.is_timed());
        let checks: Vec<_> = test.checks().collect();
        assert!(matches!(&checks[0].when, When::Within(time) if time.scaled() == 0.03));
        assert_eq!((checks[1].edge, checks[1].kind), (Some(Edge::Rising), TestKind::Count));
        assert_eq!(checks[2].tolerance, Some(Tolerance::Absolute(0.01)));
        assert_eq!(checks[2].threshold.as_ref().unwrap().scaled(), 1.5);
        assert_eq!(checks[3].second.as_ref().unwrap().1, Edge::Falling);
        assert_eq!(checks[5].expected.scaled(), 80.0);
        let Item::Test(still) = &clean("test \"t\" {\n voltage out = 1V\n temperature R1 < 60C\n}\n")[0] else { panic!() };
        assert!(!still.is_timed());
    }

    #[test]
    fn a_wrong_step_says_what_is_wrong() {
        for (step, said) in [
            ("jump SW1", "unknown step `jump`"),
            ("run 5V", "how long"),
            ("run 50", "how long"),
            ("level out = 3V", "`high` or `low`"),
            ("count out = 1", "`rising` or `falling`"),
            ("drive in wobble 1kHz", "unknown signal `wobble`"),
            ("drive in < 3V", "a voltage, or `pwm`"),
            ("drive in pwm 1kHz 140% 5V", "0% to 100%"),
            ("temperature Q1 < 80V", "told in °C"),
            ("count out rising = 1 within 5ms", "has no `within`"),
            ("repeat 0", "a whole number"),
        ] {
            let source = format!("test \"t\" {{\n{step}\n}}\n");
            let (_, problems, _) = parse(&source);
            assert!(problems.iter().any(|problem| problem.message.contains(said)), "{step}: {problems:?}");
        }
    }

    #[test]
    fn an_analysis_may_be_told_in_words() {
        let items = clean(
            "simulate {\n op\n ac 1Hz to 1MHz points 5\n transient 10ms step 1us\n dc VCC 0V to 5V step 1V\n dc VCC 0 5 1\n}\n",
        );
        let Item::Simulate(sim) = &items[0] else { panic!() };
        let said: Vec<String> = sim
            .analyses
            .iter()
            .map(|analysis| {
                let mut said = analysis.kind.name.clone();
                for param in &analysis.params {
                    said += &format!(" {}:", param.key.name);
                    for value in &param.values {
                        said += &match value {
                            ParamValue::Num(value) => format!(" {}", value.text),
                            ParamValue::Str(text) | ParamValue::Word(text) => format!(" {text}"),
                        };
                    }
                }
                said
            })
            .collect();
        assert_eq!(
            said,
            ["op", "ac : 5 1Hz 1MHz", "tran : 1us 10ms", "dc src: VCC : 0V 5V 1V", "dc src: VCC : 0 5 1"]
        );
    }

    #[test]
    fn a_word_of_the_language_is_a_name_where_it_is_used_as_one() {
        let items = clean("test = 10k\nparam -- R1.1\nnet.1 -- board\nimport = 5V\n");
        assert_eq!(items.len(), 4);
        assert!(matches!(&items[0], Item::Assign(a) if a.name.name == "test"));
        assert!(matches!(&items[2], Item::Connect(_)));
    }

    #[test]
    fn mistakes_are_marked_where_they_are() {
        assert_eq!(problem("R1 = 1k\nR2 = \nR3 = 1k\n").0, "R2");
        assert_eq!(problem("R1 = 10k 1%\n"), ("1%", "`1%` needs a name, as in `voltage=1%`".into()));
        assert_eq!(problem("R1.1 = 5\n").0, "R1.1");
        assert_eq!(problem("R1\n").0, "R1");
        let (at, message) = problem("circuit a {\n R1 = 1k\n");
        assert_eq!(at, "a", "{message}");
        assert!(message.contains("not closed"));
    }

    #[test]
    fn a_mistake_costs_only_its_line() {
        let (doc, diags, _) = parse("R1 = = 1k\nR2 = 1k\ncircuit c {\n R3 = (\n R4 = 1k\n}\n");
        assert_eq!(diags.len(), 2, "{diags:?}");
        let [Item::Assign(r2), Item::Circuit(c)] = doc.items.as_slice() else { panic!("{doc:?}") };
        assert_eq!(r2.name.name, "R2");
        assert_eq!(c.body.len(), 1);
    }
}
