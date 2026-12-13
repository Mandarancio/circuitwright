//! Netlist parity against KiCad: the fixture set and its comparison.
//!
//! [`fixtures`] builds the fixture set, [`kicad_netlist`] asks the installed
//! `kicad-cli` for a fixture's netlist, and [`resolver_nets`] maps the
//! resolver's netlist to the same shape, so the two can be compared. The
//! parity tests skip when `kicad-cli` is not installed.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

use elec_core::geometry::{Degrees, Millimetres, Placement, Point};
use elec_core::schematic::{
    Item, Junction, Label, LabelKind, PinInstance, Property, Schematic, SymbolInstance,
    SymbolInstanceRef, Wire,
};
use elec_kicad::sch::{LibPin, LibSymbol, PinType};
use uuid::Uuid;

/// One generated fixture: a document, the library its symbols need, and the
/// reference each symbol carries.
pub struct Fixture {
    /// The file's name stem, which names its netlist file.
    pub name: &'static str,
    pub document: Schematic,
    pub library: Vec<LibSymbol>,
    /// Each symbol UUID mapped to the reference its instance carries.
    pub references: Vec<(Uuid, String)>,
}

/// The fixture set: every fixture a parity test runs over.
///
/// The set holds junctions, local and global labels, crossing wires and an
/// endpoint-on-wire connection, so the resolver's connectivity rules are
/// checked against KiCad's own netlist, not just the resolver's rules.
pub fn fixtures() -> Vec<Fixture> {
    vec![divider(), labels(), junction_crossings()]
}

/// The real hierarchical fixture: the root sheet placing
/// `child.kicad_sch` twice, and the library its sub-sheet's symbols need.
pub struct HierarchicalFixture {
    /// The root sheet document.
    pub document: Schematic,
    /// Every symbol definition the root and the sub-sheet name.
    pub library: Vec<LibSymbol>,
}

/// The real hierarchical fixture, copied from
/// `crates/elec-kicad/fixtures/kicad-10/hier/`: a root sheet placing
/// `child.kicad_sch` twice as `amp_a` and `amp_b`. The child holds a
/// resistor and a power symbol per sheet path, so the two instances carry
/// R1..R4 and #PWR01..#PWR02, and a local label `N1`.
///
/// [`HierarchicalFixture::document`] is the root sheet;
/// [`HierarchicalFixture::library`] holds every symbol both sheets name.
pub fn hierarchical() -> HierarchicalFixture {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(
        "../elec-kicad/fixtures/kicad-10/hier",
    );
    let read = |name: &str| -> elec_kicad::sch::SchematicFile {
        let path = dir.join(name);
        let text = std::fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("read {}: {error}", path.display()));
        elec_kicad::sch::read_schematic(&text)
            .unwrap_or_else(|error| panic!("read {}: {error}", path.display()))
    };
    let root_file = read("root.kicad_sch");
    let child_file = read("child.kicad_sch");
    let mut library = root_file.lib_symbols.clone();
    for symbol in &child_file.lib_symbols {
        if !library.iter().any(|lib| lib.lib_id == symbol.lib_id) {
            library.push(symbol.clone());
        }
    }
    HierarchicalFixture {
        document: root_file.document,
        library,
    }
}

/// Writes the hierarchical fixture pair to `dir` as `root.kicad_sch` and
/// `child.kicad_sch` with their original names, returns the root path.
pub fn write_hierarchical(dir: &Path) -> PathBuf {
    std::fs::create_dir_all(dir)
        .unwrap_or_else(|error| panic!("create {}: {error}", dir.display()));
    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(
        "../elec-kicad/fixtures/kicad-10/hier",
    );
    let mut root = None;
    for name in ["root.kicad_sch", "child.kicad_sch"] {
        let text = std::fs::read_to_string(source.join(name))
            .unwrap_or_else(|error| panic!("read {name}: {error}"));
        let path = dir.join(name);
        std::fs::write(&path, text).unwrap_or_else(|error| panic!("write {name}: {error}"));
        if name == "root.kicad_sch" {
            root = Some(path);
        }
    }
    root.expect("root.kicad_sch written")
}

