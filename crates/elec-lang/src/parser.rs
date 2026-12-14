//! Recursive-descent parser for the `.ecl` DSL.
//!
//! Consumes tokens from [`crate::lexer`] and produces [`crate::ast::Document`]
//! plus diagnostics with spans. Never panics on bad input: errors are
//! collected and parsing continues where possible (best-effort recovery).

use crate::ast::*;
use crate::diagnostic::Diagnostic;
use crate::lexer::{Token, lex};
use crate::span::{LineMap, Span};
use crate::units::{self, Value};

#[derive(Debug, Default)]
pub struct Parser {
    pub tokens: Vec<Token>,
    pub pos: usize,
    pub diagnostics: Vec<Diagnostic>,
    pub src: String,
}

/// Parse `src` into a Document. Diagnostics are returned alongside the AST.
pub fn parse(src: &str) -> (Document, Vec<Diagnostic>, LineMap) {
    let (tokens, lex_errors) = lex(src);
    let lm = LineMap::new(src);
    let diags: Vec<Diagnostic> = lex_errors
        .into_iter()
        .map(|e| Diagnostic::error(e.span, e.message))
        .collect();
    let mut p = Parser {
        tokens,
        pos: 0,
        diagnostics: diags,
        src: src.to_string(),
    };
    let doc = p.parse_document();
    (doc, p.diagnostics, lm)
}

impl Parser {
    // ---------------------------------------------------------- helpers

    fn peek(&self) -> Token {
        self.tokens.get(self.pos).cloned().unwrap_or(Token::Eof)
    }

    /// The identifier at the cursor without consuming it, else `None`.
    fn peek_ident_name(&self) -> Option<String> {
        match self.peek() {
            Token::Ident { name, .. } => Some(name),
            _ => None,
        }
    }

    fn peek_at(&self, n: usize) -> Token {
        self.tokens.get(self.pos + n).cloned().unwrap_or(Token::Eof)
    }

    fn advance(&mut self) -> Token {
        let t = self.peek().clone();
        if self.pos < self.tokens.len() {
            self.pos += 1;
        }
        t
    }

    fn at_eof(&self) -> bool {
        matches!(self.peek(), Token::Eof)
    }

    /// Skip Newline tokens.
    fn skip_newlines(&mut self) {
        while matches!(self.peek(), Token::Newline) {
            self.advance();
        }
    }

    /// Consume a specific token if present, else record an error.
    fn expect(&mut self, t: &Token) -> bool {
        if std::mem::discriminant(&self.peek()) == std::mem::discriminant(t) {
            self.advance();
            true
        } else {
            let found = self.peek().describe();
            let want = t.describe();
            self.error_here(format!("expected {want}, found {found}"));
            false
        }
    }

    /// Record an error at the current token's span (or a synthesized span).
    fn error_here(&mut self, msg: String) {
        let span = self.peek().span().unwrap_or(Span::new(0, 0));
        self.diagnostics.push(Diagnostic::error(span, msg));
    }

    fn error_span(&mut self, span: Span, msg: String) {
        self.diagnostics.push(Diagnostic::error(span, msg));
    }

    #[allow(dead_code)] // used by later milestones (warnings, string idents)
    fn warning_here(&mut self, msg: String) {
        let span = self.peek().span().unwrap_or(Span::new(0, 0));
        self.diagnostics.push(Diagnostic::warning(span, msg));
    }

    fn eat_ident(&mut self) -> Option<Ident> {
        if let Token::Ident { name, span } = self.peek().clone() {
            self.advance();
            Some(Ident { name, span })
        } else {
            None
        }
    }

    fn expect_ident(&mut self) -> Option<Ident> {
        if let Some(id) = self.eat_ident() {
            Some(id)
        } else {
            let found = self.peek().describe();
            self.error_here(format!("expected identifier, found {found}"));
            None
        }
    }

    #[allow(dead_code)] // used by later milestones
    fn eat_str(&mut self) -> Option<String> {
        if let Token::Str { value, .. } = self.peek().clone() {
            self.advance();
            Some(value)
        } else {
            None
        }
    }

    /// Parse a numeric literal (with units) or record an error.
    fn expect_number(&mut self) -> Option<Value> {
        if let Token::Number { span } = self.peek().clone() {
            let text = crate::span::span_text(&self.src, span).to_string();
            self.advance();
            match units::parse_value(&text, span) {
                Some(v) => Some(v),
                None => {
                    self.error_span(span, format!("invalid number or unit `{text}`"));
                    None
                }
            }
        } else {
            let found = self.peek().describe();
            self.error_here(format!("expected number, found {found}"));
            None
        }
    }

