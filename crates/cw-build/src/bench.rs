//! The tests in which time passes: their steps on a time line, one run of
//! ngspice for each, and what the curves say to the checks.
//!
//! Where a chip has its firmware, that runs first, on the same time line:
//! what its pins do is then part of what ngspice is given.
//!
//! The time line is known before anything runs, for a check `within` a time
//! takes all of it, whenever it comes true. So a test takes one run, and
//! the same steps mean the same to whatever simulates them.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicUsize, Ordering};

use cw_core::oppoint::OpPoint;
use cw_core::schematic::SymbolInstance;
use cw_doc::tests::{at_rest, not_run, outcome, verdict};
use cw_doc::{Lowered, Outcome, TestResult};
use cw_lang::ast::{ActionKind, Check, Edge, Event, Step, TestBlock, TestKind, Wave, When};
use cw_netlist::Netlist;
use cw_sim::series::{Series, Unit};
use cw_sim::spice::{self, Emitted, SymbolInstanceKind};
use cw_sim::stimulus::{Signal, Steps, Stimulus, course, value_at};
use cw_thermal::{DEFAULT_THETA_JA, ThermalReport, junction_temp_c, reference_of, theta_ja_of, watts};

use crate::Settings;
use crate::firmware::{self, Boards, On, Played};
use crate::sim::{failure, first_curves, quantity};

/// The most steps ngspice may take, and the fewest for one round of a signal.
const MOST_STEPS: f64 = 400_000.0;
const STEPS_A_ROUND: f64 = 100.0;
/// Where a digital net is low and where it is high, by its supply.
const LOW: f64 = 0.3;
const HIGH: f64 = 0.7;

/// The most points of a curve to look at.
const POINTS: usize = 4000;

/// The curves of one run of a test.
#[derive(Debug, Clone, Default)]
pub struct Curves {
    /// What the test names, in its order.
    pub named: Vec<Series>,
    /// The voltages of the other nets.
    pub others: Vec<Series>,
}

/// What there is to see of one check.
#[derive(Debug, Clone)]
pub struct CheckPlot {
    /// The run that decided it: of several the one that failed.
    pub curves: Arc<Curves>,
    /// The curve that the check is about, by its name.
    pub about: String,
    /// The time that it looked at.
    pub window: (f64, f64),
    /// Where the curve had to be, below or above.
    pub limit: Option<f64>,
}

/// One run of a test: the outcome of each check, and what there is to see.
#[derive(Default)]
struct Ran {
    outcomes: Vec<Outcome>,
    plots: Vec<CheckPlot>,
    /// What the firmware and the board do not agree on.
    troubles: Vec<String>,
}

/// The runs of one test so far. Of many runs only the curves that will be
/// shown are kept.
#[derive(Default)]
struct Runs {
    outcomes: BTreeMap<u32, Vec<Outcome>>,
    plots: BTreeMap<u32, Vec<CheckPlot>>,
    /// The first seed with which each check failed.
    failed: Vec<Option<u32>>,
}

impl Runs {
    fn add(&mut self, seed: u32, first: u32, ran: Ran) {
        self.failed.resize(ran.outcomes.len(), None);
        for (failed, outcome) in self.failed.iter_mut().zip(&ran.outcomes) {
            if matches!(outcome.result, TestResult::Fail { .. }) {
                *failed = Some(failed.map_or(seed, |before| before.min(seed)));
            }
        }
        self.outcomes.insert(seed, ran.outcomes);
        self.plots.insert(seed, ran.plots);
        let failed = &self.failed;
        self.plots.retain(|seed, _| *seed == first || failed.contains(&Some(*seed)));
    }
}

/// The outcomes of all tests, in the order of their checks, and for each what
/// there is to see: nothing for one at the resting point. The last are what
/// the firmware and the board do not agree on.
pub fn run(
    lowered: &Lowered,
    op: Option<&OpPoint>,
    heat: Option<&ThermalReport>,
    settings: &Settings,
) -> (Vec<Outcome>, Vec<Option<CheckPlot>>, Vec<String>) {
    let netlist = cw_netlist::resolve(&lowered.schematic, &lowered.library);
    let circuit = Circuit::new(lowered, &netlist);
    let at_op = |kind: TestKind, name: &str| {
        circuit.has_known_power(name)?;
        let part = heat.and_then(|heat| heat.parts.iter().find(|part| part.reference == name));
        let part = part.ok_or("no simulation result")?;
        circuit.heat(kind, name, part.power_w, settings.ambient_c)
    };

    // Every test over time, with each of its seeds, is a run of its own.
    let tests = &lowered.tests;
    let jobs: Vec<(usize, u32)> = tests
        .iter()
        .enumerate()
        .filter(|(_, test)| test.is_timed())
        .flat_map(|(index, test)| seeds(test).into_iter().map(move |seed| (index, seed)))
        .collect();
    let next = AtomicUsize::new(0);
    let done: Mutex<HashMap<usize, Runs>> = Mutex::default();
    let troubles: Mutex<std::collections::BTreeSet<String>> = Mutex::default();
    let threads = std::thread::available_parallelism().map_or(2, |count| count.get() / 2).clamp(1, 8);
    std::thread::scope(|scope| {
        for _ in 0..threads.min(jobs.len()) {
            scope.spawn(|| {
                while let Some(job) = jobs.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let (index, seed) = *job;
                    let mut ran = circuit.over_time(&tests[index], seed, settings);
                    troubles.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).append(&mut ran.troubles.drain(..).collect());
                    let mut done = done.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                    done.entry(index).or_default().add(seed, tests[index].seed.unwrap_or(1), ran);
                }
            });
        }
    });
    let mut done = done.into_inner().unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut outcomes = Vec::new();
    let mut plots = Vec::new();
    for (index, test) in tests.iter().enumerate() {
        if !test.is_timed() {
            outcomes.extend(at_rest(lowered, op, &at_op, test));
            plots.resize(outcomes.len(), None);
            continue;
        }
        let runs = done.remove(&index).unwrap_or_default();
        for (check, (seed, outcome)) in worst(test, runs.outcomes.into_iter().collect()).into_iter().enumerate() {
            outcomes.push(outcome);
            plots.push(runs.plots.get(&seed).and_then(|plots| plots.get(check)).cloned());
        }
    }
    let troubles = troubles.into_inner().unwrap_or_else(|poisoned| poisoned.into_inner());
    (outcomes, plots, troubles.into_iter().collect())
}

fn on(kind: TestKind) -> On {
    if kind == TestKind::Bus { On::Bus } else { On::Console }
}

/// Whether something in a test is left to chance.
fn is_random(test: &TestBlock) -> bool {
    test.actions().any(|action| matches!(action.kind, ActionKind::Contact { bounce: Some(_), .. }))
}

/// The seeds to run a test with. Without chance all runs would be the same.
fn seeds(test: &TestBlock) -> Vec<u32> {
    let first = test.seed.unwrap_or(1);
    let count = if is_random(test) { test.repeat.unwrap_or(1) } else { 1 };
    (first..first.saturating_add(count)).collect()
}

