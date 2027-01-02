//! Code in other languages than `.ecl`: which language server a file has, and
//! what the editor asks it. The server answers later, so each question here is
//! asked again in every frame until [`Workbench::waits`] says no more.

use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeMap, BTreeSet};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use cw_build::Settings;
use cw_build::settings::Language as Choice;
use cw_build::toolchain::{How, Recipe, problems_in};
use cw_code::server::{Answer, Ask, Change, Found, Launch, Servers, Sort as Is, Wake, apply};
use cw_code::{Colour, Language};
use cw_core::tools;
use cw_lsp::{Completion, Kind, Place, Sort};
use serde_json::{Value, json};

use super::{FileEntry, Workbench, file_name, same_file};

/// What there is for the open file.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum Help {
    /// None is usual for this language, or the user wants none.
    #[default]
    None,
    /// A server, and what the user should know of it.
    Server(Launch, Option<&'static str>),
    /// The usual one is not installed.
    Missing(&'static tools::Tool),
    /// The one of the settings is not there.
    Astray(String),
    /// It would run commands of the project, which the user has not allowed.
    Untrusted(String),
}

/// A problem in a file that is not circuit code.
#[derive(Debug, Clone, PartialEq)]
pub struct CodeProblem {
    pub path: PathBuf,
    /// Both from 1.
    pub line: usize,
    pub column: usize,
    pub is_error: bool,
    pub message: String,
}

/// The words on offer for a place, which stay while the word is typed.
#[derive(Debug)]
struct Words {
    path: PathBuf,
    start: usize,
    /// What is before them.
    before: u64,
    words: Vec<Completion>,
    /// Whether there are no more.
    all: bool,
}

#[derive(Debug, Default)]
pub struct Code {
    servers: Servers,
    choices: BTreeMap<String, Choice>,
    trusted: Vec<PathBuf>,
    may_run: bool,
    help: Help,
    words: Option<Words>,
    waits: bool,
    /// The languages whose note the user has closed.
    hushed: BTreeSet<&'static str>,
    /// A formatter at work on this text.
    formatting: Option<(String, Receiver<Result<String, String>>)>,
    /// Whether the user wants the project's commands to be allowed.
    pub wants_trust: bool,
}

/// The note that clangd needs more.
const UNBUILT: &str = "Build the firmware once: then clangd knows its headers, and tells what is wrong";

/// The program of a language that is usual for it, and its arguments.
pub fn usual(language: &str) -> Option<(&'static tools::Tool, &'static [&'static str])> {
    let (id, args): (_, &[&str]) = match language {
        "c" | "cpp" => (tools::CLANGD, &["--background-index", "-j=2", "--header-insertion=never"]),
        "rust" => (tools::RUST_ANALYZER, &[]),
        // What it has to say of style is for those who ask.
        "verilog" => (tools::VERIBLE, &["--ruleset=none"]),
        "vhdl" => (tools::VHDL_LS, &[]),
        _ => return None,
    };
    Some((tools::tool(id)?, args))
}

/// Which server this is, whatever its version is called.
fn is(program: &Path, name: &str) -> bool {
    program.file_stem().is_some_and(|stem| stem.to_string_lossy().starts_with(name))
}

fn hash(value: impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

/// What is known of the project, for a server to be started.
struct Surroundings<'a> {
    root: &'a Path,
    recipes: &'a [Recipe],
    tree: &'a [FileEntry],
    may_run: bool,
}

impl Surroundings<'_> {
    /// The project's files in a language.
    fn files(&self, language: &Language) -> Vec<PathBuf> {
        fn collect(entries: &[FileEntry], language: &Language, files: &mut Vec<PathBuf>) {
            for entry in entries {
                match entry.is_dir {
                    true => collect(&entry.children, language, files),
                    false if cw_code::language_of(&entry.path).is_some_and(|of| of.id == language.id) => files.push(entry.path.clone()),
                    false => {}
                }
            }
        }
        let mut files = Vec::new();
        collect(self.tree, language, &mut files);
        files
    }

    /// The nearest folder up to the project's that has this file.
    fn with<'f>(&self, file: &'f Path, name: &str) -> Option<&'f Path> {
        let within = file.ancestors().skip(1).take_while(|folder| folder.starts_with(self.root));
        within.into_iter().find(|folder| folder.join(name).is_file())
    }

    /// A list of files for a server, in the cache: nothing is written into the
    /// project.
    fn list(&self, kind: &str, text: &str) -> Option<PathBuf> {
        let folder = cw_build::firmware::cache().ok()?.join("languages");
        let file = folder.join(format!("{:016x}-{kind}", hash(self.root)));
        if std::fs::read_to_string(&file).ok().as_deref() != Some(text) {
            std::fs::create_dir_all(&folder).and_then(|()| std::fs::write(&file, text)).ok()?;
        }
        Some(file)
    }

    fn help(&self, file: &Path, language: &Language, choice: Option<&Choice>) -> Help {
        let usual = usual(language.id);
        let named = choice.and_then(|choice| choice.server.as_deref()).map(str::trim);
        let program = match (named, usual) {
            (Some(""), _) | (None, None) => return Help::None,
            (Some(named), _) => match tools::find(named) {
                Some(program) => program,
                None => return Help::Astray(named.to_string()),
            },
            (None, Some((tool, _))) => match tools::place(tool.id) {
                Some(program) => program,
                None => return Help::Missing(tool),
            },
        };
        let mut args: Vec<std::ffi::OsString> = match choice.and_then(|choice| choice.args.as_ref()) {
            Some(args) => args.iter().map(Into::into).collect(),
            None => usual.filter(|_| named.is_none()).map_or(Vec::new(), |(_, args)| args.iter().map(Into::into).collect()),
        };
        let (mut root, mut envs, mut options, mut note) = (self.root.to_path_buf(), Vec::<(String, PathBuf)>::new(), Value::Null, None);
        if is(&program, "clangd") {
            if let Some(recipe) = self.recipes.iter().find(|recipe| matches!(recipe.how, How::CMake | How::Idf) && file.starts_with(&recipe.source)) {
                match recipe.build.join("compile_commands.json").is_file() {
                    true => {
                        let mut folder = std::ffi::OsString::from("--compile-commands-dir=");
                        folder.push(&recipe.build);
                        args.push(folder);
                    }
                    false => note = Some(UNBUILT),
                }
            }
            // It asks a compiler where its headers are only if that is one of
            // these. The project could name any program as its compiler.
            let compilers = [(tools::ARM, "arm-none-eabi-g++"), (tools::AVR, "avr-g++")].into_iter().flat_map(|(id, plus)| {
                let place = tools::place(id);
                [place.clone(), place.map(|place| place.with_file_name(format!("{plus}{}", std::env::consts::EXE_SUFFIX)))]
            });
            let compilers: Vec<String> = compilers.flatten().map(|path| path.display().to_string()).collect();
            if !compilers.is_empty() {
                args.push(format!("--query-driver={}", compilers.join(",")).into());
            }
        } else if is(&program, "verible") {
            if self.with(file, "verible.filelist").is_none() {
                let files = self.files(language);
                let lines: String = files.iter().map(|file| format!("{}\n", file.display())).collect();
                if let Some(list) = self.list("verible", &lines) {
                    let mut path = std::ffi::OsString::from("--file_list_path=");
                    path.push(list);
                    args.push(path);
                }
            }
        } else if is(&program, "vhdl_ls") {
            match self.with(file, "vhdl_ls.toml") {
                Some(folder) => root = folder.to_path_buf(),
                None => {
                    let files = self.files(language).into_iter().map(|file| Value::from(file.display().to_string()).to_string());
                    let text = format!("[libraries]\nwork.files = [{}]\n", files.collect::<Vec<_>>().join(", "));
                    envs.extend(self.list("vhdl.toml", &text).map(|list| ("VHDL_LS_CONFIG".to_string(), list)));
                }
            }
        } else if !self.may_run && !is(&program, "svls") {
            // rust-analyzer runs the build scripts of a project, and of others
            // nothing is known.
            return Help::Untrusted(file_name(&program));
        }
        if is(&program, "rust-analyzer") {
            match self.with(file, "Cargo.toml") {
                Some(folder) => root = folder.to_path_buf(),
                None => return Help::None,
            }
            options = json!({ "cachePriming": { "numThreads": 2 } });
        }
        Help::Server(Launch { program, args, envs, root, options }, note)
    }
}