    // ---------------------------------------------------------- document

    fn parse_document(&mut self) -> Document {
        let mut items = Vec::new();
        loop {
            self.skip_newlines();
            if self.at_eof() {
                break;
            }
            match self.parse_item() {
                Some(item) => items.push(item),
                None => {
                    // recovery: skip to next newline
                    while !matches!(self.peek(), Token::Newline | Token::Eof) {
                        self.advance();
                    }
                }
            }
        }
        Document { items }
    }

    fn parse_item(&mut self) -> Option<Item> {
        match self.peek() {
            Token::Ident { name, .. } => match name.as_str() {
                "project" => self.parse_project().map(Item::Project),
                "board" => self.parse_board().map(Item::Board),
                "circuit" => self.parse_circuit().map(Item::Circuit),
                "net" => self.parse_net_decl().map(Item::NetDecl),
                "import" => self.parse_import().map(Item::Import),
                "test" => self.parse_test().map(Item::Test),
                _ => self.parse_assign_or_connect().map(|a| match a {
                    Stmt::Assign(a) => Item::Assign(a),
                    Stmt::Connect(c) => Item::Connect(c),
                }),
            },
            Token::Eof => None,
            other => {
                let found = other.describe();
                self.error_here(format!("expected top-level item, found {found}"));
                None
            }
        }
    }

    // ---------------------------------------------------------- project

    fn parse_project(&mut self) -> Option<ProjectBlock> {
        let start = self.peek().span()?;
        self.advance(); // 'project'
        let name = match self.peek().clone() {
            Token::Str { value, span } => {
                self.advance();
                (value, span)
            }
            other => {
                let found = other.describe();
                self.error_here(format!("expected project name string, found {found}"));
                return None;
            }
        };
        self.skip_newlines();
        if !self.expect(&Token::LBrace) {
            return None;
        }
        let mut body = Vec::new();
        loop {
            self.skip_newlines();
            match self.peek() {
                Token::Ident { name, .. } if name == "simulate" => {
                    if let Some(sim) = self.parse_sim() {
                        body.push(ProjectItem::Sim(sim));
                    }
                }
                Token::RBrace => {
                    self.advance();
                    break;
                }
                Token::Eof => {
                    self.error_here("expected `}` to close project block".to_string());
                    break;
                }
                other => {
                    let found = other.describe();
                    self.error_here(format!(
                        "expected `simulate` or `}}` in project, found {found}"
                    ));
                    self.advance();
                }
            }
        }
        Some(ProjectBlock {
            name: name.0,
            name_span: name.1,
            body,
            span: Span::new(start.start, self.last_span_end()),
        })
    }

    // ---------------------------------------------------------------- import

    /// `import "blocks.ecl"` — pull another file's items into this one.
    fn parse_import(&mut self) -> Option<Import> {
        let start = self.peek().span()?;
        self.advance(); // 'import'
        let path = match self.peek().clone() {
            Token::Str { value, span } => {
                self.advance();
                (value, span)
            }
            other => {
                let found = other.describe();
                self.error_here(format!("expected import path string, found {found}"));
                return None;
            }
        };
        Some(Import {
            path: path.0,
            span: Span::new(start.start, path.1.end),
        })
    }

    // ------------------------------------------------------------------- test