/// Of several runs of a test the outcome of each check, and the seed of it:
/// the first that failed, or else could not be run.
fn worst(test: &TestBlock, runs: Vec<(u32, Vec<Outcome>)>) -> Vec<(u32, Outcome)> {
    let count = runs.len();
    (0..test.checks().count())
        .filter_map(|check| {
            let of = |wanted: fn(&TestResult) -> bool| {
                let mut found = runs.iter().filter(move |(_, run)| wanted(&run[check].result));
                let first = found.next().map(|(seed, run)| (*seed, run[check].clone()));
                (first, found.count() + 1)
            };
            let failed = of(|result| matches!(result, TestResult::Fail { .. }));
            let skipped = of(|result| matches!(result, TestResult::Skipped(_)));
            if let (Some((seed, mut outcome)), times) = failed {
                if is_random(test) {
                    let of_all = if count > 1 { format!(", {times} of {count} runs failed") } else { String::new() };
                    outcome.note = Some(joined(outcome.note, format!("seed {seed}{of_all}")));
                }
                return Some((seed, outcome));
            }
            if let (Some(skipped), _) = skipped {
                return Some(skipped);
            }
            let (seed, first) = runs.first()?;
            let mut outcome = first[check].clone();
            if count > 1 {
                outcome.note = Some(joined(outcome.note, format!("in all {count} runs")));
            }
            Some((*seed, outcome))
        })
        .collect()
}

fn joined(note: Option<String>, more: String) -> String {
    note.map_or_else(|| more.clone(), |note| format!("{note}; {more}"))
}

/// Numbers by chance, the same ones for the same seed: SplitMix64.
struct Chance(u64);

impl Chance {
    /// From 0 to 1.
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64
    }

    /// How a contact chatters from `at` on for `length`, before it stays
    /// `closed`.
    fn bounce(&mut self, at: f64, length: f64, closed: f64) -> Steps {
        let pairs = 2 + (self.next() * 5.0) as usize;
        let mut times: Vec<f64> = (0..2 * pairs - 1).map(|_| at + length * self.next()).collect();
        times.push(at + length);
        times.sort_by(f64::total_cmp);
        let mut steps = vec![(at, closed)];
        steps.extend(times.iter().enumerate().map(|(i, time)| (*time, if i % 2 == 0 { 1.0 - closed } else { closed })));
        steps
    }
}

/// What a check has to look at.
#[derive(Debug, Clone, Copy)]
struct Moment {
    /// When it is its turn.
    now: f64,
    /// The last stretch of time that passed before.
    last: (f64, f64),
    /// Since when edges are counted.
    counted: f64,
}

/// How fine the time has to be looked at.
struct Pace {
    /// The shortest thing there is to see.
    finest: f64,
    /// The shortest round of a signal.
    fastest: f64,
}

/// A test as it is given to ngspice, and to the firmware.
struct Plan<'t> {
    stimulus: Stimulus,
    /// What is sent to a chip, and when.
    sent: Vec<(f64, String, &'t str)>,
    /// What is done once something is so, looked for since then.
    events: Vec<(f64, &'t Event)>,
    stop: f64,
    step: f64,
    /// One for each check.
    moments: Vec<Moment>,
}

/// The circuit that is tested.
struct Circuit<'a> {
    lowered: &'a Lowered,
    netlist: &'a Netlist,
    /// The supplies and their volts.
    rails: BTreeMap<&'a str, f64>,
    /// The parts without a model.
    left_out: Vec<String>,
    /// The chips with firmware, or why it cannot run.
    boards: Option<Result<Boards, String>>,
}

fn property<'a>(symbol: &'a SymbolInstance, name: &str) -> Option<&'a str> {
    symbol.properties.iter().find(|p| p.name.eq_ignore_ascii_case(name)).map(|p| p.value.as_str())
}

impl<'a> Circuit<'a> {
    fn new(lowered: &'a Lowered, netlist: &'a Netlist) -> Self {
        let flags = netlist.symbols.iter().filter(|symbol| symbol.lib_id.ends_with(":PWR_FLAG"));
        let rails = flags.filter_map(|flag| {
            let volts = property(flag, "Voltage")?.parse::<f64>().ok()?;
            Some((property(flag, "Value")?, volts))
        });
        Circuit {
            lowered,
            netlist,
            rails: rails.collect(),
            left_out: spice::not_simulated_with(netlist, &lowered.models),
            boards: (!firmware::chips(lowered).is_empty() && lowered.tests.iter().any(TestBlock::is_timed))
                .then(|| firmware::boards(lowered, netlist)),
        }
    }

    /// What the schematic calls something that the code names.
    fn name(&self, said: &str) -> Result<String, String> {
        if said == "GND" {
            return Ok(said.into());
        }
        self.lowered.names.get(said).cloned().ok_or_else(|| format!("there is no `{said}`"))
    }

