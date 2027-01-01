//! The firmware as it runs in the window: the lights and the buttons on the
//! schematic, the console and the traces.

use std::collections::{BTreeMap, BTreeSet};

use std::sync::mpsc::{Receiver, TryRecvError, channel};

use cw_build::live::{Live, PAST, Trace};
use cw_build::toolchain::{Built, Problem, Recipe};
use cw_lang::Diagnostic;
use cw_core::schematic::{Item, Schematic};
use cw_sim::series::{Series, Unit};
use eframe::egui::{self, Color32, RichText, Sense, Ui, vec2};

use crate::drawing::Drawing;
use crate::nav::Nav;
use crate::theme;

/// The current at which a light is as bright as it is drawn, in amperes.
const BRIGHT: f64 = 0.005;
/// The speeds to choose from.
const SPEEDS: [(Option<f64>, &str); 6] = [
    (Some(0.0), "Paused"),
    (Some(0.01), "1 % of real time"),
    (Some(0.1), "10 % of real time"),
    (Some(1.0), "Real time"),
    (Some(10.0), "10 times real time"),
    (None, "As fast as it goes"),
];
/// How far back the traces are drawn, in seconds.
const SPANS: [(f64, &str); 4] = [(0.01, "10 ms"), (0.1, "100 ms"), (1.0, "1 s"), (PAST, "10 s")];

/// The run of the firmware, and what the user has set for it.
#[derive(Debug)]
pub struct LiveState {
    live: Option<Live>,
    /// Whether the circuit is no longer the one that runs.
    pub outdated: bool,
    speed: Option<f64>,
    /// Whether debuggers may look into the chips, and how the last launch file
    /// went.
    debug: bool,
    launch: Option<Result<String, String>>,
    traced: BTreeSet<String>,
    span: f64,
    /// The chip whose console is shown, whether all are, and the lines for
    /// them.
    chip: String,
    together: bool,
    lines: BTreeMap<String, String>,
    /// The button that the mouse holds down.
    held: Option<String>,
    /// The colours of the lights that name one.
    colours: BTreeMap<String, Color32>,
    chips: BTreeSet<String>,
    /// The build of the firmware, while it goes on, and how the last went.
    building: Option<Receiver<Built>>,
    built: Option<Result<String, String>>,
    /// What the compiler said in the last build.
    pub problems: Vec<Problem>,
    /// Whether to run what is being built.
    then_run: bool,
    pub timing: TimingState,
}

impl Default for LiveState {
    fn default() -> Self {
        Self {
            live: None,
            outdated: false,
            speed: Some(1.0),
            debug: false,
            launch: None,
            traced: BTreeSet::new(),
            span: 1.0,
            chip: String::new(),
            together: false,
            lines: BTreeMap::new(),
            held: None,
            colours: BTreeMap::new(),
            chips: BTreeSet::new(),
            building: None,
            built: None,
            problems: Vec::new(),
            then_run: false,
            timing: TimingState::default(),
        }
    }
}

/// The check of the FPGAs' timing, while it goes on, and what the last found.
#[derive(Debug, Default)]
pub struct TimingState {
    going: Option<Receiver<Found>>,
    found: Option<Result<String, String>>,
    /// Whether a clock is too slow.
    slow: bool,
}

type Found = Result<(Vec<cw_build::timing::Timing>, Vec<Diagnostic>), String>;

impl TimingState {
    pub fn runs(&self) -> bool {
        self.going.is_some()
    }

    /// `texts` are those of the files of the code.
    pub fn start(&mut self, ctx: &egui::Context, lowered: cw_doc::Lowered, texts: Vec<String>) {
        let (sender, receiver) = channel();
        (self.going, self.found) = (Some(receiver), None);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
            // The window may be gone by now.
            let _ = sender.send(cw_build::timing::all(&lowered, &texts));
            ctx.request_repaint();
        });
    }

    /// Takes in the end of it. Returns the problems that it found.
    pub fn poll(&mut self) -> Vec<Diagnostic> {
        let found = match self.going.as_ref().map(Receiver::try_recv) {
            None | Some(Err(TryRecvError::Empty)) => return Vec::new(),
            Some(Ok(found)) => found,
            Some(Err(TryRecvError::Disconnected)) => Err("The check of the timing broke off".into()),
        };
        self.going = None;
        let (told, problems) = match found {
            Ok((timings, problems)) => {
                self.slow = timings.iter().any(|timing| timing.clocks.iter().any(|clock| !clock.is_met()));
                let told: Vec<String> = timings.iter().map(|timing| timing.told()).collect();
                (Ok(told.join(". ")), problems)
            }
            Err(why) => (Err(why), Vec::new()),
        };
        self.found = Some(told);
        problems
    }
}

