//! Vim's commands: what to do, then to what.

use super::motion::{Motion, Reach, line_end, line_start, line_text, object, parts};
use super::*;

impl Modal {
    pub(super) fn vim(
        &mut self,
        reader: &mut Reader,
        text: &mut Vec<char>,
        goal: Option<usize>,
    ) -> Parsed<()> {
        let count = reader.count();
        let key = reader.next()?;
        if self.mode != Mode::Normal && self.vim_selected(key, reader, text)? {
            return Ok(());
        }
        if let Some(way) = self.vim_way(key, reader)? {
            if let Some((to, _)) = self.reach(text, way, count, goal) {
                self.at = to;
            }
            return Ok(());
        }
        let times = count.unwrap_or(1);
        let end = line_end(text, self.at);
        let ahead = (self.at + times).min(end);
        match key {
            Key::Char(letter @ ('d' | 'c' | 'y' | '>' | '<')) => {
                let deed = match letter {
                    'd' => Deed::Delete,
                    'c' => Deed::Change,
                    'y' => Deed::Yank,
                    '>' => Deed::Indent,
                    _ => Deed::Outdent,
                };
                self.vim_operate(deed, letter, count, reader, text)?;
            }
            Key::Char('g') => match reader.letter()? {
                'd' => self.acts.push(Act::Definition),
                'r' => self.acts.push(Act::Uses),
                'c' => self.vim_operate(Deed::Comment, 'c', count, reader, text)?,
                'u' => self.vim_operate(Deed::Lower, 'u', count, reader, text)?,
                'U' => self.vim_operate(Deed::Upper, 'U', count, reader, text)?,
                '~' => self.vim_operate(Deed::Swap, '~', count, reader, text)?,
                _ => return Err(Unfit::Unknown),
            },
            Key::Char('x') | Key::Delete if ahead > self.at => {
                self.act(text, Deed::Delete, self.at, ahead, false);
            }
            Key::Char('x') | Key::Delete => {}
            Key::Char('X') => {
                let from = self.at.saturating_sub(times).max(line_start(text, self.at));
                self.act(text, Deed::Delete, from, self.at, false);
            }
            Key::Char('s') => self.act(text, Deed::Change, self.at, ahead, false),
            Key::Char('D') => self.act(text, Deed::Delete, self.at, end, false),
            Key::Char('C') => self.act(text, Deed::Change, self.at, end, false),
            Key::Char('S') => self.vim_lines(Deed::Change, times, text),
            Key::Char('Y') => self.vim_lines(Deed::Yank, times, text),
            Key::Char('r') => {
                let letter = reader.letter()?;
                if self.at + times <= end {
                    text[self.at..self.at + times].fill(letter);
                    self.at += times - 1;
                }
            }
            Key::Char('~') => {
                self.act(text, Deed::Swap, self.at, ahead, false);
                self.at = ahead;
            }
            Key::Char('J') => {
                for _ in 0..times.saturating_sub(1).max(1) {
                    let Some(met) = self.join(text, self.at, self.at) else { break };
                    self.at = met;
                }
            }
            Key::Char(letter @ ('p' | 'P')) => {
                let after = (self.at + 1).min(end.max(self.at));
                if let Some((from, to)) =
                    self.paste(text, (self.at, after), letter == 'p', times)
                {
                    self.at = match self.register.ends_with('\n') {
                        true => line_text(text, from),
                        false => to - 1,
                    };
                }
            }
            Key::Char('u') => self.undo(text, true, times),
            Key::Ctrl('r') => self.undo(text, false, times),
            Key::Char('.') => self.again(text),
            Key::Char('v') => (self.mode, self.anchor) = (Mode::Visual, self.at),
            Key::Char('V') => (self.mode, self.anchor) = (Mode::Lines, self.at),
            Key::Char('i') => self.mode = Mode::Insert,
            Key::Char('a') => (self.mode, self.at) = (Mode::Insert, (self.at + 1).min(end)),
            Key::Char('I') => (self.mode, self.at) = (Mode::Insert, line_text(text, self.at)),
            Key::Char('A') => (self.mode, self.at) = (Mode::Insert, end),
            Key::Char('o') => self.open(text, false),
            Key::Char('O') => self.open(text, true),
            Key::Char(sign @ (':' | '/' | '?')) => self.line = Some((sign, String::new())),
            // The view follows the cursor by itself.
            Key::Char('z') => _ = reader.letter()?,
            _ => return Err(Unfit::Unknown),
        }
        Ok(())
    }

    /// The motions, by themselves or after an operator.
    fn vim_way(&mut self, key: Key, reader: &mut Reader) -> Parsed<Option<Way>> {
        let motion = match key {
            Key::Char('0') => Motion::LineStart,
            Key::Char('^' | '_') => Motion::LineText,
            Key::Char('$') => Motion::LineEnd,
            Key::Char('%') => Motion::Bracket,
            Key::Char('}') => Motion::ParagraphNext,
            Key::Char('{') => Motion::ParagraphBack,
            Key::Char(' ') => Motion::Right,
            Key::Enter => Motion::Down,
            Key::Char(';') => return Ok(Some(Way::FindAgain(false))),
            Key::Char(',') => return Ok(Some(Way::FindAgain(true))),
            Key::Char('*') => return Ok(Some(Way::Same(false))),
            Key::Char('#') => return Ok(Some(Way::Same(true))),
            // `gg`, unlike `gd`, may follow an operator.
            Key::Char('g') if matches!(reader.keys.first(), Some(Key::Char('g'))) => {
                reader.next()?;
                Motion::Top
            }
            Key::Char('g') if reader.keys.is_empty() => return Err(Unfit::More),
            other => return self.shared(other, reader),
        };
        Ok(Some(Way::Plain(motion)))
    }