    fn part(&self, reference: &str) -> Result<&'a SymbolInstance, String> {
        let found = self.netlist.symbols.iter().find(|symbol| reference_of(symbol) == reference);
        found.ok_or_else(|| format!("there is no part `{reference}`"))
    }

    /// The nets that the pins of a part are on.
    fn nets_of(&self, symbol: &SymbolInstance) -> Vec<&'a str> {
        let on = |net: &&'a cw_netlist::Net| net.pins.iter().any(|pin| pin.symbol == symbol.uuid);
        self.netlist.nets.iter().filter(on).map(|net| net.name.as_str()).collect()
    }

    fn pins(&self, symbol: &SymbolInstance) -> usize {
        self.netlist.nets.iter().flat_map(|net| &net.pins).filter(|pin| pin.symbol == symbol.uuid).count()
    }

    /// Whether the simulation tells how much a part takes.
    fn has_known_power(&self, reference: &str) -> Result<(), String> {
        let symbol = self.part(reference)?;
        if let Some(stated) = property(symbol, "power") {
            let known = watts(stated).map(|_| ());
            return known.ok_or_else(|| format!("the power of `{reference}`, `{stated}`, is not one, as `150mW` is"));
        }
        let connector = SymbolInstanceKind::from_lib_id(&symbol.lib_id).is_none() && property(symbol, "Sim.Name").is_none();
        if self.left_out.iter().any(|name| name == reference) || connector || symbol.dnp {
            return Err(format!(
                "how much `{reference}` takes is not known: it has no SPICE model. State it, as in `power=150mW`"
            ));
        }
        Ok(())
    }

    /// The `power` or the `temperature` of a part that takes `watts`.
    fn heat(&self, kind: TestKind, reference: &str, watts: f64, ambient: f64) -> Result<(f64, Option<String>), String> {
        if kind == TestKind::Power {
            return Ok((watts, None));
        }
        let symbol = self.part(reference)?;
        let degrees = junction_temp_c(watts, theta_ja_of(symbol), ambient);
        let guessed = property(symbol, "ThetaJA").is_none().then(|| {
            format!("a rough guess, with {DEFAULT_THETA_JA} °C/W: give `{reference}` the ThetaJA of its data sheet")
        });
        Ok((degrees, guessed))
    }

    /// One test, with one seed.
    fn over_time(&self, test: &TestBlock, seed: u32, settings: &Settings) -> Ran {
        let not_run = |reason: &str| Ran { outcomes: not_run(test, reason), ..Ran::default() };
        let mut plan = match self.plan(test, seed) {
            Ok(plan) => plan,
            Err(reason) => return not_run(&reason),
        };
        let played = match self.play(&mut plan, seed) {
            Ok(played) => played,
            Err(reason) => return not_run(&reason),
        };
        let models = &self.lowered.models;
        let emitted = spice::emit_over_time(self.netlist, models, &plan.stimulus, plan.stop, plan.step);
        let (result, curves) = first_curves(&emitted, models, &settings.ngspice_path);
        let curves = match curves {
            Ok(curves) if !curves.is_empty() => curves,
            curves => return not_run(&failure(&result, curves.err())),
        };
        let time = curves[0].x.clone();
        let end = time.last().copied().unwrap_or(0.0);
        if end < plan.stop * 0.999 {
            let reason = failure(&result, None);
            return not_run(&format!("ngspice got to {} of {}: {reason}", quantity(end, "s"), quantity(plan.stop, "s")));
        }
        let curves = curves.into_iter().map(|curve| (curve.name.to_lowercase(), curve.y)).collect();
        let traces = Traces { circuit: self, emitted: &emitted, plan: &plan, time, curves };
        let mut heard = HashMap::new();
        let judged = test.checks().zip(&plan.moments);
        let judge = |(check, moment): (&Check, &Moment)| match (check.kind, &played) {
            (TestKind::Console | TestKind::Bus | TestKind::Running, Some(played)) => self.judge_firmware(test, check, *moment, played, &mut heard),
            _ => traces.judge(test, check, *moment, settings.ambient_c),
        };
        let outcomes = judged.map(judge).collect();
        Ran { outcomes, plots: traces.plots(test), troubles: played.map(|played| played.troubles).unwrap_or_default() }
    }

    /// The steps of a test on a time line.
    fn plan<'t>(&self, test: &'t TestBlock, seed: u32) -> Result<Plan<'t>, String> {
        let mut chance = Chance(u64::from(seed));
        let mut stimulus = Stimulus::default();
        let (mut now, mut last) = (0.0, (0.0, 0.0));
        let mut moments = Vec::new();
        let mut counted: HashMap<(&str, Option<Edge>), f64> = HashMap::new();
        let mut pace = Pace { finest: f64::INFINITY, fastest: f64::INFINITY };
        let (mut sent, mut events) = (Vec::new(), Vec::new());
        let pass = |now: &mut f64, last: &mut (f64, f64), finest: &mut f64, time: f64| {
            *finest = finest.min(time / 100.0);
            *last = (*now, *now + time);
            *now += time;
        };
        for step in &test.steps {
            let action = match step {
                Step::Check(check) => {
                    let mut moment = Moment { now, last, counted: 0.0 };
                    if check.kind == TestKind::Count {
                        let since = counted.insert((check.target.as_str(), check.edge), now);
                        moment.counted = since.unwrap_or(0.0);
                    }
                    moments.push(moment);
                    if let When::Within(time) | When::For(time) = &check.when {
                        pass(&mut now, &mut last, &mut pace.finest, time.scaled());
                    }
                    continue;
                }
                Step::Await(event) => {
                    if self.boards.is_none() {
                        return Err("`when` goes by the firmware of a chip, and none has any".into());
                    }
                    if event.check.kind == TestKind::Bus {
                        self.on_bus(&event.check.target)?;
                    }
                    // Whether it can be done is told now, not when it is.
                    let mut trial = Stimulus::default();
                    for action in &event.actions {
                        self.act(&action.kind, now, &mut trial, &mut chance, &mut pace)?;
                    }
                    events.push((now, event));
                    continue;
                }
                Step::Act(action) => &action.kind,
            };
            // What is so from the start may have been looked at already.
            if now == 0.0 && !moments.is_empty() {
                now = 1e-6;
            }
            match action {
                ActionKind::Run(time) => pass(&mut now, &mut last, &mut pace.finest, time.scaled()),
                ActionKind::Send { part, text } => sent.push((now, self.chip(&part.name)?, text.as_str())),
                action => self.act(action, now, &mut stimulus, &mut chance, &mut pace)?,
            }
        }
        // A test without a `run` looks at the circuit as the steps leave it.
        let stop = if now > 0.0 { now } else { 1e-6 };
        let step = pace.finest.min(pace.fastest / STEPS_A_ROUND).min(stop / 1000.0);
        let most = stop / MOST_STEPS;
        if most > pace.fastest / 8.0 {
            let rounds = (stop / pace.fastest) as u64;
            return Err(format!("{} with {rounds} rounds of a signal is too much to simulate", quantity(stop, "s")));
        }
        Ok(Plan { stimulus, sent, events, stop, step: step.max(most), moments })
    }

    /// The chip that the code calls so, which has to have firmware.
    fn chip(&self, said: &str) -> Result<String, String> {
        let reference = self.name(said)?;
        match firmware::chips(self.lowered).contains(&reference) {
            true => Ok(reference),
            false => Err(format!("`{said}` has no firmware: name it, as in `firmware {said} \"app.elf\"`")),
        }
    }

    /// The chip that the code calls so, whose bus is known.
    fn on_bus(&self, said: &str) -> Result<String, String> {
        let reference = self.name(said)?;
        let all = self.lowered.firmware.iter().chain(&self.lowered.behaviours);
        match all.into_iter().any(|chip| chip.reference == reference) {
            true => Ok(reference),
            false => Err(format!("the bus of `{said}` is not followed: name a chip with a model, or the microcontroller that asks")),
        }
    }

    /// One thing that is done at a time.
    fn act(&self, action: &ActionKind, now: f64, stimulus: &mut Stimulus, chance: &mut Chance, pace: &mut Pace) -> Result<(), String> {
            match action {
                ActionKind::Run(_) => {}
                ActionKind::Send { part, .. } => {
                    self.chip(&part.name)?;
                }
                ActionKind::Contact { part, closed, bounce } => {
                    let reference = self.name(&part.name)?;
                    let kind = SymbolInstanceKind::from_lib_id(&self.part(&reference)?.lib_id);
                    if kind != Some(SymbolInstanceKind::Contact) {
                        return Err(format!("`{}` is no button or switch with two pins", part.name));
                    }
                    let steps = stimulus.contacts.entry(reference).or_insert_with(|| vec![(0.0, 0.0)]);
                    // What still chatters is over once the next thing is done.
                    steps.retain(|(time, _)| *time <= now);
                    let closed = f64::from(u8::from(*closed));
                    if value_at(steps, now) == closed {
                        return Ok(());
                    }
                    match bounce {
                        Some(length) => {
                            let length = length.scaled();
                            pace.fastest = pace.fastest.min(length / 5.0);
                            steps.extend(chance.bounce(now, length, closed));
                        }
                        None => steps.push((now, closed)),
                    }
                }
                ActionKind::Set { part, input: Some(input), value } => {
                    let reference = self.name(&part.name)?;
                    let to = value.scaled();
                    let boards = self.boards.as_ref().and_then(|boards| boards.as_ref().ok());
                    let model = boards.and_then(|boards| boards.model(&reference));
                    let model = model.ok_or_else(|| format!("`{}` has no model that runs with firmware, so there is nothing to set", part.name))?;
                    let known = model.inputs.get(&input.name).ok_or_else(|| {
                        let names: Vec<&str> = model.inputs.keys().map(String::as_str).collect();
                        format!("the model of `{}` measures no `{}`, only {}", part.name, input.name, names.join(", "))
                    })?;
                    let [low, high] = known.range;
                    if !(low..=high).contains(&to) {
                        return Err(format!("`{}` of `{}` goes from {low} to {high}, not to {}", input.name, part.name, value.text));
                    }
                    stimulus.senses.entry((reference, input.name.clone())).or_default().push((now, to));
                }
                ActionKind::Set { part, input: None, value } => {
                    let reference = self.name(&part.name)?;
                    let symbol = self.part(&reference)?;
                    let given = |name: &str| property(symbol, name).and_then(prefixed_value_or_percent);
                    let (first, value) = match SymbolInstanceKind::from_lib_id(&symbol.lib_id) {
                        Some(SymbolInstanceKind::Potentiometer) => {
                            let to = value.scaled();
                            if !(0.0..=1.0).contains(&to) {
                                return Err(format!("`{}` turns from 0% to 100%, not to {}", part.name, value.text));
                            }
                            (given("position").unwrap_or(0.5), to)
                        }
                        Some(SymbolInstanceKind::Resistor) if value.scaled() > 0.0 && !value.text.ends_with('%') => {
                            let first = given("Value").ok_or_else(|| format!("`{}` has no resistance", part.name))?;
                            (first, value.scaled())
                        }
                        Some(SymbolInstanceKind::Resistor) => {
                            return Err(format!("`{}` takes a resistance above zero, not {}", part.name, value.text));
                        }
                        _ => return Err(format!("`{}` is no potentiometer or resistor", part.name)),
                    };
                    stimulus.settings.entry(reference).or_insert_with(|| vec![(0.0, first)]).push((now, value));
                }
                ActionKind::Drive { net, wave } => {
                    let name = self.name(&net.name)?;
                    if name == "GND" {
                        return Err("the ground cannot be driven".into());
                    }
                    let signal = signal(wave)?;
                    if let Some(period) = signal.period() {
                        pace.fastest = pace.fastest.min(period);
                    } else if let Wave::Pulse { length, .. } | Wave::Ramp { length, .. } = wave {
                        pace.finest = pace.finest.min(length.scaled() / 20.0);
                    }
                    stimulus.drives.entry(name).or_default().push((now, signal));
                }
                ActionKind::Open(part) | ActionKind::Short(part) => {
                    let reference = self.name(&part.name)?;
                    if self.pins(self.part(&reference)?) != 2 {
                        return Err(format!("`{}` has not two pins, so that it cannot be opened or shorted", part.name));
                    }
                    let place = match action {
                        ActionKind::Open(_) => &mut stimulus.open,
                        _ => &mut stimulus.short,
                    };
                    place.entry(reference).or_insert(now);
                }
            }
        Ok(())
    }

    /// Runs the firmware for as long as the test takes, and puts what its
    /// pins do, and what was done because of it, into the plan.
    fn play(&self, plan: &mut Plan, seed: u32) -> Result<Option<Played>, String> {
        let boards = match &self.boards {
            None => return Ok(None),
            Some(boards) => boards.as_ref().map_err(String::clone)?,
        };
        let mut player = boards.player(&plan.stimulus, plan.stop)?;
        for (at, chip, text) in &plan.sent {
            player.send(*at, chip, text);
        }
        let mut chance = Chance(u64::from(seed) << 32 | 0x5EED);
        let mut waiting = plan.events.clone();
        while player.step()? {
            let now = player.now();
            let mut left = Vec::new();
            for (since, event) in std::mem::take(&mut waiting) {
                let name = self.name(&event.check.target)?;
                let is_so = since <= now
                    && match event.check.kind {
                        TestKind::Console | TestKind::Bus => player.said(on(event.check.kind), &name, since, event.check.text.as_deref().unwrap_or_default()),
                        _ => {
                            let (low, high) = self.levels_of(&name, &event.check, None)?;
                            let wants_high = event.check.expected.scaled() > 0.5;
                            player.was(&name, since, |volts| if wants_high { volts >= high } else { volts <= low })
                        }
                    };
                if !is_so {
                    left.push((since, event));
                    continue;
                }
                // What a button is now says whether anything changes.
                let mut done = Stimulus { contacts: plan.stimulus.contacts.clone(), ..Stimulus::default() };
                let mut pace = Pace { finest: f64::INFINITY, fastest: f64::INFINITY };
                for action in &event.actions {
                    if let ActionKind::Send { part, text } = &action.kind {
                        player.send(now, &self.chip(&part.name)?, text);
                    }
                    self.act(&action.kind, now, &mut done, &mut chance, &mut pace)?;
                }
                player.add(&done, now);
                firmware::merge(&mut plan.stimulus, done, now);
            }
            waiting = left;
        }
        let played = player.done();
        plan.stimulus.pins = played.pins.clone();
        Ok(Some(played))
    }

    /// Below which voltage a net is low, and above which it is high.
    fn levels_of(&self, net: &str, check: &Check, drives: Option<&Vec<(f64, Signal)>>) -> Result<(f64, f64), String> {
        if let Some(threshold) = &check.threshold {
            let volts = threshold.scaled();
            let room = (volts.abs() * 0.05).max(1e-3);
            return Ok((volts - room, volts + room));
        }
        let supply = self.logic(net, drives);
        let supply = supply.ok_or("what is high is not known without a supply: say it, as in `at 1.5V`")?;
        Ok((LOW * supply, HIGH * supply))
    }

    /// What the firmware has said, and whether it still runs. `heard` is how
    /// much of what each chip says the checks before have used up.
    fn judge_firmware(
        &self,
        test: &TestBlock,
        check: &Check,
        moment: Moment,
        played: &Played,
        heard: &mut HashMap<(On, String), usize>,
    ) -> Outcome {
        let chip = if check.kind == TestKind::Bus { self.on_bus(&check.target) } else { self.chip(&check.target) };
        let chip = match chip {
            Ok(chip) => chip,
            Err(reason) => return outcome(test, check, Err(reason)),
        };
        let until = match &check.when {
            When::Within(time) => moment.now + time.scaled(),
            _ => moment.now,
        };
        let mut found = outcome(test, check, Ok((f64::NAN, None)));
        let (result, note) = if check.kind == TestKind::Running {
            match played.stopped.iter().find(|(at, stopped, _)| *stopped == chip && *at <= until) {
                Some((at, _, why)) => (Err("running".to_string()), format!("{why}, after {}", quantity(*at, "s"))),
                None => (Ok(()), String::new()),
            }
        } else {
            let wanted = check.text.as_deref().unwrap_or_default();
            let key = (on(check.kind), chip);
            let from = heard.get(&key).copied().unwrap_or(0);
            match played.find(key.0, &key.1, from, until, wanted) {
                Ok((end, at)) => {
                    heard.insert(key, end);
                    (Ok(()), format!("at {}", quantity(at, "s")))
                }
                Err(said) => (Err(format!("{wanted:?} on the {}", check.kind.word())), said),
            }
        };
        found.result = match result {
            Ok(()) => TestResult::Pass(f64::NAN),
            Err(wanted) => TestResult::Fail { wanted, got: f64::NAN },
        };
        found.note = Some(note).filter(|note| !note.is_empty());
        found
    }

    /// The volts of the supply that a digital net goes by: of a chip that is
    /// on it, or of what pulls it up, or else the lowest there is.
    fn logic(&self, net: &str, drives: Option<&Vec<(f64, Signal)>>) -> Option<f64> {
        let driven = drives.and_then(|drives| match drives.last() {
            Some((_, Signal::Pwm { high, .. })) => Some(*high),
            _ => None,
        });
        if let Some(Ok(boards)) = &self.boards
            && let (None, Some(volts)) = (driven, boards.logic(net))
        {
            return Some(volts);
        }
        let lowest = |volts: Vec<f64>| volts.into_iter().filter(|volts| *volts > 0.0).min_by(f64::total_cmp);
        let of_net = self.netlist.nets.iter().find(|known| known.name == net)?;
        let near = of_net.pins.iter().filter_map(|pin| self.netlist.symbols.iter().find(|s| s.uuid == pin.symbol));
        let near = near.filter(|symbol| self.pins(symbol) < 100 || property(symbol, "Value").is_some());
        let near: Vec<f64> = near
            .filter(|symbol| !symbol.lib_id.contains(":Conn_"))
            .flat_map(|symbol| self.nets_of(symbol))
            .filter_map(|net| self.rails.get(net).copied())
            .collect();
        driven.or_else(|| lowest(near)).or_else(|| lowest(self.rails.values().copied().collect()))
    }
}