/// What the schematic shows of it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Glow {
    /// How bright each light is, 0 to 1.
    pub lamps: BTreeMap<String, f32>,
    /// Of those whose value names one.
    pub colours: BTreeMap<String, Color32>,
    pub contacts: BTreeMap<String, bool>,
    /// The chips that run, whose own light is a small part of them.
    pub chips: BTreeSet<String>,
}

/// A light that does not say its colour.
const LAMP: Color32 = Color32::from_rgb(255, 84, 60);

/// The colour that the value of a light names, as in `led "green"`.
fn colour_of(value: &str) -> Option<Color32> {
    let value = value.to_lowercase();
    let known = [
        ("red", [255, 60, 48]),
        ("green", [72, 255, 96]),
        ("blue", [72, 128, 255]),
        ("yellow", [255, 214, 64]),
        ("amber", [255, 170, 40]),
        ("orange", [255, 140, 40]),
        ("white", [255, 250, 235]),
    ];
    let mut words = value.split(|c: char| !c.is_alphabetic());
    words.find_map(|word| known.iter().find(|(name, _)| *name == word)).map(|(_, [r, g, b])| Color32::from_rgb(*r, *g, *b))
}

impl Glow {
    pub fn colour(&self, lamp: &str) -> Color32 {
        self.colours.get(lamp).copied().unwrap_or(LAMP)
    }

    /// The same for the 3D view: the lights, and the contacts that are closed.
    pub fn in_3d(&self) -> Vec<cw_view3d::Glow> {
        let rgb = |colour: Color32| [colour.r(), colour.g(), colour.b()];
        let lamps = self.lamps.iter().filter(|(part, _)| !self.chips.contains(*part)).map(|(part, bright)| {
            cw_view3d::Glow { part: part.clone(), colour: rgb(self.colour(part)), bright: *bright, halo: true }
        });
        let contacts = self.contacts.iter().map(|(part, closed)| {
            cw_view3d::Glow { part: part.clone(), colour: rgb(theme::GOOD), bright: if *closed { 0.6 } else { 0.0 }, halo: false }
        });
        lamps.chain(contacts).collect()
    }
}

impl LiveState {
    pub fn start(&mut self, lowered: cw_doc::Lowered) {
        let coloured = |symbol: &cw_core::schematic::SymbolInstance| {
            let value = symbol.properties.iter().find(|property| property.name == "Value")?;
            Some((cw_thermal::reference_of(symbol), colour_of(&value.value)?))
        };
        self.chips = cw_build::firmware::chips(&lowered).into_iter().collect();
        self.colours = lowered.netlist.symbols.iter().filter_map(coloured).collect();
        let live = Live::start(lowered);
        live.speed(self.speed);
        live.watch(self.traced.iter().cloned().collect());
        live.debug(self.debug.then_some(cw_build::debug::PORT));
        (self.live, self.outdated, self.held) = (Some(live), false, None);
    }