    /// `test "name" { <check> }` where the check is one of:
    ///
    /// - `node <name> = <value> [tolerance = <frac>]`
    /// - `value <part> = <value>`
    /// - `current <part> = <value>`
    fn parse_test(&mut self) -> Option<TestBlock> {
        let start = self.peek().span()?;
        self.advance(); // 'test'
        let name = match self.peek().clone() {
            Token::Str { value, span } => {
                self.advance();
                (value, span)
            }
            other => {
                let found = other.describe();
                self.error_here(format!("expected test name string, found {found}"));
                return None;
            }
        };
        self.skip_newlines();
        if !self.expect(&Token::LBrace) {
            return None;
        }
        self.skip_newlines();
        let kind = match self.eat_ident() {
            Some(id) if id.name == "node" => TestKind::Node,
            Some(id) if id.name == "value" => TestKind::Value,
            Some(id) if id.name == "current" => TestKind::Current,
            Some(id) => {
                self.error_span(id.span, format!("unknown test kind `{}`", id.name));
                return None;
            }
            None => {
                let found = self.peek().describe();
                self.error_here(format!("expected `node`, `value` or `current`, found {found}"));
                return None;
            }
        };
        // The target: a node name or a part reference.
        let target = match self.eat_ident() {
            Some(id) => id.name,
            None => {
                let found = self.peek().describe();
                self.error_here(format!("expected test target, found {found}"));
                return None;
            }
        };
        if !self.expect(&Token::Eq) {
            return None;
        }
        let expected = self.expect_number()?;
        // An optional relative tolerance: `tolerance = 0.1`.
        let mut tolerance = None;
        self.skip_newlines();
        if self.peek_ident_name().as_deref() == Some("tolerance") {
            self.advance(); // 'tolerance'
            if !self.expect(&Token::Eq) {
                return None;
            }
            let t = self.expect_number()?;
            tolerance = Some(t.scaled());
        }
        self.skip_newlines();
        if !self.expect(&Token::RBrace) {
            return None;
        }
        Some(TestBlock {
            name: name.0,
            kind,
            target,
            expected,
            tolerance,
            span: Span::new(start.start, self.last_span_end()),
        })
    }

    fn last_span_end(&self) -> usize {
        // approximate: end of last consumed token
        self.tokens
            .get(self.pos.saturating_sub(1))
            .and_then(|t| t.span())
            .map(|s| s.end)
            .unwrap_or(0)
    }

    fn parse_sim(&mut self) -> Option<SimBlock> {
        let start = self.peek().span()?;
        self.advance(); // 'simulate'
        self.skip_newlines();
        if !self.expect(&Token::LBrace) {
            return None;
        }
        let mut analyses = Vec::new();
        loop {
            self.skip_newlines();
            match self.peek() {
                Token::Ident { name, span } if name == "analysis" => {
                    // `analysis <kind> [params]`
                    self.advance();
                    self.skip_newlines();
                    if let Token::Ident { name: kname, span: kspan } = self.peek() {
                        if !is_analysis_kind(&kname) {
                            let found = self.peek().describe();
                            self.error_here(format!(
                                "expected analysis name (op/dc/ac/tran/noise/sp/temp), found {found}"
                            ));
                            self.advance();
                            continue;
                        }
                        let kind = Ident { name: kname, span: kspan };
                        self.advance();
                        let params = self.parse_analysis_params();
                        let end = self.last_span_end();
                        analyses.push(Analysis {
                            kind,
                            params,
                            span: Span::new(start.start, end),
                        });
                    } else {
                        let found = self.peek().describe();
                        self.error_here(format!(
                            "expected analysis name after `analysis`, found {found}"
                        ));
                    }
                }
                Token::Ident { name, span } if is_analysis_kind(&name) => {
                    let kind = Ident {
                        name: name.clone(),
                        span,
                    };
                    self.advance();
                    let params = self.parse_analysis_params();
                    let end = self.last_span_end();
                    analyses.push(Analysis {
                        kind,
                        params,
                        span: Span::new(start.start, end),
                    });
                }
                Token::RBrace => {
                    self.advance();
                    break;
                }
                Token::Eof => {
                    self.error_here("expected `}` to close simulate block".to_string());
                    break;
                }
                other => {
                    let found = other.describe();
                    self.error_here(format!(
                        "expected analysis name (op/dc/ac/tran/noise/sp/temp), found {found}"
                    ));
                    self.advance();
                }
            }
        }
        Some(SimBlock {
            analyses,
            span: Span::new(start.start, self.last_span_end()),
        })
    }

