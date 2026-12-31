//! Test evaluation: the `test` blocks a `.ecl` document declares, checked
//! against the design and, when an op point is available, against the
//! simulation result.
//!
//! A `voltage` check compares a net, and a `current` check a part, with the
//! simulation; a `value` check is a static constraint on a part's `Value`
//! property. `run` needs no simulator: without an op point
//! the simulation-based tests report as not run. A test in which time passes
//! is `cw_build::bench`'s; it judges by the same [`verdict`].

use cw_core::oppoint::OpPoint;
use cw_core::schematic::{Schematic, SymbolInstance};
use cw_lang::Span;
use cw_lang::ast::{Check, Comparison, Document, Item, TestBlock, TestKind, Tolerance};

use crate::lower::Lowered;

/// How far off a simulated value may be where the code does not say: no
/// simulation gives a value to the last digit.
const SIMULATED: Tolerance = Tolerance::Relative(0.01);

/// One test's verdict.
#[derive(Debug, Clone, PartialEq)]
pub enum TestResult {
    /// The check passed, with the value that was observed: not a number
    /// where there is none, as for what a console said.
    Pass(f64),
    /// The check failed: what was asked for, in words, and the value.
    Fail { wanted: String, got: f64 },
    /// The check could not run: the target is missing, or a simulation
    /// result is needed and none was provided.
    Skipped(String),
}

/// A named check and its verdict.
#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    pub name: String,
    pub result: TestResult,
    /// What it is measured in, as `V`; empty for a number, and for a `value`,
    /// which is in what the part has.
    pub unit: &'static str,
    /// What else there is to know: how sure it is, or when it went wrong.
    pub note: Option<String>,
}

/// What a part's `power` or `temperature` is, with a note on it, or why that
/// is not known.
pub type Heat<'a> = &'a dyn Fn(TestKind, &str) -> Result<(f64, Option<String>), String>;

/// Evaluate every check of `lowered`'s tests.
///
/// `op` is the op point from an `op` simulation run, when one happened:
/// `voltage` and `current` checks need it; `value` checks do not.
pub fn run(lowered: &Lowered, op: Option<&OpPoint>) -> Vec<Outcome> {
    let heat = |_: TestKind, _: &str| Err("heat is not known here".to_string());
    lowered.tests.iter().flat_map(|test| at_rest(lowered, op, &heat, test)).collect()
}

/// The checks of one test, at the operating point.
pub fn at_rest(lowered: &Lowered, op: Option<&OpPoint>, heat: Heat, test: &TestBlock) -> Vec<Outcome> {
    if test.is_timed() {
        return not_run(test, "it needs a simulation over time");
    }
    let one = |check: &Check| {
        let found = match check.kind {
            TestKind::Power | TestKind::Temperature => {
                let name = lowered.names.get(&check.target).unwrap_or(&check.target);
                heat(check.kind, name)
            }
            _ => observed(lowered, op, check).map(|got| (got, None)),
        };
        outcome(test, check, found)
    };
    test.checks().map(one).collect()
}

/// The outcome of a check that found a value, or why it did not.
pub fn outcome(test: &TestBlock, check: &Check, found: Result<(f64, Option<String>), String>) -> Outcome {
    let name = name(test, check);
    let unit = check.kind.unit();
    match found {
        Ok((got, note)) => Outcome { name, result: verdict(got, check), unit, note },
        Err(reason) => Outcome { name, result: TestResult::Skipped(reason), unit, note: None },
    }
}

/// That none of a test's checks could run.
pub fn not_run(test: &TestBlock, reason: &str) -> Vec<Outcome> {
    test.checks().map(|check| outcome(test, check, Err(reason.to_string()))).collect()
}

/// What the outcome of a check goes by. One check needs no name beside the
/// test's.
fn name(test: &TestBlock, check: &Check) -> String {
    match test.checks().count() {
        1 => test.name.clone(),
        _ => format!("{}: {} {}", test.name, check.kind.word(), check.target),
    }
}

/// Where the check is written whose outcome is number `index` and goes by
/// `called`. The code may have changed since the tests ran, so this looks in
/// the code as it is: `None` when no check goes by that name now.
pub fn place(document: &Document, index: usize, called: &str) -> Option<Span> {
    let tests = document.items.iter().filter_map(|item| match item {
        Item::Test(test) => Some(test),
        _ => None,
    });
    let checks = tests.flat_map(|test| test.checks().map(move |check| (test, check)));
    let alike = checks.enumerate().filter(|(_, (test, check))| name(test, check) == called);
    alike.min_by_key(|(at, _)| at.abs_diff(index)).map(|(_, (_, check))| check.span)
}