/// The word that a byte is in or behind, as its begin and end.
fn word_at(text: &str, offset: usize) -> (usize, usize) {
    let letter = |c: char| c.is_alphanumeric() || c == '_';
    let offset = text.floor_char_boundary(offset);
    let start = text[..offset].char_indices().rev().take_while(|(_, c)| letter(*c)).last().map_or(offset, |(at, _)| at);
    let end = text[offset..].find(|c| !letter(c)).map_or(text.len(), |length| offset + length);
    (start, end)
}

/// The words of the text itself, for where no server knows more.
fn own_words(text: &str, language: &'static str, offset: usize) -> Vec<Completion> {
    let colours = cw_code::colours(language, text);
    let plain = |at: usize| {
        let place = colours.partition_point(|(range, _)| range.end <= at);
        colours.get(place).filter(|(range, _)| range.start <= at).map(|(_, colour)| *colour)
    };
    if matches!(plain(offset.saturating_sub(1)), Some(Colour::Comment | Colour::Text)) {
        return Vec::new();
    }
    let mut words = BTreeMap::new();
    let mut at = 0;
    while let Some(next) = text[at..].find(|c: char| c.is_alphabetic() || c == '_') {
        let (start, end) = (at + next, word_at(text, at + next).1);
        at = end;
        // Not the one that is being written.
        if end - start < 3 || (start..=end).contains(&offset) {
            continue;
        }
        let colour = plain(start);
        if !matches!(colour, Some(Colour::Comment | Colour::Text | Colour::Number)) {
            words.entry(&text[start..end]).or_insert(colour);
        }
    }
    let sort = |colour| if colour == Some(Colour::Keyword) { Sort::Keyword } else { Sort::Name(Kind::Net) };
    words.into_iter().map(|(word, colour)| Completion { label: word.into(), sort: sort(colour), detail: "in this file".into() }).collect()
}