/// `10k`, or `30%`.
fn prefixed_value_or_percent(text: &str) -> Option<f64> {
    cw_lang::units::parse_value(text.trim(), cw_lang::Span::new(0, 0)).map(|value| value.scaled())
}

fn signal(wave: &Wave) -> Result<Signal, String> {
    const EDGE: f64 = cw_sim::stimulus::EDGE;
    Ok(match wave {
        Wave::Level(volts) => Signal::Points(vec![(0.0, volts.scaled())]),
        Wave::Pwm { frequency, duty, high } => {
            Signal::Pwm { frequency: frequency.scaled(), duty: *duty, high: high.scaled() }
        }
        Wave::Sine { frequency, amplitude, offset } => Signal::Sine {
            frequency: frequency.scaled(),
            amplitude: amplitude.scaled(),
            offset: offset.as_ref().map_or(0.0, |offset| offset.scaled()),
        },
        Wave::Pulse { from, to, length } => {
            let (from, to, length) = (from.scaled(), to.scaled(), length.scaled());
            Signal::Points(vec![(0.0, from), (EDGE, to), (length, to), (length + EDGE, from)])
        }
        Wave::Ramp { from, to, length } => {
            Signal::Points(vec![(0.0, from.scaled()), (length.scaled(), to.scaled())])
        }
        Wave::File { path, text, .. } => Signal::Points(points(path, text.as_deref())?),
    })
}