    /// Params inside an analysis: `key [= value...]` lines, or positional.
    /// Each param line consumes one key (ident) + following values.
    fn parse_analysis_params(&mut self) -> Vec<AnalysisParam> {
        let mut params = Vec::new();
        // An analysis may carry a brace-delimited param block: `tran { t0 = 0 }`.
        // If we see `{` first, consume it and require the matching `}` at the end.
        let mut braced = false;
        if matches!(self.peek(), Token::LBrace) {
            self.advance();
            braced = true;
        }
        loop {
            if !braced {
                // Bare analysis (no brace block): params end at a newline.
                if matches!(self.peek(), Token::Newline | Token::Eof | Token::RBrace) {
                    break;
                }
            }
            self.skip_newlines();
            match self.peek() {
                // Positional values (a bare number, like `tran 1u 1m`):
                // one param with a generated key, values gathered here.
                Token::Number { .. } | Token::Str { .. } => {
                    let key_span = self.peek().span().unwrap_or_else(|| Span::new(0, 0));
                    let key = Ident {
                        name: String::new(),
                        span: key_span,
                    };
                    let mut values = Vec::new();
                    self.gather_param_values(&mut values);
                    params.push(AnalysisParam {
                        key,
                        values,
                        span: key_span,
                    });
                }
                Token::Ident { name, span } => {
                    let key = Ident {
                        name: name.clone(),
                        span,
                    };
                    let key_span = span;
                    self.advance();
                    let mut values = Vec::new();
                    // optional '='
                    if matches!(self.peek(), Token::Eq) {
                        self.advance();
                    }
                    self.gather_param_values(&mut values);
                    params.push(AnalysisParam {
                        key,
                        values,
                        span: key_span,
                    });
                }
                Token::RBrace if braced => {
                    self.advance();
                    break;
                }
                Token::RBrace | Token::Eof => break,
                _ => {
                    // unexpected token inside params; skip
                    self.advance();
                }
            }
        }
        params
    }

    /// Gather param values until a newline, `}`, or EOF: numbers (with
    /// units), strings, and idents.
    fn gather_param_values(&mut self, values: &mut Vec<ParamValue>) {
        loop {
            match self.peek() {
                Token::Number { span } => {
                    let sp = span;
                    let text = crate::span::span_text(&self.src, sp).to_string();
                    if let Some(v) = units::parse_value(&text, sp) {
                        values.push(ParamValue::Num(v));
                    } else {
                        self.error_span(sp, format!("invalid number or unit `{text}`"));
                    }
                    self.advance();
                }
                Token::Str { value, .. } => {
                    let value = value.clone();
                    self.advance();
                    values.push(ParamValue::Str(value));
                }
                Token::Ident { .. } => {
                    if let Some(id) = self.eat_ident() {
                        values.push(ParamValue::Word(id.name));
                    }
                }
                _ => break,
            }
        }
    }

    // ---------------------------------------------------------- board

    fn parse_board(&mut self) -> Option<BoardBlock> {
        let start = self.peek().span()?;
        self.advance(); // 'board'
        let name = match self.peek().clone() {
            Token::Str { value, span } => {
                self.advance();
                (value, span)
            }
            other => {
                let found = other.describe();
                self.error_here(format!("expected board name string, found {found}"));
                return None;
            }
        };
        self.skip_newlines();
        if !self.expect(&Token::LBrace) {
            return None;
        }
        let mut items = Vec::new();
        loop {
            self.skip_newlines();
            match self.peek() {
                Token::Ident { name, .. } => match name.as_str() {
                    "stackup" => {
                        if let Some(s) = self.parse_stackup() {
                            items.push(BoardItem::Stackup(s));
                        }
                    }
                    "rules" => {
                        if let Some(r) = self.parse_rules() {
                            items.push(BoardItem::Rules(r));
                        }
                    }
                    "place" => {
                        if let Some(p) = self.parse_place() {
                            items.push(BoardItem::Place(p));
                        }
                    }
                    "route" => {
                        if let Some(r) = self.parse_route() {
                            items.push(BoardItem::Route(r));
                        }
                    }
                    "}" => {
                        self.advance();
                        break;
                    }
                    _ => {
                        let found = self.peek().describe();
                        self.error_here(format!(
                            "expected stackup/rules/place/route/`}}` in board, found {found}"
                        ));
                        self.advance();
                    }
                },
                Token::RBrace => {
                    self.advance();
                    break;
                }
                Token::Eof => {
                    self.error_here("expected `}` to close board block".to_string());
                    break;
                }
                other => {
                    let found = other.describe();
                    self.error_here(format!("expected board item, found {found}"));
                    self.advance();
                }
            }
        }
        Some(BoardBlock {
            name: name.0,
            name_span: name.1,
            items,
            span: Span::new(start.start, self.last_span_end()),
        })
    }

