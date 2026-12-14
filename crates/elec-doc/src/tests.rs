//! Test evaluation: the `test` blocks a `.ecl` document declares, checked
//! against the design and, when an op point is available, against the
//! simulation result.
//!
//! A `node` test compares a net's voltage (or a part's branch current)
//! against the simulation; a `value` test is a static constraint on a
//! part's `Value` property. `run` needs no simulator: without an op point
//! the simulation-based tests report as not run.

use elec_core::schematic::{Schematic, SymbolInstance};
use elec_lang::ast::TestKind;

use crate::lower::Lowered;

/// One test's verdict.
#[derive(Debug, Clone, PartialEq)]
pub enum TestResult {
    /// The check passed, with the value that was observed.
    Pass(f64),
    /// The check failed: expected, observed, and the relative tolerance.
    Fail { expected: f64, got: f64, tolerance: Option<f64> },
    /// The check could not run: the target is missing, or a simulation
    /// result is needed and none was provided.
    Skipped(String),
}

/// A named test and its verdict.
#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    pub name: String,
    pub result: TestResult,
}

/// Evaluate every test of `lowered`.
///
/// `op` is the op point from an `op` simulation run, when one happened:
/// `node` and `current` tests need it; `value` tests do not.
pub fn run(
    lowered: &Lowered,
    op: Option<&elec_core::oppoint::OpPoint>,
) -> Vec<Outcome> {
    lowered
        .tests
        .iter()
        .map(|t| {
            let result = match t.kind {
                TestKind::Node => node_check(&lowered.schematic, op, &t.target, t),
                TestKind::Current => current_check(&lowered.schematic, op, &t.target, t),
                TestKind::Value => value_check(&lowered.schematic, &t.target, t),
            };
            Outcome { name: t.name.clone(), result }
        })
        .collect()
}

/// The relative distance of `got` from `expected`: `None` is exact,
/// `Some(t)` allows up to `t` of `expected`.
fn within(got: f64, expected: f64, tolerance: Option<f64>) -> bool {
    match tolerance {
        None => got == expected,
        Some(t) => (got - expected).abs() <= t * expected.abs(),
    }
}

fn verdict(got: f64, expected: f64, tolerance: Option<f64>) -> TestResult {
    if within(got, expected, tolerance) {
        TestResult::Pass(got)
    } else {
        TestResult::Fail { expected, got, tolerance }
    }
}

/// Find a part by its `Reference` property.
fn part<'a>(schematic: &'a Schematic, reference: &str) -> Option<&'a SymbolInstance> {
    schematic
        .items
        .iter()
        .filter_map(|item| match item {
            elec_core::schematic::Item::Symbol(s) => Some(s),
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
            .then(|| elec_lang::units::parse_value(&p.value, elec_lang::span::Span::new(0, 0)))?
            .map(|v| v.scaled())
    })
}

/// `node <name> = <v>`: the net named `<name>` sits at `<v>` in the op
/// point.
fn node_check(
    schematic: &Schematic,
    op: Option<&elec_core::oppoint::OpPoint>,
    target: &str,
    t: &elec_lang::ast::TestBlock,
) -> TestResult {
    let Some(op) = op else {
        return TestResult::Skipped("no simulation result".to_string());
    };
    let expected = t.expected.scaled();
    let key = format!("v({target})");
    let Some(got) = op.voltages.get(&key).or_else(|| op.voltages.get(target)) else {
        return TestResult::Skipped(format!("node `{target}` not in the op point"));
    };
    let _ = schematic;
    verdict(*got, expected, t.tolerance)
}

/// `current <name> = <a>`: the part (or source) named `<name>` carries
/// `<a>` amperes.
fn current_check(
    schematic: &Schematic,
    op: Option<&elec_core::oppoint::OpPoint>,
    target: &str,
    t: &elec_lang::ast::TestBlock,
) -> TestResult {
    let Some(op) = op else {
        return TestResult::Skipped("no simulation result".to_string());
    };
    let expected = t.expected.scaled();
    let Some(got) = op.currents.get(target) else {
        return TestResult::Skipped(format!("`{target}` has no current in the op point"));
    };
    let _ = schematic;
    verdict(*got, expected, t.tolerance)
}

/// `value <part> = <v>`: the part's `Value` property is `<v>`.
fn value_check(schematic: &Schematic, target: &str, t: &elec_lang::ast::TestBlock) -> TestResult {
    let expected = t.expected.scaled();
    let Some(got) = part_value(schematic, target) else {
        return TestResult::Skipped(format!("part `{target}` has no Value property"));
    };
    verdict(got, expected, t.tolerance)
}

/// Did every outcome pass? Skipped tests do not fail the run, but a
/// document whose tests never ran is not verified either.
pub fn all_passed(outcomes: &[Outcome]) -> bool {
    !outcomes.is_empty() && outcomes.iter().all(|o| o.result == TestResult::Pass(0.0) || matches!(o.result, TestResult::Pass(_)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use elec_lang::ast;

    fn lowered_with_test(src: &str) -> Lowered {
        let (doc, diags, _lm) = elec_lang::parse(src);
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
        let op = elec_core::oppoint::OpPoint {
            voltages: [("v(Vout)".to_string(), 2.45)].into(),
            currents: Default::default(),
        };
        let out = run(&l, Some(&op));
        assert!(matches!(out[0].result, TestResult::Pass(_)));
    }

    #[test]
    fn node_test_out_of_tolerance_fails() {
        let l = lowered_with_test("R1 = res \"10k\"\ntest \"out\" { node Vout = 2.5 tolerance = 0.01 }\n");
        let op = elec_core::oppoint::OpPoint {
            voltages: [("v(Vout)".to_string(), 2.6)].into(),
            currents: Default::default(),
        };
        let out = run(&l, Some(&op));
        assert!(matches!(out[0].result, TestResult::Fail { .. }));
    }

    #[test]
    fn current_test_checks_branch_current() {
        let l = lowered_with_test("R1 = res \"10k\"\ntest \"current\" { current R1 = 0.001 }\n");
        let op = elec_core::oppoint::OpPoint {
            voltages: Default::default(),
            currents: [("R1".to_string(), 0.001)].into(),
        };
        let out = run(&l, Some(&op));
        assert!(matches!(out[0].result, TestResult::Pass(_)));
    }

    #[test]
    fn no_tests_yields_no_outcomes() {
        let l = lowered_with_test("R1 = res \"10k\"\n");
        let out = run(&l, None);
        assert!(out.is_empty());
    }

    #[test]
    fn ast_item_is_test() {
        let (doc, diags, _lm) = elec_lang::parse("test \"t\" { node N = 1 }\n");
        assert!(diags.is_empty(), "{diags:?}");
        assert!(matches!(doc.items[0], ast::Item::Test(_)));
    }
}