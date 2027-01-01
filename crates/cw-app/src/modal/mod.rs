//! Editing with modes, as in Vim and Helix. This knows nothing of the
//! window: it takes keys and changes a text and a selection. What is typed
//! in insert mode is the text field's own affair.
//!
//! Places are counted in characters, as egui does.

mod helix;
mod motion;
mod vim;

#[cfg(test)]
mod tests;

use motion::{Motion, Reach, Text, line_at, line_end, line_start, line_text};

pub use cw_build::settings::Editing as Style;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    #[default]
    Normal,
    Insert,
    /// Moving extends the selection; Helix calls it select mode.
    Visual,
    /// The same by whole lines.
    Lines,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Ctrl(char),
    Alt(char),
    Escape,
    Enter,
    Backspace,
    Delete,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
}

/// What a key asks of the program.
#[derive(Debug, Clone, PartialEq)]
pub enum Act {
    Save,
    SaveAll,
    Quit,
    Format,
    Definition,
    Uses,
    Rename,
    /// The list of all commands.
    Palette,
    /// The list of the project's files.
    Files,
    /// The list of the files that were open.
    Buffers,
    /// Puts what was yanked in the system's clipboard.
    Copy(String),
    /// Something to tell the user.
    Say(String),
}

/// A command is not complete yet, or there is none like it.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Unfit {
    More,
    Unknown,
}

type Parsed<T> = Result<T, Unfit>;

/// The keys of a command, read one by one. Nothing may be changed before the
/// last one is read: they are read again from the first when more come.
struct Reader<'a> {
    keys: &'a [Key],
}

impl Reader<'_> {
    fn next(&mut self) -> Parsed<Key> {
        let (first, rest) = self.keys.split_first().ok_or(Unfit::More)?;
        self.keys = rest;
        Ok(*first)
    }

    fn letter(&mut self) -> Parsed<char> {
        match self.next()? {
            Key::Char(letter) => Ok(letter),
            Key::Enter => Ok('\n'),
            _ => Err(Unfit::Unknown),
        }
    }

    /// A number, which does not begin with 0.
    fn count(&mut self) -> Option<usize> {
        let mut count = None;
        while let Some(Key::Char(letter)) = self.keys.first() {
            let Some(digit) = letter.to_digit(10).filter(|d| *d > 0 || count.is_some()) else { break };
            count = Some((count.unwrap_or(0) * 10 + digit as usize).min(9999));
            self.keys = &self.keys[1..];
        }
        count
    }
}

/// A way to go that may depend on what was done before.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Way {
    Plain(Motion),
    /// The last search for a letter once more; `true` the other way.
    FindAgain(bool),
    /// The last search once more; `true` the other way.
    SearchAgain(bool),
    /// Another place of the word here; `true` for back.
    Same(bool),
}

/// What to do with a piece of the text.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Deed {
    Delete,
    Change,
    Yank,
    Indent,
    Outdent,
    Comment,
    Lower,
    Upper,
    Swap,
}

type State = (Vec<char>, usize);

#[derive(Debug, Default)]
pub struct Modal {
    style: Style,
    mode: Mode,
    /// Where the cursor is, on a character or at the end.
    at: usize,
    /// The other end of the selection.
    anchor: usize,
    /// The column to go back to after shorter lines.
    goal: Option<usize>,
    /// The command as far as it has come.
    keys: Vec<Key>,
    /// What begins a comment in the language of the text, `# ` if none is said.
    pub note: Option<&'static str>,
    /// The line below: `:`, `/` or `?`, and what is written there.
    line: Option<(char, String)>,
    register: String,
    find: Option<Motion>,
    search: Option<(String, bool)>,
    undo: Vec<State>,
    redo: Vec<State>,
    /// The text as it was last seen, for changes made by others.
    seen: Vec<char>,
    /// The text before the command that led to insert mode, and as it was
    /// when that began.
    before: Option<State>,
    entered: Option<State>,
    /// The last change: its keys, and what was typed.
    last: Option<(Vec<Key>, Option<String>)>,
    acts: Vec<Act>,
    /// Whether the command at hand went through the history, or did the last
    /// change again.
    travelled: bool,
    repeated: bool,
    /// How many lines are in view.
    pub page: usize,
}