/// Has a command of the settings put code in order.
fn run_formatter(line: &str, file: &Path, root: &Path, text: &str) -> Result<String, String> {
    let mut words = line.split_whitespace().map(|word| word.replace("{file}", &file.display().to_string()));
    let name = words.next().ok_or("there is no formatter")?;
    let program = tools::find(&name).ok_or_else(|| format!("{name} is not found: see Settings, Languages"))?;
    let mut command = Command::new(program);
    command.args(words).current_dir(root).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = command.spawn().map_err(|error| format!("cannot run {name}: {error}"))?;
    let (stdin, text) = (child.stdin.take(), text.to_string());
    std::thread::spawn(move || {
        use std::io::Write;
        // One that does not read it says why by itself.
        let _ = stdin.map(|mut stdin| stdin.write_all(text.as_bytes()));
    });
    let done = child.wait_with_output().map_err(|error| format!("{name}: {error}"))?;
    let told = String::from_utf8_lossy(&done.stderr);
    match (done.status.success(), String::from_utf8(done.stdout)) {
        (true, Ok(out)) if !out.trim().is_empty() => Ok(out),
        (true, _) => Err(format!("{name} gave back nothing")),
        (false, _) => Err(format!("{name}: {}", told.lines().take(3).collect::<Vec<_>>().join("\n"))),
    }
}

impl Workbench {
    /// Lets language servers run. `wake` is called from their threads when
    /// one has something new.
    pub fn use_servers(&mut self, wake: Wake) {
        if !self.code.servers.is_heard() {
            self.code.servers.on_news(wake);
            self.serve();
        }
    }