    fn parse_stackup(&mut self) -> Option<Stackup> {
        let start = self.peek().span()?;
        self.advance(); // 'stackup'
        // optional layer count
        if let Token::Number { .. } = self.peek() {
            self.advance();
        }
        self.skip_newlines();
        if !self.expect(&Token::LBrace) {
            return None;
        }
        let mut layers = Vec::new();
        loop {
            self.skip_newlines();
            match self.peek() {
                Token::Ident { name, span } if name.starts_with(|c: char| c.is_ascii_uppercase()) || name == "layer" => {
                    // `layer F.Cu { ... }` keyword form, or bare `F.Cu { ... }`.
                    // The lexer splits on '.', so join ident '.' ident into one name.
                    let mut name = name.clone();
                    let mut span = span;
                    if name == "layer" {
                        self.advance(); // consume 'layer' keyword
                        span = self.peek().span().unwrap_or(span);
                        name = match self.peek().clone() {
                            Token::Ident { name, .. } => name,
                            other => {
                                let found = other.describe();
                                self.error_here(format!("expected layer name after `layer`, found {found}"));
                                String::new()
                            }
                        };
                    }
                    let lname = if matches!(self.peek_at(1), Token::Dot) {
                        let mut s = name;
                        self.advance(); // ident
                        self.advance(); // '.'
                        if let Token::Ident { name: n2, .. } = self.peek().clone() {
                            s.push('.');
                            s.push_str(&n2);
                            self.advance();
                        }
                        s
                    } else {
                        name
                    };
                    let lspan = span;
                    self.skip_newlines();
                    if !self.expect(&Token::LBrace) {
                        break;
                    }
                    let mut props = Vec::new();
                    loop {
                        self.skip_newlines();
                        match self.peek() {
                            Token::Ident { .. } => {
                                if let Some(k) = self.eat_ident() {
                                    let kspan = k.span;
                                    if matches!(self.peek(), Token::Eq) {
                                        self.advance();
                                    }
                                    let v = self.parse_param_value();
                                    props.push(LayerProp {
                                        key: k,
                                        value: v,
                                        span: kspan,
                                    });
                                }
                            }
                            Token::RBrace => {
                                self.advance();
                                break;
                            }
                            Token::Eof => break,
                            _ => {
                                self.advance();
                            }
                        }
                    }
                    layers.push(Layer {
                        name: lname,
                        name_span: lspan,
                        props,
                        span: Span::new(lspan.start, self.last_span_end()),
                    });
                }
                Token::RBrace => {
                    self.advance();
                    break;
                }
                Token::Eof => {
                    self.error_here("expected `}` to close stackup block".to_string());
                    break;
                }
                other => {
                    let found = other.describe();
                    self.error_here(format!("expected layer or `}}` in stackup, found {found}"));
                    self.advance();
                }
            }
        }
        Some(Stackup {
            layers,
            span: Span::new(start.start, self.last_span_end()),
        })
    }

    fn parse_rules(&mut self) -> Option<Rules> {
        let start = self.peek().span()?;
        self.advance(); // 'rules'
        self.skip_newlines();
        if !self.expect(&Token::LBrace) {
            return None;
        }
        let mut rules = Vec::new();
        loop {
            self.skip_newlines();
            match self.peek() {
                Token::Ident { name, span } => {
                    let id = Ident {
                        name: name.clone(),
                        span,
                    };
                    self.advance();
                    let mut values = Vec::new();
                    if matches!(self.peek(), Token::Eq) {
                        self.advance();
                    }
                    // min = 150um default = 250um
                    loop {
                        match self.peek() {
                            Token::Number { span } => {
                                let text = crate::span::span_text(&self.src, span).to_string();
                                if let Some(v) = units::parse_value(&text, span) {
                                    values.push(ParamValue::Num(v));
                                } else {
                                    self.error_span(span, format!("invalid number `{text}`"));
                                }
                                self.advance();
                            }
                            Token::Ident { .. } => {
                                if let Some(id2) = self.eat_ident() {
                                    values.push(ParamValue::Word(id2.name));
                                    if matches!(self.peek(), Token::Eq) {
                                        self.advance();
                                    }
                                }
                            }
                            _ => break,
                        }
                    }
                    rules.push(Rule {
                        name: id,
                        values,
                        span,
                    });
                }
                Token::RBrace => {
                    self.advance();
                    break;
                }
                Token::Eof => {
                    self.error_here("expected `}` to close rules block".to_string());
                    break;
                }
                other => {
                    let found = other.describe();
                    self.error_here(format!("expected rule or `}}` in rules, found {found}"));
                    self.advance();
                }
            }
        }
        Some(Rules {
            rules,
            span: Span::new(start.start, self.last_span_end()),
        })
    }