/// The most states to go back to.
const UNDO: usize = 500;
/// A step of indentation.
const STEP: usize = 4;
/// The most characters one command may put in.
const MOST: usize = 1_000_000;

impl Modal {
    pub fn style(&self) -> Style {
        self.style
    }

    pub fn set_style(&mut self, style: Style) {
        if self.style != style {
            *self = Self { style, page: self.page, ..Self::default() };
        }
    }

    /// Another file is in the editor: there is nothing to take back.
    pub fn restart(&mut self) {
        let register = std::mem::take(&mut self.register);
        let (search, find) = (self.search.take(), self.find.take());
        let (style, page) = (self.style, self.page);
        *self = Self { style, page, register, search, find, ..Self::default() };
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn cursor(&self) -> usize {
        self.at
    }

    /// Whether keys go to the text field.
    pub fn types(&self) -> bool {
        self.style == Style::Standard || self.mode == Mode::Insert && self.line.is_none()
    }

    /// The characters from the first to after the last of the selection.
    /// None in Vim's normal mode, nor of a single one in Helix.
    pub fn selection(&self) -> (usize, usize) {
        let (from, to) = (self.at.min(self.anchor), self.at.max(self.anchor));
        let all = self.seen.len();
        match self.mode {
            Mode::Lines => {
                let (from, to) = self.lines(&self.seen, from, to);
                (from, to)
            }
            Mode::Visual => (from, (to + 1).min(all)),
            Mode::Normal if self.style == Style::Helix && from != to => (from, (to + 1).min(all)),
            _ => (self.at, self.at),
        }
    }

    /// The mode's name, as the editor it is from calls it.
    pub fn name(&self) -> &'static str {
        match (self.mode, self.style) {
            (Mode::Normal, _) => "NORMAL",
            (Mode::Insert, _) => "INSERT",
            (_, Style::Helix) => "SELECT",
            (Mode::Visual, _) => "VISUAL",
            (Mode::Lines, _) => "V-LINE",
        }
    }

    /// The command as far as it is typed, or the line below.
    pub fn pending(&self) -> String {
        if let Some((sign, line)) = &self.line {
            return format!("{sign}{line}");
        }
        let shown = |key: &Key| match key {
            Key::Char(' ') => "SPC ".to_string(),
            Key::Char(letter) => letter.to_string(),
            Key::Ctrl(letter) => format!("^{letter}"),
            other => format!("{other:?}"),
        };
        self.keys.iter().map(shown).collect()
    }

    /// Whether a line is being written below the text.
    pub fn writes_line(&self) -> bool {
        self.line.is_some()
    }

    /// Takes over where the text field has its cursor and the other end of
    /// its selection: the user clicked or typed, or a command moved it.
    pub fn follow(&mut self, text: &str, at: usize, anchor: usize) {
        let text: Vec<char> = text.chars().collect();
        if self.mode != Mode::Insert && self.seen != text && !self.seen.is_empty() {
            self.remember((self.seen.clone(), self.at));
        }
        self.seen = text;
        (self.at, self.goal) = (at.min(self.seen.len()), None);
        self.anchor = self.at;
        if self.mode == Mode::Insert {
            return;
        }
        let anchor = anchor.min(self.seen.len());
        if anchor == self.at {
            self.mode = Mode::Normal;
        } else {
            // The field's selection ends after its last character.
            (self.anchor, self.at) = match anchor < self.at {
                true => (anchor, self.at - 1),
                false => (anchor - 1, self.at),
            };
            if self.style == Style::Vim {
                self.mode = Mode::Visual;
            }
        }
        self.settle();
    }

    /// Whether this is the text that was seen last.
    pub fn knows(&self, text: &str) -> bool {
        self.seen.iter().copied().eq(text.chars())
    }

