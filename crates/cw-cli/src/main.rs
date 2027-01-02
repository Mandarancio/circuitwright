//! `circuitwright-cli`: headless command-line interface.
//!
//! Every run prints exactly one JSON document: the result on stdout, or on
//! failure an error object on stderr. A failed command exits 1; a command
//! line that does not parse exits 2.

mod apply;
mod code;
mod error;
mod fmt;
mod mcp;
mod netlist;
mod part;
mod project;
mod behaviour;
mod rule;
mod symbol;

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use serde_json::{Value, json};

use apply::ChangeSetSource;
use cw_build::export::Extras;
use part::PartCommand;
use project::BoardCommand;
use behaviour::ModelCommand;
use rule::RuleCommand;
use symbol::SymbolCommand;

/// Exit code of a command that failed.
const FAILURE: u8 = 1;
/// Exit code of a command line that does not parse.
const USAGE: u8 = 2;

const USAGE_TEXT: &str = "usage: circuitwright-cli [--project <dir|.ecl|.kicad_pro>] <command> [args]

circuit code:
  new <name> [--firmware]          start a project in the folder <name>, with
                                   --firmware one with a program in it
  program                          whether the project is electronics only or
                                   has programs, and which chips take one
  program add <part> [--file <program>]
                                   give a chip a program: one of yours, or
                                   files to start from that know its pins
  program remove <part>            take it out of the code; its files stay
  program build                    build the firmware with CMake, Cargo, Arduino
                                   or ESP-IDF, where its source is beside it
  program debug [--port <n>]       run the programs on the circuit and let GDB
                                   look into them, until it is stopped; what
                                   they say goes to stderr
  program timing                   the fastest clock of an FPGA's design, by
                                   Yosys and nextpnr
  tools                            the other programs: which are there, what
                                   each is for, and how to install the rest
  tools try <purpose>              build and run something small with them:
                                   simulation, kicad, firmware, avr, stm32, esp32,
                                   fpga, vhdl or timing
  import <KiCad project> <folder>  make a project of code from one of KiCad:
                                   its circuit, its board and its tracks
  check [--kicad] [--strict]       look for errors, broken design rules and
                                   connections without a track; --kicad has
                                   KiCad check it too, --strict fails when a
                                   connection has no track
  sim [--csv <dir>]                simulate: operating point, curves, heat and
                                   tests; --csv writes the curves as tables
  test                             run the tests, and fail if one does
  build [--out <dir>] [--gerbers] [--glb]
                                   write the KiCad schematic and board, the
                                   netlist and the list of parts to build/;
                                   Gerbers and a 3D model need KiCad
  export [--out <dir>] [--force]   write a KiCad project to go on with: with
                                   design rules and libraries, to kicad/. One
                                   changed in KiCad since is only replaced
                                   with --force

  formats                          the standard boards and cases, with their
                                   sizes in mm
  stackups                         what boards can be made of: the makers',
                                   the project's and your own
  fmt [--check] <file.ecl>...      lay out code; with --check only say which
                                   files are not, and fail if there are any
  guide                            the guide to the language, in Markdown
  rule list                        the linter's rules, and those that wait for
                                   approval with what they would warn of
  rule show <name>                 the text of a rule
  rule guide                       how a rule is written, in Markdown
  rule propose <name> <file>|-     suggest a rule for the project; it does
                                   nothing until it is approved
  rule learn <design> [--part <name>]
                                   suggest rules from a design that works: a
                                   KiCad project or sheet, or .ecl code
  rule extract <file.pdf|https://…> [--part <name>] [--pages 3-5,9]
                                   suggest rules from a data sheet, which is
                                   fetched to datasheets/ if need be; its pages
                                   go to the language model of the assistant's
                                   settings
  datasheet <file.pdf|https://…> [--part <name>] [--pages 3-5,9]
                                   the pages that say what goes around a chip
  rule approve|reject <name>       put a suggested rule in force, or delete it
  model list                       the models of chips on I2C and SPI that the code
                                   uses, and those that wait for approval
  model guide                      how a model is written, in Markdown
  model propose <name> <file>|-    suggest a model; nothing uses it until it is
                                   approved
  model extract <file.pdf|https://…> [--part <name>] [--pages 3-5,9]
                                   draft the model of a chip from its data sheet,
                                   whose pages go to the language model as with
                                   rule extract
  model approve|reject <name>      put it in models/, or delete it
  mcp                              serve an AI assistant on stdin and stdout, by
                                   the Model Context Protocol
  lsp                              serve an editor on stdin and stdout by the
                                   Language Server Protocol