    fn parse_place(&mut self) -> Option<Place> {
        let start = self.peek().span()?;
        self.advance(); // 'place'
        let part = self.expect_ident()?;
        self.skip_newlines();
        // at
        match self.peek() {
            Token::Ident { name, .. } if name == "at" => {
                self.advance();
            }
            _ => {
                self.error_here("expected `at` in place statement".to_string());
                return None;
            }
        }
        self.skip_newlines();
        if !self.expect(&Token::LParen) {
            return None;
        }
        let x = self.expect_number()?;
        if !self.expect(&Token::Comma) {
            return None;
        }
        let y = self.expect_number()?;
        if !self.expect(&Token::RParen) {
            return None;
        }
        let mut layer = None;
        let mut rot = None;
        loop {
            self.skip_newlines();
            match self.peek() {
                Token::Ident { name, span } if name == "on" => {
                    self.advance();
                    // layer name may be dotted (F.Cu); join ident '.' ident
                    if let Some(id) = self.eat_ident() {
                        let mut lname = id.name;
                        if matches!(self.peek(), Token::Dot) {
                            self.advance();
                            if let Token::Ident { name: n2, .. } = self.peek().clone() {
                                lname.push('.');
                                lname.push_str(&n2);
                                self.advance();
                            }
                        }
                        layer = Some(lname);
                    }
                }
                Token::Ident { name, span } if name == "rot" => {
                    self.advance();
                    if matches!(self.peek(), Token::Eq) {
                        self.advance();
                    }
                    rot = self.expect_number();
                }
                _ => break,
            }
        }
        Some(Place {
            part,
            x,
            y,
            layer,
            rot,
            span: Span::new(start.start, self.last_span_end()),
        })
    }

    fn parse_route(&mut self) -> Option<Route> {
        let start = self.peek().span()?;
        self.advance(); // 'route'
        self.skip_newlines();
        if !self.expect(&Token::LBrace) {
            return None;
        }
        let mut entries = Vec::new();
        loop {
            self.skip_newlines();
            match self.peek() {
                Token::Ident { name, span } => {
                    let net = Ident {
                        name: name.clone(),
                        span,
                    };
                    self.advance();
                    let mut width = None;
                    if matches!(self.peek(), Token::Ident { name, .. } if name == "width") {
                        self.advance();
                        if matches!(self.peek(), Token::Eq) {
                            self.advance();
                        }
                        width = self.expect_number();
                    }
                    entries.push(RouteEntry {
                        net,
                        width,
                        span,
                    });
                }
                Token::RBrace => {
                    self.advance();
                    break;
                }
                Token::Eof => {
                    self.error_here("expected `}` to close route block".to_string());
                    break;
                }
                other => {
                    let found = other.describe();
                    self.error_here(format!("expected net name or `}}` in route, found {found}"));
                    self.advance();
                }
            }
        }
        Some(Route {
            entries,
            span: Span::new(start.start, self.last_span_end()),
        })
    }

    // ---------------------------------------------------------- circuit / net

    fn parse_circuit(&mut self) -> Option<CircuitDef> {
        let start = self.peek().span()?;
        self.advance(); // 'circuit'
        let name = self.expect_ident()?;
        self.skip_newlines();
        if !self.expect(&Token::LBrace) {
            return None;
        }
        let mut pins = Vec::new();
        let mut body = Vec::new();
        loop {
            self.skip_newlines();
            match self.peek() {
                Token::Ident { name, span } if name == "input" || name == "output" || name == "bidir" => {
                    let dir = if name == "input" {
                        PinDirection::Input
                    } else if name == "output" {
                        PinDirection::Output
                    } else {
                        PinDirection::Bidir
                    };
                    self.advance();
                    if let Some(pid) = self.expect_ident() {
                        pins.push(PinDecl {
                            direction: dir,
                            name: pid,
                            span,
                        });
                    }
                }
                Token::RBrace => {
                    self.advance();
                    break;
                }
                Token::Eof => {
                    self.error_here("expected `}` to close circuit block".to_string());
                    break;
                }
                _ => {
                    if let Some(item) = self.parse_item() {
                        body.push(item);
                    } else {
                        self.advance();
                    }
                }
            }
        }
        Some(CircuitDef {
            name,
            pins,
            body,
            span: Span::new(start.start, self.last_span_end()),
        })
    }