    /// Builds firmware on a thread. The run takes up the new program itself.
    pub fn build(&mut self, ctx: &egui::Context, recipes: Vec<Recipe>, then_run: bool) {
        let (sender, receiver) = channel();
        (self.building, self.built, self.then_run) = (Some(receiver), None, then_run);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let (mut told, mut problems) = (Ok(Vec::new()), Vec::new());
            for recipe in &recipes {
                let done = cw_build::toolchain::build(recipe);
                for problem in done.problems {
                    // Two chips may have the same source.
                    if !problems.contains(&problem) {
                        problems.push(problem);
                    }
                }
                told = told.and_then(|mut told| done.told.map(|one| {
                    told.push(one);
                    told
                }));
                if told.is_err() {
                    break;
                }
            }
            // The window may be gone by now.
            let _ = sender.send(Built { told: told.map(|told| told.join(". ")), problems });
            ctx.request_repaint();
        });
    }

    pub fn is_building(&self) -> bool {
        self.building.is_some()
    }

    /// Takes in the end of a build. Returns whether to run what it made; what
    /// runs already takes that up by itself.
    pub fn poll(&mut self) -> bool {
        match self.building.as_ref().map(Receiver::try_recv) {
            Some(Err(TryRecvError::Empty)) => return false,
            Some(Ok(done)) => (self.built, self.problems) = (Some(done.told), done.problems),
            Some(Err(TryRecvError::Disconnected)) => self.built = Some(Err("The build broke off".into())),
            None => return false,
        }
        self.building = None;
        std::mem::take(&mut self.then_run) && !self.is_on() && matches!(self.built, Some(Ok(_)))
    }

    /// Why what runs has stopped, or did not begin.
    pub fn error(&self) -> Option<String> {
        self.live.as_ref()?.state().error.clone()
    }

    /// Tells how the build went. Returns the guide that the user asks for.
    pub fn told(&self, ui: &mut Ui) -> Option<&'static str> {
        let state = self.live.as_ref().and_then(|live| live.state().error.clone());
        let mut wanted = None;
        for (good, text) in self.built.iter().map(|built| match built {
            Ok(told) => (true, told.clone()),
            Err(why) => (false, why.clone()),
        }).chain(self.timing.found.iter().map(|found| match found {
            Ok(told) => (!self.timing.slow, told.clone()),
            Err(why) => (false, why.clone()),
        })).chain(state.map(|why| (false, why))) {
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(if good { theme::GOOD } else { theme::BAD }, &text);
                if let Some(goal) = cw_core::tools::goal_of(&text).filter(|_| !good)
                    && ui.button("Set it up…").clicked()
                {
                    wanted = Some(goal);
                }
            });
        }
        wanted
    }

    pub fn stop(&mut self) {
        self.live = None;
    }

    pub fn is_on(&self) -> bool {
        self.live.is_some()
    }

    /// How fast it runs, in a few words.
    pub fn pace(&self) -> Option<String> {
        let live = self.live.as_ref()?;
        let state = live.state();
        Some(match self.speed {
            _ if state.error.is_some() && state.time == 0.0 => "stopped".into(),
            Some(most) if most <= 0.0 => "paused".into(),
            _ if state.debug.values().any(|debug| debug.halted) => "stopped by the debugger".into(),
            _ => format!("{}× real time", rounded(state.speed)),
        })
    }

    /// What there is to see on the schematic.
    pub fn glow(&self) -> Option<Glow> {
        let state = self.live.as_ref()?.state();
        let bright = |amps: &f64| (amps / BRIGHT).clamp(0.0, 1.0).sqrt() as f32;
        let lamps = state.lamps.iter().map(|(name, amps)| (name.clone(), bright(amps))).collect();
        Some(Glow { lamps, colours: self.colours.clone(), contacts: state.contacts.clone(), chips: self.chips.clone() })
    }

    fn contact(&mut self, part: &str, closed: bool) {
        if let Some(live) = &self.live {
            live.contact(part, closed);
        }
    }

    /// The button or switch under the pointer, and whether it stays as it is
    /// put.
    pub fn over(&self, ui: &Ui, rect: egui::Rect, nav: &Nav, schematic: &Schematic, drawing: &Drawing) -> Option<(String, bool)> {
        let live = self.live.as_ref()?;
        // Not through a menu or a dialog over it.
        let pointer = ui.input(|input| input.pointer.hover_pos()).filter(|_| ui.rect_contains_pointer(rect))?;
        let at = nav.to_document(rect, pointer);
        let state = live.state();
        schematic.items.iter().find_map(|item| {
            let Item::Symbol(symbol) = item else { return None };
            let reference = cw_thermal::reference_of(symbol);
            if !state.contacts.contains_key(&reference) {
                return None;
            }
            let extent = crate::canvas::extent(symbol, drawing);
            let is_in = (extent.min.x.0..=extent.max.x.0).contains(&at.x.0) && (extent.min.y.0..=extent.max.y.0).contains(&at.y.0);
            is_in.then(|| (reference, is_switch(symbol)))
        })
    }

    /// The same for a part under the pointer in the 3D view.
    pub fn contact_of(&self, part: &str, schematic: &Schematic) -> Option<(String, bool)> {
        let is_known = self.live.as_ref()?.state().contacts.contains_key(part);
        let stays = schematic.items.iter().any(|item| {
            matches!(item, Item::Symbol(symbol) if is_switch(symbol) && cw_thermal::reference_of(symbol) == part)
        });
        is_known.then(|| (part.to_string(), stays))
    }

    /// Lets the mouse press what it is on. Says whether it did, for the click
    /// to mean nothing else.
    pub fn press(&mut self, ui: &Ui, over: Option<(String, bool)>) -> bool {
        let (pressed, released, stays) =
            ui.input(|input| (input.pointer.primary_pressed(), input.pointer.primary_released(), input.modifiers.shift));
        if released && let Some(part) = self.held.take() {
            self.contact(&part, false);
            return true;
        }
        let Some((part, is_switch)) = over else { return false };
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        if pressed {
            let closed = self.live.as_ref().is_some_and(|live| live.state().contacts.get(&part) == Some(&true));
            if is_switch || stays || closed {
                self.contact(&part, !closed);
            } else {
                self.contact(&part, true);
                self.held = Some(part);
            }
        }
        true
    }

    /// Whether the mouse holds a button down.
    pub fn holds(&self) -> bool {
        self.held.is_some()
    }
}

