//! Tests over time, on ngspice, against what arithmetic says.

use cw_build::sim::run_all;
use cw_build::{Design, Settings};
use cw_doc::{Outcome, TestResult};

const RC: &str = "VCC = 5V\nR1 = 1k\nC1 = 1uF\nin -- R1 -- out -- C1 -- GND\nVCC -- R2 -- GND\nR2 = 10k\n";
const BUTTON: &str = "VCC = 5V\nSW1 = button\nR1 = 10k\nR2 = 1k\nC1 = 1uF\n\
    VCC -- R1 -- key -- SW1 -- GND\nkey -- R2 -- clean -- C1 -- GND\n";

fn outcomes(code: &str) -> Vec<Outcome> {
    let folder = std::env::temp_dir().join(format!("cw-bench-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("main.ecl"), code).unwrap();
    std::fs::write(folder.join("wave.csv"), "s,V\n0,1\n0.001,3\n").unwrap();
    std::fs::write(folder.join("q.lib"), ".model BC817 NPN(IS=1e-14 BF=250)\n").unwrap();
    let design = Design::open_unrouted(&folder.join("main.ecl"));
    let errors: Vec<_> = design.problems.iter().filter(|p| p.message.contains("test") || design.lowered.is_none()).collect();
    assert!(errors.is_empty(), "{errors:?}");
    let run = run_all(design.lowered.as_ref().unwrap(), &[], &Settings::default());
    std::fs::remove_dir_all(&folder).unwrap();
    assert_eq!(run.error, None);
    run.outcomes
}

fn test(circuit: &str, steps: &str) -> Vec<Outcome> {
    outcomes(&format!("{circuit}test \"t\" {{\n{steps}\n}}\n"))
}

/// What each check found, or why it could not.
fn found(circuit: &str, steps: &str) -> Vec<f64> {
    let value = |outcome: Outcome| match outcome.result {
        TestResult::Pass(got) | TestResult::Fail { got, .. } => got,
        TestResult::Skipped(why) => panic!("{}: {why}", outcome.name),
    };
    test(circuit, steps).into_iter().map(value).collect()
}

fn why_not(circuit: &str, steps: &str) -> String {
    match test(circuit, steps).remove(0).result {
        TestResult::Skipped(why) => why,
        other => panic!("{other:?}"),
    }
}

fn near(got: f64, wanted: f64, part: f64) {
    assert!((got - wanted).abs() <= part * wanted.abs(), "{got}, not {wanted}");
}

#[test]
fn a_filter_charges_as_its_equation_says() {
    let got = found(
        RC,
        "run 1ms\ndrive in 5V\nrun 1ms\nvoltage out = 3V\ncurrent R1 = 1mA\n\
         delay in rising to out rising at 2.5V < 1s\ndrive in ramp 5V to 0V for 1ms\nrun 1ms\nvoltage in = 0V +- 1mV",
    );
    let after = 1.0 - (-1.0f64).exp();
    near(got[0], 5.0 * after, 0.005);
    near(got[1], 5e-3 * (1.0 - after), 0.01);
    near(got[2], 1e-3 * 2f64.ln(), 0.01);
    assert!(got[3].abs() < 1e-2, "{got:?}");
}

#[test]
fn a_signal_has_the_frequency_the_duty_and_the_power_that_it_is_given() {
    let got = found(
        RC,
        "drive in pwm 20kHz 25% 4V\nrun 20ms\nfrequency in = 20kHz\nduty in = 25%\ncount in rising = 400\n\
         run 1ms\ncount in falling = 420\nvoltage out = 1V\npower R1 = 3mW",
    );
    near(got[0], 20e3, 1e-3);
    near(got[1], 0.25, 5e-3);
    assert!((got[2] - 400.0).abs() <= 1.0, "{got:?}");
    assert!((got[3] - 420.0).abs() <= 1.0, "rising and falling are counted apart: {got:?}");
    near(got[4], 1.0, 0.03);
    // 4 V at a quarter of the time, and the mean of 1 V on the capacitor.
    near(got[5], (16.0 * 0.25 - 1.0) / 1e3, 0.03);
    let sine = found(RC, "drive in sine 1kHz 1V offset 2V\nrun 10ms\nfrequency in at 2V = 1kHz\npower R2 = 2.5mW");
    near(sine[0], 1e3, 2e-3);
    near(sine[1], 2.5e-3, 1e-3);
}

#[test]
fn within_and_for_take_all_of_their_time() {
    let run = test(
        BUTTON,
        "run 100ms\npress SW1\nlevel clean = low within 20ms\nlevel clean = low for 10ms\n\
         release SW1\nlevel clean = low for 100ms\nlevel clean = high",
    );
    let TestResult::Pass(got) = run[0].result else { panic!("{run:?}") };
    assert!(got <= 1.5 + 1e-3);
    // R2 and C1, from 5 V to 1.5 V.
    assert!(run[0].note.as_ref().unwrap().starts_with("after 1.2"), "{run:?}");
    assert!(matches!(run[1].result, TestResult::Pass(_)));
    // R1, R2 and C1 back to 1.5 V: 11 ms ln(5 / 3.5).
    assert!(matches!(run[2].result, TestResult::Fail { .. }), "{run:?}");
    assert!(run[2].note.as_ref().unwrap().starts_with("after 3.9"), "{run:?}");
    assert!(matches!(run[3].result, TestResult::Pass(_)));
}

#[test]
fn a_filter_hides_the_bouncing_and_the_seed_of_a_failure_is_told() {
    let press = |net: &str, how: &str| {
        test(BUTTON, &format!("run 100ms\npress SW1 bounce 3ms\nrun 20ms\ncount {net} falling = 1\n{how}")).remove(0)
    };
    let clean = press("clean", "repeat 20");
    assert_eq!(clean.result, TestResult::Pass(1.0));
    assert_eq!(clean.note.as_deref(), Some("in all 20 runs"));
    let raw = press("key", "repeat 5\nseed 7");
    // One of them opens only when the capacitor is empty, and holds the key down.
    assert_eq!(raw.note.as_deref(), Some("seed 7, 4 of 5 runs failed"));
    let one = press("key", "seed 7");
    assert_eq!(one.result, raw.result, "the same seed fails the same way");
    assert_eq!(one.note.as_deref(), Some("seed 7"));
}

#[test]
fn the_curves_kept_are_of_the_run_that_failed() {
    let code = format!(
        "{BUTTON}test \"rest\" {{ voltage VCC = 5V }}\ntest \"t\" {{\nrun 100ms\npress SW1 bounce 3ms\nrun 20ms\n\
         count key falling = 1\nlevel clean = low\nseed 1\nrepeat 12\n}}\n"
    );
    let (document, _, _) = cw_lang::parse(&code);
    let lowered = cw_doc::lower(&document).unwrap();
    let run = run_all(&lowered, &[], &Settings::default());
    assert!(run.test_plots[0].is_none() && run.test_plots.len() == 3);
    let (count, level) = (run.test_plots[1].as_ref().unwrap(), run.test_plots[2].as_ref().unwrap());
    let TestResult::Fail { got, .. } = run.outcomes[1].result else { panic!("{:?}", run.outcomes) };
    let key = count.curves.named.iter().find(|series| series.name == "key").unwrap();
    let (mut high, mut falls) = (true, 0.0);
    for volts in &key.y {
        if high && *volts <= 1.5 {
            (high, falls) = (false, falls + 1.0);
        } else if *volts >= 3.5 {
            high = true;
        }
    }
    assert_eq!(falls, got, "what is seen is what was counted");
    assert!(count.window.0 == 0.0 && (count.window.1 - 0.12).abs() < 1e-9);
    assert_eq!((level.about.as_str(), level.limit), ("clean", Some(1.5)));
    let names: Vec<&str> = level.curves.named.iter().map(|series| series.name.as_str()).collect();
    assert_eq!(names, ["SW1 closed", "key", "clean"]);
    assert_eq!(level.curves.others.iter().map(|series| series.name.as_str()).collect::<Vec<_>>(), ["VCC"]);
}

#[test]
fn a_transistor_is_as_hot_as_its_load_makes_it() {
    let circuit = |theta: &str| {
        format!(
            "import \"q.lib\"\nVCC = 5V\nQ1 = npn BC817{theta}\nR1 = 1k\nR2 = 100\nVCC -- R1 -- Q1.B\n\
             VCC -- R2 -- c -- Q1.C\nQ1.E -- GND\n"
        )
    };
    let steps = "run 1ms\nvoltage c < 1V\ncurrent R2 > 1mA\npower Q1 < 1W\ntemperature Q1 < 100C\nset R2 10\nrun 1ms\n\
                 voltage c < 1V\ncurrent R2 > 1mA\npower Q1 < 1W\ntemperature Q1 < 100C";
    let run = test(&circuit(" ThetaJA=200"), steps);
    assert!(run.iter().all(|outcome| outcome.note.is_none() && matches!(outcome.result, TestResult::Pass(_))), "{run:?}");
    let got = found(&circuit(" ThetaJA=200"), steps);
    for load in got.chunks(4) {
        // The base takes some more, at about 0.8 V and 4.2 mA.
        near(load[2], load[0] * load[1] + 0.8 * 4.2e-3, 0.03);
        near(load[3], 25.0 + 200.0 * load[2], 1e-6);
    }
    assert!(got[7] > got[3] + 5.0, "{got:?}");
    let guess = test(&circuit(""), "temperature Q1 < 100C");
    assert!(matches!(guess[0].result, TestResult::Pass(_)), "at rest too: {guess:?}");
    assert!(guess[0].note.as_ref().unwrap().contains("ThetaJA"), "{guess:?}");
}

#[test]
fn parts_can_be_turned_opened_and_shorted() {
    let pot = "VCC = 5V\nRV1 = pot 10k position=20%\nR1 = 1k\nR2 = 1k\nD1 = led red\nVCC -- RV1.1\nRV1.2 -- wiper\n\
               RV1.3 -- GND\nVCC -- R1 -- mid -- R2 -- GND\nVCC -- R3 -- D1 -- GND\nR3 = 330\n";
    let got = found(
        pot,
        "voltage wiper = 4V\nset RV1 100%\nrun 1ms\nvoltage wiper = 0V\npower RV1 = 2.5mW\nopen R2\nrun 1ms\n\
         voltage mid = 5V\nshort R1\nopen D1\nrun 1ms\nvoltage mid = 5V\ncurrent D1 < 1uA",
    );
    near(got[0], 4.0, 1e-3);
    assert!(got[1] < 0.01, "{got:?}");
    near(got[2], 2.5e-3, 5e-3);
    near(got[3], 5.0, 1e-3);
    near(got[4], 5.0, 1e-3);
    assert!(got[5].abs() < 1e-6, "{got:?}");
}

#[test]
fn a_supply_can_be_driven_and_a_file_read() {
    let got = found(
        RC,
        "drive VCC pulse 5V to 4V for 1ms\ndrive in file \"wave.csv\"\nrun 500us\nvoltage VCC = 4V\n\
         voltage in = 2V\nrun 1ms\nvoltage VCC = 5V\nvoltage in = 3V",
    );
    for (got, wanted) in got.iter().zip([4.0, 2.0, 5.0, 3.0]) {
        near(*got, wanted, 2e-3);
    }
}

#[test]
fn what_cannot_be_done_is_told() {
    assert!(why_not(RC, "press R1\nrun 1ms\nvoltage out = 0V").contains("no button"));
    assert!(why_not(RC, "set C1 2uF\nrun 1ms\nvoltage out = 0V").contains("no potentiometer or resistor"));
    assert!(why_not(RC, "set R1 30%\nrun 1ms\nvoltage out = 0V").contains("resistance"));
    assert!(why_not(RC, "drive GND 1V\nrun 1ms\nvoltage out = 0V").contains("ground"));
    assert!(why_not(RC, "drive in pwm 10MHz 50% 5V\nrun 1s\nvoltage out = 0V").contains("too much"));
    let chip = format!("{RC}part chip {{ pins 1 A, 2 B }}\nU1 = chip\nU1.A -- out\nU1.B -- GND\n");
    assert!(why_not(&chip, "run 1ms\ntemperature U1 < 50C").contains("power=150mW"));
    let stated = chip.replace("U1 = chip", "U1 = chip power=150mW ThetaJA=100");
    near(found(&stated, "run 1ms\ntemperature U1 < 50C")[0], 40.0, 1e-9);
    let never = test(RC, "drive in 5V\nrun 1ms\ndelay out falling to in rising < 1ms");
    assert!(matches!(never[0].result, TestResult::Fail { got, .. } if got.is_infinite()), "{never:?}");
}

#[test]
fn a_plain_test_is_still_about_the_resting_point_and_all_keep_their_order() {
    let code = format!(
        "{RC}test \"a\" {{ voltage VCC = 5V }}\ntest \"b\" {{\nrun 1ms\nvoltage VCC = 5V\nvalue R1 = 1k\n}}\n\
         test \"c\" {{ value R2 = 10k }}\n"
    );
    let run = outcomes(&code);
    let names: Vec<&str> = run.iter().map(|outcome| outcome.name.as_str()).collect();
    assert_eq!(names, ["a", "b: voltage VCC", "b: value R1", "c"]);
    assert!(run.iter().all(|outcome| matches!(outcome.result, TestResult::Pass(_))), "{run:?}");
}
