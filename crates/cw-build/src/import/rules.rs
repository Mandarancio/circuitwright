//! What a KiCad project says of its nets and of its checks: the classes of
//! nets, the file of design rules, how much each check counts, and what of
//! their findings is meant to be so.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cw_kicad::sexpr::Sexp;
use cw_pcb::Board;
use serde_json::Value;

use super::board::Layout;
use super::circuit::{Circuit, wrapped};
use super::{lists, some, string};
use crate::carried::{Carried, Excluded};
use crate::edit;

/// Nets that KiCad treats alike.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Class {
    pub name: String,
    width: Option<f64>,
    clearance: Option<f64>,
    /// The width and the gap of its pairs.
    pair: Option<[f64; 2]>,
    via: Option<[f64; 2]>,
    /// By their numbers on the board.
    pub nets: Vec<usize>,
}

/// The classes that nets of the board are in, but for the default one.
pub(crate) fn classes(project: &Value, board: &Board, notes: &mut Vec<String>) -> Vec<Class> {
    let settings = &project["net_settings"];
    let known: Vec<&Value> = settings["classes"].as_array().into_iter().flatten().filter(|class| class["name"] != "Default").collect();
    let patterns: Vec<(&str, &str)> = settings["netclass_patterns"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|one| Some((one["netclass"].as_str()?, one["pattern"].as_str()?)))
        .collect();
    let mut classes: Vec<Class> = Vec::new();
    let mut several: BTreeSet<&str> = BTreeSet::new();
    for net in board.nets.iter().filter(|net| net.index != 0 && !net.name.is_empty()) {
        let assigned = &settings["netclass_assignments"][&net.name];
        let assigned = assigned.as_array().map_or(std::slice::from_ref(assigned), Vec::as_slice).iter().filter_map(Value::as_str);
        let matched = patterns.iter().filter(|(_, pattern)| fits(pattern, &net.name)).map(|(name, _)| *name);
        let names: BTreeSet<&str> = assigned.chain(matched).collect();
        let mut on: Vec<&Value> = known.iter().copied().filter(|class| class["name"].as_str().is_some_and(|name| names.contains(name))).collect();
        // The one with the lowest number is asked first, and the next one
        // for what it does not say.
        on.sort_by_key(|class| class["priority"].as_i64().unwrap_or(i64::MAX));
        let Some(first) = on.first().and_then(|class| class["name"].as_str()) else { continue };
        if on.len() > 1 {
            several.insert(&net.name);
        }
        let size = |field: &str| on.iter().find_map(|class| class[field].as_f64()).filter(|size| *size > 0.0);
        let both = |a: &str, b: &str| Some([size(a)?, size(b)?]);
        let class = Class {
            name: first.to_string(),
            width: size("track_width"),
            clearance: size("clearance"),
            pair: both("diff_pair_width", "diff_pair_gap"),
            via: both("via_diameter", "via_drill"),
            nets: Vec::new(),
        };
        let same = |other: &&mut Class| Class { nets: Vec::new(), ..(**other).clone() } == class;
        match classes.iter_mut().find(same) {
            Some(there) => there.nets.push(net.index),
            None => classes.push(Class { nets: vec![net.index], ..class }),
        }
    }
    if !several.is_empty() {
        let names: Vec<&str> = several.into_iter().collect();
        notes.push(format!("In several net classes in KiCad, here only in the first of them: {}", some(&names)));
    }
    // What only KiCad reads, as a regular expression.
    let strange: Vec<&str> = patterns
        .iter()
        .filter(|(_, pattern)| pattern.contains(['(', '[', '\\', '^', '$', '|', '+']))
        .map(|(_, pattern)| *pattern)
        .filter(|pattern| !board.nets.iter().any(|net| fits(pattern, &net.name)))
        .collect();
    if !strange.is_empty() {
        notes.push(format!("Patterns of net classes that no net fits here: {}", some(&strange)));
    }
    classes
}

/// Whether a net is one that a pattern means: `*` and `?` stand for others.
fn fits(pattern: &str, name: &str) -> bool {
    fn from(pattern: &[u8], name: &[u8]) -> bool {
        match pattern.split_first() {
            None => name.is_empty(),
            Some((b'*', rest)) => (0..=name.len()).any(|skip| from(rest, &name[skip..])),
            Some((one, rest)) => name.split_first().is_some_and(|(first, more)| (*one == b'?' || one == first) && from(rest, more)),
        }
    }
    from(pattern.as_bytes(), name.as_bytes())
}

/// The other net of a pair, by its name: `USB_D+` and `USB_D-`, `TX_P` and
/// `TX_N`. Only for the first of the two.
fn partner(name: &str) -> Option<String> {
    let (stem, other) = match name.chars().last()? {
        '+' => (&name[..name.len() - 1], '-'),
        'P' => (&name[..name.len() - 1], 'N'),
        _ => return None,
    };
    Some(format!("{stem}{other}"))
}