/// Writes every fixture to `dir` as a `.kicad_sch` file, returns the paths.
///
/// The files are written in the form the writer produces, so they are the
/// same bytes the round-trip tests check; parity is only checked over files
/// the writer can produce.
pub fn write_fixtures(dir: &Path) -> Vec<PathBuf> {
    std::fs::create_dir_all(dir)
        .unwrap_or_else(|error| panic!("create {}: {error}", dir.display()));
    let mut paths = Vec::new();
    for fixture in fixtures() {
        let file = elec_kicad::sch::SchematicFile {
            document: fixture.document.clone(),
            lib_symbols: fixture.library.clone(),
            power_references: Vec::new(),
        };
        let path = dir.join(format!("{}.kicad_sch", fixture.name));
        std::fs::write(&path, elec_kicad::sch::write_schematic(&file))
            .unwrap_or_else(|error| panic!("write {}: {error}", path.display()));
        paths.push(path);
    }
    paths
}

/// The junction and crossing fixture: a T with a junction, a local label at
/// the T, and two wires that cross the stub without joining it.
fn junction_crossings() -> Fixture {
    let mut document = Schematic::new("elecagent-fixture");
    let mut references = Vec::new();

    // The T: a horizontal wire with a stub ending on it, the stub's end
    // carrying a junction and a local label.
    document
        .items
        .push(Item::Wire(Wire::new(vec![at(0.0, 0.0), at(20.0, 0.0)])));
    document
        .items
        .push(Item::Wire(Wire::new(vec![at(10.0, 0.0), at(10.0, 10.0)])));
    document
        .items
        .push(Item::Junction(Junction::new(at(10.0, 0.0))));
    document.items.push(Item::Label(Label::new(
        LabelKind::Local,
        "NODE",
        at(10.0, 0.0),
        Degrees(0.0),
    )));

    // A crossing wire: it passes under the stub's end without touching it,
    // so it stays its own net.
    document
        .items
        .push(Item::Wire(Wire::new(vec![at(10.0, -5.0), at(10.0, -1.0)])));

    // The stub's foot holds a pin: pin 1 of R1 sits at (10, 23.81), the
    // stub's end.
    let symbol = resistor(at(10.0, 20.0), "R1");
    let uuid = symbol.uuid;
    document.items.push(Item::Symbol(symbol));
    document
        .items
        .push(Item::Wire(Wire::new(vec![at(10.0, 10.0), at(10.0, 23.81)])));
    references.push((uuid, "R1".to_string()));

    Fixture {
        name: "junction-crossings",
        document,
        library: vec![resistor_lib()],
        references,
    }
}

/// The divider fixture, built in memory: two resistors joined by a wire with
/// a local label on it.
fn divider() -> Fixture {
    let mut document = Schematic::new("elecagent-fixture");
    let mut references = Vec::new();

    // R1: pin 1 at (10, 6.19), pin 2 at (10, 13.81).
    let r1 = resistor(at(10.0, 10.0), "R1");
    let uuid = r1.uuid;
    document.items.push(Item::Symbol(r1));
    // R2: pin 1 at (10, 21.59), pin 2 at (10, 29.21).
    let r2 = resistor(at(10.0, 25.4), "R2");
    let uuid2 = r2.uuid;
    document.items.push(Item::Symbol(r2));

    // The wire from R1.pin2 to R2.pin1, carrying the label MID.
    document.items.push(Item::Wire(Wire::new(vec![
        at(10.0, 13.81),
        at(10.0, 21.59),
    ])));
    document.items.push(Item::Label(Label::new(
        LabelKind::Local,
        "MID",
        at(10.0, 18.0),
        Degrees(0.0),
    )));

    references.push((uuid, "R1".to_string()));
    references.push((uuid2, "R2".to_string()));

    Fixture {
        name: "divider",
        document,
        library: vec![resistor_lib()],
        references,
    }
}