/// Whether it stays as it is put, unlike a button.
fn is_switch(symbol: &cw_core::schematic::SymbolInstance) -> bool {
    symbol.lib_id.ends_with("SW_SPST")
}

fn rounded(speed: f64) -> String {
    match speed {
        speed if speed >= 10.0 => format!("{speed:.0}"),
        speed if speed >= 0.095 => format!("{speed:.1}"),
        speed => format!("{speed:.2}"),
    }
}

/// The light of a lamp, under its symbol.
pub fn paint_glow(painter: &egui::Painter, body: egui::Rect, colour: Color32, bright: f32) {
    if bright < 0.02 {
        return;
    }
    let radius = body.size().max_elem().max(12.0);
    for ring in 1..=8 {
        let part = ring as f32 / 8.0;
        painter.circle_filled(body.center(), radius * part, colour.gamma_multiply(0.16 * bright));
    }
}

/// What can be set for the run, in the head of its view.
pub fn controls(ui: &mut Ui, state: &mut LiveState) {
    let Some(live) = &state.live else { return };
    if ui.button("Reset").on_hover_text("Reset all chips, as their reset pins do").clicked() {
        live.reset();
    }
    let name = SPEEDS.iter().find(|speed| speed.0 == state.speed).map_or("", |speed| speed.1);
    let mut chosen = state.speed;
    egui::ComboBox::from_id_salt("speed").selected_text(name).width(125.0).show_ui(ui, |ui| {
        for (speed, name) in SPEEDS {
            ui.selectable_value(&mut chosen, speed, name);
        }
    });
    if chosen != state.speed {
        state.speed = chosen;
        live.speed(chosen);
    }
    let hint = "Let GDB on this computer look into the programs: breakpoints, steps and variables";
    if ui.toggle_value(&mut state.debug, "Debug").on_hover_text(hint).changed() {
        live.debug(state.debug.then_some(cw_build::debug::PORT));
        state.launch = None;
    }
    let time = live.state().time;
    // The view may be narrow, and the bar of the window has it in full.
    let pace = state.pace().unwrap_or_default();
    ui.weak(format!("{time:.2} s, {}", pace.trim_end_matches(" real time"))).on_hover_text(&pace);
    if state.outdated {
        ui.colored_label(theme::WARN, "Older than the code: start it again");
    }
}