parts:
  part search <words> [--footprints]
                                   look in the libraries of KiCad, the user and
                                   the project
  part show <library:name>         its pins, data sheet and footprints
  part online <words>              look among the parts of JLCPCB and LCSC; the
                                   words are sent to jlcsearch.tscircuit.com
  part sites <words>               the pages of SnapMagic, Ultra Librarian and
                                   others for a part, to open in a browser
  part import <file|https://…> [--mine]
                                   copy KiCad symbols and footprints, or a .zip
                                   of them, to the project's folder library, or
                                   with --mine to the user's own
  part fetch <C number> [--mine]   copy the drawings of EasyEDA for a part of
                                   LCSC; its licence is to be accepted first

either kind of project:
  netlist [--format json|sexpr]    the netlist: JSON nets and components, or
                                   KiCad's netlist s-expression
  nets                             the nets as JSON
  components                       the components as JSON

KiCad projects:
  project init <name>              create <name>.kicad_pro, <name>.kicad_sch and .elec/
  board add <name> [--sheet <s>]   register the board <project>-<name>.kicad_pcb
  board remove <name>              drop the board's registration
  board list                       list the boards
  symbol show <library:nickname>   print a library symbol's pins and footprint filters
  symbol search <query>            list symbols whose name contains the query
  symbol list                      list the symbol libraries of both tables
  apply [--sheet <file>] <file>|-  apply a JSON change set to a sheet and
                                   print the document summary; - reads stdin

--project names the project directory, or the .ecl or .kicad_pro file, and
defaults to the current directory. A directory of code begins with main.ecl.
It does not apply to new and project init. sim and test use the application's
settings, ~/.config/circuitwright/settings.toml. apply changes the
root schematic unless --sheet names another one, relative to the project. The
result is one JSON document on stdout; errors are JSON on stderr.";

fn main() -> ExitCode {
    if cw_build::worker::is_worker() {
        return cw_build::worker::work();
    }
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    // An editor has the word from here on; `--stdio` is what some say.
    if let ["lsp"] | ["lsp", "--stdio"] = args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        return match cw_lsp::server::stdio() {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("circuitwright-cli lsp: {error}");
                ExitCode::from(FAILURE)
            }
        };
    }
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    if args == ["mcp"] {
        return match mcp::serve(std::io::stdin().lock(), std::io::stdout(), &cwd) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("circuitwright-cli mcp: {error}");
                ExitCode::from(FAILURE)
            }
        };
    }
    // Only `apply -`, `rule propose … -` and `model propose … -` read standard input; nothing else waits on a terminal.
    let mut stdin = String::new();
    if reads_stdin(&args)
        && let Err(error) = std::io::stdin().lock().read_to_string(&mut stdin)
    {
        eprintln!(
            "{}",
            pretty(&json!({
                "status": "error",
                "code": "io_error",
                "message": format!("cannot read standard input: {error}"),
            }))
        );
        return ExitCode::from(FAILURE);
    }
    let output = run(&args, &cwd, &stdin);
    if !output.stdout.is_empty() {
        println!("{}", output.stdout);
    }
    if !output.stderr.is_empty() {
        eprintln!("{}", output.stderr);
    }
    ExitCode::from(output.code)
}

/// Whether the command line asks to read a change set, a rule or a model from stdin.
fn reads_stdin(args: &[String]) -> bool {
    matches!(
        parse(args),
        Ok(CommandLine {
            command: Command::Apply {
                source: ChangeSetSource::Stdin,
                ..
            } | Command::Rule(RuleCommand::Propose { file: None, .. }) | Command::Model(ModelCommand::Propose { file: None, .. }),
            ..
        })
    )
}