    /// Writes in insert mode what a key stands for, in place of the text
    /// field.
    pub fn type_key(&mut self, key: Key, text: &mut String) {
        let mut chars: Vec<char> = text.chars().collect();
        let at = self.at.min(chars.len());
        let at = match key {
            Key::Char(letter) => {
                chars.insert(at, letter);
                at + 1
            }
            Key::Enter => {
                chars.insert(at, '\n');
                at + 1
            }
            Key::Backspace if at > 0 => {
                chars.remove(at - 1);
                at - 1
            }
            _ => return,
        };
        *text = chars.into_iter().collect();
        self.follow(text, at, at);
    }

    /// Takes a key that is not for the text field.
    pub fn key(&mut self, key: Key, text: &mut String) -> Vec<Act> {
        let mut chars: Vec<char> = text.chars().collect();
        self.at = self.at.min(chars.len());
        self.anchor = self.anchor.min(chars.len());
        if self.line.is_some() {
            self.line_key(key, &mut chars);
        } else if self.mode == Mode::Insert {
            if key == Key::Escape {
                self.leave(&chars);
            }
        } else if key == Key::Escape {
            if self.keys.is_empty() {
                (self.mode, self.anchor) = (Mode::Normal, self.at);
            }
            self.keys.clear();
        } else {
            self.keys.push(key);
            let keys = self.keys.clone();
            if self.run(&keys, &mut chars) != Err(Unfit::More) {
                self.keys.clear();
            }
        }
        if chars != self.seen || chars.len() != text.len() {
            let new: String = chars.iter().collect();
            if new != *text {
                *text = new;
            }
        }
        self.seen = chars;
        self.settle();
        std::mem::take(&mut self.acts)
    }

    /// Does a command, if it is complete.
    fn run(&mut self, keys: &[Key], text: &mut Vec<char>) -> Parsed<()> {
        let before = (text.clone(), self.at);
        self.travelled = false;
        let goal = self.goal.take();
        let mut reader = Reader { keys };
        let done = match self.style {
            Style::Helix => self.helix(&mut reader, text, goal),
            _ => self.vim(&mut reader, text, goal),
        };
        if let Err(unfit) = done {
            self.goal = goal;
            return Err(unfit);
        }
        let repeats = keys.last() == Some(&Key::Char('.')) && self.repeated;
        self.repeated = false;
        if self.mode == Mode::Insert {
            self.last = Some((keys.to_vec(), None));
            self.before = Some(before);
            self.entered = Some((text.clone(), self.at));
        } else if before.0 != *text && !self.travelled {
            if !repeats {
                self.last = Some((keys.to_vec(), None));
            }
            self.remember(before);
        }
        Ok(())
    }

    fn remember(&mut self, state: State) {
        self.redo.clear();
        self.undo.push(state);
        if self.undo.len() > UNDO {
            self.undo.remove(0);
        }
    }

    /// Leaves insert mode.
    fn leave(&mut self, text: &[char]) {
        self.mode = Mode::Normal;
        if let Some((old, from)) = self.entered.take() {
            let after = old.len() - from;
            let typed = text.len().checked_sub(after).filter(|end| {
                *end >= from && text[..from] == old[..from] && text[*end..] == old[from..]
            });
            let typed = typed.map(|end| text[from..end].iter().collect());
            if let (Some(last), Some(typed)) = (&mut self.last, typed) {
                last.1 = Some(typed);
            }
        }
        if let Some(before) = self.before.take().filter(|before| before.0 != text) {
            self.remember(before);
        }
        // Vim's cursor is on what was typed last, Helix's after it.
        if self.style == Style::Vim && self.at > line_start(text, self.at) {
            self.at -= 1;
        }
        self.anchor = self.at;
    }

    /// Does the last change once more.
    fn again(&mut self, text: &mut Vec<char>) {
        let Some((keys, typed)) = self.last.clone() else { return };
        // What it does is this command's to take back.
        let undo = std::mem::take(&mut self.undo);
        let first = self.run(&keys, text);
        if first.is_ok() && self.mode == Mode::Insert {
            if let Some(typed) = &typed {
                self.insert(text, self.at, typed);
                self.at += typed.chars().count();
            }
            self.leave(text);
        }
        self.undo = undo;
        self.last = Some((keys, typed));
        (self.repeated, self.travelled) = (true, false);
    }

