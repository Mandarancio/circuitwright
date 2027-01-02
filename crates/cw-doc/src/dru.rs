//! KiCad's design rules (`.kicad_dru`), as far as the router can keep them:
//! the clearance and the width of nets, and those within an area.
//!
//! KiCad goes by the last rule that fits, so the rules are put on the plan
//! in their order. What is not understood is told, for then only KiCad's own
//! check goes by it.

use cw_pcb as pcb;

use crate::lower::Routing;

/// How far around an area the width of a rule goes on, so that a track which
/// only reaches into it has it too.
const REACH: f64 = 0.5;

/// What one of the tests of a condition asks for.
#[derive(Debug, Clone, PartialEq)]
enum Test {
    Class(String),
    Net(String),
    Area(String),
}

/// The least, the wanted and the greatest value of a constraint.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
struct Range {
    least: Option<f64>,
    wanted: Option<f64>,
    most: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
struct Rule {
    name: String,
    line: usize,
    /// It is for what passes all tests of one of these.
    on: Vec<Vec<Test>>,
    clearance: Option<Range>,
    width: Option<Range>,
    /// What of it is not understood.
    strange: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
enum Node {
    Word(String),
    List(usize, Vec<Node>),
}

impl Node {
    fn word(&self) -> &str {
        match self {
            Node::Word(word) => word,
            Node::List(..) => "",
        }
    }
}

/// Puts the rules in `text` on a plan and on what nets keep. Returns what to
/// tell of those that are not understood.
pub(crate) fn apply(
    text: &str,
    nets: &[pcb::Net],
    routing: &mut Routing,
    areas: &mut [pcb::Area],
    spacing: &mut Vec<(usize, f64)>,
) -> Option<String> {
    let rules = match read(text) {
        Ok(rules) => rules,
        Err(message) => return Some(format!("{} cannot be read: {message}", cw_lang::ast::KICAD_RULES)),
    };
    let mut strange: Vec<String> = Vec::new();
    for rule in rules {
        let mut why = rule.strange.clone();
        for tests in &rule.on {
            let done = lay(&rule, tests, nets, routing, areas, spacing);
            why = why.or(done.err());
        }
        strange.extend(why.map(|why| format!("\"{}\" (line {}): {why}", rule.name, rule.line)));
    }
    let count = match strange.len() {
        0 => return None,
        1 => "a rule".to_string(),
        count => format!("{count} rules"),
    };
    Some(format!(
        "the router does not go by {count} of {}, which only KiCad's own check does: {}",
        cw_lang::ast::KICAD_RULES,
        strange.join("; ")
    ))
}

/// Puts one rule on the plan, for what passes `tests`.
fn lay(
    rule: &Rule,
    tests: &[Test],
    nets: &[pcb::Net],
    routing: &mut Routing,
    areas: &mut [pcb::Area],
    spacing: &mut Vec<(usize, f64)>,
) -> Result<(), String> {
    let class = |net: usize| routing.classes.iter().find(|class| class.0 == net).map_or("Default", |class| &class.1);
    let mut on: Vec<usize> = nets.iter().map(|net| net.index).filter(|net| *net != 0).collect();
    let mut place = None;
    for test in tests {
        match test {
            Test::Class(name) => on.retain(|net| matches(name, class(*net))),
            // KiCad has the path of the sheet before the name.
            Test::Net(name) => on.retain(|net| {
                let known = nets.iter().find(|other| other.index == *net).map_or("", |net| &net.name);
                matches(name, known) || matches(name, &format!("/{known}"))
            }),
            Test::Area(name) if place.is_some() => return Err(format!("`{name}` is a second area")),
            Test::Area(name) => {
                let found = areas.iter().position(|area| matches(name, &area.name));
                place = Some(found.ok_or_else(|| format!("the code has no `area` called `{name}`"))?);
            }
        }
        if on.is_empty() {
            return Err(match test {
                Test::Class(name) => format!("no `route` or `pair` is of the `class {name}`"),
                _ => "there is no such net".to_string(),
            });
        }
    }
    let by_net = tests.iter().any(|test| !matches!(test, Test::Area(_)));
    if let Some(range) = rule.clearance {
        let least = range.least.ok_or("a clearance without `min`")?;
        match place {
            Some(_) if by_net => return Err("a clearance is by net or by area, not by both".into()),
            Some(area) => areas[area].clearance = Some(least),
            None if by_net => {
                spacing.retain(|own| !on.contains(&own.0));
                spacing.extend(on.iter().map(|net| (*net, least)));
            }
            None => {
                spacing.clear();
                routing.plan.rules.clearance = least;
            }
        }
    }
    if let Some(range) = rule.width {
        let fit = |width: f64| {
            let width = range.wanted.unwrap_or(width);
            width.max(range.least.unwrap_or(0.0)).min(range.most.unwrap_or(f64::INFINITY))
        };
        let plan = &mut routing.plan;
        if let Some(area) = place {
            let area = &areas[area];
            let orders = plan.orders.iter().filter(|order| on.contains(&order.net));
            let near = orders.map(|order| pcb::Near {
                net: order.net,
                polygon: area.polygon.clone(),
                layers: area.layers.clone(),
                reach: REACH,
                width: fit(order.width),
            });
            // The first one counts.
            let near: Vec<pcb::Near> = near.collect();
            plan.near.splice(0..0, near);
        } else {
            plan.orders.iter_mut().filter(|order| on.contains(&order.net)).for_each(|order| order.width = fit(order.width));
            plan.near.iter_mut().filter(|near| on.contains(&near.net)).for_each(|near| near.width = fit(near.width));
            let pairs = plan.pairs.iter_mut().filter(|pair| pair.nets.iter().any(|net| on.contains(net)));
            pairs.for_each(|pair| pair.width = fit(pair.width));
        }
    }
    Ok(())
}

/// Whether a name is what a rule says, where `*` and `?` stand for others.
fn matches(pattern: &str, name: &str) -> bool {
    fn from(pattern: &[char], name: &[char]) -> bool {
        match pattern.split_first() {
            None => name.is_empty(),
            Some(('*', rest)) => (0..=name.len()).any(|skip| from(rest, &name[skip..])),
            Some((one, rest)) => name.split_first().is_some_and(|(first, more)| {
                (*one == '?' || one.to_lowercase().eq(first.to_lowercase())) && from(rest, more)
            }),
        }
    }
    from(&pattern.chars().collect::<Vec<_>>(), &name.chars().collect::<Vec<_>>())
}

fn read(text: &str) -> Result<Vec<Rule>, String> {
    let nodes = parse(text)?;
    let rules = nodes.into_iter().filter_map(|node| match node {
        Node::List(line, items) if items.first().is_some_and(|head| head.word() == "rule") => Some(rule(line, &items)),
        _ => None,
    });
    Ok(rules.collect())
}

fn rule(line: usize, items: &[Node]) -> Rule {
    let mut rule = Rule {
        name: items.get(1).map_or("", Node::word).to_string(),
        line,
        on: vec![Vec::new()],
        clearance: None,
        width: None,
        strange: None,
    };
    let mut strange: Vec<String> = Vec::new();
    let mut condition = Ok(vec![Vec::new()]);
    let mut asks = 0;
    for item in &items[2.min(items.len())..] {
        let Node::List(_, fields) = item else { continue };
        let second = fields.get(1).map_or("", Node::word);
        match fields.first().map_or("", Node::word) {
            "condition" => condition = tests(second),
            "layer" => strange.push(format!("it is for the layer {second} alone")),
            "severity" if second == "ignore" => strange.push("its severity is `ignore`".into()),
            "constraint" => {
                asks += 1;
                match (second, range(&fields[2..])) {
                    ("clearance", Ok(range)) => rule.clearance = Some(range),
                    ("track_width", Ok(range)) => rule.width = Some(range),
                    ("clearance" | "track_width", Err(why)) => strange.push(why),
                    _ => strange.push(format!("`{second}` is nothing it knows")),
                }
            }
            _ => {}
        }
    }
    match condition {
        Ok(on) => rule.on = on,
        Err(why) => {
            rule.on.clear();
            // One that is about something else is told of once.
            if rule.clearance.is_some() || rule.width.is_some() || asks == 0 {
                strange.push(why);
            }
        }
    }
    let narrow = strange.iter().any(|why| !why.starts_with('`'));
    if narrow || rule.clearance.is_none() && rule.width.is_none() {
        rule.on.clear();
    }
    rule.strange = (!strange.is_empty()).then(|| strange.join(", "));
    rule
}

fn range(fields: &[Node]) -> Result<Range, String> {
    let mut range = Range::default();
    for field in fields {
        let Node::List(_, field) = field else { continue };
        let said: Vec<&str> = field[1..].iter().map(Node::word).collect();
        let value = length(&said.concat()).ok_or_else(|| format!("`{}` is no length", said.join(" ")))?;
        match field[0].word() {
            "min" => range.least = Some(value),
            "opt" => range.wanted = Some(value),
            "max" => range.most = Some(value),
            _ => {}
        }
    }
    Ok(range)
}

fn length(text: &str) -> Option<f64> {
    let units = [("mm", 1.0), ("mil", 0.0254), ("um", 0.001), ("in", 25.4), ("\"", 25.4)];
    let (number, unit) = units.iter().find_map(|(unit, size)| Some((text.strip_suffix(unit)?, *size)))?;
    number.trim().parse::<f64>().ok().map(|number| number * unit).filter(|length| length.is_finite() && *length >= 0.0)
}

/// The tests of a condition: all of one of the lists have to be passed.
fn tests(condition: &str) -> Result<Vec<Vec<Test>>, String> {
    let mut all = Vec::new();
    for either in split(condition, "||") {
        let mut tests = Vec::new();
        let both = split(&either, "&&");
        // A rule is for two things in either order, so one that asks only
        // for the second is the same as for the first.
        let second = both.iter().all(|test| test.trim().starts_with("B."));
        for said in &both {
            let said = said.trim();
            let plain: String = said.split_whitespace().collect();
            let plain = if second { plain.replacen("B.", "A.", 1) } else { plain };
            // A plane keeps the distance by itself.
            if ["A.Type!='Zone'", "A.Type!='zone'"].contains(&plain.as_str()) {
                continue;
            }
            let quoted = said.split_once('\'').and_then(|(_, rest)| rest.split_once('\'')).map(|quoted| quoted.0.to_string());
            let head = plain.split('\'').next().unwrap_or_default();
            let tail = plain.rsplit('\'').next().unwrap_or_default();
            let one = plain.matches('\'').count() == 2;
            tests.push(match (head, tail, quoted) {
                ("A.NetClass==", "", Some(name)) if one => Test::Class(name),
                ("A.hasNetclass(" | "A.hasExactNetclass(", ")", Some(name)) if one => Test::Class(name),
                ("A.NetName==", "", Some(name)) if one => Test::Net(name),
                ("A.insideArea(" | "A.intersectsArea(", ")", Some(name)) if one => Test::Area(name),
                _ => return Err(format!("`{said}` is no test it knows")),
            });
        }
        all.push(tests);
    }
    Ok(all)
}

/// The pieces of a condition between `by`, but for what is in quotes.
fn split(text: &str, by: &str) -> Vec<String> {
    let mut pieces = vec![String::new()];
    let (mut quoted, mut rest) = (false, text);
    while let Some(one) = rest.chars().next() {
        if !quoted && rest.starts_with(by) {
            pieces.push(String::new());
            rest = &rest[by.len()..];
            continue;
        }
        quoted ^= one == '\'';
        pieces.last_mut().expect("there is always one").push(one);
        rest = &rest[one.len_utf8()..];
    }
    pieces
}

/// The lists of a file. A `#` begins a comment, as in KiCad.
fn parse(text: &str) -> Result<Vec<Node>, String> {
    let mut open: Vec<(usize, Vec<Node>)> = vec![(0, Vec::new())];
    let mut line = 1;
    let mut rest = text.chars().peekable();
    while let Some(one) = rest.next() {
        match one {
            '\n' => line += 1,
            '#' => while rest.next_if(|next| *next != '\n').is_some() {},
            '(' if open.len() > 500 => return Err(format!("line {line} has too many lists within lists")),
            '(' => open.push((line, Vec::new())),
            ')' => {
                let (at, items) = open.pop().filter(|_| !open.is_empty()).ok_or(format!("line {line} has a `)` too many"))?;
                open.last_mut().expect("the file itself").1.push(Node::List(at, items));
            }
            '"' => {
                let (begin, mut word) = (line, String::new());
                loop {
                    match rest.next() {
                        Some('"') => break,
                        Some('\\') => word.extend(rest.next()),
                        Some(next) => {
                            line += usize::from(next == '\n');
                            word.push(next);
                        }
                        None => return Err(format!("the text that begins in line {begin} has no end")),
                    }
                }
                open.last_mut().expect("the file itself").1.push(Node::Word(word));
            }
            one if one.is_whitespace() => {}
            one => {
                let mut word = String::from(one);
                while let Some(next) = rest.next_if(|next| !next.is_whitespace() && !"()\"".contains(*next)) {
                    word.push(next);
                }
                open.last_mut().expect("the file itself").1.push(Node::Word(word));
            }
        }
    }
    match open.len() {
        1 => Ok(open.remove(0).1),
        _ => Err(format!("the `(` in line {} is not closed", open.last().map_or(0, |open| open.0))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read_one(text: &str) -> Rule {
        read(text).unwrap().remove(0)
    }

    #[test]
    fn a_condition_is_what_a_rule_is_for() {
        let class = |name: &str| Test::Class(name.into());
        assert_eq!(tests("A.NetClass == 'High V'").unwrap(), [[class("High V")]]);
        assert_eq!(tests("B.hasNetclass('HV')").unwrap(), [[class("HV")]]);
        let either = tests("A.NetName=='a || b' || A.NetClass == 'HV' && A.intersectsArea('in')").unwrap();
        assert_eq!(either, [vec![Test::Net("a || b".into())], vec![class("HV"), Test::Area("in".into())]]);
        assert_eq!(tests("A.Type != 'Zone' && A.insideArea('in')").unwrap(), [[Test::Area("in".into())]]);
        for strange in ["A.NetClass == 'HV' && B.NetClass == 'LV'", "A.NetClass != 'HV'", "A.Pad_Type == 'SMD'", "(A.NetClass == 'HV')", "A.enclosedByArea('in')"] {
            assert!(tests(strange).is_err(), "{strange}");
        }
    }

    #[test]
    fn a_rule_has_lengths_in_its_units() {
        let rule = read_one("(version 1)\n# (rule no)\n(rule \"HV\" (constraint clearance (min 20mil)) (constraint track_width (min 0.3mm) (opt 0.5mm)))");
        assert_eq!((rule.line, rule.strange.clone()), (3, None));
        assert!((rule.clearance.unwrap().least.unwrap() - 0.508).abs() < 1e-9);
        assert_eq!(rule.width.unwrap(), Range { least: Some(0.3), wanted: Some(0.5), most: None });
        assert_eq!(rule.on, [[]]);
    }

    /// What the router does not understand it does not do in part, for the
    /// wrong things.
    #[test]
    fn a_rule_for_something_else_does_nothing() {
        let strange = |text: &str| {
            let rule = read_one(text);
            assert!(rule.on.is_empty(), "{text}");
            rule.strange.unwrap()
        };
        assert!(strange("(rule a (layer outer) (constraint clearance (min 1mm)))").contains("the layer outer"));
        assert!(strange("(rule a (constraint hole_size (min 1mm)))").contains("`hole_size`"));
        assert!(strange("(rule a (condition \"A.Foo == 'x'\") (constraint clearance (min 1mm)))").contains("A.Foo"));
        assert!(strange("(rule a (constraint clearance (min 1)))").contains("no length"));
        // But the half of one that it does.
        let both = read_one("(rule a (constraint clearance (min 1mm)) (constraint hole_size (min 1mm)))");
        assert!(both.on.len() == 1 && both.strange.is_some());
        assert!(read("(rule a").unwrap_err().contains("not closed"));
        assert!(read("(rule a))").unwrap_err().contains("too many"));
    }

    #[test]
    fn a_star_stands_for_anything() {
        assert!(matches("USB_*", "usb_dp") && matches("*", "") && matches("a?c", "abc"));
        assert!(!matches("USB_*", "SDA") && !matches("a?c", "ac"));
    }
}