/// What one run prints and exits with.
struct Output {
    code: u8,
    stdout: String,
    stderr: String,
}

/// A parsed command line.
#[derive(Debug, PartialEq)]
struct CommandLine {
    /// The `--project` option, as given.
    project: Option<PathBuf>,
    command: Command,
}

/// What the command line asks for.
#[derive(Debug, PartialEq)]
enum Command {
    /// Start a project of circuit code.
    New {
        name: String,
        kind: cw_build::program::Kind,
    },
    /// Builds the firmware of the project.
    BuildPrograms,
    /// How fast the designs of its FPGAs are.
    Timing,
    Debug { port: u16 },
    /// The other programs that ours calls.
    Tools,
    /// A real trial of those for one guide.
    TryTools(String),
    /// What kind of project it is, and the programs of its chips.
    Program(code::ProgramChange),
    /// Make a project of circuit code from a KiCad project.
    Import {
        from: PathBuf,
        folder: PathBuf,
    },
    /// Write a KiCad project.
    Export {
        out: Option<PathBuf>,
        force: bool,
    },
    Check(code::Checks),
    /// The standard boards.
    Formats,
    /// The makers' stackups and the user's own.
    Stackups,
    /// The guide to the language.
    Guide,
    Sim {
        csv: Option<PathBuf>,
    },
    Test,
    Build {
        out: Option<PathBuf>,
        extras: Extras,
    },
    Init {
        name: String,
    },
    AddBoard {
        name: String,
        sheets: Vec<String>,
    },
    RemoveBoard {
        name: String,
    },
    ListBoards,
    /// Apply a change set to the root sheet, or the sheet `--sheet` names.
    Apply {
        sheet: Option<PathBuf>,
        source: ChangeSetSource,
    },
    /// Find a library symbol; `--project` picks the project table.
    Symbol(SymbolCommand),
    /// The project's netlist; `--format sexpr` writes KiCad's document.
    Netlist {
        format: netlist::Format,
    },
    /// The project's resolved nets as JSON.
    Nets,
    /// The project's components as JSON.
    Components,
    /// The catalogue; `--project` adds the project's own library.
    Part(PartCommand),
    /// The linter's rules.
    Rule(RuleCommand),
    /// Models of chips on a bus.
    Model(ModelCommand),
    /// Pages of a data sheet.
    Datasheet {
        from: PathBuf,
        part: Option<String>,
        pages: Option<Vec<usize>>,
    },
    /// Lay out `.ecl` files, or only say which are not.
    Format {
        check: bool,
        files: Vec<PathBuf>,
    },
}

impl Command {
    /// The name reported in the JSON documents.
    fn name(&self) -> &'static str {
        match self {
            Self::New { .. } => "new",
            Self::Program(_) => "program",
            Self::BuildPrograms => "program build",
            Self::Timing => "program timing",
            Self::Debug { .. } => "program debug",
            Self::Tools => "tools",
            Self::TryTools(_) => "tools try",
            Self::Import { .. } => "import",
            Self::Export { .. } => "export",
            Self::Check(_) => "check",
            Self::Formats => "formats",
            Self::Stackups => "stackups",
            Self::Guide => "guide",
            Self::Sim { .. } => "sim",
            Self::Test => "test",
            Self::Build { .. } => "build",
            Self::Init { .. } => "project init",
            Self::AddBoard { .. } => "board add",
            Self::RemoveBoard { .. } => "board remove",
            Self::ListBoards => "board list",
            Self::Apply { .. } => "apply",
            Self::Symbol(SymbolCommand::Show { .. }) => "symbol show",
            Self::Symbol(SymbolCommand::Search { .. }) => "symbol search",
            Self::Symbol(SymbolCommand::List) => "symbol list",
            Self::Netlist { .. } => "netlist",
            Self::Nets => "nets",
            Self::Components => "components",
            Self::Part(command) => command.name(),
            Self::Rule(command) => command.name(),
            Self::Model(command) => command.name(),
            Self::Datasheet { .. } => "datasheet",
            Self::Format { .. } => "fmt",
        }
    }
}