/// The value a check is about, or why there is none.
fn observed(lowered: &Lowered, op: Option<&OpPoint>, check: &Check) -> Result<f64, String> {
    let target = &check.target;
    let name = lowered.names.get(target).unwrap_or(target);
    if check.kind == TestKind::Value {
        let value = part_value(&lowered.schematic, name);
        return value.ok_or_else(|| format!("part `{target}` has no value"));
    }
    let op = op.ok_or("no simulation result")?;
    let found = match check.kind {
        TestKind::Node => {
            op.voltages.get(&format!("v({name})")).or_else(|| op.voltages.get(name))
        }
        _ => op.currents.get(name),
    };
    found.copied().ok_or_else(|| format!("no {} of `{target}` in the simulation", check.kind.word()))
}

/// Whether a value is what a check asks for.
pub fn verdict(got: f64, check: &Check) -> TestResult {
    let expected = check.expected.scaled();
    let tolerance = match check.kind {
        TestKind::Value | TestKind::Count => check.tolerance,
        _ => Some(check.tolerance.unwrap_or(SIMULATED)),
    };
    let off = match tolerance {
        Some(Tolerance::Relative(part)) => part * expected.abs(),
        Some(Tolerance::Absolute(off)) => off,
        None => 0.0,
    };
    // Beyond that, what the arithmetic itself is off by.
    let off = off + 1e-9 * expected.abs() + 1e-12;
    let text = &check.expected.text;
    let (right, wanted) = match (check.comparison, tolerance) {
        (Comparison::Below, _) => (got < expected, format!("below {text}")),
        (Comparison::Above, _) => (got > expected, format!("above {text}")),
        (Comparison::Equal, tolerance) => {
            let wanted = match tolerance {
                Some(Tolerance::Relative(part)) => {
                    format!("{text} ±{}%", (part * 1e5).round() / 1e3)
                }
                Some(Tolerance::Absolute(off)) => format!("{text} ±{off}"),
                None => text.clone(),
            };
            ((got - expected).abs() <= off, wanted)
        }
    };
    match right {
        true => TestResult::Pass(got),
        false => TestResult::Fail { wanted, got },
    }
}

/// Find a part by its `Reference` property.
fn part<'a>(schematic: &'a Schematic, reference: &str) -> Option<&'a SymbolInstance> {
    schematic
        .items
        .iter()
        .filter_map(|item| match item {
            cw_core::schematic::Item::Symbol(s) => Some(s),
            _ => None,
        })
        .find(|s| {
            s.properties
                .iter()
                .any(|p| p.name == "Reference" && p.value == reference)
        })
}

/// A part's `Value` property, parsed to its base magnitude.
fn part_value(schematic: &Schematic, reference: &str) -> Option<f64> {
    part(schematic, reference)?.properties.iter().find_map(|p| {
        (p.name == "Value")
            .then(|| cw_lang::units::parse_value(&p.value, cw_lang::span::Span::new(0, 0)))?
            .map(|v| v.scaled())
    })
}

/// Did every outcome pass? Skipped tests do not fail the run, but a
/// document whose tests never ran is not verified either.
pub fn all_passed(outcomes: &[Outcome]) -> bool {
    !outcomes.is_empty() && outcomes.iter().all(|o| matches!(o.result, TestResult::Pass(_)))
}

#[cfg(test)]
mod unit {
    use super::*;
    use cw_lang::ast;

    fn lowered_with_test(src: &str) -> Lowered {
        let (doc, diags, _lm) = cw_lang::parse(src);
        assert!(diags.is_empty(), "{diags:?}");
        crate::lower::lower(&doc).expect("lower")
    }

    #[test]
    fn value_test_passes() {
        let l = lowered_with_test("R1 = res \"10k\"\ntest \"R1 value\" { value R1 = 10k }\n");
        let out = run(&l, None);
        assert_eq!(out.len(), 1);
        assert!(matches!(out[0].result, TestResult::Pass(v) if (v - 1e4).abs() < 1e-6));
    }

    #[test]
    fn value_test_fails() {
        let l = lowered_with_test("R1 = res \"10k\"\ntest \"R1 value\" { value R1 = 20k }\n");
        let out = run(&l, None);
        assert!(matches!(out[0].result, TestResult::Fail { got, .. } if (got - 1e4).abs() < 1e-6));
    }

    #[test]
    fn value_test_missing_part_skips() {
        let l = lowered_with_test("R1 = res \"10k\"\ntest \"nope\" { value R9 = 10k }\n");
        let out = run(&l, None);
        assert!(matches!(out[0].result, TestResult::Skipped(_)));
    }