    /// Takes over what the settings say of the languages, if that is new.
    pub fn follow_languages(&mut self, settings: &Settings) {
        if self.builds != settings.builds {
            self.builds = settings.builds.clone();
            let recipe = |(chip, program): &(String, PathBuf)| {
                cw_build::toolchain::recipe_with(program, cw_build::settings::build_of(&self.builds, &self.root, chip))
            };
            self.recipes = self.firmware.iter().filter_map(recipe).collect();
        }
        if self.code.choices == settings.languages && self.code.trusted == settings.trusted {
            return;
        }
        (self.code.choices, self.code.trusted) = (settings.languages.clone(), settings.trusted.clone());
        self.code.may_run = settings.trusts(&self.root);
        self.code.servers.forgive();
        cw_code::language::choose(
            settings
                .languages
                .iter()
                .map(|(id, choice)| cw_code::language::Choice { id: id.clone(), endings: choice.files.clone(), comment: choice.comment.clone() })
                .collect(),
        );
        self.serve();
    }

    /// The language of the open file, if it is another than `.ecl`.
    pub fn language(&self) -> Option<&'static Language> {
        cw_code::language_of(self.open_file.as_deref()?).filter(|language| language.id != "ecl")
    }

    /// Gives the open file to its language server as it is now.
    pub fn serve(&mut self) {
        let (Some(language), Some(path)) = (self.language(), self.open_file.clone()) else {
            self.code.help = Help::None;
            return;
        };
        if !self.code.servers.is_heard() {
            return;
        }
        let around = Surroundings { root: &self.root, recipes: &self.recipes, tree: &self.tree, may_run: self.code.may_run };
        self.code.help = around.help(&path, language, self.code.choices.get(language.id));
        match &self.code.help {
            Help::Server(launch, _) => self.code.servers.show(launch, &path, language.id, &self.buffer),
            _ => self.code.servers.close(&path),
        }
    }

    /// The open file goes out of the editor.
    pub(super) fn left(&mut self) {
        // One with changes is the editor's still.
        if !self.dirty()
            && let Some(path) = &self.open_file
        {
            self.code.servers.close(path);
        }
    }

    pub(super) fn told_saved(&mut self, path: &Path) {
        self.code.servers.saved(path);
    }

    /// Takes in what the servers have said.
    pub fn poll_servers(&mut self) {
        self.code.servers.poll();
    }

    /// Whether the last question about the code has no answer yet.
    pub fn waits(&self) -> bool {
        self.code.waits
    }

    /// What the user should know of the help for the open file: the text, and
    /// whether it only says what goes on.
    pub fn help_note(&self) -> Option<(String, &Help)> {
        let (language, help) = (self.language()?, &self.code.help);
        if self.code.hushed.contains(language.id) {
            return None;
        }
        let text = match help {
            Help::None => return None,
            Help::Missing(tool) => format!("{} completes {} and shows its errors, and is not installed", tool.name, language.name),
            Help::Astray(name) => format!("The language server {name} of the settings is not found"),
            Help::Untrusted(name) => format!("{name} helps with {}, and runs commands that this project brings along", language.name),
            Help::Server(launch, note) => match self.code.servers.failure(launch) {
                Some(why) => format!("{}: {why}", file_name(&launch.program)),
                None => note.map(str::to_string)?,
            },
        };
        Some((text, help))
    }

    /// What the server of the open file does by itself.
    pub fn server_at_work(&self) -> Option<&str> {
        self.code.servers.busy(self.open_file.as_deref()?)
    }

    /// The note goes, for this language.
    pub fn hush(&mut self) {
        self.code.hushed.extend(self.language().map(|language| language.id));
    }

    /// Starts a server again that has failed.
    pub fn restart_server(&mut self) {
        self.code.servers.forgive();
        self.serve();
    }

    /// What the servers find wrong, those in the open file first.
    pub fn code_problems(&self) -> Vec<CodeProblem> {
        let unbuilt = matches!(self.code.help, Help::Server(_, Some(UNBUILT)));
        let mut all = Vec::new();
        for (path, problems) in self.code.servers.problems() {
            // Without its headers everything is unknown to it.
            if unbuilt && cw_code::language_of(path).is_some_and(|language| ["c", "cpp"].contains(&language.id)) {
                continue;
            }
            let text = self.text_of(path).unwrap_or_default();
            all.extend(problems.iter().map(|problem| {
                let (line, column) = cw_lang::LineMap::new(&text).line_col(problem.start.offset(&text));
                CodeProblem { path: path.to_path_buf(), line, column, is_error: problem.is_error, message: problem.message.clone() }
            }));
        }
        // What a compiler has said, where the server does not say it too.
        let live = self.live.error().map_or(Vec::new(), |error| problems_in(&error, &self.designs.iter().map(PathBuf::as_path).collect::<Vec<_>>()));
        for problem in self.live.problems.iter().chain(&live) {
            let same = |other: &CodeProblem| other.line == problem.line && other.is_error == problem.is_error && same_file(&other.path, &problem.path);
            if !all.iter().any(same) {
                all.push(CodeProblem {
                    path: self.known(&problem.path),
                    line: problem.line,
                    column: problem.column,
                    is_error: problem.is_error,
                    message: problem.message.clone(),
                });
            }
        }
        let here = |problem: &CodeProblem| self.open_file.as_deref() == Some(problem.path.as_path());
        all.sort_by_key(|problem| (!here(problem), !problem.is_error, problem.path.clone(), problem.line, problem.column));
        all
    }

    /// The ones in the open file, by the bytes of the buffer.
    pub fn code_problems_here(&self) -> Vec<(std::ops::Range<usize>, bool, &str)> {
        let Some(open) = self.open_file.as_deref().filter(|_| self.language().is_some()) else { return Vec::new() };
        let unbuilt = matches!(self.code.help, Help::Server(_, Some(UNBUILT)));
        let here = self.code.servers.problems().filter(|(path, _)| *path == open && !unbuilt).flat_map(|(_, problems)| problems);
        let mut all: Vec<_> = here.map(|problem| {
            let (start, end) = (problem.start.offset(&self.buffer), problem.end.offset(&self.buffer));
            // At the end of the text there is nothing to mark but what is before.
            let start = if start >= self.buffer.len() { self.buffer.floor_char_boundary(start.saturating_sub(1)) } else { start };
            (start..end.max(start + 1).min(self.buffer.len()), problem.is_error, problem.message.as_str())
        })
        .filter(|(range, _, _)| !range.is_empty())
        .collect();
        // What the compiler has said is of the file as it was saved.
        let said = self.live.problems.iter().filter(|problem| !self.dirty() && same_file(&problem.path, open));
        for problem in said {
            let at = self.offset_of(problem.line, problem.column);
            let (start, end) = word_at(&self.buffer, at);
            let range = at..if start < end { end } else { (at + 1).min(self.buffer.len()) };
            let line = self.buffer[..at].rfind('\n').map_or(0, |end| end + 1);
            let told = all.iter().any(|(other, is_error, _)| *is_error == problem.is_error && other.start >= line && !self.buffer[line..other.start.max(line)].contains('\n'));
            if !told && !range.is_empty() && self.buffer.is_char_boundary(range.end) {
                all.push((range, problem.is_error, problem.message.as_str()));
            }
        }
        all
    }

    /// The byte of the buffer at a line and a column, both from 1.
    fn offset_of(&self, line: usize, column: usize) -> usize {
        let start = self.buffer.split_inclusive('\n').take(line.saturating_sub(1)).map(str::len).sum::<usize>();
        let end = self.buffer[start..].find('\n').map_or(self.buffer.len(), |length| start + length);
        self.buffer.floor_char_boundary((start + column.saturating_sub(1)).min(end))
    }

    /// Takes the editor to a place of another file than `.ecl`.
    pub fn go_to_line(&mut self, path: &Path, line: usize, column: usize) {
        self.open_path(self.known(path));
        self.pending_cursor = Some(self.offset_of(line, column));
    }

    /// Asks the server about the open file.
    fn ask(&mut self, ask: &Ask, offset: usize) -> Option<Answer> {
        let answer = self.open_file.as_deref().map(|path| self.code.servers.ask(ask, path, offset));
        let answer = answer.unwrap_or(Some(Answer::Nothing(None)));
        self.code.waits = answer.is_none();
        answer
    }

    /// A place that the server tells, by the bytes of its file.
    fn place_of(&self, found: &Found) -> Option<Place> {
        let text = self.text_of(&found.path)?;
        Some(Place { path: found.path.clone(), start: found.start.offset(&text), end: found.end.offset(&text) })
    }

    pub(super) fn code_completions(&mut self, language: &'static Language, offset: usize) -> Option<(usize, Vec<Completion>)> {
        let path = self.open_file.clone()?;
        let start = word_at(&self.buffer, offset).0;
        let before = hash(&self.buffer[..start]);
        self.code.words.take_if(|words| (&words.path, words.start, words.before) != (&path, start, before));
        if self.code.words.as_ref().is_some_and(|words| words.all) {
            self.code.waits = false;
        } else if self.code.servers.can(&Ask::Complete, &path) {
            let found = match self.ask(&Ask::Complete, offset) {
                Some(Answer::Words(words, all)) => Some((words.into_iter().map(completion).collect(), all)),
                Some(_) => Some((Vec::new(), true)),
                // The ones so far do until then.
                None => None,
            };
            if let Some((words, all)) = found {
                self.code.words = Some(Words { path, start, before, words, all });
            }
        } else {
            self.code.waits = false;
            let words = own_words(&self.buffer, language.id, offset);
            self.code.words = Some(Words { path, start, before, words, all: true });
        }
        self.code.words.as_ref().map(|words| (start, words.words.clone()))
    }

    pub(super) fn code_definition(&mut self, offset: usize) -> Option<Place> {
        let start = word_at(&self.buffer, offset).0;
        match self.ask(&Ask::Definition, start)? {
            Answer::Places(places) => self.place_of(places.first()?),
            _ => None,
        }
    }

    pub(super) fn code_uses(&mut self, offset: usize) -> Vec<Place> {
        let start = word_at(&self.buffer, offset).0;
        match self.ask(&Ask::Uses, start) {
            Some(Answer::Places(places)) => places.iter().filter_map(|found| self.place_of(found)).collect(),
            _ => Vec::new(),
        }
    }

    pub(super) fn code_hover(&mut self, offset: usize) -> Option<String> {
        let (start, end) = word_at(&self.buffer, offset);
        if start == end {
            return None;
        }
        match self.ask(&Ask::Hover, start)? {
            Answer::Text(text) => Some(text),
            _ => None,
        }
    }

    pub(super) fn code_name_at(&self, offset: usize) -> Option<(usize, usize)> {
        Some(word_at(&self.buffer, offset)).filter(|(start, end)| start < end)
    }

    pub(super) fn code_renamable(&self, offset: usize) -> Result<String, String> {
        let can = self.open_file.as_deref().is_some_and(|path| self.code.servers.can(&Ask::Rename(String::new()), path));
        if !can {
            return Err("There is no language server here that could rename this".into());
        }
        let (start, end) = self.code_name_at(offset).ok_or("There is no name here")?;
        Ok(self.buffer[start..end].to_string())
    }

    /// Renames in all files of the project. `false` while the server thinks.
    pub(super) fn code_rename(&mut self, offset: usize, new: &str) -> Result<bool, String> {
        if new.is_empty() || !new.chars().all(|c| c.is_alphanumeric() || "_$#".contains(c)) {
            return Err(format!("“{new}” is no name"));
        }
        let start = word_at(&self.buffer, offset).0;
        // One after the other, for it waits for both.
        let Some(definition) = self.ask(&Ask::Definition, start) else { return Ok(false) };
        let Some(answer) = self.ask(&Ask::Rename(new.to_string()), start) else { return Ok(false) };
        let files = match answer {
            Answer::Changes(files) => files,
            Answer::Nothing(Some(why)) => return Err(why),
            _ => return Err("There is no name here".into()),
        };
        let inside = |path: &Path| path.starts_with(&self.root) || std::fs::canonicalize(&self.root).is_ok_and(|root| path.starts_with(root));
        if let Some((other, _)) = files.iter().find(|(path, _)| !inside(path)) {
            return Err(format!("{} is not of this project, and would have to change", other.display()));
        }
        // A server that has not read all files yet changes only those that it
        // knows, which would break the others.
        if let Answer::Places(places) = definition
            && let Some(place) = places.iter().find(|place| !files.iter().any(|(path, _)| same_file(path, &place.path)))
        {
            return Err(match inside(&place.path) {
                true => format!("The language server has not read all of the project yet: it leaves out {}", file_name(&place.path)),
                false => format!("This is of {}, which is not of this project", place.path.display()),
            });
        }
        let count: usize = files.iter().map(|(_, changes)| changes.len()).sum();
        let here = files.iter().find(|(path, _)| self.open_file.as_deref().is_some_and(|open| same_file(path, open)));
        let cursor = here.map_or(start, |(_, changes)| moved(&self.buffer, changes, start));
        let changes: Vec<(PathBuf, Option<String>)> =
            files.iter().filter_map(|(path, changes)| Some((self.known(path), Some(apply(&self.text_of(path)?, changes))))).collect();
        let many = changes.len();
        self.replace(changes);
        self.pending_cursor = Some(self.buffer.floor_char_boundary(cursor));
        self.message = Some(match many {
            1 => format!("Renamed in {count} places, not saved yet"),
            many => format!("Renamed in {count} places of {many} files, not saved yet"),
        });
        Ok(true)
    }

    /// The open file put in order, by the formatter of the settings or by the
    /// server. `None` while that is at work.
    pub fn formatted(&mut self) -> Option<Result<String, String>> {
        let (Some(language), Some(path)) = (self.language(), self.open_file.clone()) else {
            self.code.waits = false;
            return Some(Ok(cw_lang::format::format(&self.buffer)));
        };
        let line = self.code.choices.get(language.id).and_then(|choice| choice.formatter.clone()).filter(|line| !line.trim().is_empty());
        let Some(line) = line else {
            return Some(match self.ask(&Ask::Format, 0)? {
                Answer::Changes(files) => Ok(files.first().map_or(self.buffer.clone(), |(_, changes)| apply(&self.buffer, changes))),
                Answer::Nothing(Some(why)) => Err(why),
                _ if self.code.servers.can(&Ask::Format, &path) => Ok(self.buffer.clone()),
                _ => Err(format!("There is no formatter for {}: Settings, Languages can name one", language.name)),
            });
        };
        self.code.waits = false;
        // What was typed meanwhile is not thrown away.
        self.code.formatting.take_if(|(text, _)| *text != self.buffer);
        let root = self.root.clone();
        let (_, done) = self.code.formatting.get_or_insert_with(|| {
            let (sender, receiver) = channel();
            let text = self.buffer.clone();
            std::thread::spawn(move || {
                // The window may be gone by then.
                let _ = sender.send(run_formatter(&line, &path, &root, &text));
            });
            (self.buffer.clone(), receiver)
        });
        let done = match done.try_recv() {
            Ok(done) => done,
            Err(TryRecvError::Empty) => {
                self.code.waits = true;
                return None;
            }
            Err(TryRecvError::Disconnected) => Err("the formatter broke off".into()),
        };
        self.code.formatting = None;
        Some(done)
    }
}