/// How a debugger gets to each chip.
fn debuggers(ui: &mut Ui, live: &Live, launch: &mut Option<Result<String, String>>, root: Option<&std::path::Path>) {
    let all = live.state().debug.clone();
    for (chip, debug) in &all {
        ui.horizontal_wrapped(|ui| {
            ui.strong(chip);
            match (debug.connected, debug.halted) {
                (true, true) => ui.colored_label(theme::WARN, "stopped by the debugger, and the whole board with it"),
                (true, false) => ui.colored_label(theme::GOOD, "the debugger is connected"),
                _ => ui.weak(format!("GDB finds it at {}", debug.address)),
            };
            if !debug.connected && ui.button("Copy the command").on_hover_text("The line that starts GDB, for a terminal").clicked() {
                ui.ctx().copy_text(cw_build::debug::line(&debug.program, &debug.address));
            }
        });
    }
    if let Some(root) = root.filter(|_| !all.is_empty()) {
        ui.horizontal_wrapped(|ui| {
            let hint = "Writes .vscode/launch.json into the project, for the C/C++ extension. What else is in that file stays";
            if ui.button("Set up VS Code").on_hover_text(hint).clicked() {
                let target = |(chip, debug): (&String, &cw_build::live::Debug)| cw_build::debug::Target {
                    chip: chip.clone(),
                    program: debug.program.clone(),
                    address: debug.address.clone(),
                };
                let targets: Vec<_> = all.iter().map(target).collect();
                *launch = Some(cw_build::debug::launch(root, &targets).map(|file| format!("Wrote {}", file.display())));
            }
            match launch {
                Some(Ok(told)) => drop(ui.colored_label(theme::GOOD, told.as_str())),
                Some(Err(why)) => drop(ui.colored_label(theme::BAD, why.as_str())),
                None => {}
            }
        });
    }
}

/// The body of the view, while it runs. `root` is the folder of the project.
pub fn show(ui: &mut Ui, state: &mut LiveState, net: Option<&str>, root: Option<&std::path::Path>) {
    let Some(live) = &state.live else { return };
    debuggers(ui, live, &mut state.launch, root);
    let mut orders: Vec<(String, bool)> = Vec::new();
    let mut turned: Option<(String, f64)> = None;
    let mut felt: Option<(String, String, f64)> = None;
    let (nets, traces) = {
        let shown = live.state();
        if shown.building {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Building the design of the FPGA…");
            });
        }
        for trouble in &shown.troubles {
            ui.colored_label(theme::WARN, trouble);
        }
        ui.horizontal_wrapped(|ui| {
            for (part, closed) in &shown.contacts {
                let button = egui::Button::new(part).selected(*closed).sense(Sense::click_and_drag());
                let hint = "Press it for as long as the mouse is down. With Shift, or for a switch, it stays";
                let response = ui.add(button).on_hover_text(hint);
                let (pressed, stays) = ui.input(|input| (input.pointer.primary_pressed(), input.modifiers.shift));
                if response.is_pointer_button_down_on() && pressed {
                    orders.push((part.clone(), stays));
                }
            }
            for (part, at) in &shown.pots {
                let mut percent = at * 100.0;
                let slider = egui::Slider::new(&mut percent, 0.0..=100.0).suffix(" %").fixed_decimals(0).text(part);
                if ui.add(slider).changed() {
                    turned = Some((part.clone(), percent / 100.0));
                }
            }
            for ((chip, name), sense) in &shown.senses {
                let mut value = sense.value;
                let unit = if sense.unit.is_empty() { String::new() } else { format!(" {}", sense.unit) };
                let slider = egui::Slider::new(&mut value, sense.range[0]..=sense.range[1]).suffix(unit).text(format!("{chip} {name}"));
                if ui.add(slider).on_hover_text("What the model of this chip measures").changed() {
                    felt = Some((chip.clone(), name.clone(), value));
                }
            }
            for (part, amps) in &shown.lamps {
                let (rect, _) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
                let bright = (amps / BRIGHT).clamp(0.0, 1.0).sqrt() as f32;
                ui.painter().circle_filled(rect.center(), 5.0, theme::GRID);
                ui.painter().circle_filled(rect.center(), 5.0, Color32::from_rgb(255, 84, 60).gamma_multiply(bright));
                ui.label(part).on_hover_text(cw_build::sim::quantity(*amps, "A"));
            }
        });
        let nets: Vec<String> = shown.volts.keys().filter(|net| *net != "GND").cloned().collect();
        let first = shown.time - state.span;
        let traces: Vec<Series> = shown.traces.iter().map(|(net, trace)| series(net, trace, first.max(0.0), shown.time)).collect();
        (nets, traces)
    };
    for (part, stays) in orders {
        let closed = live.state().contacts.get(&part) == Some(&true);
        live.contact(&part, !closed);
        if !stays && !closed {
            state.held = Some(part);
        }
    }
    if let Some((part, to)) = turned {
        live.set(&part, to);
    }
    if let Some((chip, name, to)) = felt {
        live.feel(&chip, &name, to);
    }
    if ui.input(|input| input.pointer.primary_released())
        && let Some(part) = state.held.take()
    {
        live.contact(&part, false);
    }

    ui.separator();
    let mut watch = false;
    ui.horizontal(|ui| {
        ui.menu_button("Traces", |ui| {
            egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                for net in nets.iter().filter(|net| uuid::Uuid::parse_str(net).is_err()) {
                    let mut on = state.traced.contains(net);
                    if ui.checkbox(&mut on, net).changed() {
                        watch = true;
                        if on { state.traced.insert(net.clone()) } else { state.traced.remove(net) };
                    }
                }
            });
        });
        if let Some(net) = net.filter(|net| !state.traced.contains(*net) && nets.iter().any(|known| known == net)) {
            let title = if uuid::Uuid::parse_str(net).is_ok() { "the net picked" } else { net };
            if ui.button(format!("Trace {title}")).clicked() {
                state.traced.insert(net.into());
                watch = true;
            }
        }
        if !state.traced.is_empty() {
            for (span, name) in SPANS {
                ui.selectable_value(&mut state.span, span, name);
            }
        } else {
            ui.weak("Pick a net in the schematic, or here, to see its voltage");
        }
    });
    if watch {
        live.watch(state.traced.iter().cloned().collect());
    }
    // The console has what the curves leave, and a third at least.
    let room = ui.available_height();
    let each = (room * 0.6 / traces.len().max(1) as f32 - 26.0).clamp(60.0, 130.0);
    if !traces.is_empty() {
        egui::ScrollArea::vertical().id_salt("traces").max_height(room * 0.62).show(ui, |ui| {
            crate::sim::traces_ui(ui, &traces, each);
        });
        ui.separator();
    }
    consoles(ui, live, &mut state.chip, &mut state.together, &mut state.lines);
}