    fn undo(&mut self, text: &mut Vec<char>, back: bool, times: usize) {
        self.travelled = true;
        for _ in 0..times {
            let (from, to) = match back {
                true => (&mut self.undo, &mut self.redo),
                false => (&mut self.redo, &mut self.undo),
            };
            let Some((old, at)) = from.pop() else {
                let what = if back { "Nothing to undo" } else { "Nothing to redo" };
                self.acts.push(Act::Say(what.into()));
                return;
            };
            // The way back leads to where the change was.
            to.push((std::mem::replace(text, old), at));
            (self.at, self.anchor) = (at, at);
        }
    }

    /// Keeps the cursor within the text, and in Vim on a character.
    fn settle(&mut self) {
        let all = self.seen.len();
        self.at = self.at.min(all);
        if self.style == Style::Vim && self.mode != Mode::Insert {
            let start = line_start(&self.seen, self.at);
            // The place after the last newline is no line.
            if self.at == all && self.at == start && all > 0 {
                self.at = line_start(&self.seen, all - 1);
            }
            let (start, end) = (line_start(&self.seen, self.at), line_end(&self.seen, self.at));
            if self.at >= end && self.mode != Mode::Visual {
                self.at = end.saturating_sub(1).max(start);
            }
            if self.mode == Mode::Normal {
                self.anchor = self.at;
            }
        }
        self.anchor = self.anchor.min(all);
    }

    // ------------------------------------------------------------- motions

    /// The motion that `key` begins, of those Vim and Helix share.
    fn shared(&mut self, key: Key, reader: &mut Reader) -> Parsed<Option<Way>> {
        let plain = |motion| Ok(Some(Way::Plain(motion)));
        match key {
            Key::Char('h') | Key::Left | Key::Backspace => plain(Motion::Left),
            Key::Char('l') | Key::Right => plain(Motion::Right),
            Key::Char('k') | Key::Up => plain(Motion::Up),
            Key::Char('j') | Key::Down => plain(Motion::Down),
            Key::Char('w') => plain(Motion::Word(false)),
            Key::Char('W') => plain(Motion::Word(true)),
            Key::Char('e') => plain(Motion::WordEnd(false)),
            Key::Char('E') => plain(Motion::WordEnd(true)),
            Key::Char('b') => plain(Motion::WordBack(false)),
            Key::Char('B') => plain(Motion::WordBack(true)),
            Key::Char('G') => plain(Motion::Bottom),
            Key::Home => plain(Motion::LineStart),
            Key::End => plain(Motion::LineEnd),
            Key::PageUp | Key::Ctrl('b') => plain(Motion::PageUp(true)),
            Key::PageDown | Key::Ctrl('f') => plain(Motion::PageDown(true)),
            Key::Ctrl('u') => plain(Motion::PageUp(false)),
            Key::Ctrl('d') => plain(Motion::PageDown(false)),
            Key::Char(kind @ ('f' | 'F' | 't' | 'T')) => {
                let letter = reader.letter()?;
                let (till, back) = ("tT".contains(kind), "FT".contains(kind));
                let motion = Motion::Find { letter, till, back };
                self.find = Some(motion);
                plain(motion)
            }
            Key::Char('n') => Ok(Some(Way::SearchAgain(false))),
            Key::Char('N') => Ok(Some(Way::SearchAgain(true))),
            _ => Ok(None),
        }
    }