/// The times and volts in a file: two numbers in each line.
fn points(path: &str, text: Option<&str>) -> Result<Steps, String> {
    let text = text.ok_or_else(|| format!("{path} was not read"))?;
    let mut points: Steps = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let mut numbers = line.split([',', ';', '\t']).map(|number| number.trim().parse::<f64>());
        let point = match (numbers.next(), numbers.next()) {
            (Some(Ok(time)), Some(Ok(volts))) => (time, volts),
            // The names of the columns, or nothing.
            _ if index == 0 || line.trim().is_empty() => continue,
            _ => return Err(format!("{path}, line {}: not a time and a voltage", index + 1)),
        };
        if points.last().is_some_and(|last| last.0 >= point.0) || point.0 < 0.0 {
            return Err(format!("{path}, line {}: the time does not go on", index + 1));
        }
        points.push(point);
    }
    if points.is_empty() {
        return Err(format!("{path} has no times and voltages"));
    }
    Ok(points)
}

/// What ngspice found: all curves at the same times.
struct Traces<'a> {
    circuit: &'a Circuit<'a>,
    emitted: &'a Emitted,
    plan: &'a Plan<'a>,
    time: Vec<f64>,
    curves: HashMap<String, Vec<f64>>,
}

/// The value of a curve between its points.
fn at(time: &[f64], values: &[f64], moment: f64) -> f64 {
    let after = time.partition_point(|t| *t < moment);
    if after == 0 || after >= time.len() {
        return values[after.min(time.len() - 1)];
    }
    let (from, to) = (time[after - 1], time[after]);
    let part = if to > from { (moment - from) / (to - from) } else { 1.0 };
    values[after - 1] + part * (values[after] - values[after - 1])
}

/// The points of a curve in a stretch of time, its ends included.
fn between(time: &[f64], values: &[f64], (from, to): (f64, f64)) -> Vec<(f64, f64)> {
    let inside = time.iter().zip(values).filter(|(t, _)| **t > from && **t < to).map(|(t, v)| (*t, *v));
    let mut points = vec![(from, at(time, values, from))];
    points.extend(inside);
    points.push((to, at(time, values, to)));
    points
}

fn mean(points: &[(f64, f64)]) -> f64 {
    let (from, to) = (points[0].0, points[points.len() - 1].0);
    if to <= from {
        return points[points.len() - 1].1;
    }
    let area = points.windows(2).map(|pair| (pair[1].0 - pair[0].0) * (pair[0].1 + pair[1].1) / 2.0);
    area.sum::<f64>() / (to - from)
}

/// Where a curve goes from low to high and back. Between the two it is what
/// it was, so that a slow or a noisy edge counts once.
fn edges(points: &[(f64, f64)], low: f64, high: f64) -> Vec<(f64, Edge)> {
    let middle = (low + high) / 2.0;
    let mut found = Vec::new();
    let mut is_high = points[0].1 > middle;
    let mut crossed = points[0].0;
    for pair in points.windows(2) {
        let [(t0, v0), (t1, v1)] = [pair[0], pair[1]];
        if (v0 <= middle) != (v1 <= middle) {
            crossed = t0 + (t1 - t0) * (middle - v0) / (v1 - v0);
        }
        if !is_high && v1 >= high {
            is_high = true;
            found.push((crossed, Edge::Rising));
        } else if is_high && v1 <= low {
            is_high = false;
            found.push((crossed, Edge::Falling));
        }
    }
    found
}

/// The rounds of a signal, from one rising edge to the next: when each ends,
/// how long it takes and how much of it is high.
fn rounds(edges: &[(f64, Edge)]) -> Vec<(f64, f64, f64)> {
    let mut rounds = Vec::new();
    let mut from = None;
    let mut fell = None;
    for (time, edge) in edges {
        match edge {
            Edge::Falling => fell = Some(*time),
            Edge::Rising => {
                if let (Some(from), Some(fell)) = (from, fell) {
                    rounds.push((*time, time - from, (fell - from) / (time - from)));
                }
                (from, fell) = (Some(*time), None);
            }
        }
    }
    rounds
}

