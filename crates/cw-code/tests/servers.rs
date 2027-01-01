//! The client with real servers. Each test returns early without its one;
//! `RUST_ANALYZER` and `VHDL_LS` name those that are not on the path.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use cw_code::server::{Answer, Ask, Launch, Servers, apply};

/// A folder of its own with these files, by the name of the test.
fn folder(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let root = std::env::temp_dir().join(format!("cw-servers-{}-{name}", std::process::id()));
    for (file, text) in files {
        let path = root.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    std::fs::canonicalize(root).unwrap()
}

fn is_there(program: &str) -> bool {
    let found = std::process::Command::new(program).arg("--version").output();
    // That of rustup is there without the server too, and only fails.
    let found = found.is_ok_and(|output| output.status.success());
    if !found {
        eprintln!("{program} is not there: nothing tested");
    }
    found
}

fn launch(program: &str, root: &Path, args: &[&str]) -> Launch {
    Launch {
        program: program.into(),
        args: args.iter().map(Into::into).collect(),
        envs: vec![],
        root: root.to_path_buf(),
        options: serde_json::Value::Null,
    }
}

fn wait<T>(servers: &mut Servers, what: &str, mut done: impl FnMut(&mut Servers) -> Option<T>) -> T {
    let begun = Instant::now();
    loop {
        servers.poll();
        if let Some(value) = done(servers) {
            return value;
        }
        assert!(begun.elapsed() < Duration::from_secs(40), "no {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn messages(servers: &Servers, path: &Path) -> Vec<String> {
    let of_file = servers.problems().filter(|(file, _)| *file == path);
    of_file.flat_map(|(_, problems)| problems).map(|problem| format!("{}: {}", problem.start.line + 1, problem.message)).collect()
}

#[test]
fn clangd_knows_c() {
    if !is_there("clangd") {
        return;
    }
    let text = "#include \"lamp.h\"\nint main(void) {\n    /* µ */ lamp_on(3);\n    return lam;\n}\n";
    let lamp = "#include \"lamp.h\"\nvoid lamp_on(int pin) { (void)pin; }\n";
    let root = folder("c", &[("lamp.h", "/** Turns the lamp on. */\nvoid lamp_on(int pin);\n"), ("lamp.c", lamp), ("main.c", text)]);
    let commands = ["main.c", "lamp.c"].map(|file| serde_json::json!({ "directory": root, "file": file, "command": format!("cc -c {file}") }));
    std::fs::write(root.join("compile_commands.json"), serde_json::json!(commands).to_string()).unwrap();
    let main = root.join("main.c");
    let folder = format!("--compile-commands-dir={}", root.display());
    let launch = launch("clangd", &root, &["-j=2", "--background-index", "--background-index-priority=normal", &folder]);
    let mut servers = Servers::default();
    servers.show(&launch, &main, "c", text);
    let wrong = wait(&mut servers, "problems", |servers| Some(messages(servers, &main)).filter(|all| !all.is_empty()));
    assert!(wrong[0].starts_with("4: Use of undeclared identifier 'lam'"), "{wrong:?}");

    let at = text.find("lam;").unwrap() + 3;
    let Answer::Words(words, _) = wait(&mut servers, "words", |servers| servers.ask(&Ask::Complete, &main, at)) else { panic!() };
    let word = words.iter().find(|word| word.text == "lamp_on").unwrap();
    assert!(word.detail.contains("int pin") && word.detail.contains("void"), "{word:?}");

    let at = text.find("lamp_on").unwrap() + 2;
    let Answer::Text(about) = wait(&mut servers, "hover", |servers| servers.ask(&Ask::Hover, &main, at)) else { panic!() };
    assert!(about.contains("Turns the lamp on"), "{about}");
    let Answer::Places(places) = wait(&mut servers, "definition", |servers| servers.ask(&Ask::Definition, &main, at)) else { panic!() };
    // In the header, until it has read the other file.
    assert!(places[0].start.line == 1 && places[0].path.with_extension("") == root.join("lamp"), "{places:?}");

    // A rename goes through all files, once it has read them.
    let header = root.join("lamp.h");
    let in_header = std::fs::read_to_string(&header).unwrap();
    let rename = Ask::Rename("light".into());
    let files = wait(&mut servers, "rename", |servers| match servers.ask(&rename, &main, at)? {
        Answer::Changes(files) if files.len() == 3 => Some(files),
        _ => {
            servers.ask(&Ask::Rename("other".into()), &main, at);
            None
        }
    });
    let of = |path: &Path| files.iter().find(|(file, _)| file == path).map(|(_, changes)| changes.clone()).unwrap();
    assert!(apply(text, &of(&main)).contains("/* µ */ light(3);"));
    assert!(apply(&in_header, &of(&header)).contains("void light(int pin);"));

    // What is put right is no longer wrong.
    let text = text.replace("lam;", "0;");
    servers.show(&launch, &main, "c", &text);
    wait(&mut servers, "sound code", |servers| messages(servers, &main).is_empty().then_some(()));
    let Answer::Changes(files) = wait(&mut servers, "format", |servers| servers.ask(&Ask::Format, &main, 0)) else { panic!() };
    assert!(apply(&text, &files[0].1).contains("\n  return 0;"));
    drop(servers);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn verible_knows_verilog() {
    if !is_there("verible-verilog-ls") {
        return;
    }
    let text = "module lamp (\n    input  wire clk,\n    output reg  led\n);\n  always @(posedge clk) led <= ~led;\nendmodule\n";
    let root = folder("v", &[("lamp.v", text)]);
    let file = root.join("lamp.v");
    let launch = launch("verible-verilog-ls", &root, &[]);
    let mut servers = Servers::default();
    servers.show(&launch, &file, "verilog", text);
    let at = text.rfind("led").unwrap();
    let Answer::Places(places) = wait(&mut servers, "definition", |servers| servers.ask(&Ask::Definition, &file, at)) else { panic!() };
    assert_eq!(places[0].start.line, 2);
    let broken = text.replace("endmodule", "endmodul");
    servers.show(&launch, &file, "verilog", &broken);
    wait(&mut servers, "problems", |servers| messages(servers, &file).iter().any(|one| one.contains("syntax error")).then_some(()));
    drop(servers);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn vhdl_ls_knows_vhdl() {
    let program = std::env::var("VHDL_LS").unwrap_or("vhdl_ls".into());
    if !is_there(&program) {
        return;
    }
    let text = "library ieee;\nuse ieee.std_logic_1164.all;\nentity lamp is\n  port (clk : in std_logic; led : out std_logic);\nend;\narchitecture a of lamp is\nbegin\n  led <= clks;\nend;\n";
    let root = folder("vhdl", &[("lamp.vhd", text), ("list/vhdl_ls.toml", "")]);
    let file = root.join("lamp.vhd");
    let list = root.join("list/vhdl_ls.toml");
    std::fs::write(&list, format!("[libraries]\nwork.files = [{:?}]\n", file)).unwrap();
    let mut launch = launch(&program, &root, &[]);
    launch.envs.push(("VHDL_LS_CONFIG".into(), list));
    let mut servers = Servers::default();
    servers.show(&launch, &file, "vhdl", text);
    let wrong = wait(&mut servers, "problems", |servers| Some(messages(servers, &file)).filter(|all| !all.is_empty()));
    assert!(wrong[0].starts_with("8: No declaration of 'clks'"), "{wrong:?}");
    let at = text.rfind("led").unwrap();
    let Answer::Places(places) = wait(&mut servers, "definition", |servers| servers.ask(&Ask::Definition, &file, at)) else { panic!() };
    assert_eq!(places[0].start.line, 3);
    drop(servers);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn rust_analyzer_knows_rust() {
    let program = std::env::var("RUST_ANALYZER").unwrap_or("rust-analyzer".into());
    if !is_there(&program) {
        return;
    }
    let text = "struct Lamp {\n    pin: u8,\n}\nfn main() {\n    let lamp = Lamp { pin: 3 };\n    lamp.p;\n}\n";
    let manifest = "[package]\nname = \"lamp\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[workspace]\n";
    let root = folder("rust", &[("Cargo.toml", manifest), ("src/main.rs", text)]);
    let file = root.join("src/main.rs");
    let launch = Launch {
        options: serde_json::json!({
            "checkOnSave": false, "cargo": { "buildScripts": { "enable": false } }, "procMacro": { "enable": false },
            "cachePriming": { "enable": false },
        }),
        ..launch(&program, &root, &[])
    };
    let mut servers = Servers::default();
    servers.show(&launch, &file, "rust", text);
    let at = text.find("lamp.p;").unwrap() + 6;
    let word = wait(&mut servers, "words", |servers| match servers.ask(&Ask::Complete, &file, at)? {
        Answer::Words(words, _) => words.into_iter().find(|word| word.text == "pin"),
        // It has not read the project yet.
        _ => {
            servers.show(&launch, &file, "rust", &format!("{text}\n"));
            servers.show(&launch, &file, "rust", text);
            None
        }
    });
    assert!(word.detail.contains("u8"), "{word:?}");
    drop(servers);
    std::fs::remove_dir_all(root).unwrap();
}
