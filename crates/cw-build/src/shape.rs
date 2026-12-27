//! Changing the size, the format and the mounting holes of a board in its
//! code.

use cw_lang::Span;
use cw_lang::ast::{BoardBlock, BoardItem, Document, Item, ShapeKind};

/// What to change about a board.
#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    /// A standard board, by its name.
    Format(String),
    /// Its width, its height, its top left corner and what its corners are
    /// rounded by.
    Size { size: [f64; 2], at: [f64; 2], corner: f64 },
    /// A hole in each corner for a screw, `m3`; none without.
    Holes(Option<String>),
}

impl Change {
    /// The line of code that says it.
    fn line(&self) -> Option<String> {
        match self {
            Self::Format(name) => Some(format!("format {name}")),
            Self::Size { size: [width, height], at: [x, y], corner } => {
                let mut line = format!("size {width}, {height}");
                if *corner > 0.0 {
                    line += &format!(" corner {corner}");
                }
                if [*x, *y] != [0.0; 2] {
                    line += &format!(" at {x}, {y}");
                }
                Some(line)
            }
            Self::Holes(screw) => screw.as_ref().map(|screw| format!("holes {screw}")),
        }
    }

    /// Whether an item of a board says the same thing.
    fn replaces(&self, item: &BoardItem) -> Option<Span> {
        match (self, item) {
            (Self::Format(_) | Self::Size { .. }, BoardItem::Shape(shape)) => Some(shape.span),
            (Self::Holes(_), BoardItem::Holes(holes)) if holes.at.is_none() => Some(holes.span),
            _ => None,
        }
    }
}

/// The size that `board` has without one in the code, to write there: around
/// its parts, on half millimetres. `None` for a board that has its outline.
pub fn unwritten(board: &cw_pcb::Board) -> Option<Change> {
    if board.outline.len() >= 3 {
        return None;
    }
    let (min, max) = cw_pcb::body(board)?;
    let (at, end) = (min.map(|at| (at * 2.0).floor() / 2.0), max.map(|at| (at * 2.0).ceil() / 2.0));
    Some(Change::Size { size: [end[0] - at[0], end[1] - at[1]], at, corner: 0.0 })
}

/// What the corners are rounded by in the size that the code gives, in
/// millimetres.
pub fn corner(document: &Document) -> f64 {
    let boards = document.items.iter().filter_map(|item| match item {
        Item::Board(board) => Some(&board.items),
        _ => None,
    });
    let corner = boards.flatten().find_map(|item| match item {
        BoardItem::Shape(shape) => match &shape.kind {
            ShapeKind::Size { corner, .. } => corner.as_ref().map(|corner| corner.length_mm()),
            _ => None,
        },
        _ => None,
    });
    corner.unwrap_or(0.0)
}

/// The code of a project after `change`: the number of the file that is
/// another now, and its text. `texts` are those of the files that `document`
/// was read from. A project without a board gets one in its first file.
pub fn change(document: &Document, texts: &[&str], change: &Change) -> Option<(usize, String)> {
    let blocks: Vec<&BoardBlock> = document
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Board(board) => Some(board),
            _ => None,
        })
        .collect();
    let line = change.line();
    let old = blocks.iter().flat_map(|board| &board.items).find_map(|item| change.replaces(item));
    if let Some(span) = old {
        let file = span.file as usize;
        let text = *texts.get(file)?;
        let (before, after) = (text.get(..span.start)?, text.get(span.end..)?);
        let text = match line {
            Some(line) => format!("{before}{line}{after}"),
            None => {
                // The whole line goes, unless there is something else on it.
                let start = before.trim_end_matches([' ', '\t']);
                let end = after.trim_start_matches([' ', '\t']);
                let alone = start.ends_with('\n') && end.starts_with('\n');
                if alone { format!("{start}{}", &end[1..]) } else { format!("{before}{after}") }
            }
        };
        return Some((file, text));
    }
    let line = line?;
    if let Some(board) = blocks.first() {
        let file = board.span.file as usize;
        let text = *texts.get(file)?;
        let open = board.span.start + text.get(board.span.start..)?.find('{')? + 1;
        let (before, after) = text.split_at(open);
        let after = if after.starts_with('\n') { after.into() } else { format!("\n   {after}") };
        return Some((file, format!("{before}\n    {line}{after}")));
    }
    let text = texts.first()?.trim_end();
    let gap = if text.is_empty() { "" } else { "\n\n" };
    Some((0, format!("{text}{gap}board {{\n    {line}\n}}\n")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn changed(code: &str, by: Change) -> String {
        let (document, problems, _) = cw_lang::parse(code);
        assert!(problems.is_empty(), "{problems:?}");
        let text = change(&document, &[code], &by).map_or(code.to_string(), |change| change.1);
        let (_, problems, _) = cw_lang::parse(&text);
        assert!(problems.is_empty(), "{problems:?}\n{text}");
        text
    }

    fn format() -> Change {
        Change::Format("din_4".into())
    }

    #[test]
    fn a_board_gets_its_size() {
        let code = "R1 = 1k\n\nboard \"x\" {\n    layers 4\n}\n";
        let sized = changed(code, Change::Size { size: [50.0, 32.5], at: [0.0; 2], corner: 3.0 });
        assert_eq!(sized, "R1 = 1k\n\nboard \"x\" {\n    size 50, 32.5 corner 3\n    layers 4\n}\n");
        assert_eq!(corner(&cw_lang::parse(&sized).0), 3.0);
        assert_eq!(corner(&cw_lang::parse(code).0), 0.0);
        let other = changed(&sized, format());
        assert_eq!(other, "R1 = 1k\n\nboard \"x\" {\n    format din_4\n    layers 4\n}\n");
        assert_eq!(changed("R1 = 1k\n", format()), "R1 = 1k\n\nboard {\n    format din_4\n}\n");
        assert_eq!(changed("board { layers 4 }\n", format()), "board {\n    format din_4\n    layers 4 }\n");
    }

    /// Writing down the outline there is changes where nothing is.
    #[test]
    fn an_outline_around_the_parts_can_be_written_down() {
        let code = "R1, R2 = 1k\nboard {\n    place R1 at 5.2, 7\n    place R2 at 20, 30\n}\n";
        let board = |code: &str| cw_doc::lower(&cw_lang::parse(code).0).unwrap().board.unwrap();
        let before = board(code);
        let text = changed(code, unwritten(&before).unwrap());
        assert!(text.contains(" at "), "{text}");
        let after = board(&text);
        assert_eq!(unwritten(&after), None);
        let (was, is) = (cw_pcb::body(&before).unwrap(), cw_pcb::body(&after).unwrap());
        for axis in [0, 1] {
            assert!((0.0..0.5).contains(&(was.0[axis] - is.0[axis])), "{was:?} {is:?}");
            assert!((0.0..0.5).contains(&(is.1[axis] - was.1[axis])), "{was:?} {is:?}");
        }
    }

    #[test]
    fn holes_come_and_go() {
        let code = "board {\n    size 50, 30\n    hole 5, 5 m3\n}\n";
        let four = changed(code, Change::Holes(Some("m2.5".into())));
        assert!(four.contains("    holes m2.5\n") && four.contains("hole 5, 5 m3"), "{four}");
        assert_eq!(changed(&four, Change::Holes(None)), code);
        assert_eq!(changed(code, Change::Holes(None)), code);
    }
}