type Found = Result<(f64, Option<String>), String>;

/// The curve that a check is about, as it is called in the plots.
fn curve_name(kind: TestKind, target: &str) -> String {
    match kind {
        TestKind::Current => format!("I({target})"),
        TestKind::Power | TestKind::Temperature => format!("P({target})"),
        _ => target.to_string(),
    }
}

/// A curve with few enough points to draw: of each stretch the lowest and the
/// highest, so that no spike is lost.
pub fn thinned(name: String, unit: Unit, time: &[f64], values: &[f64]) -> Series {
    let mut series = Series::new(name, unit);
    let points = time.len().min(values.len());
    if points <= POINTS {
        (series.x, series.y) = (time[..points].to_vec(), values[..points].to_vec());
        return series;
    }
    let (from, to) = (time[0], time[points - 1]);
    let stretch = (to - from) / (POINTS / 2 - 1) as f64;
    let mut at = 0;
    series.push(from, values[0]);
    while at < points {
        let end = time[at] + stretch;
        let next = at + time[at..points].partition_point(|time| *time < end).max(1);
        let by_value = |a: &usize, b: &usize| values[*a].total_cmp(&values[*b]);
        let low = (at..next).min_by(by_value).unwrap_or(at);
        let high = (at..next).max_by(by_value).unwrap_or(at);
        for point in [low.min(high), low.max(high)] {
            if series.x.last().is_none_or(|last| *last < time[point]) {
                series.push(time[point], values[point]);
            }
        }
        at = next;
    }
    if series.x.last().is_some_and(|last| *last < to) {
        series.push(to, values[points - 1]);
    }
    series
}