    #[test]
    fn node_test_without_op_skips() {
        let l = lowered_with_test("R1 = res \"10k\"\ntest \"out\" { node Vout = 2.5 }\n");
        let out = run(&l, None);
        assert!(matches!(out[0].result, TestResult::Skipped(_)));
    }

    #[test]
    fn node_test_with_op_checks_voltage() {
        let l = lowered_with_test("R1 = res \"10k\"\ntest \"out\" { node Vout = 2.5 tolerance = 0.1 }\n");
        let op = cw_core::oppoint::OpPoint {
            voltages: [("v(Vout)".to_string(), 2.45)].into(),
            currents: Default::default(),
            ..Default::default()
        };
        let out = run(&l, Some(&op));
        assert!(matches!(out[0].result, TestResult::Pass(_)));
    }

    #[test]
    fn node_test_out_of_tolerance_fails() {
        let l = lowered_with_test("R1 = res \"10k\"\ntest \"out\" { node Vout = 2.5 tolerance = 0.01 }\n");
        let op = cw_core::oppoint::OpPoint {
            voltages: [("v(Vout)".to_string(), 2.6)].into(),
            currents: Default::default(),
            ..Default::default()
        };
        let out = run(&l, Some(&op));
        assert!(matches!(out[0].result, TestResult::Fail { .. }));
    }

    #[test]
    fn current_test_checks_branch_current() {
        let l = lowered_with_test("R1 = res \"10k\"\ntest \"current\" { current R1 = 0.001 }\n");
        let op = cw_core::oppoint::OpPoint {
            voltages: Default::default(),
            currents: [("R1".to_string(), 0.001)].into(),
            ..Default::default()
        };
        let out = run(&l, Some(&op));
        assert!(matches!(out[0].result, TestResult::Pass(_)));
    }

    #[test]
    fn checks_know_the_nets_and_parts_by_the_names_of_the_code() {
        let lowered = lowered_with_test(
            "VCC = 5V\ncircuit half {\n input in\n output out\n R1, R2 = 1k\n in -- R1 -- out -- R2 -- GND\n}\n\
             U1 = half { in = VCC }\nU1.out -- probe\n\
             test \"half\" {\n voltage U1.out = 2.5V\n voltage probe = 2.5V +- 1mV\n voltage VCC > 6V\n\
             current U1.R1 < 3mA\n value U1.R2 = 1k\n}\n",
        );
        let op = OpPoint {
            voltages: [("v(probe)".to_string(), 2.51), ("v(VCC)".to_string(), 5.0)].into(),
            currents: [("U1_R1".to_string(), 0.0025)].into(),
            ..Default::default()
        };
        let outcomes = run(&lowered, Some(&op));
        let results: Vec<_> = outcomes.iter().map(|outcome| outcome.result.clone()).collect();
        assert_eq!(
            results,
            [
                TestResult::Pass(2.51),
                TestResult::Fail { wanted: "2.5V ±0.001".into(), got: 2.51 },
                TestResult::Fail { wanted: "above 6V".into(), got: 5.0 },
                TestResult::Pass(0.0025),
                TestResult::Pass(1000.0),
            ]
        );
        assert_eq!(outcomes[0].name, "half: voltage U1.out");
    }

    #[test]
    fn no_tests_yields_no_outcomes() {
        let l = lowered_with_test("R1 = res \"10k\"\n");
        let out = run(&l, None);
        assert!(out.is_empty());
    }

    #[test]
    fn ast_item_is_test() {
        let (doc, diags, _lm) = cw_lang::parse("test \"t\" { node N = 1 }\n");
        assert!(diags.is_empty(), "{diags:?}");
        assert!(matches!(doc.items[0], ast::Item::Test(_)));
    }

    #[test]
    fn an_outcome_is_found_in_code_that_has_changed() {
        let code = "test \"a\" {\n    value R1 = 1k\n    value R1 = 1k\n}\ntest \"b\" {\n    value R2 = 1k\n}\n";
        let at = |code: &str, index, called| {
            let (document, problems, _) = cw_lang::parse(code);
            assert!(problems.is_empty(), "{problems:?}");
            let line = |span: Span| code[..span.start].lines().count();
            place(&document, index, called).map(line)
        };
        // Of two of one name, the one that is where it was.
        assert_eq!(at(code, 0, "a: value R1"), Some(2));
        assert_eq!(at(code, 1, "a: value R1"), Some(3));
        assert_eq!(at(code, 2, "b"), Some(6));
        assert_eq!(at(&format!("# new\n\n{code}"), 2, "b"), Some(8));
        assert_eq!(at(code, 2, "c"), None);
    }
}