    fn parse_net_decl(&mut self) -> Option<NetDecl> {
        let start = self.peek().span()?;
        self.advance(); // 'net'
        let name = self.expect_ident()?;
        self.skip_newlines();
        if !self.expect(&Token::LBrace) {
            return None;
        }
        let mut terms = Vec::new();
        loop {
            self.skip_newlines();
            match self.peek() {
                Token::Ident { .. } => {
                    if let Some(t) = self.parse_term() {
                        terms.push(t);
                    }
                }
                Token::RBrace => {
                    self.advance();
                    break;
                }
                Token::Eof => {
                    self.error_here("expected `}` to close net block".to_string());
                    break;
                }
                other => {
                    let found = other.describe();
                    self.error_here(format!("expected net term or `}}`, found {found}"));
                    self.advance();
                }
            }
        }
        Some(NetDecl {
            name,
            terms,
            span: Span::new(start.start, self.last_span_end()),
        })
    }

    // ---------------------------------------------------------- assign / connect

    fn parse_assign_or_connect(&mut self) -> Option<Stmt> {
        // Statement forms:
        //   IDENT '=' value        → assign
        //   TERM ('--' TERM)+      → connect chain
        // where TERM = IDENT | IDENT '.' IDENT
        let first = self.peek().clone();
        let Token::Ident { name: fname, .. } = first else {
            self.error_here("expected identifier to start statement".to_string());
            return None;
        };
        // Look ahead past an optional `.pin` suffix for `=` or `--`.
        let mut ahead = 1;
        if matches!(self.peek_at(1), Token::Dot) {
            ahead = 3; // IDENT . IDENT
        }
        if matches!(self.peek_at(ahead), Token::DashDash) {
            return self.parse_connect().map(Stmt::Connect);
        }
        if matches!(self.peek_at(ahead), Token::Eq) {
            return self.parse_assign().map(Stmt::Assign);
        }
        let found = self.peek_at(ahead).describe();
        self.error_here(format!(
            "expected `=` or `--` after `{fname}`, found {found}"
        ));
        None
    }

    fn parse_assign(&mut self) -> Option<Assign> {
        let id = self.expect_ident()?;
        if !self.expect(&Token::Eq) {
            return None;
        }
        let value = self.parse_value_expr()?;
        let span = Span::new(id.span.start, value.span().end);
        Some(Assign {
            name: id,
            value,
            span,
        })
    }

    fn parse_value_expr(&mut self) -> Option<ValueExpr> {
        // Ident followed by Str → Part: res "10k" ref=R1 ...
        // Ident followed by '(' → Call: rail("VCC", 5V)
        // Ident followed by '{' → Instance: divider_stage { in = VCC }
        // Ident alone → Ref: X = Y
        let id = self.expect_ident()?;
        let id_span = id.span;
        match self.peek() {
            Token::Str { .. } => {
                // part instantiation: kind "value" [props...]
                let value = if let Token::Str { value, span } = self.peek() {
                    self.advance();
                    // try parse as unit value
                    units::parse_value(&value, span)
                } else {
                    None
                };
                let props = self.parse_props();
                Some(ValueExpr::Part {
                    kind: id,
                    value,
                    props,
                    span: Span::new(id_span.start, self.last_span_end()),
                })
            }
            Token::LParen => {
                // call
                let args = self.parse_call_args();
                Some(ValueExpr::Call {
                    name: id,
                    args,
                    span: Span::new(id_span.start, self.last_span_end()),
                })
            }
            Token::LBrace => {
                // instance: circuit_name { prop = value, ... }
                // Brace-delimited: newlines inside are allowed.
                self.advance(); // '{'
                let mut args = Vec::new();
                loop {
                    self.skip_newlines();
                    match self.peek() {
                        Token::RBrace => {
                            self.advance();
                            break;
                        }
                        Token::Eof => {
                            self.error_here("expected `}` to close instance".to_string());
                            break;
                        }
                        Token::Ident { .. } => {
                            if let Some(key) = self.eat_ident() {
                                let kspan = key.span;
                                if matches!(self.peek(), Token::Eq) {
                                    self.advance();
                                }
                                let v = self.parse_param_value();
                                args.push(Prop {
                                    name: key,
                                    value: v,
                                    span: kspan,
                                });
                            }
                        }
                        _ => {
                            self.advance();
                        }
                    }
                }
                Some(ValueExpr::Instance {
                    circuit: id,
                    args,
                    span: Span::new(id_span.start, self.last_span_end()),
                })
            }
            _ => {
                // reference
                Some(ValueExpr::Ref {
                    name: id,
                    span: id_span,
                })
            }
        }
    }

