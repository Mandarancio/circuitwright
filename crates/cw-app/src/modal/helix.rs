//! Helix's commands: motions select, and then something is done to that.

use super::motion::{self, Motion, line_end, line_start, line_text, object, parts};
use super::*;

impl Modal {
    pub(super) fn helix(
        &mut self,
        reader: &mut Reader,
        text: &mut Vec<char>,
        goal: Option<usize>,
    ) -> Parsed<()> {
        let count = reader.count();
        let times = count.unwrap_or(1);
        let key = reader.next()?;
        // Before the motions, of which some have the letters.
        match key {
            Key::Char('g') => return self.helix_go(count, reader, text),
            Key::Char('m') => return self.helix_match(reader, text),
            Key::Char(' ') => {
                match reader.letter()? {
                    'r' => self.acts.push(Act::Rename),
                    'h' => self.acts.push(Act::Uses),
                    '?' => self.acts.push(Act::Palette),
                    'f' => self.acts.push(Act::Files),
                    'b' => self.acts.push(Act::Buffers),
                    'y' => {
                        let (from, to) = self.helix_range(text);
                        self.acts.push(Act::Copy(text[from..to].iter().collect()));
                    }
                    _ => return Err(Unfit::Unknown),
                }
                return Ok(());
            }
            _ => {}
        }
        let way = match key {
            Key::Char('*') => {
                let (from, to) = self.helix_range(text);
                self.search = Some((text[from..to].iter().collect(), false));
                return Ok(());
            }
            other => self.shared(other, reader)?,
        };
        if let Some(way) = way {
            self.helix_move(way, count, text, goal);
            return Ok(());
        }
        let (from, to) = self.helix_range(text);
        let lines = to > from && text[to - 1] == '\n';
        match key {
            Key::Char('v') => {
                self.mode = if self.mode == Mode::Normal { Mode::Visual } else { Mode::Normal };
            }
            Key::Char(letter @ ('x' | 'X')) => {
                let (start, mut end) = (line_start(text, from), line_end(text, to.max(1) - 1));
                // Whole lines already: one more.
                let whole = from == start && to > from && to > end;
                let more = if letter == 'X' { 0 } else { times - usize::from(!whole) };
                for _ in 0..more {
                    if end + 1 < text.len() {
                        end = line_end(text, end + 1);
                    }
                }
                (self.anchor, self.at) = (start, end.min(text.len().saturating_sub(1)));
            }
            Key::Char('%') => (self.anchor, self.at) = (0, text.len().saturating_sub(1)),
            Key::Char(';') => self.anchor = self.at,
            Key::Alt(';') => std::mem::swap(&mut self.at, &mut self.anchor),
            Key::Char('d') | Key::Delete => {
                self.yank(text, from, to, false);
                text.drain(from..to);
                self.helix_at(from);
            }
            Key::Alt('d') => {
                text.drain(from..to);
                self.helix_at(from);
            }
            Key::Char('c') => {
                self.yank(text, from, to, false);
                // The line stays when all of it is selected.
                text.drain(from..to - usize::from(lines && to - from > 1));
                self.helix_at(from);
                self.mode = Mode::Insert;
            }
            Key::Char('y') => {
                self.yank(text, from, to, false);
                self.acts.push(Act::Copy(self.register.clone()));
                self.mode = Mode::Normal;
            }
            Key::Char(letter @ ('p' | 'P')) => {
                if let Some((from, to)) = self.paste(text, (from, to), letter == 'p', times) {
                    (self.mode, self.anchor, self.at) = (Mode::Normal, from, to - 1);
                }
            }
            Key::Char('R') if !self.register.is_empty() => {
                let new = self.register.clone();
                text.splice(from..to, new.chars());
                let end = from + new.chars().count() - 1;
                (self.mode, self.anchor, self.at) = (Mode::Normal, from, end);
            }
            Key::Char('r') => {
                let letter = reader.letter()?;
                text[from..to].iter_mut().filter(|c| **c != '\n').for_each(|c| *c = letter);
                self.mode = Mode::Normal;
            }
            Key::Char('~') | Key::Char('`') | Key::Alt('`') => {
                let deed = match key {
                    Key::Char('~') => Deed::Swap,
                    Key::Char(_) => Deed::Lower,
                    _ => Deed::Upper,
                };
                let ends = (self.anchor, self.at);
                self.act(text, deed, from, to, false);
                (self.anchor, self.at) = ends;
            }
            Key::Char('>') => self.change_lines(text, Deed::Indent, from, to),
            Key::Char('<') => self.change_lines(text, Deed::Outdent, from, to),
            Key::Ctrl('c') => self.change_lines(text, Deed::Comment, from, to),
            Key::Char('J') => {
                self.join(text, from, to.max(1) - 1);
            }
            Key::Char('u') => self.undo(text, true, times),
            Key::Char('U') => self.undo(text, false, times),
            Key::Char('.') => self.again(text),
            Key::Char(letter @ ('i' | 'a' | 'I' | 'A')) => {
                self.helix_at(match letter {
                    'i' => from,
                    'a' => to,
                    'I' => line_text(text, self.at),
                    _ => line_end(text, self.at),
                });
                self.mode = Mode::Insert;
            }
            Key::Char(letter @ ('o' | 'O')) => {
                self.open(text, letter == 'O');
                self.anchor = self.at;
            }
            Key::Char(sign @ (':' | '/' | '?')) => self.line = Some((sign, String::new())),
            Key::Char('s' | 'S' | 'C' | ',') => {
                self.acts.push(Act::Say("This editor has one cursor only".into()));
            }
            Key::Char('z') => _ = reader.letter()?,
            _ => return Err(Unfit::Unknown),
        }
        Ok(())
    }