    /// Where a way leads from the cursor.
    fn reach(
        &mut self,
        text: &Text,
        way: Way,
        count: Option<usize>,
        goal: Option<usize>,
    ) -> Option<(usize, Reach)> {
        let column = goal.unwrap_or(self.at - line_start(text, self.at));
        let go = |at, motion| motion::go(text, at, motion, count, column, self.page.max(2));
        match way {
            Way::Plain(motion) => {
                let found = go(self.at, motion);
                let upright = matches!(
                    motion,
                    Motion::Up | Motion::Down | Motion::PageUp(_) | Motion::PageDown(_)
                );
                self.goal = upright.then_some(column);
                found
            }
            Way::FindAgain(other) => {
                let Some(Motion::Find { letter, till, back }) = self.find else { return None };
                let back = back != other;
                // Right before the letter it would stay where it is.
                let from = match (till, back) {
                    (true, false) => (self.at + 1).min(text.len()),
                    (true, true) => self.at.saturating_sub(1),
                    _ => self.at,
                };
                go(from, Motion::Find { letter, till, back })
            }
            Way::SearchAgain(other) => {
                let (what, back) = self.search.clone()?;
                let mut at = self.at.min(self.anchor);
                for _ in 0..count.unwrap_or(1) {
                    at = self.look_for(text, at, &what, back != other)?;
                }
                Some((at, Reach::Before))
            }
            Way::Same(back) => {
                let (from, to) = motion::object(text, self.at, 'w', false)?;
                let word: String = text[from..to].iter().collect();
                self.search = Some((word.clone(), back));
                Some((self.look_for(text, from, &word, back)?, Reach::Before))
            }
        }
    }

    fn look_for(&mut self, text: &Text, at: usize, what: &str, back: bool) -> Option<usize> {
        let found = motion::search(text, at, what, back);
        if found.is_none() {
            self.acts.push(Act::Say(format!("There is no `{what}`")));
        }
        found
    }

    // --------------------------------------------------------------- deeds

    /// The whole lines from one place to another.
    fn lines(&self, text: &Text, from: usize, to: usize) -> (usize, usize) {
        (line_start(text, from), (line_end(text, to) + 1).min(text.len()))
    }

    fn insert(&self, text: &mut Vec<char>, at: usize, new: &str) {
        text.splice(at..at, new.chars());
    }

    /// Keeps `text[from..to]` for pasting. Whole lines end with a newline.
    fn yank(&mut self, text: &Text, from: usize, to: usize, lines: bool) {
        self.register = text[from..to].iter().collect();
        if lines && !self.register.ends_with('\n') {
            self.register.push('\n');
        }
    }

    /// Does `deed` to `text[from..to]`, and puts the cursor where Vim has it
    /// after that.
    fn act(&mut self, text: &mut Vec<char>, deed: Deed, from: usize, to: usize, lines: bool) {
        let to = to.min(text.len());
        let from = from.min(to);
        match deed {
            Deed::Delete => {
                self.yank(text, from, to, lines);
                // The last line takes the newline before it along.
                let ends = to == text.len() && text.last() != Some(&'\n');
                let first = if lines && ends && from > 0 { from - 1 } else { from };
                text.drain(first..to);
                self.at = match lines {
                    true => line_text(text, first.min(text.len())),
                    false => from,
                };
                if lines && ends {
                    self.at = line_text(text, line_start(text, text.len()));
                }
            }
            Deed::Change => {
                self.yank(text, from, to, lines);
                let (mut from, mut to) = (from, to);
                if lines {
                    // The line stays, and so does its indentation.
                    from = line_text(text, from);
                    to -= usize::from(to > from && text[to - 1] == '\n');
                }
                text.drain(from..to.max(from));
                self.at = from;
                self.mode = Mode::Insert;
            }
            Deed::Yank => {
                self.yank(text, from, to, lines);
                self.acts.push(Act::Copy(self.register.clone()));
                self.at = if lines { self.at.min(from.max(line_start(text, self.at))) } else { from };
            }
            Deed::Indent | Deed::Outdent | Deed::Comment => {
                self.at = from;
                self.change_lines(text, deed, from, to);
                self.at = line_text(text, from);
            }
            Deed::Lower | Deed::Upper | Deed::Swap => {
                for letter in &mut text[from..to] {
                    let up = deed == Deed::Upper || deed == Deed::Swap && letter.is_lowercase();
                    let new = if up { one(letter.to_uppercase()) } else { one(letter.to_lowercase()) };
                    *letter = new.unwrap_or(*letter);
                }
                self.at = from;
            }
        }
        if self.mode != Mode::Insert {
            self.mode = Mode::Normal;
        }
        self.anchor = self.at;
    }