impl Traces<'_> {
    /// What there is to see of each check.
    fn plots(&self, test: &TestBlock) -> Vec<CheckPlot> {
        let mut curves = Curves::default();
        let mut drawn = Vec::new();
        // What waits for a level shows that net as a check does.
        let steps = test.steps.iter().flat_map(|step| match step {
            Step::Await(event) => {
                let actions = event.actions.iter().cloned().map(Step::Act);
                std::iter::once(Step::Check(event.check.clone())).chain(actions).collect()
            }
            other => vec![other.clone()],
        });
        let steps: Vec<Step> = steps.collect();
        for step in &steps {
            let mut draw = |name: String, unit: Unit, values: Result<Vec<f64>, String>| {
                if let Ok(values) = values
                    && curves.named.iter().all(|known| known.name != name)
                {
                    curves.named.push(thinned(name, unit, &self.time, &values));
                }
            };
            let mut net = |target: &str| {
                let name = self.circuit.name(target);
                draw(target.to_string(), Unit::Volts, name.clone().and_then(|name| self.volts(&name)));
                drawn.extend(name);
            };
            match step {
                Step::Check(check) if check.kind.is_of_net() => {
                    net(&check.target);
                    if let Some((second, _)) = &check.second {
                        net(&second.name);
                    }
                }
                Step::Check(check) => {
                    let Ok(name) = self.circuit.name(&check.target) else { continue };
                    let title = curve_name(check.kind, &check.target);
                    match check.kind {
                        TestKind::Current => draw(title, Unit::Amps, self.amps(&name)),
                        TestKind::Power | TestKind::Temperature => draw(title, Unit::Watts, self.watts(&name)),
                        _ => {}
                    }
                }
                Step::Act(action) => match &action.kind {
                    ActionKind::Drive { net: driven, .. } => net(&driven.name),
                    ActionKind::Contact { part, .. } => {
                        let steps = self.circuit.name(&part.name).ok();
                        let steps = steps.and_then(|name| self.plan.stimulus.contacts.get(&name));
                        let closed = steps.map(|steps| self.over(steps)).ok_or_else(String::new);
                        draw(format!("{} closed", part.name), Unit::Unitless, closed);
                    }
                    _ => {}
                },
                Step::Await(_) => {}
            }
        }
        for net in &self.circuit.netlist.nets {
            let lonely = net.pins.len() < 2 && !self.circuit.rails.contains_key(net.name.as_str());
            if lonely || net.name == "GND" || drawn.contains(&net.name) {
                continue;
            }
            if let Ok(volts) = self.volts(&net.name) {
                let name = crate::sim::net_label(self.circuit.netlist, &net.name);
                curves.others.push(thinned(name, Unit::Volts, &self.time, &volts));
            }
        }
        let curves = Arc::new(curves);
        let one = |(check, moment): (&Check, &Moment)| {
            let window = match (&check.when, check.kind) {
                (When::Within(time) | When::For(time), _) => (moment.now, moment.now + time.scaled()),
                (_, TestKind::Power | TestKind::Temperature | TestKind::Frequency | TestKind::Duty) => moment.last,
                (_, TestKind::Count) => (moment.counted, moment.now),
                (_, TestKind::Delay) => (0.0, moment.now),
                _ => (moment.now, moment.now),
            };
            let limit = match check.kind {
                TestKind::Node | TestKind::Current | TestKind::Power => Some(check.expected.scaled()),
                TestKind::Level => {
                    let levels = self.circuit.name(&check.target).and_then(|name| self.levels(&name, check));
                    levels.ok().map(|(low, high)| if check.expected.scaled() > 0.5 { high } else { low })
                }
                _ => check.threshold.as_ref().map(|threshold| threshold.scaled()),
            };
            CheckPlot { curves: curves.clone(), about: curve_name(check.kind, &check.target), window, limit }
        };
        test.checks().zip(&self.plan.moments).map(one).collect()
    }

    /// The voltage of a net, by what the schematic calls it.
    fn volts(&self, net: &str) -> Result<Vec<f64>, String> {
        if net == "GND" {
            return Ok(vec![0.0; self.time.len()]);
        }
        let node = self.emitted.nodes.get(net);
        let node = node.ok_or_else(|| format!("nothing that is simulated is on `{net}`"))?;
        self.node(node).ok_or_else(|| format!("no voltage of `{net}` in the simulation"))
    }

    fn node(&self, node: &str) -> Option<Vec<f64>> {
        match node {
            "0" => Some(vec![0.0; self.time.len()]),
            node => self.curves.get(&format!("v({})", node.to_lowercase())).cloned(),
        }
    }

    /// What changes in steps, at each time.
    fn over(&self, steps: &Steps) -> Vec<f64> {
        let (times, values): (Vec<f64>, Vec<f64>) = course(steps).into_iter().unzip();
        self.time.iter().map(|time| at(&times, &values, *time)).collect()
    }

    fn branch(&self, source: &str) -> Option<&Vec<f64>> {
        self.curves.get(&format!("i({})", source.to_lowercase()))
    }

    fn diode(&self, reference: &str) -> Option<&Vec<f64>> {
        let (_, name) = self.emitted.diodes.iter().find(|diode| diode.0 == reference)?;
        let asked = format!("@{}[id]", name.to_lowercase());
        self.curves.iter().find(|(name, _)| name.contains(&asked)).map(|(_, values)| values)
    }

    /// The current through a part with two ends.
    fn amps(&self, reference: &str) -> Result<Vec<f64>, String> {
        let part = self.emitted.modelled.iter().find(|part| part.reference == reference && part.one_current);
        if let Some(found) = part.and_then(|part| self.branch(&part.connections.first()?.1)) {
            return Ok(found.clone());
        }
        if let Some(found) = self.diode(reference) {
            return Ok(found.clone());
        }
        let mut halves = self.emitted.resistors.iter().filter(|part| part.reference == reference);
        if let (Some(part), None) = (halves.next(), halves.next())
            && let (Some(a), Some(b)) = (self.node(&part.nodes[0]), self.node(&part.nodes[1]))
        {
            let points = self.over(&part.ohms).into_iter().zip(a.iter().zip(b));
            return Ok(points.map(|(ohms, (a, b))| (a - b) / ohms).collect());
        }
        Err(format!("no current of `{reference}` in the simulation"))
    }

    /// What a part turns into heat.
    fn watts(&self, reference: &str) -> Result<Vec<f64>, String> {
        self.circuit.has_known_power(reference)?;
        let symbol = self.circuit.part(reference)?;
        if let Some(stated) = property(symbol, "power").and_then(watts) {
            return Ok(vec![stated; self.time.len()]);
        }
        let missing = || format!("no power of `{reference}` in the simulation");
        let mut watts = vec![0.0; self.time.len()];
        let mut add = |volts: &[f64], amps: &[f64]| {
            watts.iter_mut().zip(volts.iter().zip(amps)).for_each(|(watts, (volts, amps))| *watts += volts * amps);
        };
        if let Some(part) = self.emitted.modelled.iter().find(|part| part.reference == reference) {
            for (node, source) in &part.connections {
                add(&self.node(node).ok_or_else(missing)?, self.branch(source).ok_or_else(missing)?);
            }
            return Ok(watts);
        }
        if let Some(amps) = self.diode(reference) {
            let nets = self.circuit.nets_of(symbol);
            let [a, b] = nets.as_slice() else { return Ok(watts) };
            let (a, b) = (self.volts(a)?, self.volts(b)?);
            let across: Vec<f64> = a.iter().zip(b).map(|(a, b)| (a - b).abs()).collect();
            let amps: Vec<f64> = amps.iter().map(|amps| amps.abs()).collect();
            add(&across, &amps);
            return Ok(watts);
        }
        if SymbolInstanceKind::from_lib_id(&symbol.lib_id) == Some(SymbolInstanceKind::Contact) {
            return Err(format!("`{reference}` is a contact without loss here"));
        }
        for part in self.emitted.resistors.iter().filter(|part| part.reference == reference) {
            let (a, b) = (self.node(&part.nodes[0]).ok_or_else(missing)?, self.node(&part.nodes[1]).ok_or_else(missing)?);
            let across: Vec<f64> = a.iter().zip(b).map(|(a, b)| a - b).collect();
            let ohms = self.over(&part.ohms);
            let amps: Vec<f64> = across.iter().zip(ohms).map(|(volts, ohms)| volts / ohms).collect();
            add(&across, &amps);
        }
        Ok(watts)
    }

    fn levels(&self, net: &str, check: &Check) -> Result<(f64, f64), String> {
        self.circuit.levels_of(net, check, self.plan.stimulus.drives.get(net))
    }

    fn judge(&self, test: &TestBlock, check: &Check, moment: Moment, ambient: f64) -> Outcome {
        let name = match self.circuit.name(&check.target) {
            Ok(name) => name,
            Err(reason) => return outcome(test, check, Err(reason)),
        };
        if check.kind == TestKind::Level {
            return self.level(test, check, &name, moment);
        }
        let found = match check.kind {
            TestKind::Value => return at_value(self.circuit.lowered, test, check),
            TestKind::Node => self.volts(&name).map(|volts| self.pick(&volts, check, moment)),
            TestKind::Current => self.amps(&name).map(|amps| self.pick(&amps, check, moment)),
            TestKind::Power | TestKind::Temperature => self.watts(&name).and_then(|watts| {
                let watts = mean(&between(&self.time, &watts, moment.last));
                self.circuit.heat(check.kind, &name, watts, ambient)
            }),
            TestKind::Frequency | TestKind::Duty => self.rhythm(check, &name, moment),
            TestKind::Count => self.edges(&name, check, (moment.counted, moment.now)).map(|edges| {
                let wanted = edges.iter().filter(|(_, edge)| Some(*edge) == check.edge);
                (wanted.count() as f64, None)
            }),
            TestKind::Delay => match self.delay(check, &name, moment) {
                Ok(Some(delay)) => Ok((delay, None)),
                Ok(None) => {
                    let mut never = outcome(test, check, Ok((f64::NAN, None)));
                    if let TestResult::Fail { got, .. } = &mut never.result {
                        *got = f64::INFINITY;
                    }
                    never.note = Some("one of the two edges did not come".into());
                    return never;
                }
                Err(reason) => Err(reason),
            },
            TestKind::Console | TestKind::Bus | TestKind::Running => {
                Err(format!("`{0}` has no firmware: name it, as in `firmware {0} \"app.elf\"`", check.target))
            }
            TestKind::Level => unreachable!("done above"),
        };
        outcome(test, check, found)
    }

    /// Of a curve the value that decides, and when that was.
    fn pick(&self, values: &[f64], check: &Check, moment: Moment) -> (f64, Option<String>) {
        let right = |value: f64| matches!(verdict(value, check), TestResult::Pass(_));
        self.pick_by(values, check, moment, &right)
    }

    fn pick_by(
        &self,
        values: &[f64],
        check: &Check,
        moment: Moment,
        right: &dyn Fn(f64) -> bool,
    ) -> (f64, Option<String>) {
        let window = |length: f64| between(&self.time, values, (moment.now, moment.now + length));
        first_or_last(check, moment.now, &|length| window(length), right)
            .unwrap_or_else(|| (at(&self.time, values, moment.now), None))
    }

    fn level(&self, test: &TestBlock, check: &Check, net: &str, moment: Moment) -> Outcome {
        let found = self.volts(net).and_then(|volts| Ok((volts, self.levels(net, check)?)));
        let (volts, (low, high)) = match found {
            Ok(found) => found,
            Err(reason) => return outcome(test, check, Err(reason)),
        };
        let wants_high = check.expected.scaled() > 0.5;
        let right = |volts: f64| if wants_high { volts >= high } else { volts <= low };
        let (got, note) = self.pick_by(&volts, check, moment, &right);
        let mut found = outcome(test, check, Ok((got, note)));
        let border = if wants_high { format!("high, above {high:.3} V") } else { format!("low, below {low:.3} V") };
        found.result = match right(got) {
            true => TestResult::Pass(got),
            false => TestResult::Fail { wanted: border, got },
        };
        found
    }

    fn edges(&self, net: &str, check: &Check, window: (f64, f64)) -> Result<Vec<(f64, Edge)>, String> {
        let volts = self.volts(net)?;
        let (low, high) = self.levels(net, check)?;
        Ok(edges(&between(&self.time, &volts, window), low, high))
    }

    /// The frequency or the duty of a net.
    fn rhythm(&self, check: &Check, net: &str, moment: Moment) -> Found {
        let is_duty = check.kind == TestKind::Duty;
        let window = match &check.when {
            When::Now => moment.last,
            When::Within(time) | When::For(time) => (moment.now, moment.now + time.scaled()),
        };
        let rounds = rounds(&self.edges(net, check, window)?);
        if rounds.is_empty() {
            // It stands still.
            let (low, high) = self.levels(net, check)?;
            let still = at(&self.time, &self.volts(net)?, window.1) > (low + high) / 2.0;
            let value = if is_duty { f64::from(u8::from(still)) } else { 0.0 };
            return Ok((value, Some("without one whole round in that time".into())));
        }
        if check.when == When::Now {
            let long: f64 = rounds.iter().map(|round| round.1).sum();
            let high: f64 = rounds.iter().map(|round| round.1 * round.2).sum();
            return Ok((if is_duty { high / long } else { rounds.len() as f64 / long }, None));
        }
        let points: Vec<_> = rounds.iter().map(|(end, long, high)| (*end, if is_duty { *high } else { 1.0 / long })).collect();
        let right = |value: f64| matches!(verdict(value, check), TestResult::Pass(_));
        let found = first_or_last(check, moment.now, &|_| points.clone(), &right);
        found.ok_or_else(|| "nothing to see".into())
    }

    /// The time from the last edge of the first net to the next one of the
    /// second.
    fn delay(&self, check: &Check, first: &str, moment: Moment) -> Result<Option<f64>, String> {
        let Some((second, edge)) = &check.second else { return Ok(None) };
        let name = self.circuit.name(&second.name)?;
        let window = (0.0, moment.now);
        let from = self.edges(first, check, window)?;
        let from = from.iter().rev().find(|(_, edge)| Some(*edge) == check.edge);
        let to = self.edges(&name, check, window)?;
        Ok(from.and_then(|(from, _)| to.iter().find(|(time, found)| found == edge && time >= from).map(|(time, _)| time - from)))
    }
}