    /// Parse `key = value` or `key value` pairs until `}` or end of line.
    fn parse_props(&mut self) -> Vec<Prop> {
        let mut props = Vec::new();
        loop {
            match self.peek() {
                Token::Ident { name, span } => {
                    let key = Ident {
                        name: name.clone(),
                        span,
                    };
                    self.advance();
                    if matches!(self.peek(), Token::Eq) {
                        self.advance();
                    }
                    let v = self.parse_param_value();
                    props.push(Prop {
                        name: key,
                        value: v,
                        span,
                    });
                }
                Token::RBrace | Token::Newline | Token::Eof => break,
                _ => break,
            }
        }
        props
    }

    fn parse_param_value(&mut self) -> ParamValue {
        match self.peek().clone() {
            Token::Number { span } => {
                let text = crate::span::span_text(&self.src, span).to_string();
                self.advance();
                match units::parse_value(&text, span) {
                    Some(v) => ParamValue::Num(v),
                    None => {
                        self.error_span(span, format!("invalid number or unit `{text}`"));
                        ParamValue::Word(text)
                    }
                }
            }
            Token::Str { value, .. } => {
                self.advance();
                ParamValue::Str(value)
            }
            Token::Ident { .. } => {
                if let Some(id) = self.eat_ident() {
                    ParamValue::Word(id.name)
                } else {
                    ParamValue::Word(String::new())
                }
            }
            _ => {
                self.error_here(format!(
                    "expected value, found {}",
                    self.peek().describe()
                ));
                ParamValue::Word(String::new())
            }
        }
    }

    fn parse_connect(&mut self) -> Option<Connect> {
        let start = self.peek().span()?;
        let mut chain = Vec::new();
        // first term
        chain.push(self.parse_term()?);
        while matches!(self.peek(), Token::DashDash) {
            self.advance();
            self.skip_newlines();
            chain.push(self.parse_term()?);
        }
        Some(Connect {
            chain,
            span: Span::new(start.start, self.last_span_end()),
        })
    }

    fn parse_term(&mut self) -> Option<Term> {
        let id = self.expect_ident()?;
        match self.peek() {
            Token::Dot => {
                self.advance();
                let pin = self.expect_ident()?;
                let span = Span::new(id.span.start, pin.span.end);
                Some(Term::Pin { owner: id, pin, span })
            }
            Token::LParen => {
                // call term: gnd(), rail("VCC", 5V)
                let args = self.parse_call_args();
                let span = Span::new(id.span.start, self.last_span_end());
                Some(Term::Call { name: id, args, span })
            }
            _ => Some(Term::Net(id)),
        }
    }

    /// Parse a parenthesised argument list: `(` [param (`,` param)*] `)`.
    /// Assumes the caller has already seen `(`.
    fn parse_call_args(&mut self) -> Vec<ParamValue> {
        self.advance(); // '('
        let mut args = Vec::new();
        loop {
            self.skip_newlines();
            match self.peek() {
                Token::RParen => {
                    self.advance();
                    break;
                }
                Token::Eof => {
                    self.error_here("expected `)` to close call".to_string());
                    break;
                }
                Token::Comma => {
                    self.advance();
                }
                _ => {
                    let v = self.parse_param_value();
                    args.push(v);
                }
            }
        }
        args
    }
}

/// Statements before item dispatch (for error messages).
enum Stmt {
    Assign(Assign),
    Connect(Connect),
}

fn is_analysis_kind(name: &str) -> bool {
    matches!(name, "op" | "dc" | "ac" | "tran" | "noise" | "sp" | "temp")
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
                assert_eq!(t.kind, TestKind::Node);
                assert_eq!(t.target, "Vout");
                assert!((t.expected.scaled() - 2.5).abs() < 1e-12);
                assert_eq!(t.tolerance, Some(0.1));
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
                assert_eq!(t.kind, TestKind::Value);
                assert_eq!(t.target, "R1");
                assert!((t.expected.scaled() - 1e4).abs() < 1e-6);
                assert_eq!(t.tolerance, None);
            }
            _ => panic!(),
        }
        match &doc.items[1] {
            Item::Test(t) => {
                assert_eq!(t.kind, TestKind::Current);
                assert!((t.expected.scaled() + 0.005).abs() < 1e-12);
            }
            _ => panic!(),
        }
    }

    #[test]
    fn parse_test_unknown_kind_errors() {
        let (doc, diags, _lm) = parse("test \"bad\" { power Vcc = 5 }\n");
        assert!(!diags.is_empty(), "{diags:?}");
        assert!(diags[0].message.contains("unknown test kind"), "{:?}", diags[0]);
        let _ = doc;
    }
}