    /// Indents or comments the lines from one place to another. The cursor
    /// and the anchor stay on their characters.
    fn change_lines(&mut self, text: &mut Vec<char>, deed: Deed, from: usize, to: usize) {
        let mut starts = vec![line_start(text, from)];
        loop {
            let next = line_end(text, starts[starts.len() - 1]) + 1;
            if next >= to.min(text.len()) {
                break;
            }
            starts.push(next);
        }
        starts.retain(|start| text.get(*start).is_some_and(|c| *c != '\n'));
        // What begins a comment, and the same without the space after it.
        let note: Vec<char> = self.note.unwrap_or("# ").chars().collect();
        let sign = note.iter().filter(|c| **c != ' ').count();
        let noted = |start: &usize| text[line_text(text, *start)..].starts_with(&note[..sign]);
        let uncomment = starts.iter().all(noted);
        let column = starts.iter().map(|start| line_text(text, *start) - start).min().unwrap_or(0);
        for start in starts.into_iter().rev() {
            let (place, out, new) = match deed {
                Deed::Indent => (start, 0, " ".repeat(STEP)),
                Deed::Outdent => {
                    let spaces = text[start..].iter().take(STEP).take_while(|c| **c == ' ').count();
                    let tab = text[start] == '\t';
                    (start, if tab { 1 } else { spaces }, String::new())
                }
                _ if uncomment => {
                    let at = line_text(text, start);
                    (at, sign + usize::from(text.get(at + sign) == Some(&' ')), String::new())
                }
                _ => (start + column, 0, note.iter().collect()),
            };
            let count = new.chars().count();
            text.splice(place..place + out, new.chars());
            for spot in [&mut self.at, &mut self.anchor] {
                if *spot >= place + out {
                    *spot = *spot + count - out;
                } else if *spot > place {
                    *spot = place;
                }
            }
        }
    }

    /// Puts what was yanked before or after `text[from..to]`. Returns where
    /// it is.
    fn paste(
        &mut self,
        text: &mut Vec<char>,
        (from, to): (usize, usize),
        after: bool,
        times: usize,
    ) -> Option<(usize, usize)> {
        let length = self.register.chars().count();
        if length == 0 {
            self.acts.push(Act::Say("Nothing is yanked".into()));
            return None;
        }
        let times = times.min(MOST / length).max(1);
        let mut new = self.register.repeat(times);
        let mut at = if after { to } else { from }.min(text.len());
        if self.register.ends_with('\n') {
            at = match after {
                true => (line_end(text, to.saturating_sub(1).max(from)) + 1).min(text.len()),
                false => line_start(text, from),
            };
            // After a last line that has no newline.
            if at == text.len() && at > 0 && text[at - 1] != '\n' {
                new.pop();
                text.push('\n');
                at += 1;
            }
        }
        self.insert(text, at, &new);
        Some((at, at + new.chars().count()))
    }

    /// Joins the lines from one place to another, or the line with the next.
    /// Returns where the last two met.
    fn join(&self, text: &mut Vec<char>, from: usize, to: usize) -> Option<usize> {
        let count = text[from..to.min(text.len()).max(from)].iter().filter(|c| **c == '\n').count();
        let mut met = None;
        for _ in 0..count.max(1) {
            let end = line_end(text, from);
            if end + 1 >= text.len() {
                break;
            }
            let next = line_text(text, end + 1);
            let bare = next == line_end(text, next) || end == line_start(text, end);
            text.splice(end..next, (!bare).then_some(' '));
            met = Some(end);
        }
        met
    }

    /// Opens a line below or above the cursor's, indented like that.
    fn open(&mut self, text: &mut Vec<char>, above: bool) {
        let (start, end) = (line_start(text, self.at), line_end(text, self.at));
        let mut indent = line_text(text, self.at) - start;
        let begins = text[start..end].iter().rfind(|c| !c.is_whitespace());
        if !above && begins.is_some_and(|c| "{(".contains(*c)) {
            indent += STEP;
        }
        let spaces = " ".repeat(indent);
        if above {
            self.insert(text, start, &(spaces + "\n"));
            self.at = start + indent;
        } else {
            self.insert(text, end, &format!("\n{spaces}"));
            self.at = end + 1 + indent;
        }
        self.mode = Mode::Insert;
    }

    // ------------------------------------------------------ the line below