/// What follows a chip's name for what goes over its bus.
const BUS: &str = " bus";

/// What each chip says, with what there is to do to it alone.
fn consoles(ui: &mut Ui, live: &Live, chip: &mut String, together: &mut bool, lines: &mut BTreeMap<String, String>) {
    let chips = live.chips();
    let mut all = chips.to_vec();
    all.extend(live.state().passed.keys().map(|name| format!("{name}{BUS}")));
    if !all.contains(chip) {
        *chip = all.first().cloned().unwrap_or_default();
    }
    ui.horizontal(|ui| {
        ui.label("Console");
        for name in &all {
            let tab = ui.selectable_label(*name == *chip && !*together, name);
            let tab = if name.ends_with(BUS) { tab.on_hover_text("What goes over I2C and SPI, a line for each transfer") } else { tab };
            if tab.clicked() {
                (*chip, *together) = (name.clone(), false);
            }
        }
        if chips.len() > 1 {
            ui.toggle_value(together, "Side by side").on_hover_text("The consoles of all chips at once");
        }
    });
    if *together && chips.len() > 1 {
        ui.columns(chips.len(), |columns| {
            for (ui, chip) in columns.iter_mut().zip(chips) {
                ui.push_id(chip, |ui| console(ui, live, chip, lines));
            }
        });
    } else {
        console(ui, live, chip, lines);
    }
}

/// What can be done to one chip, while the others go on.
fn chip_bar(ui: &mut Ui, live: &Live, chip: &str) {
    let (is_off, crashed) = {
        let state = live.state();
        (state.off.contains(chip), state.stopped.iter().any(|name| name == chip))
    };
    ui.horizontal(|ui| {
        ui.strong(chip);
        let (word, hint) = if is_off { ("Start", "Start this chip anew") } else { ("Stop", "Hold this chip in reset, while the others go on") };
        if ui.small_button(word).on_hover_text(hint).clicked() {
            live.power(chip, is_off);
        }
        if ui.add_enabled(!is_off, egui::Button::new("Reset").small()).on_hover_text("Reset this chip, while the others go on").clicked() {
            live.reset_one(chip);
        }
        match (is_off, crashed) {
            (true, _) => drop(ui.weak("stopped")),
            (_, true) => drop(ui.colored_label(theme::BAD, "crashed")),
            _ => {}
        }
    });
}