/// Runs the command line from `cwd`, with `stdin` as the standard input,
/// producing what to print.
fn run(args: &[String], cwd: &Path, stdin: &str) -> Output {
    if let [only] = args
        && ["--help", "-h", "help"].contains(&only.as_str())
    {
        let help = json!({ "status": "ok", "command": "help", "usage": USAGE_TEXT });
        return Output { code: 0, stdout: pretty(&help), stderr: String::new() };
    }
    let line = match parse(args) {
        Ok(line) => line,
        Err(message) => return usage_failure(message),
    };
    let project = line.project.as_deref();
    // Those that go by other settings tell what is wrong with them.
    if let Ok(settings) = cw_build::Settings::load() {
        settings.use_tools();
    }
    let result = match &line.command {
        Command::New { name, kind } => code::new(cwd, name, *kind),
        Command::BuildPrograms => code::build_programs(cwd, project),
        Command::Timing => code::timing(cwd, project),
        Command::Debug { port } => code::debug(cwd, project, *port),
        Command::Tools => Ok(code::tools()),
        Command::TryTools(goal) => code::try_tools(goal),
        Command::Program(change) => code::program(cwd, project, change),
        Command::Import { from, folder } => code::import(cwd, from, folder),
        Command::Export { out, force } => code::export_kicad(cwd, project, out.as_deref(), *force),
        Command::Check(checks) => code::check(cwd, project, *checks),
        Command::Formats => Ok(code::formats()),
        Command::Stackups => Ok(code::stackups(cwd, project)),
        Command::Guide => Ok(json!({ "guide": include_str!("../../../docs/language.md") })),
        Command::Sim { csv } => code::sim(cwd, project, csv.as_deref()),
        Command::Test => code::test(cwd, project),
        Command::Build { out, extras } => code::build(cwd, project, out.as_deref(), *extras),
        Command::Init { name } => project::init(cwd, name),
        Command::AddBoard { name, sheets } => project::board(
            cwd,
            line.project.as_deref(),
            BoardCommand::Add {
                name: name.clone(),
                sheets: sheets.clone(),
            },
        ),
        Command::RemoveBoard { name } => project::board(
            cwd,
            line.project.as_deref(),
            BoardCommand::Remove { name: name.clone() },
        ),
        Command::ListBoards => project::board(cwd, line.project.as_deref(), BoardCommand::List),
        Command::Apply { sheet, source } => apply::apply(
            cwd,
            line.project.as_deref(),
            sheet.as_deref(),
            source,
            stdin,
        ),
        Command::Symbol(SymbolCommand::Show { lib_id }) => {
            symbol::show(cwd, line.project.as_deref(), lib_id)
        }
        Command::Symbol(SymbolCommand::Search { query }) => {
            symbol::search(cwd, line.project.as_deref(), query)
        }
        Command::Symbol(SymbolCommand::List) => symbol::list(cwd, line.project.as_deref()),
        Command::Netlist { format } => netlist::netlist(cwd, line.project.as_deref(), *format),
        Command::Nets => netlist::nets(cwd, line.project.as_deref()),
        Command::Components => netlist::components(cwd, line.project.as_deref()),
        Command::Part(command) => part::run(cwd, project, command),
        Command::Rule(command) => rule::run(cwd, project, command, stdin),
        Command::Model(command) => behaviour::run(cwd, project, command, stdin),
        Command::Datasheet { from, part, pages } => {
            rule::datasheet(cwd, project, from, part.as_deref(), pages.as_deref())
        }
        Command::Format { check, files } => fmt::fmt(cwd, *check, files),
    };
    match result {
        Ok(mut document) => {
            document["status"] = json!("ok");
            document["command"] = json!(line.command.name());
            Output {
                code: 0,
                stdout: pretty(&document),
                stderr: String::new(),
            }
        }
        Err(error) => {
            let mut document = error.details.clone().unwrap_or_else(|| json!({}));
            document["status"] = json!("error");
            document["command"] = json!(line.command.name());
            document["code"] = json!(error.code);
            document["message"] = json!(error.to_string());
            Output { code: FAILURE, stdout: String::new(), stderr: pretty(&document) }
        }
    }
}

