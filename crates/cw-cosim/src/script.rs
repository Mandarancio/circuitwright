//! What a model of a chip says in code: the formulas of its registers, and
//! the functions of its script. It reaches nothing outside, and runs only for
//! a moment.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, VecDeque};
use std::rc::Rc;

use rhai::{AST, Array, CallFnOptions, Dynamic, FuncArgs, Map, Scope};

use crate::analog::Probe;
use crate::engine::Time;

/// The most that one formula or one function of a script may do.
const WORK: u64 = 200_000;
/// So much a script may remember: the largest memory of two bytes of address.
const MOST: usize = 65_536;
/// What a formula is called inside.
const FORMULA: &str = "formula_of_a_register";

/// The functions that a bus calls, with what they get, and whether they are
/// of I2C and of SPI.
const HOOKS: [(&str, &[&str], bool, bool); 9] = [
    ("start", &[], true, true),
    ("written", &["number", "value"], true, true),
    ("ready", &["reading"], true, false),
    ("write", &["bytes"], true, false),
    ("read", &[], true, false),
    ("select", &[], false, true),
    ("bit", &["value"], false, true),
    ("byte", &["value"], false, true),
    ("deselect", &[], false, true),
];

pub type Formula = AST;

/// What formulas and functions find.
#[derive(Default)]
pub struct World {
    pub registers: RefCell<BTreeMap<u8, i64>>,
    pub inputs: RefCell<BTreeMap<String, f64>>,
    constants: RefCell<BTreeMap<String, Dynamic>>,
    /// The voltages at the pins, and the time that it is.
    pub probes: RefCell<BTreeMap<String, Probe>>,
    pub time: Cell<Time>,
    /// The bits that a script wants out on SPI.
    pub sends: RefCell<VecDeque<bool>>,
}

pub struct Script {
    engine: rhai::Engine,
    functions: AST,
    hooks: Vec<&'static str>,
    pub world: Rc<World>,
    /// What it remembers: `this`.
    state: RefCell<Dynamic>,
    /// The first thing that went wrong.
    wrong: RefCell<Option<String>>,
}

fn crc8(bytes: Array, polynomial: i64, start: i64) -> i64 {
    let bytes = bytes.iter().map(|byte| byte.as_int().unwrap_or(0) as u8);
    let shifted = |crc: u8| if crc & 0x80 != 0 { crc << 1 ^ polynomial as u8 } else { crc << 1 };
    bytes.fold(start as u8, |crc, byte| (0..8).fold(crc ^ byte, |crc, _| shifted(crc))).into()
}

impl Script {
    pub fn new(text: &str, inputs: BTreeMap<String, f64>, is_spi: bool) -> Result<Script, String> {
        let world = Rc::new(World { inputs: RefCell::new(inputs), ..World::default() });
        let mut engine = rhai::Engine::new_raw();
        engine.register_global_module(rhai::packages::Package::as_shared_module(&rhai::packages::StandardPackage::new()));
        engine.set_max_operations(WORK);
        engine.set_max_expr_depths(64, 32);
        engine.set_max_call_levels(16);
        engine.set_max_string_size(1000);
        engine.set_max_array_size(MOST);
        engine.set_max_map_size(1000);
        for word in ["eval", "while", "loop"] {
            engine.disable_symbol(word);
        }
        let here = world.clone();
        engine.register_fn("register", move |number: i64| -> i64 {
            u8::try_from(number).ok().and_then(|number| here.registers.borrow().get(&number).copied()).unwrap_or(0)
        });
        let here = world.clone();
        engine.register_fn("register", move |number: i64, value: i64| {
            let mut registers = here.registers.borrow_mut();
            if let Some(register) = u8::try_from(number).ok().and_then(|number| registers.get_mut(&number)) {
                *register = value;
            }
        });
        let here = world.clone();
        // Before it is on a circuit every pin has 1 V, to try the formulas.
        engine.register_fn("volts", move |pin: &str| here.probes.borrow().get(pin).map_or(1.0, |probe| probe.at(here.time.get())));
        let here = world.clone();
        engine.register_fn("now", move || here.time.get() as f64 * 1e3 / crate::engine::SECOND as f64);
        let here = world.clone();
        engine.register_fn("send", move |value: i64, bits: i64| {
            let mut sends = here.sends.borrow_mut();
            if sends.len() < MOST {
                sends.extend((0..bits.clamp(0, 64)).rev().map(|bit| value >> bit & 1 == 1));
            }
        });
        engine.register_fn("crc8", crc8);
        engine.register_fn("clamp", |value: f64, low: f64, high: f64| value.max(low).min(high));
        let here = world.clone();
        // What is measured goes by its name, also within functions.
        #[allow(deprecated, reason = "it is not, says its text, but may change")]
        engine.on_var(move |name, _, context| match context.scope().contains(name) {
            true => Ok(None),
            false => Ok(match here.inputs.borrow().get(name) {
                Some(value) => Some(Dynamic::from_float(*value)),
                None => here.constants.borrow().get(name).cloned(),
            }),
        });
        let functions = engine.compile(text).map_err(|error| format!("the script: {error}"))?;
        // What stands outside of the functions are its constants.
        let mut outside = Scope::new();
        engine.run_ast_with_scope(&mut outside, &functions).map_err(|error| format!("the script: {error}"))?;
        for (name, is_constant, value) in outside.iter() {
            if !is_constant {
                return Err(format!("the script: write `const {name}`, or keep it in `this.{name}`, which the functions can change"));
            }
            world.constants.borrow_mut().insert(name.into(), value);
        }
        let mut hooks = Vec::new();
        for function in functions.iter_functions() {
            let Some((name, gets, i2c, spi)) = HOOKS.iter().find(|hook| hook.0 == function.name) else { continue };
            if !(if is_spi { *spi } else { *i2c }) {
                return Err(format!("the script: `{name}` is not for {}", if is_spi { "SPI" } else { "I2C" }));
            }
            if function.params.len() != gets.len() {
                return Err(format!("the script: it is `fn {name}({})`", gets.join(", ")));
            }
            hooks.push(*name);
        }
        let state = RefCell::new(Dynamic::from_map(Map::new()));
        Ok(Script { engine, functions, hooks, world, state, wrong: RefCell::new(None) })
    }

