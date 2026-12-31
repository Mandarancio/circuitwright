//! Ways through a text, by characters: motions and what is around a place.

/// A way to go.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Motion {
    Left,
    Right,
    Up,
    Down,
    /// Half a page, or a whole one.
    PageUp(bool),
    PageDown(bool),
    /// To the next word; `true` for words that end at white space only.
    Word(bool),
    WordEnd(bool),
    WordBack(bool),
    LineStart,
    /// The first letter of the line.
    LineText,
    LineEnd,
    /// To a line, the first or the last one without a number.
    Top,
    Bottom,
    /// To a letter of the line, or right before it.
    Find { letter: char, till: bool, back: bool },
    /// The bracket that belongs to the one here.
    Bracket,
    ParagraphNext,
    ParagraphBack,
}

/// How far an operator goes with a motion.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Reach {
    /// Not the last character.
    Before,
    /// That too.
    Through,
    Lines,
}

pub type Text = [char];

pub fn line_start(text: &Text, at: usize) -> usize {
    text[..at.min(text.len())].iter().rposition(|c| *c == '\n').map_or(0, |i| i + 1)
}

/// The end of the line, where its newline is or the text ends.
pub fn line_end(text: &Text, at: usize) -> usize {
    let at = at.min(text.len());
    text[at..].iter().position(|c| *c == '\n').map_or(text.len(), |i| at + i)
}

/// The first letter of the line, or its end.
pub fn line_text(text: &Text, at: usize) -> usize {
    let (start, end) = (line_start(text, at), line_end(text, at));
    (start..end).find(|i| !text[*i].is_whitespace()).unwrap_or(end)
}

/// The number of the line, from 0.
pub fn line_of(text: &Text, at: usize) -> usize {
    text[..at.min(text.len())].iter().filter(|c| **c == '\n').count()
}

/// Where line `number` begins, or the last one there is.
pub fn line_at(text: &Text, number: usize) -> usize {
    let mut start = 0;
    for _ in 0..number {
        let end = line_end(text, start);
        // What follows the last newline is no line of its own.
        if end + 1 >= text.len() {
            break;
        }
        start = end + 1;
    }
    start
}

#[derive(PartialEq, Clone, Copy)]
enum Class {
    Space,
    Word,
    Sign,
}

fn class(letter: char, big: bool) -> Class {
    match letter {
        c if c.is_whitespace() => Class::Space,
        c if big || c.is_alphanumeric() || c == '_' => Class::Word,
        _ => Class::Sign,
    }
}

/// Where the next word begins, or the end of the text.
pub fn word(text: &Text, mut at: usize, big: bool) -> usize {
    let Some(first) = text.get(at) else { return text.len() };
    let here = class(*first, big);
    while at < text.len() && here != Class::Space && class(text[at], big) == here {
        at += 1;
    }
    while at < text.len() && class(text[at], big) == Class::Space {
        at += 1;
        // An empty line is a word.
        if text[at - 1] == '\n' && text.get(at) == Some(&'\n') {
            break;
        }
    }
    at
}

/// The last letter of this word, or of the next when that is here.
pub fn word_end(text: &Text, at: usize, big: bool) -> usize {
    let mut at = at + 1;
    while at < text.len() && class(text[at], big) == Class::Space {
        at += 1;
    }
    if at >= text.len() {
        return text.len().saturating_sub(1);
    }
    while at + 1 < text.len() && class(text[at + 1], big) == class(text[at], big) {
        at += 1;
    }
    at
}

/// Where this word begins, or the one before when that is here.
pub fn word_back(text: &Text, at: usize, big: bool) -> usize {
    let mut at = at.min(text.len());
    while at > 0 && class(text[at - 1], big) == Class::Space {
        at -= 1;
    }
    let Some(here) = at.checked_sub(1).map(|i| class(text[i], big)) else { return 0 };
    while at > 0 && class(text[at - 1], big) == here {
        at -= 1;
    }
    at
}