/// Reads the `--project` option and the command words off the command line.
fn parse(args: &[String]) -> Result<CommandLine, String> {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let mut project = None;
    let mut words: Vec<&str> = Vec::new();
    let mut rest = args.as_slice();
    while let [arg, tail @ ..] = rest {
        rest = tail;
        if let Some(value) = arg.strip_prefix("--project=") {
            project = Some(PathBuf::from(value));
        } else if *arg == "--project" {
            let [value, tail @ ..] = rest else {
                return Err("--project needs a directory or .kicad_pro file".to_string());
            };
            rest = tail;
            project = Some(PathBuf::from(value));
        } else {
            words.push(arg);
        }
    }
    let command = match words.as_slice() {
        [] => Err("missing command".to_string()),
        ["new", name, mixed @ ..] if !name.is_empty() && !name.starts_with('-') => {
            if project.is_some() {
                return Err("--project does not apply to new".to_string());
            }
            let kind = match *mixed {
                [] => cw_build::program::Kind::Electronics,
                ["--firmware"] => cw_build::program::Kind::Mixed,
                _ => return Err("new takes only --firmware".to_string()),
            };
            Ok(Command::New { name: name.to_string(), kind })
        }
        ["program"] => Ok(Command::Program(code::ProgramChange::None)),
        ["program", "add", part, options @ ..] if !part.starts_with('-') => {
            let file = match options {
                [] => None,
                ["--file", file] => Some(PathBuf::from(file)),
                _ => return Err("program add takes only --file <program>".to_string()),
            };
            Ok(Command::Program(code::ProgramChange::Add { part: part.to_string(), file }))
        }
        ["program", "remove", part] => Ok(Command::Program(code::ProgramChange::Remove { part: part.to_string() })),
        ["program", "build"] => Ok(Command::BuildPrograms),
        ["program", "timing"] => Ok(Command::Timing),
        ["program", "debug"] => Ok(Command::Debug { port: cw_build::debug::PORT }),
        ["program", "debug", "--port", port] => {
            let port = port.parse().ok().filter(|port| *port > 0).ok_or("--port needs a number up to 65535")?;
            Ok(Command::Debug { port })
        }
        ["program", ..] => Err("program takes add <part>, remove <part>, build, debug or timing".to_string()),
        ["tools"] => Ok(Command::Tools),
        ["tools", "try", goal] if cw_build::trial::has(goal) => Ok(Command::TryTools(goal.to_string())),
        ["tools", ..] => {
            let goals = cw_core::tools::GOALS.iter().map(|goal| goal.id).filter(|goal| cw_build::trial::has(goal));
            Err(format!("tools takes try and one of {}", goals.collect::<Vec<_>>().join(", ")))
        }
        ["import", from, folder] if ![from, folder].iter().any(|word| word.starts_with('-')) => {
            if project.is_some() {
                return Err("--project does not apply to import".to_string());
            }
            Ok(Command::Import { from: PathBuf::from(from), folder: PathBuf::from(folder) })
        }
        ["import", ..] => Err("import needs a KiCad project and the folder to make".to_string()),
        ["export", options @ ..] => export_args(options),
        ["check", options @ ..] => {
            let mut checks = code::Checks::default();
            for option in options {
                match *option {
                    "--kicad" => checks.kicad = true,
                    "--strict" => checks.strict = true,
                    _ => return Err("check takes only --kicad and --strict".to_string()),
                }
            }
            Ok(Command::Check(checks))
        }
        ["formats"] => Ok(Command::Formats),
        ["stackups"] => Ok(Command::Stackups),
        ["guide"] => Ok(Command::Guide),
        ["sim"] => Ok(Command::Sim { csv: None }),
        ["sim", "--csv", folder] => Ok(Command::Sim { csv: Some(PathBuf::from(folder)) }),
        ["sim", ..] => Err("sim takes only --csv <dir>".to_string()),
        ["test"] => Ok(Command::Test),
        ["build", options @ ..] => build_args(options),
        ["project", "init", name] if !name.is_empty() => {
            if project.is_some() {
                return Err("--project does not apply to project init".to_string());
            }
            Ok(Command::Init {
                name: name.to_string(),
            })
        }
        ["board", "add", name, options @ ..] => Ok(Command::AddBoard {
            name: name.to_string(),
            sheets: sheets(options)?,
        }),
        ["board", "remove", name] => Ok(Command::RemoveBoard {
            name: name.to_string(),
        }),
        ["board", "list"] => Ok(Command::ListBoards),
        ["symbol", "show", lib_id] if !lib_id.is_empty() => {
            Ok(Command::Symbol(SymbolCommand::Show {
                lib_id: lib_id.to_string(),
            }))
        }
        ["symbol", "search", query] if !query.is_empty() => {
            Ok(Command::Symbol(SymbolCommand::Search {
                query: query.to_string(),
            }))
        }
        ["symbol", "list"] => Ok(Command::Symbol(SymbolCommand::List)),
        ["apply", options @ ..] => {
            let (sheet, source) = apply_args(options)?;
            Ok(Command::Apply { sheet, source })
        }
        ["netlist", options @ ..] => {
            let format = netlist_args(options)?;
            Ok(Command::Netlist { format })
        }
        ["nets"] => Ok(Command::Nets),
        ["components"] => Ok(Command::Components),
        ["datasheet", from, options @ ..] if !from.starts_with('-') => {
            let (part, pages) = rule::options_of(options)?;
            Ok(Command::Datasheet { from: PathBuf::from(from), part, pages })
        }
        ["datasheet", ..] => Err("datasheet needs a PDF".to_string()),
        ["model", words @ ..] => ModelCommand::parse(words).map(Command::Model),
        ["rule", words @ ..] => RuleCommand::parse(words).map(Command::Rule),
        ["part", words @ ..] => PartCommand::parse(words).map(Command::Part),
        ["fmt", options @ ..] => {
            let check = options.contains(&"--check");
            let files = options.iter().filter(|option| **option != "--check");
            let files: Vec<PathBuf> = files.map(PathBuf::from).collect();
            if let Some(option) = files.iter().find(|file| file.to_string_lossy().starts_with('-')) {
                return Err(format!("unknown option `{}`", option.display()));
            }
            if files.is_empty() {
                return Err("fmt needs the files to lay out".to_string());
            }
            Ok(Command::Format { check, files })
        }
        [word, ..] if word.starts_with('-') => Err(format!("unknown option `{word}`")),
        words => Err(format!("unknown command `{}`", words.join(" "))),
    }?;
    Ok(CommandLine { project, command })
}

