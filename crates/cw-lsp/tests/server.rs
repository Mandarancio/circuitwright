//! The protocol, as an editor speaks it.

use std::path::PathBuf;

use lsp_server::{Connection, Message, Notification, Request, RequestId};
use serde_json::{Value, json};

struct Editor {
    connection: Option<Connection>,
    server: Option<std::thread::JoinHandle<()>>,
    dir: PathBuf,
    id: i32,
}

impl Drop for Editor {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Editor {
    fn new(files: &[(&str, &str)]) -> Self {
        let dir = std::env::temp_dir().join(format!("cw-server-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        for (name, text) in files {
            std::fs::write(dir.join(name), text).unwrap();
        }
        let (server, client) = Connection::memory();
        let server = std::thread::spawn(move || cw_lsp::server::serve(&server).unwrap());
        let mut editor = Self { connection: Some(client), server: Some(server), dir, id: 0 };
        let root = editor.uri("");
        let answer = editor.ask("initialize", json!({ "capabilities": {}, "rootUri": root }));
        assert_eq!(answer["capabilities"]["hoverProvider"], true);
        editor.tell("initialized", json!({}));
        editor
    }

    fn uri(&self, name: &str) -> String {
        format!("file://{}", self.dir.join(name).display())
    }

    fn send(&self, message: Message) {
        self.connection.as_ref().unwrap().sender.send(message).unwrap();
    }

    fn tell(&self, method: &str, params: Value) {
        self.send(Message::Notification(Notification::new(method.into(), params)));
    }

    fn receive(&self) -> Message {
        let wait = std::time::Duration::from_secs(20);
        self.connection.as_ref().unwrap().receiver.recv_timeout(wait).expect("an answer")
    }

    /// The result, or the error's message.
    fn ask(&mut self, method: &str, params: Value) -> Value {
        self.id += 1;
        let id = RequestId::from(self.id);
        self.send(Message::Request(Request::new(id.clone(), method.into(), params)));
        loop {
            if let Message::Response(response) = self.receive()
                && response.id == id
            {
                let response = serde_json::to_value(&response).unwrap();
                return match response.get("error") {
                    Some(error) => error["message"].clone(),
                    None => response["result"].clone(),
                };
            }
        }
    }

    fn open(&self, name: &str, text: &str) {
        let document = json!({ "uri": self.uri(name), "languageId": "ecl", "version": 1, "text": text });
        self.tell("textDocument/didOpen", json!({ "textDocument": document }));
    }

    fn at(&self, name: &str, line: u32, character: u32) -> Value {
        json!({ "textDocument": { "uri": self.uri(name) }, "position": { "line": line, "character": character } })
    }

    /// The next problems told of a file.
    fn problems(&self, name: &str) -> Vec<String> {
        loop {
            if let Message::Notification(note) = self.receive()
                && note.params["uri"] == self.uri(name)
            {
                let list = note.params["diagnostics"].as_array().unwrap().clone();
                return list.iter().map(|d| d["message"].as_str().unwrap().into()).collect();
            }
        }
    }
}

const MAIN: &str = "import \"f.ecl\" as f\nVCC = 5V\nF1 = f.lowpass { in = VCC }\nF1.out -- R9 -- GND\nR9 = 1k\n";
const FILTERS: &str = "circuit lowpass {\n    input in\n    output out\n    R1 = 1k\n    in -- R1 -- out\n}\n";

#[test]
fn an_editor_gets_what_it_asks_for() {
    let mut editor = Editor::new(&[("main.ecl", MAIN), ("f.ecl", FILTERS)]);
    editor.open("main.ecl", MAIN);
    let at = editor.at("main.ecl", 2, 9);
    let found = editor.ask("textDocument/definition", at.clone());
    assert_eq!(found["uri"], editor.uri("f.ecl"));
    assert_eq!(found["range"]["start"], json!({ "line": 0, "character": 8 }));
    let hover = editor.ask("textDocument/hover", at);
    assert!(hover["contents"]["value"].as_str().unwrap().contains("input in"));
    let found = editor.ask("textDocument/completion", editor.at("main.ecl", 3, 3));
    let labels: Vec<&str> = found.as_array().unwrap().iter().map(|c| c["label"].as_str().unwrap()).collect();
    assert_eq!(labels, ["in", "out", "R1"]);
    assert_eq!(found[1]["textEdit"]["newText"], "out");
    let symbols = editor.ask("textDocument/documentSymbol", json!({ "textDocument": { "uri": editor.uri("f.ecl") } }));
    assert_eq!(symbols[0]["name"], "lowpass");
    assert_eq!(symbols[0]["children"][2]["name"], "R1");
    let marks = editor.ask("textDocument/documentHighlight", editor.at("main.ecl", 4, 0));
    assert_eq!(marks.as_array().unwrap().len(), 2);

    editor.id += 1;
    editor.send(Message::Request(Request::new(editor.id.into(), "shutdown".into(), Value::Null)));
    editor.tell("exit", Value::Null);
    editor.server.take().unwrap().join().unwrap();
}

#[test]
fn the_linter_warns_in_the_editor() {
    let chip = "part chip { top 8 VCC\n left 1 IN, 2 OUT\n bottom 4 GND }\nVCC = 5V\n";
    let code = format!("{chip}U1 = chip\nVCC -- U1.VCC\nU1.GND -- GND\nU1.IN -- U1.OUT\n");
    let editor = Editor::new(&[("main.ecl", &code)]);
    editor.open("main.ecl", &code);
    let found = editor.problems("main.ecl");
    assert!(found.len() == 1 && found[0].contains("no capacitor"), "{found:?}");
}

#[test]
fn a_rename_is_an_edit_of_all_files_or_a_reason() {
    let mut editor = Editor::new(&[("main.ecl", MAIN), ("f.ecl", FILTERS)]);
    editor.open("f.ecl", FILTERS);
    let mut at = editor.at("f.ecl", 0, 9);
    let name = editor.ask("textDocument/prepareRename", at.clone());
    assert_eq!(name["placeholder"], "lowpass");
    at["newName"] = "rc".into();
    let edit = editor.ask("textDocument/rename", at.clone());
    assert_eq!(edit["changes"].as_object().unwrap().len(), 2);
    assert_eq!(edit["changes"][editor.uri("main.ecl")][0]["newText"], "rc");
    at["newName"] = "r c".into();
    assert!(editor.ask("textDocument/rename", at).as_str().unwrap().contains("not a name"));
}

#[test]
fn problems_come_and_go_with_the_text() {
    let editor = Editor::new(&[("main.ecl", MAIN), ("f.ecl", FILTERS)]);
    // A change to a file shows in the one that uses it.
    editor.open("main.ecl", MAIN);
    assert_eq!(editor.problems("main.ecl"), [""; 0]);
    editor.open("f.ecl", &FILTERS.replace("output out", "output o"));
    let found = editor.problems("main.ecl");
    assert!(!found.is_empty(), "there is no F1.out to use");
    let change = json!({ "textDocument": { "uri": editor.uri("f.ecl"), "version": 2 }, "contentChanges": [{ "text": FILTERS }] });
    editor.tell("textDocument/didChange", change);
    assert_eq!(editor.problems("main.ecl"), [""; 0]);
}

#[test]
fn code_is_laid_out() {
    let mut editor = Editor::new(&[]);
    editor.open("x.ecl", "circuit a {\ninput in\n}\n");
    let params = json!({ "textDocument": { "uri": editor.uri("x.ecl") }, "options": { "tabSize": 4, "insertSpaces": true } });
    let edits = editor.ask("textDocument/formatting", params);
    assert_eq!(edits[0]["newText"], "circuit a {\n    input in\n}\n");
}

#[test]
fn what_it_does_not_know_is_an_error_and_no_end() {
    let mut editor = Editor::new(&[("main.ecl", MAIN)]);
    assert!(editor.ask("textDocument/moon", json!({})).as_str().unwrap().contains("moon"));
    assert!(editor.ask("textDocument/hover", json!({ "wrong": 1 })).is_string());
    assert!(editor.ask("textDocument/hover", editor.at("main.ecl", 1, 0)).is_object());
}