/// Whether two letters next to each other are of two words.
pub fn parts(text: &Text, a: usize, b: usize, big: bool) -> bool {
    match (text.get(a), text.get(b)) {
        (Some(a), Some(b)) => class(*a, big) != class(*b, big),
        _ => false,
    }
}

const PAIRS: [(char, char); 4] = [('(', ')'), ('{', '}'), ('[', ']'), ('<', '>')];

/// The bracket that belongs to the one at `at`.
fn partner(text: &Text, at: usize) -> Option<usize> {
    let here = *text.get(at)?;
    let (open, close) = *PAIRS[..3].iter().find(|pair| pair.0 == here || pair.1 == here)?;
    let mut depth = 0;
    let mut deeper = |i: &usize| {
        depth += i32::from(text[*i] == open) - i32::from(text[*i] == close);
        depth == 0
    };
    if here == open { (at..text.len()).find(&mut deeper) } else { (0..=at).rev().find(&mut deeper) }
}

/// Goes from `at` by `motion`. `goal` is the column to keep on the way up
/// and down; `page` how many lines are in view. `None` when there is no way.
pub fn go(
    text: &Text,
    at: usize,
    motion: Motion,
    count: Option<usize>,
    goal: usize,
    page: usize,
) -> Option<(usize, Reach)> {
    let times = count.unwrap_or(1).min(100_000);
    let repeat = |step: &dyn Fn(usize) -> usize| {
        let mut at = at;
        for _ in 0..times {
            let next = step(at);
            if next == at {
                break;
            }
            at = next;
        }
        at
    };
    let vertical = |lines: isize| {
        let here = line_of(text, at) as isize;
        let start = line_at(text, (here + lines).max(0) as usize);
        (start + goal).min(line_end(text, start))
    };
    let lines = times as isize;
    let pages = |whole: bool| lines * (if whole { page } else { page / 2 }).max(1) as isize;
    let (to, reach) = match motion {
        Motion::Left => (at.saturating_sub(times).max(line_start(text, at)), Reach::Before),
        Motion::Right => ((at + times).min(line_end(text, at)), Reach::Before),
        Motion::Up => (vertical(-lines), Reach::Lines),
        Motion::Down => (vertical(lines), Reach::Lines),
        Motion::PageUp(whole) => (vertical(-pages(whole)), Reach::Lines),
        Motion::PageDown(whole) => (vertical(pages(whole)), Reach::Lines),
        Motion::Word(big) => (repeat(&|at| word(text, at, big)), Reach::Before),
        Motion::WordEnd(big) => (repeat(&|at| word_end(text, at, big)), Reach::Through),
        Motion::WordBack(big) => (repeat(&|at| word_back(text, at, big)), Reach::Before),
        Motion::LineStart => (line_start(text, at), Reach::Before),
        Motion::LineText => (line_text(text, at), Reach::Before),
        Motion::LineEnd => {
            let last = line_at(text, line_of(text, at) + times - 1);
            (line_end(text, last), Reach::Before)
        }
        Motion::Top => (line_text(text, line_at(text, times - 1)), Reach::Lines),
        Motion::Bottom => {
            let line = count.map_or(usize::MAX, |line| line.saturating_sub(1));
            let line = line.min(line_of(text, text.len()));
            (line_text(text, line_at(text, line)), Reach::Lines)
        }
        Motion::Find { letter, till, back } => {
            let is = |i: &usize| text[*i] == letter;
            let (start, end) = (line_start(text, at), line_end(text, at));
            if back {
                let found = (start..at).rev().filter(is).nth(times - 1)?;
                (found + usize::from(till), Reach::Before)
            } else {
                let found = ((at + 1).min(end)..end).filter(is).nth(times - 1)?;
                (found - usize::from(till), Reach::Through)
            }
        }
        Motion::Bracket => {
            let end = line_end(text, at);
            let on = (at..end).find(|i| "(){}[]".contains(text[*i]))?;
            (partner(text, on)?, Reach::Through)
        }
        Motion::ParagraphNext | Motion::ParagraphBack => {
            let empty = |i: usize| text[i] == '\n' && (i == 0 || text[i - 1] == '\n');
            let next = |at: usize| (at + 1..text.len()).find(|i| empty(*i)).unwrap_or(text.len());
            let back = |at: usize| (0..at).rev().find(|i| empty(*i)).unwrap_or(0);
            let ahead = motion == Motion::ParagraphNext;
            (repeat(&|at| if ahead { next(at) } else { back(at) }), Reach::Before)
        }
    };
    Some((to, reach))
}