/// The options after `export`.
fn export_args(options: &[&str]) -> Result<Command, String> {
    let (mut out, mut force) = (None, false);
    let mut rest = options.iter();
    while let Some(option) = rest.next() {
        match *option {
            "--out" => out = Some(PathBuf::from(rest.next().ok_or("--out needs a directory")?)),
            "--force" => force = true,
            other => return Err(format!("unknown option `{other}`")),
        }
    }
    Ok(Command::Export { out, force })
}

/// The options after `build`.
fn build_args(options: &[&str]) -> Result<Command, String> {
    let (mut out, mut extras) = (None, Extras::default());
    let mut rest = options;
    loop {
        rest = match rest {
            [] => return Ok(Command::Build { out, extras }),
            ["--out", folder, rest @ ..] => {
                out = Some(PathBuf::from(folder));
                rest
            }
            ["--out"] => return Err("--out needs a directory".to_string()),
            ["--gerbers", rest @ ..] => {
                extras.gerbers = true;
                rest
            }
            ["--glb", rest @ ..] => {
                extras.glb = true;
                rest
            }
            [other, ..] => return Err(format!("unknown option `{other}`")),
        };
    }
}

/// The `--sheet <file>` option and the change set source after `apply`:
/// a file, or `-` for standard input.
fn apply_args(options: &[&str]) -> Result<(Option<PathBuf>, ChangeSetSource), String> {
    let mut sheet = None;
    let mut source = None;
    let mut rest = options;
    while let [arg, tail @ ..] = rest {
        rest = tail;
        if *arg == "--sheet" {
            let [value, tail @ ..] = rest else {
                return Err("--sheet needs a sheet file".to_string());
            };
            rest = tail;
            if value.is_empty() {
                return Err("--sheet needs a sheet file".to_string());
            }
            sheet = Some(PathBuf::from(value));
        } else if arg.starts_with('-') && *arg != "-" {
            return Err(format!("unknown option `{arg}`"));
        } else if source.is_some() {
            return Err(format!("unexpected argument `{arg}`"));
        } else if *arg == "-" {
            source = Some(ChangeSetSource::Stdin);
        } else {
            source = Some(ChangeSetSource::File(PathBuf::from(arg)));
        }
    }
    let source =
        source.ok_or_else(|| "apply needs a change set file, or - for stdin".to_string())?;
    Ok((sheet, source))
}

