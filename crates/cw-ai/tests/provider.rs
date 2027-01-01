//! The two protocols, against a server that stands in for the real ones.

mod common;

use std::sync::atomic::AtomicBool;

use common::{Server, ollama};
use cw_ai::{Finish, Heard, Kind, Message, Provider, chat, models, pull};

fn provider(kind: Kind, url: &str) -> Provider {
    Provider { kind, url: url.into(), model: "small".into(), key: "s3cret".into(), context: 9000, web: true }
}

fn ask(provider: &Provider) -> (String, Result<Finish, String>) {
    let mut answer = String::new();
    let messages = [Message::system("rules"), Message::user("why?")];
    let end = chat(provider, &messages, &AtomicBool::new(false), &mut |heard| {
        if let Heard::Text(piece) = heard {
            answer += piece;
        }
    });
    (answer, end)
}

#[test]
fn ollama_streams_an_answer_and_is_told_the_size_of_the_context() {
    let server = Server::new(vec![ollama(&["Be", "cause ⚡"])]);
    let (answer, end) = ask(&provider(Kind::Ollama, &format!("{}/", server.url)));
    assert_eq!((answer.as_str(), end), ("Because ⚡", Ok(Finish::Complete)));
    let asked = &server.asked()[0];
    assert!(asked.starts_with("POST /api/chat "), "{asked}");
    let body: serde_json::Value = serde_json::from_str(asked.split("\n\n").last().unwrap()).unwrap();
    assert_eq!(body["options"]["num_ctx"], 9000);
    assert_eq!(body["model"], "small");
    assert_eq!(body["messages"][1]["content"], "why?");
}

#[test]
fn an_openai_server_streams_events_and_gets_the_key() {
    let body = concat!(
        ": a comment\n\n",
        "data: {\"choices\":[{\"delta\":{\"role\":\"assistant\",\"content\":null}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"content\":\"Be\"}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"content\":\"cause\"},\"finish_reason\":\"length\"}]}\n\n",
        "data: {\"choices\":[],\"usage\":{}}\n\n",
        "data: [DONE]\n\n"
    );
    let server = Server::new(vec![(200, body.into())]);
    let (answer, end) = ask(&provider(Kind::OpenAi, &format!("{}/v1", server.url)));
    assert_eq!((answer.as_str(), end), ("Because", Ok(Finish::CutOff)));
    let asked = server.asked()[0].to_lowercase();
    assert!(asked.starts_with("post /v1/chat/completions "), "{asked}");
    assert!(asked.contains("authorization: bearer s3cret"));
}

#[test]
fn what_the_server_complains_about_is_passed_on() {
    let missing = (404, r#"{"error":"model 'small' not found"}"#.to_string());
    let server = Server::new(vec![missing]);
    let error = ask(&provider(Kind::Ollama, &server.url)).1.unwrap_err();
    assert!(error.contains("model 'small' not found"), "{error}");
    let denied = (401, r#"{"error":{"message":"bad key"}}"#.to_string());
    let server = Server::new(vec![denied]);
    let error = ask(&provider(Kind::OpenAi, &server.url)).1.unwrap_err();
    assert!(error.contains("bad key") && !error.contains("s3cret"), "{error}");
}

#[test]
fn what_a_model_reasons_is_told_apart() {
    let ollama = "{\"message\":{\"thinking\":\"Hm\",\"content\":\"\"}}\n{\"message\":{\"content\":\"Yes\"},\"done\":true}\n";
    let openai = concat!(
        "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"Hm\"}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"content\":\"Yes\"},\"finish_reason\":\"stop\"}]}\n\n",
    );
    for (kind, body) in [(Kind::Ollama, ollama), (Kind::OpenAi, openai)] {
        let server = Server::new(vec![(200, body.into())]);
        let (mut thoughts, mut answer) = (String::new(), String::new());
        let never = AtomicBool::new(false);
        chat(&provider(kind, &server.url), &[Message::user("?")], &never, &mut |heard| match heard {
            Heard::Text(text) => answer += text,
            Heard::Thought(text) => thoughts += text,
        })
        .unwrap();
        assert_eq!((thoughts.as_str(), answer.as_str()), ("Hm", "Yes"));
    }
}

#[test]
fn a_stream_that_breaks_off_is_an_error() {
    let half = (200, "{\"message\":{\"content\":\"Be\"},\"done\":false}\n".to_string());
    let server = Server::new(vec![half]);
    let (answer, end) = ask(&provider(Kind::Ollama, &server.url));
    assert_eq!(answer, "Be");
    assert!(end.unwrap_err().contains("broke off"));
}

#[test]
fn a_server_that_is_not_there_is_named() {
    let error = ask(&provider(Kind::Ollama, "http://127.0.0.1:9")).1.unwrap_err();
    assert!(error.contains("127.0.0.1:9"), "{error}");
}

#[test]
fn stopping_ends_the_answer() {
    let server = Server::new(vec![ollama(&["a", "b", "c"])]);
    let stop = AtomicBool::new(false);
    let mut answer = String::new();
    let end = chat(
        &provider(Kind::Ollama, &server.url),
        &[Message::user("go")],
        &stop,
        &mut |heard| {
            if let Heard::Text(piece) = heard {
                answer += piece;
            }
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
        },
    );
    assert_eq!((answer.as_str(), end), ("a", Ok(Finish::Stopped)));
}

#[test]
fn both_list_their_models() {
    let tags = (200, r#"{"models":[{"name":"qwen:7b"},{"name":"llama:8b"}]}"#.to_string());
    let server = Server::new(vec![tags]);
    let list = models(&provider(Kind::Ollama, &server.url)).unwrap();
    assert_eq!(list, ["llama:8b", "qwen:7b"]);
    let server = Server::new(vec![(200, r#"{"data":[{"id":"big"}]}"#.to_string())]);
    assert_eq!(models(&provider(Kind::OpenAi, &server.url)).unwrap(), ["big"]);
}

#[test]
fn only_a_server_on_this_computer_is_local() {
    let local = |url| provider(Kind::OpenAi, url).is_local();
    assert!(local("http://localhost:11434") && local("http://127.0.0.1:1/v1") && local("http://[::1]:8"));
    assert!(!local("https://api.example.com/v1") && !local("http://localhost.example.com"));
    assert!(!local("http://localhost@example.com/"));
}

#[test]
fn ollama_fetches_a_model() {
    let fetched = |body: &str| {
        let server = Server::new(vec![(200, body.to_string())]);
        let mut told = Vec::new();
        let end = pull(&provider(Kind::Ollama, &server.url), "tiny:1b", &AtomicBool::new(false), &mut |what, part| told.push((what.to_string(), part)));
        assert!(server.asked()[0].starts_with("POST /api/pull ") && server.asked()[0].contains("tiny:1b"));
        (end, told)
    };
    let (end, told) = fetched("{\"status\":\"pulling manifest\"}\n{\"status\":\"pulling ab\",\"total\":200,\"completed\":50}\n{\"status\":\"success\"}\n");
    assert_eq!((end, told), (Ok(true), vec![("pulling manifest".into(), None), ("pulling ab".into(), Some(0.25))]));
    assert_eq!(fetched("{\"error\":\"pull model manifest: file does not exist\"}\n").0, Err("pull model manifest: file does not exist".into()));
    assert!(fetched("{\"status\":\"pulling manifest\"}\n").0.unwrap_err().contains("broke off"));
}