/// When a curve came to be so, on the line between its last two points. How far
/// apart these are is up to the simulator, and is not to show in the result.
fn crossing(points: &[(f64, f64)], is_so: &dyn Fn(f64) -> bool) -> f64 {
    let [.., before, after] = points else { return points.first().map_or(0.0, |point| point.0) };
    let (mut low, mut high) = (0.0, 1.0);
    for _ in 0..40 {
        let middle = (low + high) / 2.0;
        if is_so(before.1 + middle * (after.1 - before.1)) {
            high = middle;
        } else {
            low = middle;
        }
    }
    before.0 + high * (after.0 - before.0)
}

/// The value that decides a check `within` or `for` a time, and when it was:
/// `None` for one about this moment.
fn first_or_last(
    check: &Check,
    now: f64,
    window: &dyn Fn(f64) -> Vec<(f64, f64)>,
    right: &dyn Fn(f64) -> bool,
) -> Option<(f64, Option<String>)> {
    let (points, wanted) = match &check.when {
        When::Now => return None,
        When::Within(time) => (window(time.scaled()), true),
        When::For(time) => (window(time.scaled()), false),
    };
    let decides = points.iter().position(|(_, value)| right(*value) == wanted);
    let decides = decides.map(|index| (crossing(&points[..=index], &|value| right(value) == wanted), points[index].1));
    let after = |time: f64| format!("after {}", quantity(time - now, "s"));
    Some(match decides {
        Some((time, value)) => (value, Some(after(time))),
        None => (points.last()?.1, None),
    })
}

/// A `value` is the same at all times.
fn at_value(lowered: &Lowered, test: &TestBlock, check: &Check) -> Outcome {
    let one = TestBlock { steps: vec![Step::Check(check.clone())], ..test.clone() };
    let heat = |_: TestKind, _: &str| Err(String::new());
    let mut found = at_rest(lowered, None, &heat, &one).remove(0);
    found.name = outcome(test, check, Err(String::new())).name;
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slow_or_noisy_edge_counts_once() {
        let noisy = [(0.0, 0.0), (1.0, 1.4), (2.0, 1.2), (3.0, 1.6), (4.0, 3.0), (5.0, 2.0), (6.0, 3.0), (7.0, 0.0)];
        let found = edges(&noisy, 1.0, 2.0);
        assert_eq!(found.iter().map(|edge| edge.1).collect::<Vec<_>>(), [Edge::Rising, Edge::Falling]);
        assert!((found[0].0 - 2.75).abs() < 1e-9, "{found:?}");
    }

    #[test]
    fn a_crossing_lies_between_the_points() {
        let at = crossing(&[(0.0, 0.0), (1.0, 1.0), (3.0, 2.0)], &|value| value > 1.5);
        assert!((at - 2.0).abs() < 1e-9, "{at}");
        assert_eq!(crossing(&[(4.0, 9.0)], &|value| value > 1.5), 4.0);
    }

    #[test]
    fn a_thinned_curve_keeps_its_spikes_and_its_ends() {
        let time: Vec<f64> = (0..100_000).map(f64::from).collect();
        let mut values = vec![0.0; time.len()];
        values[54_321] = 7.0;
        values[77_777] = -3.0;
        let thin = thinned("a".into(), Unit::Volts, &time, &values);
        assert!(thin.len() <= POINTS + 2, "{}", thin.len());
        assert!(thin.y.contains(&7.0) && thin.y.contains(&-3.0));
        assert_eq!((thin.x[0], *thin.x.last().unwrap()), (0.0, 99_999.0));
        assert!(thin.x.windows(2).all(|pair| pair[0] < pair[1]));
    }

    #[test]
    fn a_round_has_a_length_and_a_duty() {
        let up = |time| (time, Edge::Rising);
        let down = |time| (time, Edge::Falling);
        let found = rounds(&[down(0.5), up(1.0), down(2.0), up(5.0), down(6.0), up(9.0), down(9.5)]);
        assert_eq!(found, [(5.0, 4.0, 0.25), (9.0, 4.0, 0.25)]);
    }

    #[test]
    fn a_contact_bounces_the_same_way_with_the_same_seed() {
        let of = |seed| Chance(seed).bounce(0.1, 5e-3, 1.0);
        assert_eq!(of(3), of(3));
        assert_ne!(of(3), of(4));
        for seed in 0..200 {
            let steps = of(seed);
            assert_eq!(steps[0], (0.1, 1.0));
            assert_eq!(*steps.last().unwrap(), (0.1 + 5e-3, 1.0));
            assert!(steps.windows(2).all(|pair| pair[0].0 <= pair[1].0 && pair[0].1 != pair[1].1), "{steps:?}");
            assert!(steps.len() >= 5);
        }
    }

    #[test]
    fn a_file_of_points_is_read_with_or_without_names() {
        assert_eq!(points("a.csv", Some("time,volts\n0,1\n0.5, 2\n\n")).unwrap(), [(0.0, 1.0), (0.5, 2.0)]);
        assert!(points("a.csv", Some("0,1\n0,2")).unwrap_err().contains("line 2"));
        assert!(points("a.csv", Some("0,1\n1,x")).unwrap_err().contains("line 2"));
        assert!(points("a.csv", None).is_err());
    }
}