/// What is around `at`, from its first to after its last character: a word
/// (`w`, `W`), what is in quotes or brackets, or a paragraph (`p`). With
/// `all` the space after a word and the quotes or brackets count.
pub fn object(text: &Text, at: usize, name: char, all: bool) -> Option<(usize, usize)> {
    match name {
        'w' | 'W' => {
            let big = name == 'W';
            let here = class(*text.get(at)?, big);
            let same = |i: &usize| class(text[*i], big) == here && text[*i] != '\n';
            if text[at] == '\n' {
                return None;
            }
            let start = (0..at).rev().take_while(same).last().unwrap_or(at);
            let mut end = (at..text.len()).take_while(same).last()? + 1;
            if all {
                let space = |i: &usize| text[*i] == ' ' || text[*i] == '\t';
                end = (end..text.len()).take_while(space).last().map_or(end, |last| last + 1);
            }
            Some((start, end))
        }
        '"' | '\'' | '`' => {
            let (start, end) = (line_start(text, at), line_end(text, at));
            let marks: Vec<usize> = (start..end).filter(|i| text[*i] == name).collect();
            // The quotes around, or else the next ones.
            let pair = marks.as_chunks::<2>().0.iter().find(|pair| at <= pair[1])?;
            Some(if all { (pair[0], pair[1] + 1) } else { (pair[0] + 1, pair[1]) })
        }
        'p' => {
            let empty = |line: usize| text.get(line).is_none_or(|c| *c == '\n');
            let (mut start, mut end) = (line_start(text, at), line_end(text, at));
            let here = empty(start);
            while start > 0 && empty(line_start(text, start - 1)) == here {
                start = line_start(text, start - 1);
            }
            while end + 1 < text.len() && empty(end + 1) == here {
                end = line_end(text, end + 1);
            }
            while all && end + 1 < text.len() && empty(end + 1) != here {
                end = line_end(text, end + 1);
            }
            Some((start, (end + 1).min(text.len())))
        }
        _ => {
            let name = match name {
                'b' => '(',
                'B' => '{',
                other => other,
            };
            let (open, close) = *PAIRS.iter().find(|pair| pair.0 == name || pair.1 == name)?;
            let mut depth = 0;
            let start = (0..=at.min(text.len().checked_sub(1)?)).rev().find(|i| {
                if text[*i] == close && *i != at {
                    depth += 1;
                } else if text[*i] == open {
                    depth -= 1;
                }
                depth < 0
            })?;
            let mut depth = 0;
            let end = (start..text.len()).find(|i| {
                depth += i32::from(text[*i] == open) - i32::from(text[*i] == close);
                depth == 0
            })?;
            Some(if all { (start, end + 1) } else { (start + 1, end) })
        }
    }
}

/// The next place of `what` after `at`, or the last before it, going on at
/// the other end. Capitals count only when there are some in `what`.
pub fn search(text: &Text, at: usize, what: &str, back: bool) -> Option<usize> {
    let exact = what.chars().any(char::is_uppercase);
    let what: Vec<char> = what.chars().collect();
    if what.is_empty() || what.len() > text.len() {
        return None;
    }
    let same = |a: char, b: char| a == b || !exact && a.to_lowercase().eq(b.to_lowercase());
    let is = |i: &usize| text[*i..*i + what.len()].iter().zip(&what).all(|(a, b)| same(*a, *b));
    let last = text.len() - what.len();
    let mut all = (0..=last).filter(is).peekable();
    let first = *all.peek()?;
    let all: Vec<usize> = all.collect();
    if back {
        all.iter().rev().find(|i| **i < at).or(all.last()).copied()
    } else {
        Some(all.iter().find(|i| **i > at).copied().unwrap_or(first))
    }
}