/// The lines for the classes. Nets that are laid out already are `laid`:
/// the router leaves them alone.
pub(crate) fn lines(
    classes: &[Class],
    board: &Board,
    circuit: &Circuit,
    nets: &HashMap<usize, usize>,
    laid: bool,
    // The distance between nets and the via that the rules give.
    (usual, via): (f64, [f64; 2]),
    notes: &mut Vec<String>,
) -> Vec<String> {
    let name = |net: &usize| nets.get(net).and_then(|net| circuit.net_name(*net));
    let mut lines = Vec::new();
    let mut vias: Vec<String> = Vec::new();
    for class in classes {
        let mut single: Vec<usize> = class.nets.clone();
        let title = match class.name.chars().all(|one| one.is_ascii_alphanumeric() || one == '_') && !class.name.starts_with(|one: char| one.is_ascii_digit()) {
            true => class.name.clone(),
            false => format!("\"{}\"", class.name.replace(['"', '\\'], "_")),
        };
        let clearance = class.clearance.filter(|clearance| (clearance - usual).abs() > 1e-6);
        let clearance = clearance.map(|clearance| format!(" clearance {}mm", edit::number(clearance))).unwrap_or_default();
        let end = format!("{clearance} class {title}{}", if laid { " off" } else { "" });
        if let Some([width, gap]) = class.pair {
            for net in &class.nets {
                let other = partner(board.net_name(*net)).and_then(|other| class.nets.iter().find(|net| board.net_name(**net) == other));
                let Some((other, (first, second))) = other.and_then(|other| Some((other, name(net).zip(name(other))?))) else { continue };
                single.retain(|one| one != net && one != other);
                lines.push(format!("pair {first}, {second} {}mm gap {}mm{end}", edit::number(width), edit::number(gap)));
            }
        }
        let mut names: Vec<String> = single.iter().filter_map(name).map(str::to_string).collect();
        names.sort();
        names.dedup();
        if !names.is_empty() {
            let width = class.width.map(|width| format!(" {}mm", edit::number(width))).unwrap_or_default();
            lines.push(wrapped("route ", &names, ", ", &format!("{width}{end}")).replace("\n    ", "\n        "));
        }
        if let Some([size, drill]) = class.via.filter(|own| !laid && *own != via) {
            vias.push(format!("{} {}/{} mm", class.name, edit::number(size), edit::number(drill)));
        }
    }
    vias.dedup();
    if !vias.is_empty() {
        let vias: Vec<&str> = vias.iter().map(String::as_str).collect();
        notes.push(format!("The size of new vias is that of the `rules`, not that of the net class: {}", some(&vias)));
    }
    lines
}