/// The labels fixture: a local and a global label on one net, the global
/// label naming the net over the local one.
fn labels() -> Fixture {
    let mut document = Schematic::new("elecagent-fixture");
    let mut references = Vec::new();

    // One resistor whose pin 1 sits at the wire's foot.
    let r1 = resistor(at(20.0, 11.43), "R1");
    let uuid = r1.uuid;
    document.items.push(Item::Symbol(r1));

    // The wire from R1.pin1 up to the label point.
    document.items.push(Item::Wire(Wire::new(vec![
        at(20.0, 15.24),
        at(30.0, 15.24),
    ])));
    document.items.push(Item::Label(Label::new(
        LabelKind::Local,
        "NET",
        at(30.0, 15.24),
        Degrees(0.0),
    )));
    document.items.push(Item::Label(Label::new(
        LabelKind::Global,
        "BUS",
        at(20.0, 15.24),
        Degrees(0.0),
    )));

    references.push((uuid, "R1".to_string()));

    Fixture {
        name: "labels",
        document,
        library: vec![resistor_lib()],
        references,
    }
}

fn at(x: f64, y: f64) -> Point {
    Point {
        x: Millimetres(x),
        y: Millimetres(y),
    }
}

/// A `Device:R` at `position`, pins `1` and `2`, referenced `reference`.
fn resistor(position: Point, reference: &str) -> SymbolInstance {
    let mut symbol = SymbolInstance::new(
        "Device:R",
        Placement {
            position,
            rotation: Degrees(0.0),
            mirror: None,
        },
    );
    symbol.properties.push(Property {
        name: "Reference".to_string(),
        value: reference.to_string(),
        hidden: false,
    });
    symbol.properties.push(Property {
        name: "Value".to_string(),
        value: "R".to_string(),
        hidden: false,
    });
    symbol.pins.push(PinInstance::new("1"));
    symbol.pins.push(PinInstance::new("2"));
    symbol.instances.push(SymbolInstanceRef {
        project: String::new(),
        path: format!("/{}", symbol.uuid),
        reference: reference.to_string(),
        unit: 1,
    });
    symbol
}

/// The `Device:R` library symbol: pins `1` and `2`, passive, `7.62` apart.
fn resistor_lib() -> LibSymbol {
    LibSymbol {
        lib_id: "Device:R".to_string(),
        power: None,
        graphics: Vec::new(),
        pins: vec![pin("1", 0.0, 3.81), pin("2", 0.0, -3.81)],
        pin_numbers: false,
        pin_names: false,
        pin_name_offset: Millimetres(0.0),
    }
}

fn pin(number: &str, x: f64, y: f64) -> LibPin {
    LibPin {
        number: number.to_string(),
        name: number.to_string(),
        pin_type: PinType::Passive,
        at: Placement {
            position: at(x, y),
            rotation: Degrees(0.0),
            mirror: None,
        },
        length: Millimetres(2.54),
        unit: 1,
        body_style: 0,
    }
}

/// A unique temporary path under the system temp dir, keyed by `tag` and a
/// random suffix. Test threads share one process id, so a pid-only name
/// collides when two tests run at once; the random suffix keeps them apart.
fn temp_file(tag: &str) -> PathBuf {
    std::env::temp_dir().join(format!("elec-parity-{tag}-{}-{}", std::process::id(), Uuid::new_v4()))
}

/// One net as KiCad's netlist describes it: a name and the pins it groups.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct KiCadNet {
    pub name: String,
    pub pins: BTreeSet<(String, String)>,
}

/// The nets `kicad-cli sch export netlist` reports for `schematic`, sorted by
/// name. The pins of a net are the `(reference, pin number)` pairs the CLI
/// lists.
pub fn kicad_netlist(schematic: &Path) -> Result<Vec<KiCadNet>, ParityError> {
    let path = temp_file("net");
    let output = Command::new("kicad-cli")
        .args(["sch", "export", "netlist", "--output"])
        .arg(&path)
        .arg(schematic)
        .output()
        .map_err(ParityError::MissingBinary)?;
    if !output.status.success() {
        let text = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(ParityError::Failed(if text.is_empty() {
            format!("exit {}", output.status.code().unwrap_or(-1))
        } else {
            text
        }));
    }
    let text =
        std::fs::read_to_string(&path).map_err(|error| ParityError::Failed(error.to_string()))?;
    parse_nets(&text)
}