    fn line_key(&mut self, key: Key, text: &mut Vec<char>) {
        let Some((sign, line)) = &mut self.line else { return };
        match key {
            Key::Char(letter) => line.push(letter),
            Key::Backspace => {
                if line.pop().is_none() {
                    self.line = None;
                }
            }
            Key::Escape => self.line = None,
            Key::Enter => {
                let (sign, line) = (*sign, std::mem::take(line));
                self.line = None;
                match sign {
                    ':' => self.told(line.trim(), text),
                    sign => self.looked(&line, sign == '?', text),
                }
            }
            _ => {}
        }
    }

    /// A search was typed; an empty one is the last once more.
    fn looked(&mut self, line: &str, back: bool, text: &[char]) {
        if !line.is_empty() {
            self.search = Some((line.to_string(), back));
        }
        let Some((what, _)) = self.search.clone() else { return };
        let Some(at) = self.look_for(text, self.at, &what, back) else { return };
        self.at = at;
        if self.style == Style::Helix {
            self.show_match(text, at);
        } else if self.mode == Mode::Normal {
            self.anchor = at;
        }
    }

    /// Selects the match at `at`, as Helix does.
    fn show_match(&mut self, text: &Text, at: usize) {
        let length = self.search.as_ref().map_or(1, |search| search.0.chars().count());
        if self.mode == Mode::Normal {
            self.anchor = at;
        }
        self.at = (at + length.max(1) - 1).min(text.len());
    }

    /// A command was typed after `:`.
    fn told(&mut self, line: &str, text: &mut Vec<char>) {
        if let Ok(number) = line.parse::<usize>() {
            self.at = line_text(text, line_at(text, number.saturating_sub(1)));
            (self.mode, self.anchor) = (Mode::Normal, self.at);
            return;
        }
        let substitute = line.strip_prefix('%').unwrap_or(line);
        let order = substitute.strip_prefix("s/").or(substitute.strip_prefix("substitute/"));
        if let Some(order) = order {
            self.substitute(order, line.starts_with('%'), text);
            return;
        }
        let acts: &[Act] = match line {
            "" => &[],
            "w" | "write" | "w!" => &[Act::Save],
            "wa" | "wall" | "write-all" => &[Act::SaveAll],
            "q" | "quit" | "qa" | "q!" | "qa!" => &[Act::Quit],
            "wq" | "x" => &[Act::Save, Act::Quit],
            "wqa" | "xa" => &[Act::SaveAll, Act::Quit],
            "fmt" | "format" => &[Act::Format],
            "e" | "edit" | "o" | "open" => &[Act::Files],
            "b" | "buffer" | "buffers" | "ls" => &[Act::Buffers],
            _ => &[Act::Say(format!("There is no command `:{line}`"))],
        };
        self.acts.extend(acts.iter().cloned());
    }

    /// `a/b/g`: puts b in place of a, in this line or in all.
    fn substitute(&mut self, order: &str, all: bool, text: &mut Vec<char>) {
        let mut parts = order.split('/');
        let (old, new) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
        let every = parts.next().is_some_and(|flags| flags.contains('g'));
        let whole: String = text.iter().collect();
        let here = motion::line_of(text, self.at);
        if old.is_empty() || !whole.contains(old) {
            self.acts.push(Act::Say(format!("There is no `{old}`")));
            return;
        }
        let before = (text.clone(), self.at);
        let mut last = here;
        let lines = whole.split('\n').enumerate().map(|(number, line)| {
            if !(all || number == here) || !line.contains(old) {
                return line.to_string();
            }
            last = number;
            if every { line.replace(old, new) } else { line.replacen(old, new, 1) }
        });
        let changed = lines.collect::<Vec<_>>().join("\n");
        *text = changed.chars().collect();
        if before.0 != *text {
            self.remember(before);
        }
        self.at = line_text(text, line_at(text, last));
        (self.mode, self.anchor) = (Mode::Normal, self.at);
    }
}

/// The one letter there is, for letters that change to several.
fn one(mut letters: impl Iterator<Item = char>) -> Option<char> {
    letters.next().filter(|_| letters.next().is_none())
}
