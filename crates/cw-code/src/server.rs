//! Language servers: programs of others that know C, Rust or Verilog, by the
//! Language Server Protocol. Nothing here waits for one: what is asked is
//! answered at a later call, and `wake` tells when to call again.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::ffi::OsString;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

/// How a server is started. Files with the same one share a process.
#[derive(Debug, Clone, PartialEq)]
pub struct Launch {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    pub envs: Vec<(String, PathBuf)>,
    /// The folder of the project, as the server sees it.
    pub root: PathBuf,
    /// What only this server understands.
    pub options: Value,
}

/// A place in a text as a server counts it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Spot {
    /// From 0.
    pub line: usize,
    column: usize,
    /// Whether columns are counted in UTF-16, not in bytes.
    utf16: bool,
}

impl Spot {
    fn of(text: &str, offset: usize, utf16: bool) -> Self {
        let before = &text[..text.floor_char_boundary(offset)];
        let start = before.rfind('\n').map_or(0, |end| end + 1);
        let column = if utf16 { before[start..].encode_utf16().count() } else { before.len() - start };
        Self { line: before.matches('\n').count(), column, utf16 }
    }

    /// The byte of `text` that it is at, or the nearest one that there is.
    pub fn offset(self, text: &str) -> usize {
        let Some(start) = (match self.line {
            0 => Some(0),
            line => text.match_indices('\n').nth(line - 1).map(|(at, _)| at + 1),
        }) else {
            return text.len();
        };
        let line = text[start..].split('\n').next().unwrap_or_default();
        if !self.utf16 {
            return start + line.floor_char_boundary(self.column);
        }
        let mut units = 0;
        let at = line.char_indices().find(|(_, letter)| {
            let here = units >= self.column;
            units += letter.len_utf16();
            here
        });
        start + at.map_or(line.len(), |(at, _)| at)
    }

    fn read(value: &Value, utf16: bool) -> Option<Self> {
        let number = |name: &str| value[name].as_u64().map(|number| number as usize);
        Some(Self { line: number("line")?, column: number("character")?, utf16 })
    }

    fn json(self) -> Value {
        json!({ "line": self.line, "character": self.column })
    }
}

/// A piece of a file.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub path: PathBuf,
    pub start: Spot,
    pub end: Spot,
}

/// What a server finds wrong.
#[derive(Debug, Clone, PartialEq)]
pub struct Problem {
    pub start: Spot,
    pub end: Spot,
    pub is_error: bool,
    pub message: String,
}

/// What a word on offer is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sort {
    Keyword,
    Function,
    Type,
    Member,
    Name,
    File,
}

/// A word that can be written.
#[derive(Debug, Clone, PartialEq)]
pub struct Word {
    /// What is put in the text.
    pub text: String,
    pub sort: Sort,
    /// A few words about it.
    pub detail: String,
}

/// A piece of a text that gets another.
#[derive(Debug, Clone, PartialEq)]
pub struct Change {
    pub start: Spot,
    pub end: Spot,
    pub new: String,
}

/// What a server can be asked about a place in a file.
#[derive(Debug, Clone, PartialEq)]
pub enum Ask {
    Complete,
    Hover,
    Definition,
    Uses,
    /// With the new name.
    Rename(String),
    Format,
}