/// The `--format <name>` option after `netlist`; the default is the
/// assistant-facing JSON document.
fn netlist_args(options: &[&str]) -> Result<netlist::Format, String> {
    let mut format = netlist::Format::Json;
    let mut rest = options;
    while let [arg, tail @ ..] = rest {
        rest = tail;
        if *arg == "--format" {
            let [value, tail @ ..] = rest else {
                return Err("--format needs a name: json or sexpr".to_string());
            };
            rest = tail;
            format = match *value {
                "json" => netlist::Format::Json,
                "sexpr" => netlist::Format::Sexpr,
                _ => return Err(format!("unknown netlist format `{value}`")),
            };
        } else if arg.starts_with('-') {
            return Err(format!("unknown option `{arg}`"));
        } else {
            return Err(format!("unexpected argument `{arg}`"));
        }
    }
    Ok(format)
}

/// The `--sheet <path>` options after `board add <name>`; the root sheet
/// when there are none.
fn sheets(options: &[&str]) -> Result<Vec<String>, String> {
    let mut sheets = Vec::new();
    let mut rest = options;
    while let [arg, tail @ ..] = rest {
        rest = tail;
        if *arg != "--sheet" {
            return Err(format!("unknown option `{arg}`"));
        }
        let [value, tail @ ..] = rest else {
            return Err("--sheet needs a sheet path".to_string());
        };
        rest = tail;
        if value.is_empty() {
            return Err("--sheet needs a sheet path".to_string());
        }
        sheets.push(value.to_string());
    }
    if sheets.is_empty() {
        sheets.push("/".to_string());
    }
    Ok(sheets)
}

fn usage_failure(message: String) -> Output {
    Output {
        code: USAGE,
        stdout: String::new(),
        stderr: pretty(&json!({
            "status": "error",
            "code": "usage",
            "message": message,
            "usage": USAGE_TEXT,
        })),
    }
}