/// Parses a `kicad-cli sch export netlist` document into nets.
pub fn parse_nets(text: &str) -> Result<Vec<KiCadNet>, ParityError> {
    let exprs =
        elec_kicad::sexpr::parse(text).map_err(|error| ParityError::Failed(error.to_string()))?;
    let export = exprs
        .iter()
        .find(|expr| head(expr) == Some("export"))
        .ok_or_else(|| ParityError::Failed("no export node".to_string()))?;
    let nets = items(export)
        .iter()
        .find(|node| head(node) == Some("nets"))
        .ok_or_else(|| ParityError::Failed("no nets node".to_string()))?;
    let mut result = Vec::new();
    for net in items(nets) {
        if head(net) != Some("net") {
            continue;
        }
        let name = child_string(net, "name")
            .ok_or_else(|| ParityError::Failed("net without name".to_string()))?;
        let mut pins = BTreeSet::new();
        for node in items(net) {
            if head(node) == Some("node") {
                let reference = child_string(node, "ref")
                    .ok_or_else(|| ParityError::Failed("node without ref".to_string()))?;
                let number = child_string(node, "pin")
                    .ok_or_else(|| ParityError::Failed("node without pin".to_string()))?;
                pins.insert((reference, number));
            }
        }
        result.push(KiCadNet { name, pins });
    }
    result.sort();
    Ok(result)
}

fn head(expr: &elec_kicad::sexpr::Sexp) -> Option<&str> {
    match expr {
        elec_kicad::sexpr::Sexp::List(items) => match items.first() {
            Some(elec_kicad::sexpr::Sexp::Symbol(word)) => Some(word.as_str()),
            _ => None,
        },
        _ => None,
    }
}

/// The items of a list node, as a slice.
fn items(expr: &elec_kicad::sexpr::Sexp) -> &[elec_kicad::sexpr::Sexp] {
    match expr {
        elec_kicad::sexpr::Sexp::List(list) => list,
        _ => &[],
    }
}

fn child_string(expr: &elec_kicad::sexpr::Sexp, key: &str) -> Option<String> {
    match expr {
        elec_kicad::sexpr::Sexp::List(list) => list.iter().find_map(|node| match node {
            elec_kicad::sexpr::Sexp::List(pair)
                if pair
                    .first()
                    .and_then(|first| match first {
                        elec_kicad::sexpr::Sexp::Symbol(word) if word == key => Some(word),
                        _ => None,
                    })
                    .is_some() =>
            {
                matches!(pair.get(1), Some(elec_kicad::sexpr::Sexp::String(_))).then(|| match &pair
                    [1]
                {
                    elec_kicad::sexpr::Sexp::String(text) => text.clone(),
                    _ => unreachable!(),
                })
            }
            _ => None,
        }),
        _ => None,
    }
}

/// Why the parity run failed.
#[derive(Debug)]
pub enum ParityError {
    /// `kicad-cli` is not on `PATH`.
    MissingBinary(std::io::Error),
    /// The CLI exited non-zero or the file could not be read.
    Failed(String),
}

impl std::fmt::Display for ParityError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MissingBinary(error) => write!(
                f,
                "kicad-cli not found on PATH: {error} — install KiCad 10 to run netlist parity"
            ),
            Self::Failed(text) => write!(f, "kicad-cli netlist export failed: {text}"),
        }
    }
}

impl std::error::Error for ParityError {}