/// What the project brings along for KiCad.
pub(crate) fn carried(
    project: &Value,
    rules: Option<String>,
    sheets: &[Vec<Sexp>],
    layout: Option<&Layout>,
    circuit: &Circuit,
    notes: &mut Vec<String>,
) -> Carried {
    let mut carried = Carried { rules: rules.filter(|rules| rules.contains("(rule")), ..Carried::default() };
    carried.severities(project);
    let mut about: HashMap<String, String> = HashMap::new();
    let uuid = |node: &[Sexp]| lists(node, "uuid").chain(lists(node, "tstamp")).next().and_then(|id| string(id, 1)).map(str::to_string);
    let part = |reference: &str| {
        circuit.parts.iter().find(|part| part.reference == reference).map_or(reference, |part| part.name.as_str()).to_string()
    };
    let all_in = |node: &[Sexp], name: &str, about: &mut HashMap<String, String>| {
        let inner = node.iter().filter_map(|item| if let Sexp::List(inner) = item { uuid(inner) } else { None });
        about.extend(inner.chain(uuid(node)).map(|id| (id, name.to_string())));
    };
    let reference = |node: &[Sexp]| {
        lists(node, "property").find(|field| string(field, 1) == Some("Reference")).and_then(|field| string(field, 2)).map(part)
    };
    for sheet in sheets {
        for symbol in lists(sheet, "symbol") {
            all_in(symbol, &reference(symbol).unwrap_or_default(), &mut about);
        }
        for label in ["label", "global_label", "hierarchical_label"].iter().flat_map(|kind| lists(sheet, kind)) {
            let net = string(label, 1).and_then(|name| circuit.net_called(name));
            about.extend(uuid(label).zip(net.map(str::to_string)));
        }
    }
    if let Some(layout) = layout {
        let nets = circuit.on_board(&layout.board);
        for footprint in &layout.footprints {
            all_in(footprint, &reference(footprint).unwrap_or_default(), &mut about);
        }
        for copper in ["segment", "arc", "via", "zone"].iter().flat_map(|kind| lists(&layout.items, kind)) {
            let net = lists(copper, "net").next();
            let number = net.and_then(|net| super::number(net, 1)).map(|number| number as usize).or_else(|| {
                let name = net.and_then(|net| string(net, 1))?;
                layout.board.nets.iter().find(|other| other.name == name).map(|net| net.index)
            });
            let net = number.and_then(|number| nets.get(&number)).and_then(|net| circuit.net_name(*net));
            about.extend(uuid(copper).zip(net.map(str::to_string)));
        }
        for text in lists(&layout.items, "gr_text") {
            about.extend(uuid(text).zip(string(text, 1).map(str::to_string)));
        }
    }
    let lists = [&project["board"]["design_settings"]["drc_exclusions"], &project["erc"]["erc_exclusions"]];
    let (mut found, mut lost): (BTreeMap<(String, Vec<String>), String>, usize) = (BTreeMap::new(), 0);
    for one in lists.into_iter().filter_map(Value::as_array).flatten() {
        // The finding, and what someone said to it.
        let said = one.as_str().or_else(|| one[0].as_str()).unwrap_or_default();
        let why = one[1].as_str().unwrap_or_default();
        let mut fields = said.split('|');
        let check = fields.next().unwrap_or_default().to_string();
        let ids: Vec<&str> = fields.skip(2).filter(|id| id.len() == 36 && !id.starts_with("00000000-0000-0000")).collect();
        let mut of: Vec<String> = ids.iter().filter_map(|id| about.get(*id).filter(|name| !name.is_empty())).cloned().collect();
        if check.is_empty() || of.len() < ids.len() || of.is_empty() {
            lost += 1;
            continue;
        }
        of.sort();
        of.dedup();
        found.entry((check, of)).or_insert_with(|| why.to_string());
    }
    if lost > 0 {
        notes.push(format!("Findings that are excluded in KiCad, about nothing that has a name here: {lost}"));
    }
    carried.settings.excluded = found.into_iter().map(|((check, of), why)| Excluded { check, of, why }).collect();
    carried
}

/// Puts the names that nets now have into the rules, for `there` the name in
/// KiCad of the net that each pin is on.
pub(crate) fn renamed(rules: &str, board: &Board, there: &HashMap<(String, String), String>) -> String {
    let mut names: BTreeMap<&str, &str> = BTreeMap::new();
    for (part, pad) in board.pads().filter(|(_, pad)| pad.net != 0) {
        if let Some(name) = there.get(&(part.reference.clone(), pad.number.clone())) {
            names.insert(board.net_name(pad.net), name);
        }
    }
    // Between quotes, each once.
    let mut pieces: Vec<&str> = rules.split('\'').collect();
    for piece in pieces.iter_mut().skip(1).step_by(2) {
        *piece = names.get(piece).copied().unwrap_or(piece);
    }
    pieces.join("'")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pattern_means_the_nets_that_it_fits() {
        assert!(fits("/USB_*", "/USB_D+") && fits("GND", "GND") && fits("/D?", "/D1"));
        assert!(!fits("/USB_*", "/SDA") && !fits("GND", "GNDA"));
    }

    #[test]
    fn the_two_of_a_pair_are_known_by_their_names() {
        assert_eq!(partner("/USB_D+").as_deref(), Some("/USB_D-"));
        assert_eq!(partner("TX_P").as_deref(), Some("TX_N"));
        assert_eq!((partner("/USB_D-"), partner("SDA")), (None, None));
    }

    #[test]
    fn a_net_has_what_its_classes_say_the_first_of_them_first() {
        let net = |index: usize, name: &str| cw_pcb::Net { index, name: name.into() };
        let board = Board { nets: vec![net(0, ""), net(1, "/A"), net(2, "/B"), net(3, "/C")], ..Board::default() };
        let project = serde_json::json!({ "net_settings": {
            "classes": [
                { "name": "Default", "track_width": 0.2, "clearance": 0.2 },
                { "name": "Wide", "track_width": 1.0, "priority": 1 },
                { "name": "HV", "track_width": 0.5, "clearance": 0.6, "priority": 0 },
            ],
            "netclass_assignments": { "/B": ["Wide"] },
            "netclass_patterns": [{ "netclass": "HV", "pattern": "/A" }, { "netclass": "Wide", "pattern": "/A" }],
        } });
        let mut notes = Vec::new();
        let found = classes(&project, &board, &mut notes);
        let told: Vec<_> = found.iter().map(|class| (class.name.as_str(), class.width, class.clearance, class.nets.clone())).collect();
        assert_eq!(told, [("HV", Some(0.5), Some(0.6), vec![1]), ("Wide", Some(1.0), None, vec![2])]);
        assert_eq!(notes.len(), 1);
    }
}