/// A JSON document, one line per value, ending in a newline.
fn pretty(document: &Value) -> String {
    let mut text = serde_json::to_string_pretty(document).expect("a JSON document");
    text.push('\n');
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    fn cwd() -> &'static Path {
        Path::new("/home/me")
    }

    #[test]
    fn without_arguments_it_exits_non_zero() {
        let output = run(&[], cwd(), "");
        assert_eq!(output.code, USAGE);
        assert_eq!(output.stdout, "");
    }

    #[test]
    fn the_project_option_is_read_wherever_it_stands() {
        for line in [
            args(&["--project", "a", "board", "list"]),
            args(&["board", "list", "--project", "a"]),
            args(&["board", "--project=a", "list"]),
        ] {
            assert_eq!(
                parse(&line),
                Ok(CommandLine {
                    project: Some(PathBuf::from("a")),
                    command: Command::ListBoards,
                })
            );
        }
    }

    #[test]
    fn board_add_reads_its_sheets_and_defaults_to_the_root_sheet() {
        assert_eq!(
            parse(&args(&["board", "add", "main"])),
            Ok(CommandLine {
                project: None,
                command: Command::AddBoard {
                    name: "main".to_string(),
                    sheets: vec!["/".to_string()],
                },
            })
        );
        assert_eq!(
            parse(&args(&[
                "board", "add", "main", "--sheet", "/", "--sheet", "/psu/"
            ])),
            Ok(CommandLine {
                project: None,
                command: Command::AddBoard {
                    name: "main".to_string(),
                    sheets: vec!["/".to_string(), "/psu/".to_string()],
                },
            })
        );
    }

    #[test]
    fn apply_reads_its_sheet_and_source() {
        assert_eq!(
            parse(&args(&["apply", "changes.json"])),
            Ok(CommandLine {
                project: None,
                command: Command::Apply {
                    sheet: None,
                    source: ChangeSetSource::File(PathBuf::from("changes.json")),
                },
            })
        );
        assert_eq!(
            parse(&args(&[
                "--project",
                "a",
                "apply",
                "--sheet",
                "psu.kicad_sch",
                "-"
            ])),
            Ok(CommandLine {
                project: Some(PathBuf::from("a")),
                command: Command::Apply {
                    sheet: Some(PathBuf::from("psu.kicad_sch")),
                    source: ChangeSetSource::Stdin,
                },
            })
        );
    }

    #[test]
    fn a_malformed_command_line_is_a_usage_error() {
        for line in [
            args(&["project", "init", "robot", "--project", "a"]),
            args(&["project", "init"]),
            args(&["board", "add", "main", "--sheet"]),
            args(&["board", "add", "main", "--sheet", ""]),
            args(&["board", "add", "main", "--sheets", "/"]),
            args(&["board", "remove", "a", "b"]),
            args(&["board", "list", "--verbose"]),
            args(&["--project"]),
            args(&["ai", "check"]),
            args(&["apply"]),
            args(&["apply", "--sheet"]),
            args(&["apply", "--sheet", ""]),
            args(&["apply", "a.json", "b.json"]),
            args(&["apply", "--dry-run", "a.json"]),
        ] {
            assert!(parse(&line).is_err(), "{line:?}");
        }
    }

    #[test]
    fn a_failed_command_prints_its_error_on_stderr_only() {
        let scratch = std::env::temp_dir().join(format!("cw-cli-{}", uuid::Uuid::new_v4()));
        let output = run(&args(&["board", "list"]), &scratch, "");
        assert_eq!(output.code, FAILURE);
        assert_eq!(output.stdout, "");
        let error: Value = serde_json::from_str(&output.stderr).unwrap();
        assert_eq!(error["status"], "error");
        assert_eq!(error["command"], "board list");
        assert_eq!(error["code"], "no_project");
    }

    #[test]
    fn a_successful_command_prints_json_on_stdout_only() {
        let scratch = std::env::temp_dir().join(format!("cw-cli-{}", uuid::Uuid::new_v4()));
        let output = run(
            &args(&["--project", scratch.to_str().unwrap(), "board", "list"]),
            cwd(),
            "",
        );
        assert_eq!(output.code, FAILURE, "no project in the scratch directory");
        std::fs::create_dir_all(&scratch).unwrap();
        std::fs::write(scratch.join("robot.kicad_pro"), "{}").unwrap();
        let output = run(
            &args(&["--project", scratch.to_str().unwrap(), "board", "list"]),
            cwd(),
            "",
        );
        std::fs::remove_dir_all(&scratch).unwrap();
        assert_eq!(output.code, 0);
        assert_eq!(output.stderr, "");
        let document: Value = serde_json::from_str(&output.stdout).unwrap();
        assert_eq!(document["status"], "ok");
        assert_eq!(document["command"], "board list");
        assert_eq!(document["project"]["boards"], json!([]));
    }

    #[test]
    fn board_command_names_are_stable() {
        assert_eq!(Command::Init { name: "r".into() }.name(), "project init");
        assert_eq!(
            Command::AddBoard {
                name: "m".into(),
                sheets: vec![]
            }
            .name(),
            "board add"
        );
        assert_eq!(
            Command::RemoveBoard { name: "m".into() }.name(),
            "board remove"
        );
        assert_eq!(Command::ListBoards.name(), "board list");
        assert_eq!(
            Command::Apply {
                sheet: None,
                source: ChangeSetSource::Stdin,
            }
            .name(),
            "apply"
        );
    }
}