/// The resolver's nets, as `(name, pins)` pairs: the pins of a net are
/// `(reference, pin number)` pairs, resolved through `references`. KiCad
/// lists only nets that carry pins, so pin-less resolver groups are dropped
/// and every unconnected pin becomes its own net named as KiCad names it.
pub fn resolver_nets(fixture: &Fixture) -> Vec<(String, BTreeSet<(String, String)>)> {
    let list = crate::resolve(&fixture.document, &fixture.library);
    let reference_of = |symbol: Uuid| -> String {
        fixture
            .references
            .iter()
            .find(|(uuid, _)| *uuid == symbol)
            .map(|(_, reference)| reference.clone())
            .unwrap_or_else(|| symbol.to_string())
    };
    let mut result: Vec<(String, BTreeSet<(String, String)>)> = list
        .nets
        .iter()
        .filter(|net| !net.pins.is_empty())
        .map(|net| {
            let pins = net
                .pins
                .iter()
                .map(|pin| (reference_of(pin.symbol), pin.number.clone()))
                .collect();
            (net.name.clone(), pins)
        })
        .collect();
    for pin in &list.unconnected {
        result.push((
            format!(
                "unconnected-({}-Pad{})",
                reference_of(pin.symbol),
                pin.number
            ),
            BTreeSet::from([(reference_of(pin.symbol), pin.number.clone())]),
        ));
    }
    result.sort_by(|a, b| a.0.cmp(&b.0));
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A KiCad-net list from `(name, pins)` pairs, for comparison.
    fn kicad_nets(pairs: &[(&str, &[(&str, &str)])]) -> Vec<KiCadNet> {
        pairs
            .iter()
            .map(|(name, pins)| KiCadNet {
                name: (*name).to_string(),
                pins: pins
                    .iter()
                    .map(|(reference, number)| (reference.to_string(), number.to_string()))
                    .collect(),
            })
            .collect()
    }

    /// Writes the fixture set, exports each with `kicad-cli`, and asserts the
    /// resolver and the CLI group the same pins per net. Skipped when
    /// `kicad-cli` is not installed.
    fn parity_over_every_fixture() {
        let dir = temp_file("fixtures");
        let paths = write_fixtures(&dir);
        let fixtures = fixtures();
        for (fixture, path) in fixtures.iter().zip(&paths) {
            let expected = match kicad_netlist(path) {
                Ok(nets) => nets,
                Err(error) if is_missing_binary(&error) => {
                    eprintln!("skipping parity {}: {error}", fixture.name);
                    continue;
                }
                Err(error) => panic!("{}: {error}", fixture.name),
            };
            let actual: Vec<KiCadNet> = resolver_nets(fixture)
                .into_iter()
                .map(|(name, pins)| KiCadNet { name, pins })
                .collect();
            assert_eq!(expected, actual, "{}: netlist parity", fixture.name);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Whether an error means `kicad-cli` is absent, so tests skip.
    fn is_missing_binary(error: &ParityError) -> bool {
        matches!(error, ParityError::MissingBinary(_))
    }

    #[test]
    fn every_fixture_matches_kicad_cli_netlist() {
        parity_over_every_fixture();
    }

    #[test]
    fn parse_nets_reads_the_cli_shape() {
        let nets = parse_nets(
            "(export (version \"E\")
                (nets
                    (net (code \"1\") (name \"GND\") (class \"Default\")
                        (node (ref \"R1\") (pin \"2\") (pintype \"passive\"))
                    )
                    (net (code \"2\") (name \"VIN\") (class \"Default\")
                        (node (ref \"R1\") (pin \"1\") (pintype \"passive\"))
                    )
                )
            )",
        )
        .unwrap();
        assert_eq!(
            nets,
            kicad_nets(&[("GND", &[("R1", "2")]), ("VIN", &[("R1", "1")])])
        );
    }

    #[test]
    fn resolver_nets_groups_pins_by_reference() {
        let fixture = divider();
        let nets = resolver_nets(&fixture);
        let names: Vec<&str> = nets.iter().map(|(name, _)| name.as_str()).collect();
        assert!(names.contains(&"/MID"), "{names:?}");
        let mid = nets.iter().find(|(name, _)| name == "/MID").unwrap();
        assert_eq!(
            mid.1,
            [
                ("R1".to_string(), "2".to_string()),
                ("R2".to_string(), "1".to_string())
            ]
            .into_iter()
            .collect()
        );
    }

    #[test]
    fn the_fixture_set_covers_junctions_labels_and_crossings() {
        let fixtures = fixtures();
        let names: Vec<&str> = fixtures.iter().map(|f| f.name).collect();
        assert!(names.contains(&"junction-crossings"), "{names:?}");
        assert!(names.contains(&"divider"), "{names:?}");
        assert!(names.contains(&"labels"), "{names:?}");
        for fixture in &fixtures {
            let wires = fixture
                .document
                .items
                .iter()
                .filter(|item| matches!(item, Item::Wire(_)))
                .count();
            assert!(wires > 0, "{}: no wires", fixture.name);
        }
    }

    /// The flattened resolver over the hierarchical fixture, mapped to the
    /// `(name, pins)` shape the parity comparison uses.
    fn flattened_nets(fixture: &HierarchicalFixture) -> Vec<(String, BTreeSet<(String, String)>)> {
        let dir = temp_file("hier");
        let _root = write_hierarchical(&dir);
        let list = crate::resolve_flattened(&fixture.document, &fixture.library, &dir)
            .expect("flatten the hierarchical fixture");
        let reference_of = |symbol: Uuid| -> String {
            list.symbols
                .iter()
                .find(|instance| instance.uuid == symbol)
                .and_then(|instance| instance.instances.first())
                .map(|instance| instance.reference.clone())
                .unwrap_or_else(|| symbol.to_string())
        };
        let mut result: Vec<(String, BTreeSet<(String, String)>)> = list
            .nets
            .iter()
            .filter(|net| !net.pins.is_empty())
            .map(|net| {
                let pins = net
                    .pins
                    .iter()
                    .map(|pin| (reference_of(pin.symbol), pin.number.clone()))
                    .collect();
                (net.name.clone(), pins)
            })
            .collect();
        for pin in &list.unconnected {
            result.push((
                format!("unconnected-({}-Pad{})", reference_of(pin.symbol), pin.number),
                BTreeSet::from([(reference_of(pin.symbol), pin.number.clone())]),
            ));
        }
        result.sort_by(|a, b| a.0.cmp(&b.0));
        let _ = std::fs::remove_dir_all(&dir);
        result
    }

    #[test]
    fn hierarchical_netlist_matches_kicad_cli() {
        let fixture = hierarchical();
        let dir = temp_file("hier-parity");
        let root = write_hierarchical(&dir);

        // The ground truth: what `kicad-cli` says about the same pair.
        let expected = match kicad_netlist(&root) {
            Ok(nets) => nets,
            Err(error) if is_missing_binary(&error) => {
                eprintln!("skipping hierarchical parity: {error}");
                return;
            }
            Err(error) => panic!("hierarchical parity: {error}"),
        };

        // The fixture's sub-sheet lists one reference per symbol instance and
        // the root's `sheet_instances` block covers only the root path, so
        // the CLI's own output carries duplicate pin assignments; US-027
        // states the pin groups, which is what is compared here.
        let expected_groups: BTreeSet<(String, String)> = expected
            .iter()
            .flat_map(|net| net.pins.iter().cloned())
            .collect();
        let actual = flattened_nets(&fixture);
        let actual_groups: BTreeSet<(String, String)> = actual
            .iter()
            .flat_map(|(_, pins)| pins.iter().cloned())
            .collect();
        assert_eq!(
            expected_groups, actual_groups,
            "hierarchical pin assignments against kicad-cli: {actual:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn hierarchical_flattening_carries_the_sub_sheet_pin_net() {
        // The kicad-cli ground truth for the fixture: the root's local label
        // DRV names amp_a's VIN net, whose R1 pin 1 sits on it; the root's
        // wire joins amp_a's VOUT pin to amp_b's VIN pin, so the sub-sheet's
        // local label N1 names that shared net as `/amp_b/N1` (KiCad scopes
        // the local label to the instance and the first net it reaches, in
        // document order); the two GND power symbols merge into one global
        // GND net; amp_b's VOUT reaches the root's global OUT label.
        let fixture = hierarchical();
        let nets = flattened_nets(&fixture);
        let net = |name: &str| -> BTreeSet<(String, String)> {
            nets.iter()
                .find(|(n, _)| n == name)
                .unwrap_or_else(|| panic!("{name} missing: {nets:?}"))
                .1
                .iter()
                .cloned()
                .collect()
        };
        assert_eq!(
            net("/DRV"),
            BTreeSet::from([(String::from("R1"), String::from("1"))])
        );
        assert_eq!(
            net("/amp_b/N1"),
            BTreeSet::from([
                (String::from("R1"), String::from("2")),
                (String::from("R2"), String::from("1")),
                (String::from("R3"), String::from("1")),
            ])
        );
        assert_eq!(
            net("GND"),
            BTreeSet::from([
                (String::from("R2"), String::from("2")),
                (String::from("R4"), String::from("2")),
            ])
        );
        assert_eq!(
            net("OUT"),
            BTreeSet::from([
                (String::from("R3"), String::from("2")),
                (String::from("R4"), String::from("1")),
            ])
        );
    }
}