    /// An operator, whose own letter once more is for whole lines.
    fn vim_operate(
        &mut self,
        deed: Deed,
        letter: char,
        count: Option<usize>,
        reader: &mut Reader,
        text: &mut Vec<char>,
    ) -> Parsed<()> {
        let second = reader.count();
        let count = match (count, second) {
            (Some(a), Some(b)) => Some((a * b).min(9999)),
            (a, b) => a.or(b),
        };
        let key = reader.next()?;
        if key == Key::Char(letter) {
            self.vim_lines(deed, count.unwrap_or(1), text);
            return Ok(());
        }
        if let Key::Char(which @ ('i' | 'a')) = key {
            let name = reader.letter()?;
            if let Some((from, to)) = object(text, self.at, name, which == 'a') {
                self.act(text, deed, from, to, name == 'p');
            }
            return Ok(());
        }
        let Some(mut way) = self.vim_way(key, reader)? else { return Err(Unfit::Unknown) };
        // `cw` leaves the space after the word.
        let on_word = text.get(self.at).is_some_and(|c| !c.is_whitespace());
        if let (Deed::Change, Way::Plain(Motion::Word(big)), true) = (deed, way, on_word) {
            // On the last letter `e` would go to the next word.
            let single = self.at + 1 >= text.len() || parts(text, self.at, self.at + 1, big);
            if single && count.unwrap_or(1) == 1 {
                self.act(text, deed, self.at, self.at + 1, false);
                return Ok(());
            }
            way = Way::Plain(Motion::WordEnd(big));
        }
        let from = self.at;
        let Some((to, reach)) = self.reach(text, way, count, None) else { return Ok(()) };
        self.goal = None;
        let (first, mut last) = (from.min(to), from.max(to));
        match reach {
            Reach::Lines => {
                let (first, last) = self.lines(text, first, last);
                self.act(text, deed, first, last, true);
            }
            Reach::Through => self.act(text, deed, first, last + 1, false),
            Reach::Before => {
                // `dw` on the last word of a line leaves the next one alone.
                if let Way::Plain(Motion::Word(_)) = way {
                    let space = |i: &usize| text[*i].is_whitespace();
                    let blank = (first..last).rev().take_while(space).last().unwrap_or(last);
                    let newline = (blank..last).find(|i| text[*i] == '\n' && *i > first);
                    last = newline.unwrap_or(last);
                }
                self.act(text, deed, first, last, false);
            }
        }
        Ok(())
    }

    /// `dd`: whole lines, from the cursor's on.
    fn vim_lines(&mut self, deed: Deed, count: usize, text: &mut Vec<char>) {
        let mut end = self.at;
        for _ in 1..count {
            end = (line_end(text, end) + 1).min(text.len());
        }
        let (from, to) = self.lines(text, self.at, end);
        self.act(text, deed, from, to, true);
    }

    /// What is different while something is selected. Returns whether that
    /// was all.
    fn vim_selected(
        &mut self,
        key: Key,
        reader: &mut Reader,
        text: &mut Vec<char>,
    ) -> Parsed<bool> {
        let whole = self.mode == Mode::Lines;
        let ends = (self.at.min(self.anchor), self.at.max(self.anchor));
        let (from, to) = match whole {
            true => self.lines(text, ends.0, ends.1),
            false => (ends.0, (ends.1 + 1).min(text.len())),
        };
        let deed = match key {
            Key::Char('d' | 'x') | Key::Delete => Deed::Delete,
            Key::Char('c' | 's') => Deed::Change,
            Key::Char('y') => Deed::Yank,
            Key::Char('>') => Deed::Indent,
            Key::Char('<') => Deed::Outdent,
            Key::Char('u') => Deed::Lower,
            Key::Char('U') => Deed::Upper,
            Key::Char('~') => Deed::Swap,
            Key::Char('g') if matches!(reader.keys.first(), Some(Key::Char('c'))) => Deed::Comment,
            Key::Char('o') => {
                std::mem::swap(&mut self.at, &mut self.anchor);
                return Ok(true);
            }
            Key::Char('v') => {
                self.mode = if whole { Mode::Visual } else { Mode::Normal };
                return Ok(true);
            }
            Key::Char('V') => {
                self.mode = if whole { Mode::Normal } else { Mode::Lines };
                return Ok(true);
            }
            Key::Char(which @ ('i' | 'a')) => {
                if let Some((from, to)) = object(text, self.at, reader.letter()?, which == 'a')
                    && to > from
                {
                    (self.anchor, self.at) = (from, to - 1);
                }
                return Ok(true);
            }
            Key::Char('r') => {
                let letter = reader.letter()?;
                text[from..to].iter_mut().filter(|c| **c != '\n').for_each(|c| *c = letter);
                (self.mode, self.at) = (Mode::Normal, from);
                return Ok(true);
            }
            Key::Char('J') => {
                self.at = self.join(text, from, to).unwrap_or(from);
                self.mode = Mode::Normal;
                return Ok(true);
            }
            Key::Char('p' | 'P') => {
                let new = self.register.clone();
                self.act(text, Deed::Delete, from, to, false);
                self.register = new;
                self.insert(text, from, &self.register);
                self.at = (from + self.register.chars().count()).saturating_sub(1).max(from);
                return Ok(true);
            }
            _ => return Ok(false),
        };
        self.act(text, deed, from, to, whole);
        Ok(true)
    }
}