/// Where a byte of a text is once the changes are made.
fn moved(text: &str, changes: &[Change], offset: usize) -> usize {
    let before = changes.iter().filter(|change| change.end.offset(text) <= offset);
    let (gone, come) = before.fold((0, 0), |(gone, come), change| {
        (gone + change.end.offset(text) - change.start.offset(text), come + change.new.len())
    });
    offset + come - gone
}

fn completion(word: cw_code::server::Word) -> Completion {
    let sort = match word.sort {
        Is::Keyword => Sort::Keyword,
        Is::Function | Is::Type => Sort::Builtin,
        Is::Member => Sort::Property,
        Is::Name => Sort::Name(Kind::Net),
        Is::File => Sort::File,
    };
    Completion { label: word.text, sort, detail: word.detail }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn choice(server: &str) -> Choice {
        Choice { server: Some(server.into()), ..Choice::default() }
    }

    #[test]
    fn a_server_gets_what_it_needs() {
        let root = std::env::temp_dir().join(format!("cw-help-{}", std::process::id()));
        for (file, text) in [("fw/main.c", ""), ("fw/CMakeLists.txt", ""), ("fw/build/compile_commands.json", "[]"), ("app/src/main.rs", ""), ("app/Cargo.toml", "")] {
            std::fs::create_dir_all(root.join(file).parent().unwrap()).unwrap();
            std::fs::write(root.join(file), text).unwrap();
        }
        // Programs that stand in for the servers, which need not be there.
        for name in ["clangd", "rust-analyzer"] {
            std::fs::write(root.join(name), "").unwrap();
        }
        let recipe = Recipe {
            how: How::CMake,
            source: root.join("fw"),
            build: root.join("fw/build"),
            program: root.join("fw/build/a.elf"),
            with: Default::default(),
        };
        let named = |name: &str| choice(&root.join(name).display().to_string());
        let of = |file: &str, recipes: &[Recipe], may_run: bool, choice: &Choice| {
            let path = root.join(file);
            let around = Surroundings { root: &root, recipes, tree: &[], may_run };
            around.help(&path, cw_code::language_of(&path).unwrap(), Some(choice))
        };
        let Help::Server(launch, None) = of("fw/main.c", std::slice::from_ref(&recipe), false, &named("clangd")) else { panic!() };
        assert!(launch.args.iter().any(|arg| *arg == *format!("--compile-commands-dir={}", recipe.build.display())), "{launch:?}");
        // Not built yet, in another folder.
        let unbuilt = Recipe { build: root.join("fw/out"), ..recipe };
        assert!(matches!(of("fw/main.c", &[unbuilt], false, &named("clangd")), Help::Server(_, Some(UNBUILT))));
        // One that runs the project's commands waits for the user.
        assert_eq!(of("app/src/main.rs", &[], false, &named("rust-analyzer")), Help::Untrusted("rust-analyzer".into()));
        let Help::Server(launch, None) = of("app/src/main.rs", &[], true, &named("rust-analyzer")) else { panic!() };
        assert_eq!(launch.root, root.join("app"));
        assert_eq!(of("fw/main.c", &[], true, &choice("")), Help::None);
        assert_eq!(of("fw/main.c", &[], true, &choice("/there/is/none")), Help::Astray("/there/is/none".into()));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_text_has_words_of_its_own() {
        let text = "module lamp(input wire clock); // the lantern\n  wire blink_now = clock;\n  assign bli\nendmodule\n";
        let at = text.find("bli\n").unwrap() + 3;
        let words: Vec<String> = own_words(text, "verilog", at).into_iter().map(|word| word.label).collect();
        assert!(["blink_now", "clock", "lamp", "endmodule"].iter().all(|word| words.contains(&word.to_string())), "{words:?}");
        assert!(!words.iter().any(|word| word == "bli" || word == "lantern"));
        // Nothing is offered in a comment.
        assert!(own_words(text, "verilog", text.find("lantern").unwrap() + 3).is_empty());
        assert_eq!(word_at("a µs_2 b", 5), (2, 7));
    }

    #[test]
    fn a_formatter_of_the_settings() {
        if tools::find("tr").is_none() {
            return;
        }
        let there = std::env::temp_dir();
        assert_eq!(run_formatter("tr a b", Path::new("x.c"), &there, "a a\n"), Ok("b b\n".into()));
        assert!(run_formatter("tr", Path::new("x.c"), &there, "a").is_err());
        assert!(run_formatter("there-is-none", Path::new("x.c"), &there, "a").unwrap_err().contains("Settings, Languages"));
    }
}