    /// The selection, which has a character at least but at the end.
    fn helix_range(&self, text: &[char]) -> (usize, usize) {
        let (from, to) = (self.at.min(self.anchor), self.at.max(self.anchor));
        (from.min(text.len()), (to + 1).min(text.len()))
    }

    fn helix_at(&mut self, at: usize) {
        (self.mode, self.at, self.anchor) = (Mode::Normal, at, at);
    }

    fn helix_move(
        &mut self,
        way: Way,
        count: Option<usize>,
        text: &[char],
        goal: Option<usize>,
    ) {
        let extends = self.mode == Mode::Visual;
        if let Way::SearchAgain(_) = way {
            if let Some((at, _)) = self.reach(text, way, count, goal) {
                self.show_match(text, at);
            }
            return;
        }
        let last = text.len().saturating_sub(1);
        let Way::Plain(motion) = way else { return };
        // A word at a time: each one is selected by itself.
        if let Motion::Word(big) | Motion::WordEnd(big) | Motion::WordBack(big) = motion {
            for _ in 0..count.unwrap_or(1) {
                let back = matches!(motion, Motion::WordBack(_));
                let next = if back { self.at.checked_sub(1) } else { Some(self.at + 1) };
                let Some(next) = next.filter(|next| *next <= last) else { break };
                // On the edge of a word, the next one begins beyond.
                let edge = parts(text, self.at, next, big);
                let from = if edge { next } else { self.at };
                if !extends {
                    self.anchor = from;
                }
                self.at = match motion {
                    Motion::Word(_) => motion::word(text, from, big).saturating_sub(1).max(from),
                    Motion::WordEnd(_) if edge && from < last && parts(text, from, from + 1, big)
                        && !text[from].is_whitespace() => from,
                    Motion::WordEnd(_) => motion::word_end(text, from, big),
                    _ => motion::word_back(text, self.at, big),
                };
            }
            return;
        }
        let from = self.at;
        if let Some((to, _)) = self.reach(text, way, count, goal) {
            self.at = to;
            let finds = matches!(motion, Motion::Find { .. });
            if !extends {
                self.anchor = if finds { from } else { to };
            }
        }
    }

    /// `g` and where to.
    fn helix_go(
        &mut self,
        count: Option<usize>,
        reader: &mut Reader,
        text: &[char],
    ) -> Parsed<()> {
        let motion = match reader.letter()? {
            'g' => Motion::Top,
            'e' => Motion::Bottom,
            'h' => Motion::LineStart,
            's' => Motion::LineText,
            'l' => {
                self.helix_move(Way::Plain(Motion::LineEnd), None, text, None);
                // On the last letter, not on the newline.
                let start = line_start(text, self.at);
                self.at = self.at.saturating_sub(1).max(start);
                if self.mode == Mode::Normal {
                    self.anchor = self.at;
                }
                return Ok(());
            }
            'd' => {
                self.acts.push(Act::Definition);
                return Ok(());
            }
            'r' => {
                self.acts.push(Act::Uses);
                return Ok(());
            }
            _ => return Err(Unfit::Unknown),
        };
        self.helix_move(Way::Plain(motion), count, text, None);
        Ok(())
    }

    /// `m`: brackets, and what is in or around something.
    fn helix_match(&mut self, reader: &mut Reader, text: &[char]) -> Parsed<()> {
        match reader.letter()? {
            'm' => self.helix_move(Way::Plain(Motion::Bracket), None, text, None),
            which @ ('i' | 'a') => {
                let name = reader.letter()?;
                if let Some((from, to)) = object(text, self.at, name, which == 'a')
                    && to > from
                {
                    (self.anchor, self.at) = (from, to - 1);
                }
            }
            _ => return Err(Unfit::Unknown),
        }
        Ok(())
    }
}
