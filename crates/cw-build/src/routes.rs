//! The tracks of a project's board, kept beside its code, so that they need
//! not be found again each time it is opened.
//!
//! They are in `.elec/routes`, a text with a line for each track and via.
//! It is only a copy of what the router makes: it can be deleted at any
//! time, and one that cannot be read counts as none.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use cw_pcb::{Board, Kept, Layer, Memory, Plan, Routed, Segment, Via};

/// What takes less than this to route is not worth a file.
const WORTH: Duration = Duration::from_millis(300);
/// The first line.
const HEAD: &str = "circuitwright routes 2";

/// Where the tracks of the project whose first file is `entry` are kept.
pub fn file(entry: &Path) -> PathBuf {
    let root = entry.parent().unwrap_or(Path::new("."));
    root.join(cw_core::project::SIDECAR_DIR).join("routes")
}

/// Routes `board` as `plan` says. What did not change since `before`, or
/// since the tracks in `file`, stays as it was. The new ones are kept in
/// `file`. `None` soon after `stop` is set.
pub fn route(
    board: &Board,
    plan: &Plan,
    before: Option<&Memory>,
    file: Option<&Path>,
    stop: &AtomicBool,
) -> Option<(Routed, Memory)> {
    let start = Instant::now();
    let kept = if before.is_none() { file.and_then(load) } else { None };
    let known = before.or(kept.as_ref());
    let routed = match known {
        Some(known) => cw_pcb::reroute(board, plan, known, stop)?,
        None => cw_pcb::route(board, plan, stop)?,
    };
    let memory = Memory::of(board, plan, &routed);
    if let Some(file) = file
        && known != Some(&memory)
        && (file.exists() || start.elapsed() >= WORTH)
    {
        // Without the file it only takes longer the next time.
        let _ = save(file, &memory);
    }
    Some((routed, memory))
}

fn save(file: &Path, memory: &Memory) -> std::io::Result<()> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    // In one step, for another program may be reading it.
    let new = file.with_extension(format!("{}.new", std::process::id()));
    std::fs::write(&new, text(memory))?;
    std::fs::rename(&new, file)
}

fn load(file: &Path) -> Option<Memory> {
    parse(&std::fs::read_to_string(file).ok()?)
}

fn text(memory: &Memory) -> String {
    let mut text = format!("{HEAD}\nboard {}\nrules {}\n", memory.board, memory.rules);
    if memory.wider {
        text += "wider\n";
    }
    for net in &memory.nets {
        text += &format!("net {}", net.net);
        if net.missing > 0 {
            text += &format!(" missing {}", net.missing);
        }
        if let Some(short) = net.short {
            text += &format!(" short {short}");
        }
        text += if net.uncoupled { " apart\n" } else { "\n" };
        for Segment { start, end, width, layer, .. } in &net.segments {
            let [[x, y], [to_x, to_y]] = [start, end];
            text += &format!("track {} {x} {y} {to_x} {to_y} {width}\n", layer.name());
        }
        for Via { at: [x, y], size, drill, layers, .. } in &net.vias {
            text += &format!("via {x} {y} {size} {drill}");
            layers.iter().for_each(|layer| text += &format!(" {}", layer.name()));
            text += "\n";
        }
    }
    text
}

fn parse(text: &str) -> Option<Memory> {
    let mut lines = text.lines();
    if lines.next()? != HEAD {
        return None;
    }
    let mut memory = Memory::default();
    for line in lines {
        let words: Vec<&str> = line.split(' ').collect();
        let numbers = |words: &[&str]| {
            let numbers = words.iter().map(|word| word.parse().ok().filter(|n: &f64| n.is_finite()));
            numbers.collect::<Option<Vec<f64>>>()
        };
        match words[..] {
            ["board", number] => memory.board = number.into(),
            ["rules", number] => memory.rules = number.into(),
            ["wider"] => memory.wider = true,
            ["net", number, ref rest @ ..] => {
                let mut net = Kept { net: number.into(), ..Kept::default() };
                let after = |word: &str| {
                    let at = rest.iter().position(|other| *other == word)?;
                    rest.get(at + 1)
                };
                net.missing = after("missing").map_or(Some(0), |count| count.parse().ok())?;
                net.short = after("short").and_then(|short| short.parse().ok());
                net.uncoupled = rest.contains(&"apart");
                memory.nets.push(net);
            }
            ["track", layer, ref rest @ ..] => {
                let [x, y, to_x, to_y, width] = numbers(rest)?[..] else { return None };
                let layer = Layer::from_name(layer)?;
                let (start, end) = ([x, y], [to_x, to_y]);
                let track = Segment { start, end, width, layer, net: 0 };
                memory.nets.last_mut()?.segments.push(track);
            }
            ["via", x, y, size, drill, ref layers @ ..] => {
                let [x, y, size, drill] = numbers(&[x, y, size, drill])?[..] else { return None };
                let layers = layers.iter().map(|layer| Layer::from_name(layer)).collect::<Option<_>>()?;
                memory.nets.last_mut()?.vias.push(Via { at: [x, y], size, drill, layers, net: 0 });
            }
            _ => return None,
        }
    }
    Some(memory)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn memory() -> Memory {
        let segment = Segment {
            start: [0.1 + 0.2, -4.0],
            end: [1.0 / 3.0, 7.0],
            width: 0.15,
            layer: Layer::Inner(2),
            net: 0,
        };
        let via =
            Via { at: [1.0, 2.5], size: 0.5, drill: 0.25, layers: vec![Layer::Fcu, Layer::Bcu], net: 0 };
        let whole =
            Kept { net: "0a".into(), segments: vec![segment], vias: vec![via], ..Kept::default() };
        let poor =
            Kept { net: "0b".into(), missing: 2, uncoupled: true, short: Some(0.31), ..Kept::default() };
        Memory { board: "ff".into(), rules: "01".into(), wider: true, nets: vec![whole, poor] }
    }

    #[test]
    fn what_is_written_is_read_exactly() {
        assert_eq!(parse(&text(&memory())), Some(memory()));
    }

    #[test]
    fn a_file_that_is_broken_counts_as_none() {
        let whole = text(&memory());
        assert_eq!(parse(""), None);
        assert_eq!(parse(&whole.replace("routes 2", "routes 0")), None);
        assert_eq!(parse(&whole.replace("0.15", "NaN")), None);
        assert_eq!(parse(&whole.replace("via 1 ", "via ")), None);
        assert_eq!(parse(&format!("{whole}nonsense\n")), None);
    }
}