impl Ask {
    /// How the protocol calls it, and the server's word that it can.
    fn method(&self) -> (&'static str, &'static str) {
        match self {
            Self::Complete => ("textDocument/completion", "completionProvider"),
            Self::Hover => ("textDocument/hover", "hoverProvider"),
            Self::Definition => ("textDocument/definition", "definitionProvider"),
            Self::Uses => ("textDocument/references", "referencesProvider"),
            Self::Rename(_) => ("textDocument/rename", "renameProvider"),
            Self::Format => ("textDocument/formatting", "documentFormattingProvider"),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Answer {
    /// The words, the best first, and whether these are all.
    Words(Vec<Word>, bool),
    /// Markdown.
    Text(String),
    Places(Vec<Found>),
    Changes(Vec<(PathBuf, Vec<Change>)>),
    /// There is none, perhaps with the reason.
    Nothing(Option<String>),
}

/// Something that was asked, with its answer once that is there.
struct Asked {
    ask: Ask,
    path: PathBuf,
    offset: usize,
    version: i64,
    id: i64,
    at: Instant,
    answer: Option<Answer>,
}

struct Open {
    version: i64,
    text: String,
}

/// For how long an answer is waited for.
const PATIENCE: Duration = Duration::from_secs(20);

/// Called from other threads when there is something new.
pub type Wake = Arc<dyn Fn() + Send + Sync>;

struct Server {
    launch: Launch,
    child: Child,
    /// To its input. Gone once it is told to end.
    input: Option<Sender<Value>>,
    output: Receiver<Value>,
    /// The last lines it wrote for people.
    words: Arc<Mutex<VecDeque<String>>>,
    /// What waits until it has said hello.
    held: Option<Vec<Value>>,
    utf16: bool,
    can: Value,
    open: HashMap<PathBuf, Open>,
    problems: BTreeMap<PathBuf, Vec<Problem>>,
    asked: Vec<Asked>,
    /// What it is doing by itself, by its own name for it.
    busy: BTreeMap<String, String>,
    last: i64,
}

/// The number of the first question, in which both sides say what they can.
const HELLO: i64 = 1;

impl Server {
    fn start(launch: &Launch, wake: Wake) -> Result<Self, String> {
        let name = launch.program.display();
        let mut command = Command::new(&launch.program);
        command.args(&launch.args).envs(launch.envs.iter().map(|(name, value)| (name, value)));
        command.current_dir(&launch.root).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = command.spawn().map_err(|error| format!("cannot run {name}: {error}"))?;
        let (mut stdin, stdout, stderr) = match (child.stdin.take(), child.stdout.take(), child.stderr.take()) {
            (Some(stdin), Some(stdout), Some(stderr)) => (stdin, stdout, stderr),
            _ => return Err(format!("cannot talk to {name}")),
        };
        let (input, to_write) = channel::<Value>();
        std::thread::spawn(move || {
            for message in to_write {
                let text = message.to_string();
                let sent = write!(stdin, "Content-Length: {}\r\n\r\n{text}", text.len()).and_then(|()| stdin.flush());
                if sent.is_err() {
                    break;
                }
            }
        });
        let (sender, output) = channel();
        std::thread::spawn(move || {
            let mut from = BufReader::new(stdout);
            while let Some(message) = read_message(&mut from) {
                if sender.send(message).is_err() {
                    return;
                }
                wake();
            }
            drop(sender);
            wake();
        });
        let words = Arc::new(Mutex::new(VecDeque::new()));
        let kept = words.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(stderr).split(b'\n').map_while(Result::ok) {
                let mut kept = kept.lock().unwrap_or_else(PoisonError::into_inner);
                kept.push_back(String::from_utf8_lossy(&line).chars().take(400).collect::<String>());
                if kept.len() > 6 {
                    kept.pop_front();
                }
            }
        });
        let root = uri(&launch.root);
        let hello = json!({
            "processId": std::process::id(),
            "clientInfo": { "name": "circuitwright" },
            "rootUri": root,
            "rootPath": launch.root,
            "workspaceFolders": [{ "uri": root, "name": "project" }],
            "initializationOptions": launch.options,
            "capabilities": {
                "general": { "positionEncodings": ["utf-8", "utf-16"] },
                "window": { "workDoneProgress": true },
                "workspace": { "configuration": true, "workspaceFolders": true, "workspaceEdit": { "documentChanges": true } },
                "textDocument": {
                    "synchronization": { "didSave": true },
                    "publishDiagnostics": {},
                    "completion": {
                        "completionItem": { "snippetSupport": false, "labelDetailsSupport": true },
                        "contextSupport": true,
                    },
                    "hover": { "contentFormat": ["markdown", "plaintext"] },
                    "definition": { "linkSupport": true },
                    "references": {},
                    "rename": {},
                    "formatting": {},
                },
            },
        });
        let server = Self {
            launch: launch.clone(),
            child,
            input: Some(input),
            output,
            words,
            held: Some(Vec::new()),
            utf16: true,
            can: Value::Null,
            open: HashMap::new(),
            problems: BTreeMap::new(),
            asked: Vec::new(),
            busy: BTreeMap::new(),
            last: HELLO,
        };
        server.write(json!({ "jsonrpc": "2.0", "id": HELLO, "method": "initialize", "params": hello }));
        Ok(server)
    }

    fn write(&self, message: Value) {
        if let Some(input) = &self.input {
            // One that has ended is noticed by what it does not answer.
            let _ = input.send(message);
        }
    }

    fn tell(&mut self, method: &str, params: Value) {
        self.send(json!({ "jsonrpc": "2.0", "method": method, "params": params }));
    }

    fn send(&mut self, message: Value) {
        match &mut self.held {
            Some(held) => held.push(message),
            None => self.write(message),
        }
    }

    /// Gives it the text of a file, if that is new to it.
    fn show(&mut self, path: &Path, language: &str, text: &str) {
        match self.open.get_mut(path) {
            Some(open) if open.text == text => {}
            Some(open) => {
                open.version += 1;
                open.text = text.to_string();
                let version = open.version;
                self.tell(
                    "textDocument/didChange",
                    json!({ "textDocument": { "uri": uri(path), "version": version }, "contentChanges": [{ "text": text }] }),
                );
            }
            None => {
                self.open.insert(path.to_path_buf(), Open { version: 1, text: text.to_string() });
                self.tell(
                    "textDocument/didOpen",
                    json!({ "textDocument": { "uri": uri(path), "languageId": language, "version": 1, "text": text } }),
                );
            }
        }
    }

    fn close(&mut self, path: &Path) {
        if self.open.remove(path).is_some() {
            self.problems.remove(path);
            self.tell("textDocument/didClose", json!({ "textDocument": { "uri": uri(path) } }));
        }
    }

    fn can(&self, ask: &Ask) -> bool {
        !matches!(&self.can[ask.method().1], Value::Null | Value::Bool(false))
    }

    fn ask(&mut self, ask: &Ask, path: &Path, offset: usize) -> Option<Answer> {
        if self.held.is_some() {
            return None;
        }
        if !self.can(ask) {
            return Some(Answer::Nothing(None));
        }
        let Open { version, text } = self.open.get(path)?;
        let (version, spot) = (*version, Spot::of(text, offset, self.utf16));
        let same_kind = |asked: &&mut Asked| std::mem::discriminant(&asked.ask) == std::mem::discriminant(ask);
        if let Some(asked) = self.asked.iter_mut().find(same_kind) {
            if asked.ask == *ask && asked.path == path && asked.offset == offset && asked.version == version {
                if asked.answer.is_none() && asked.at.elapsed() > PATIENCE {
                    asked.answer = Some(Answer::Nothing(Some("the language server does not answer".into())));
                }
                return asked.answer.clone();
            }
            let (id, waits) = (asked.id, asked.answer.is_none());
            self.asked.retain(|asked| asked.id != id);
            if waits {
                self.tell("$/cancelRequest", json!({ "id": id }));
            }
        }
        self.last += 1;
        let id = self.last;
        let mut params = json!({ "textDocument": { "uri": uri(path) }, "position": spot.json() });
        match ask {
            Ask::Complete => params["context"] = json!({ "triggerKind": 1 }),
            Ask::Uses => params["context"] = json!({ "includeDeclaration": true }),
            Ask::Rename(name) => params["newName"] = json!(name),
            Ask::Format => params["options"] = json!({ "tabSize": 4, "insertSpaces": true }),
            Ask::Hover | Ask::Definition => {}
        }
        self.send(json!({ "jsonrpc": "2.0", "id": id, "method": ask.method().0, "params": params }));
        self.asked.push(Asked {
            ask: ask.clone(),
            path: path.to_path_buf(),
            offset,
            version,
            id,
            at: Instant::now(),
            answer: None,
        });
        None
    }

    /// Takes in what it has said. An error is why it has ended.
    fn listen(&mut self) -> Result<bool, String> {
        let mut heard = false;
        loop {
            match self.output.try_recv() {
                Ok(message) => {
                    heard = true;
                    self.hear(message)?;
                }
                Err(TryRecvError::Empty) => return Ok(heard),
                Err(TryRecvError::Disconnected) => {
                    let words = self.words.lock().unwrap_or_else(PoisonError::into_inner);
                    let words: Vec<&str> = words.iter().map(|line| line.trim()).filter(|line| !line.is_empty()).collect();
                    return Err(match words.is_empty() {
                        true => "it has ended".into(),
                        false => format!("it has ended: {}", words[words.len().saturating_sub(3)..].join("\n")),
                    });
                }
            }
        }
    }

    fn hear(&mut self, message: Value) -> Result<(), String> {
        let id = &message["id"];
        let Some(method) = message["method"].as_str() else {
            let Some(id) = id.as_i64() else { return Ok(()) };
            if id == HELLO {
                if let Some(why) = message["error"]["message"].as_str() {
                    return Err(why.to_string());
                }
                let can = &message["result"]["capabilities"];
                self.utf16 = can["positionEncoding"] != "utf-8";
                self.can = can.clone();
                self.write(json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }));
                for held in self.held.take().unwrap_or_default() {
                    self.write(held);
                }
                return Ok(());
            }
            let Some(place) = self.asked.iter().position(|asked| asked.id == id) else { return Ok(()) };
            let error = &message["error"];
            // The text has changed meanwhile, or it is still reading the
            // project: it is asked again.
            if matches!(error["code"].as_i64(), Some(-32802..=-32800)) {
                self.asked.remove(place);
                return Ok(());
            }
            let answer = match error["message"].as_str() {
                Some(why) => Answer::Nothing(Some(why.to_string())),
                None => answer_of(&self.asked[place].ask, &self.asked[place].path, &message["result"], self.utf16),
            };
            self.asked[place].answer = Some(answer);
            return Ok(());
        };
        let params = &message["params"];
        match method {
            "textDocument/publishDiagnostics" => {
                if let Some(path) = params["uri"].as_str().and_then(path_of) {
                    let problems: Vec<Problem> =
                        params["diagnostics"].as_array().into_iter().flatten().filter_map(|one| problem(one, self.utf16)).collect();
                    match problems.is_empty() {
                        true => self.problems.remove(&path),
                        false => self.problems.insert(path, problems),
                    };
                }
            }
            "$/progress" => {
                let (token, value) = (params["token"].to_string(), &params["value"]);
                match value["kind"].as_str() {
                    Some("begin") => {
                        self.busy.insert(token, value["title"].as_str().unwrap_or_default().to_string());
                    }
                    Some("end") => {
                        self.busy.remove(&token);
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        // What it asks of us needs an answer, or it waits.
        if !id.is_null() {
            let result = match method {
                "workspace/configuration" => {
                    let wanted = params["items"].as_array().map_or(0, Vec::len);
                    json!(vec![self.launch.options.clone(); wanted])
                }
                "workspace/applyEdit" => json!({ "applied": false }),
                "workspace/workspaceFolders" => json!([{ "uri": uri(&self.launch.root), "name": "project" }]),
                "client/registerCapability" | "client/unregisterCapability" | "window/workDoneProgress/create"
                | "window/showMessageRequest" => Value::Null,
                _ => {
                    self.write(json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": "not known here" } }));
                    return Ok(());
                }
            };
            self.write(json!({ "jsonrpc": "2.0", "id": id, "result": result }));
        }
        Ok(())
    }
}

impl Drop for Server {
    /// It is asked to end, and made to if it does not.
    fn drop(&mut self) {
        self.write(json!({ "jsonrpc": "2.0", "id": self.last + 1, "method": "shutdown" }));
        self.write(json!({ "jsonrpc": "2.0", "method": "exit" }));
        self.input = None;
        let begun = Instant::now();
        while begun.elapsed() < Duration::from_millis(300) {
            if !matches!(self.child.try_wait(), Ok(None)) {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl std::fmt::Debug for Servers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let running: Vec<&Path> = self.running.iter().map(|server| server.launch.program.as_path()).collect();
        f.debug_struct("Servers").field("running", &running).field("failed", &self.failed).finish()
    }
}

/// The servers that run, each for the files that are open.
#[derive(Default)]
pub struct Servers {
    running: Vec<Server>,
    /// Those that did not start or have ended, and why.
    failed: Vec<(Launch, String)>,
    wake: Option<Wake>,
}

impl Servers {
    /// What is called, from another thread, when there is something new.
    pub fn on_news(&mut self, wake: Wake) {
        self.wake = Some(wake);
    }

    /// Whether it is known what to call.
    pub fn is_heard(&self) -> bool {
        self.wake.is_some()
    }

    /// Gives a file as it is in the editor to its server, which is started if
    /// it does not run. Call it with each change.
    pub fn show(&mut self, launch: &Launch, path: &Path, language: &str, text: &str) {
        // The same one started otherwise, before the settings or the build
        // have changed, is of no more use.
        for server in self.running.iter_mut().filter(|server| server.launch != *launch) {
            server.close(path);
        }
        self.running.retain(|server| server.launch == *launch || server.launch.program != launch.program || !server.open.is_empty());
        if self.failed.iter().any(|(failed, _)| failed == launch) {
            return;
        }
        if !self.running.iter().any(|server| server.launch == *launch) {
            match Server::start(launch, self.wake.clone().unwrap_or_else(|| Arc::new(|| {}))) {
                Ok(server) => self.running.push(server),
                Err(why) => {
                    self.failed.push((launch.clone(), why));
                    return;
                }
            }
        }
        if let Some(server) = self.running.iter_mut().find(|server| server.launch == *launch) {
            server.show(path, language, text);
        }
    }

    /// The file is as on the disk again and out of the editor.
    pub fn close(&mut self, path: &Path) {
        self.running.iter_mut().for_each(|server| server.close(path));
    }

    /// The file was written.
    pub fn saved(&mut self, path: &Path) {
        if let Some(server) = self.of(path) {
            server.tell("textDocument/didSave", json!({ "textDocument": { "uri": uri(path) } }));
        }
    }

    fn of(&mut self, path: &Path) -> Option<&mut Server> {
        self.running.iter_mut().find(|server| server.open.contains_key(path))
    }

    /// Takes in what the servers have said. Returns whether that was
    /// anything.
    pub fn poll(&mut self) -> bool {
        let mut news = false;
        let mut ended = Vec::new();
        self.running.retain_mut(|server| match server.listen() {
            Ok(heard) => {
                news |= heard;
                true
            }
            Err(why) => {
                ended.push((server.launch.clone(), why));
                false
            }
        });
        news |= !ended.is_empty();
        self.failed.extend(ended);
        news
    }

    /// Asks about a byte of a file that was shown. `None` until the answer is
    /// there: ask the same again then. What is asked of each kind replaces
    /// what was asked before.
    pub fn ask(&mut self, ask: &Ask, path: &Path, offset: usize) -> Option<Answer> {
        match self.of(path) {
            Some(server) => server.ask(ask, path, offset),
            None => Some(Answer::Nothing(None)),
        }
    }

    /// Whether there is a server for the file that can answer this. One that
    /// is still starting may.
    pub fn can(&self, ask: &Ask, path: &Path) -> bool {
        let server = self.running.iter().find(|server| server.open.contains_key(path));
        server.is_some_and(|server| server.held.is_some() || server.can(ask))
    }

    /// What the servers find wrong, by file.
    pub fn problems(&self) -> impl Iterator<Item = (&Path, &[Problem])> {
        self.running.iter().flat_map(|server| &server.problems).map(|(path, problems)| (path.as_path(), problems.as_slice()))
    }

    /// What a server is doing by itself, such as reading the project.
    pub fn busy(&self, path: &Path) -> Option<&str> {
        let server = self.running.iter().find(|server| server.open.contains_key(path))?;
        match server.held {
            Some(_) => Some("Starting"),
            None => server.busy.values().next().map(String::as_str),
        }
    }

    /// Why this server does not run.
    pub fn failure(&self, launch: &Launch) -> Option<&str> {
        self.failed.iter().find(|(failed, _)| failed == launch).map(|(_, why)| why.as_str())
    }

    /// Those that have failed may be started again.
    pub fn forgive(&mut self) {
        self.failed.clear();
    }

    /// Ends them all.
    pub fn stop(&mut self) {
        self.running.clear();
        self.failed.clear();
    }

    /// Whether any runs.
    pub fn any(&self) -> bool {
        !self.running.is_empty()
    }
}

fn answer_of(ask: &Ask, path: &Path, result: &Value, utf16: bool) -> Answer {
    let list = |value: &Value| value.as_array().cloned().unwrap_or_default();
    let answer = match ask {
        Ask::Complete => {
            let items = if result.is_array() { list(result) } else { list(&result["items"]) };
            let mut words: Vec<(String, Word)> = items.iter().filter_map(word).collect();
            words.sort_by(|a, b| a.0.cmp(&b.0));
            let mut words: Vec<Word> = words.into_iter().map(|(_, word)| word).collect();
            // A function with several forms is offered once.
            let mut seen = std::collections::HashSet::new();
            words.retain(|word| seen.insert(word.text.clone()));
            Answer::Words(words, result["isIncomplete"] != true)
        }
        Ask::Hover => Answer::Text(markdown(&result["contents"]).trim().to_string()),
        Ask::Definition | Ask::Uses => {
            let places = if result.is_object() { vec![result.clone()] } else { list(result) };
            Answer::Places(places.iter().filter_map(|place| found(place, utf16)).collect())
        }
        Ask::Format => Answer::Changes(vec![(path.to_path_buf(), changes(result, utf16))]),
        Ask::Rename(_) => {
            let mut files: Vec<(PathBuf, Vec<Change>)> = Vec::new();
            for change in list(&result["documentChanges"]) {
                // One that moves files is not for us.
                let Some(path) = change["textDocument"]["uri"].as_str().and_then(path_of) else {
                    return Answer::Nothing(Some("this would rename files too, which cannot be done here".into()));
                };
                files.push((path, changes(&change["edits"], utf16)));
            }
            for (uri, edits) in result["changes"].as_object().into_iter().flatten() {
                if let Some(path) = path_of(uri) {
                    files.push((path, changes(edits, utf16)));
                }
            }
            Answer::Changes(files)
        }
    };
    let empty = match &answer {
        Answer::Words(words, _) => words.is_empty(),
        Answer::Text(text) => text.is_empty(),
        Answer::Places(places) => places.is_empty(),
        Answer::Changes(files) => files.is_empty(),
        Answer::Nothing(_) => false,
    };
    if empty { Answer::Nothing(None) } else { answer }
}

/// The changes of one text, in its order.
fn changes(edits: &Value, utf16: bool) -> Vec<Change> {
    let edits = edits.as_array().into_iter().flatten();
    let mut changes: Vec<Change> = edits
        .filter_map(|edit| {
            let spot = |name: &str| Spot::read(&edit["range"][name], utf16);
            Some(Change { start: spot("start")?, end: spot("end")?, new: edit["newText"].as_str()?.to_string() })
        })
        .collect();
    changes.sort_by_key(|change| (change.start, change.end));
    changes
}

/// A text with the changes in it. Of two that overlap only the first is made.
pub fn apply(text: &str, changes: &[Change]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for change in changes {
        let (start, end) = (change.start.offset(text), change.end.offset(text));
        if start < at || end < start {
            continue;
        }
        out.push_str(&text[at..start]);
        out.push_str(&change.new);
        at = end;
    }
    out + &text[at..]
}

fn found(place: &Value, utf16: bool) -> Option<Found> {
    let (uri, range) = match place["targetUri"].as_str() {
        Some(uri) => (uri, &place["targetSelectionRange"]),
        None => (place["uri"].as_str()?, &place["range"]),
    };
    Some(Found { path: path_of(uri)?, start: Spot::read(&range["start"], utf16)?, end: Spot::read(&range["end"], utf16)? })
}

fn problem(value: &Value, utf16: bool) -> Option<Problem> {
    let range = &value["range"];
    // Mere hints, such as code that is not used here, are left out.
    let severity = value["severity"].as_u64().unwrap_or(1);
    // What clangd could put right by itself is not offered here.
    let message = value["message"].as_str()?.trim().trim_end_matches(" (fix available)").trim_end_matches(" (fixes available)");
    (severity <= 2).then_some(Problem {
        start: Spot::read(&range["start"], utf16)?,
        end: Spot::read(&range["end"], utf16)?,
        is_error: severity == 1,
        message: message.to_string(),
    })
}

/// A word with what it is sorted by.
fn word(item: &Value) -> Option<(String, Word)> {
    let label = item["label"].as_str()?.trim();
    let edit = item["textEdit"]["newText"].as_str();
    let text = edit.or(item["insertText"].as_str()).unwrap_or(label);
    // Without snippets there is nothing to fill in, but some send them still.
    if item["insertTextFormat"] == 2 && text.contains('$') || text.contains('\n') {
        return None;
    }
    let more = [
        label.strip_prefix(text).unwrap_or(if label == text { "" } else { label }),
        item["labelDetails"]["detail"].as_str().unwrap_or_default(),
        item["detail"].as_str().unwrap_or_default(),
    ];
    let more: Vec<&str> = more.iter().map(|more| more.trim()).filter(|more| !more.is_empty()).collect();
    let sort = match item["kind"].as_u64().unwrap_or(1) {
        2..=4 => Sort::Function,
        5 | 10 => Sort::Member,
        7 | 8 | 13 | 22 | 25 => Sort::Type,
        1 | 14 | 15 => Sort::Keyword,
        9 | 17 | 19 => Sort::File,
        _ => Sort::Name,
    };
    let order = item["sortText"].as_str().unwrap_or(label).to_string();
    Some((order, Word { text: text.to_string(), sort, detail: more.join("  ") }))
}

/// What a hover says: a text, a piece of code in a language, or several.
fn markdown(contents: &Value) -> String {
    match contents {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts.iter().map(markdown).collect::<Vec<_>>().join("\n\n"),
        Value::Object(part) => {
            let value = part.get("value").and_then(Value::as_str).unwrap_or_default();
            match part.get("language").and_then(Value::as_str) {
                Some(language) => format!("```{language}\n{value}\n```"),
                None => value.to_string(),
            }
        }
        _ => String::new(),
    }
}

/// The next message of a server; `None` once it has ended or speaks another
/// protocol.
fn read_message(from: &mut impl BufRead) -> Option<Value> {
    const MOST: usize = 256 << 20;
    let mut length = None;
    loop {
        let mut line = String::new();
        if from.read_line(&mut line).ok()? == 0 {
            return None;
        }
        let line = line.trim();
        if line.is_empty() {
            if length.is_some() {
                break;
            }
            continue;
        }
        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse::<usize>().ok().filter(|length| *length < MOST);
        }
    }
    let mut text = vec![0; length?];
    from.read_exact(&mut text).ok()?;
    serde_json::from_slice(&text).ok()
}

/// A path as the protocol writes it.
fn uri(path: &Path) -> String {
    let path = path.to_string_lossy().replace('\\', "/");
    let mut uri = String::from(if path.starts_with('/') { "file://" } else { "file:///" });
    for byte in path.bytes() {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' | b':' => uri.push(byte as char),
            _ => uri += &format!("%{byte:02X}"),
        }
    }
    uri
}

fn path_of(uri: &str) -> Option<PathBuf> {
    let path = uri.strip_prefix("file://")?.as_bytes();
    let mut bytes = Vec::with_capacity(path.len());
    let mut at = 0;
    while at < path.len() {
        let code = path.get(at + 1..at + 3).filter(|_| path[at] == b'%');
        let code = code.and_then(|code| std::str::from_utf8(code).ok()).and_then(|code| u8::from_str_radix(code, 16).ok());
        bytes.push(code.unwrap_or(path[at]));
        at += if code.is_some() { 3 } else { 1 };
    }
    let path = String::from_utf8(bytes).ok()?;
    // `/C:/a` is a path of Windows.
    let drive = path.as_bytes().get(2) == Some(&b':');
    Some(PathBuf::from(if drive { &path[1..] } else { &path }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_are_counted_both_ways() {
        let text = "a = 1\nµΩ𝛀b = 2\n";
        let at = text.find("b = 2").unwrap();
        for utf16 in [true, false] {
            let spot = Spot::of(text, at, utf16);
            assert_eq!((spot.line, spot.column), (1, if utf16 { 4 } else { 8 }));
            assert_eq!(spot.offset(text), at);
            // Past the line and past the text.
            assert_eq!(Spot { column: 99, ..spot }.offset(text), text.len() - 1);
            assert_eq!(Spot { line: 99, ..spot }.offset(text), text.len());
        }
    }

    #[test]
    fn paths_go_both_ways() {
        for path in ["/home/a b/µ#1.c", "/a/100%.v"] {
            assert!(!uri(Path::new(path)).contains([' ', '#', 'µ']));
            assert_eq!(path_of(&uri(Path::new(path))).unwrap(), Path::new(path));
        }
        assert_eq!(path_of("file:///c%3A/a.c").unwrap(), Path::new("c:/a.c"));
        assert_eq!(path_of("https://a/b"), None);
    }

    #[test]
    fn changes_are_made_in_order() {
        let edits = json!([
            { "range": { "start": { "line": 1, "character": 0 }, "end": { "line": 1, "character": 1 } }, "newText": "yy" },
            { "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 1 } }, "newText": "" },
        ]);
        assert_eq!(apply("x\nx = x\n", &changes(&edits, true)), "\nyy = x\n");
    }

    #[test]
    fn a_server_that_ends_is_no_trouble() {
        let launch = |program: &str| Launch {
            program: program.into(),
            args: vec!["-c".into(), "echo it is broken >&2".into()],
            envs: vec![],
            root: std::env::temp_dir(),
            options: Value::Null,
        };
        let mut servers = Servers::default();
        servers.show(&launch("/there/is/none"), Path::new("/a.c"), "c", "");
        assert!(servers.failure(&launch("/there/is/none")).unwrap().starts_with("cannot run"));
        servers.show(&launch("sh"), Path::new("/a.c"), "c", "");
        let begun = Instant::now();
        while servers.failure(&launch("sh")).is_none() && begun.elapsed().as_secs() < 10 {
            servers.poll();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(servers.failure(&launch("sh")).is_some_and(|why| why.contains("ended")));
        assert_eq!(servers.ask(&Ask::Hover, Path::new("/a.c"), 0), Some(Answer::Nothing(None)));
        // It is not tried again until the user says so.
        servers.show(&launch("sh"), Path::new("/a.c"), "c", "x");
        assert!(!servers.any());
    }
}