    pub fn has(&self, hook: &str) -> bool {
        self.hooks.contains(&hook)
    }

    /// Takes a formula, which can call the functions too.
    pub fn formula(&self, text: &str) -> Result<Formula, String> {
        // As a function it has `this` too.
        let formula = self.engine.compile(format!("fn {FORMULA}() {{\n{text}\n}}"));
        let formula = formula.map_err(|error| format!("`{text}`: {}", error.err_type()))?;
        Ok(self.functions.merge(&formula))
    }

    fn run(&self, of: &AST, name: &str, gets: impl FuncArgs) -> Result<Dynamic, String> {
        let mut state = self.state.borrow_mut();
        let options = CallFnOptions::new().eval_ast(false).bind_this_ptr(&mut state);
        self.engine.call_fn_with_options::<Dynamic>(options, &mut Scope::new(), of, name, gets).map_err(|error| {
            let why = error.to_string();
            let hint = if why.contains("'this' not bound") { "; call a function that uses `this` as `this.name()`" } else { "" };
            why.replace(FORMULA, "formula") + hint
        })
    }

    pub fn evaluate(&self, formula: &Formula) -> Result<i64, String> {
        let value = self.run(formula, FORMULA, ())?;
        if let Some(value) = value.clone().try_cast::<f64>() {
            return if value.is_finite() { Ok(value.round() as i64) } else { Err(format!("it gives {value}")) };
        }
        if let Some(value) = value.clone().try_cast::<bool>() {
            return Ok(value.into());
        }
        value.as_int().map_err(|kind| format!("it gives no number but {kind}"))
    }

    /// Calls a function of the script, if it has it.
    pub fn call(&self, hook: &str, gets: impl FuncArgs) -> Result<Dynamic, String> {
        if !self.has(hook) {
            return Ok(Dynamic::UNIT);
        }
        self.run(&self.functions, hook, gets).map_err(|why| format!("`{hook}`: {why}"))
    }

    /// The same while it runs: what goes wrong is kept.
    pub fn on(&self, hook: &str, gets: impl FuncArgs) {
        let _ = self.ask(hook, gets);
    }

    fn ask(&self, hook: &str, gets: impl FuncArgs) -> Dynamic {
        self.call(hook, gets).unwrap_or_else(|why| {
            self.fails(why);
            Dynamic::UNIT
        })
    }

    fn fails(&self, why: String) {
        self.wrong.borrow_mut().get_or_insert(why);
    }

    pub fn wrong(&self) -> Option<String> {
        self.wrong.borrow().clone()
    }

    /// It may answer: a script without a word about it always does.
    pub fn ready(&self, reading: bool) -> bool {
        !self.has("ready") || self.ask("ready", (reading,)).as_bool().unwrap_or_else(|kind| {
            self.fails(format!("`ready` gives neither true nor false but {kind}"));
            false
        })
    }

    /// The bytes that it gives to who reads.
    pub fn read(&self) -> Vec<u8> {
        let given = self.ask("read", ());
        if given.is_unit() {
            return Vec::new();
        }
        let given = given.into_array().and_then(|bytes| bytes.iter().map(|byte| byte.as_int().map(|byte| byte as u8)).collect());
        given.unwrap_or_else(|kind| {
            self.fails(format!("`read` gives no list of bytes but {kind}"));
            Vec::new()
        })
    }
}