fn console(ui: &mut Ui, live: &Live, chip: &str, lines: &mut BTreeMap<String, String>) {
    let bus = chip.strip_suffix(BUS);
    // With one chip the head of the view does all that.
    if bus.is_none() && live.chips().len() > 1 {
        chip_bar(ui, live, chip);
    }
    let height = (ui.available_height() - if bus.is_some() { 0.0 } else { 34.0 }).max(40.0);
    egui::Frame::NONE.fill(theme::CANVAS).inner_margin(6.0).show(ui, |ui| {
        let scroll = egui::ScrollArea::vertical().id_salt("console").stick_to_bottom(true).auto_shrink(false);
        // Or it takes the room of the line below it in a low view.
        let scroll = scroll.min_scrolled_height(0.0);
        scroll.max_height(height - 12.0).show(ui, |ui| {
            let shown = live.state();
            let said = bus.map_or_else(|| shown.said.get(chip), |chip| shown.passed.get(chip));
            let said = said.map(String::as_str).unwrap_or_default();
            // Only the end of it: all is laid out anew in each frame.
            let from = said.len().saturating_sub(8000);
            let from = (from..=said.len()).find(|at| said.is_char_boundary(*at)).unwrap_or(0);
            let text = RichText::new(&said[from..]).monospace();
            ui.add(egui::Label::new(text).wrap().selectable(true));
        });
    });
    if bus.is_some() {
        return;
    }
    let line = lines.entry(chip.to_string()).or_default();
    ui.horizontal(|ui| {
        let width = ui.available_width() - 60.0;
        let hint = format!("A line for {chip}");
        let field = ui.add(egui::TextEdit::singleline(line).font(egui::TextStyle::Monospace).hint_text(hint).desired_width(width));
        let entered = field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
        if ui.button("Send").clicked() || entered {
            live.send(chip, &format!("{line}\n"));
            line.clear();
            field.request_focus();
        }
    });
}

/// The stairs that a digital net makes, from one time to another.
fn series(net: &str, trace: &Trace, from: f64, to: f64) -> Series {
    let (mut x, mut y) = (vec![from], Vec::new());
    let start = trace.partition_point(|(at, _)| *at <= from).saturating_sub(1);
    let mut last = trace.get(start).and_then(|(_, volts)| *volts).unwrap_or(0.0);
    y.push(last);
    for (at, volts) in trace[start.min(trace.len())..].iter().filter(|(at, _)| *at > from && *at <= to) {
        let volts = volts.unwrap_or(0.0);
        x.extend([*at, *at]);
        y.extend([last, volts]);
        last = volts;
    }
    x.push(to);
    y.push(last);
    cw_build::bench::thinned(net.into(), Unit::Volts, &x, &y)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_trace_is_drawn_as_stairs() {
        let trace = vec![(0.0, Some(0.0)), (1.0, Some(3.3)), (2.0, None)];
        let drawn = series("light", &trace, 0.5, 3.0);
        assert_eq!(drawn.x, [0.5, 1.0, 1.0, 2.0, 2.0, 3.0]);
        assert_eq!(drawn.y, [0.0, 0.0, 3.3, 3.3, 0.0, 0.0]);
    }

    #[test]
    fn what_is_missing_has_its_guide() {
        let verilator = "the design of U1: Verilator, which reads designs, is not found: see Settings, Tools";
        assert_eq!(cw_core::tools::goal_of(verilator), Some("fpga"));
        assert_eq!(cw_core::tools::goal_of("the design of U1: GHDL, which reads VHDL, is not found: see Settings, Tools"), Some("vhdl"));
        let cmake = "CMake is needed to build firmware, and is not found: see Settings, Tools";
        assert_eq!(cw_core::tools::goal_of(cmake), Some("firmware"));
        assert_eq!(cw_core::tools::goal_of("main.c:3: error: expected ';'"), None);
    }

    #[test]
    fn a_speed_is_told_shortly() {
        assert_eq!([12.34, 1.0, 0.4567, 0.012].map(rounded), ["12", "1.0", "0.5", "0.01"]);
    }
}
