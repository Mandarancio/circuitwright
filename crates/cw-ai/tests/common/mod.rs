//! A stand-in for a model's server: it gives each request the next of the
//! answers it was made with, and keeps what it was asked.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

pub struct Server {
    pub url: String,
    asked: Arc<Mutex<Vec<String>>>,
}

impl Server {
    /// Answers with these, as status and body.
    pub fn new(answers: Vec<(u16, String)>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let asked = Arc::new(Mutex::new(Vec::new()));
        let seen = asked.clone();
        std::thread::spawn(move || {
            for (status, body) in answers {
                let Ok((mut stream, _)) = listener.accept() else { return };
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut request = String::new();
                let mut length = 0;
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    let lower = line.to_lowercase();
                    if let Some(value) = lower.strip_prefix("content-length:") {
                        length = value.trim().parse().unwrap();
                    }
                    if line.trim().is_empty() {
                        break;
                    }
                    request += &line;
                }
                let mut content = vec![0; length];
                reader.read_exact(&mut content).unwrap();
                request += "\n";
                request += &String::from_utf8(content).unwrap();
                seen.lock().unwrap().push(request);
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        Self { url, asked }
    }

    /// The requests so far: the head, an empty line and the body.
    pub fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }
}

/// What Ollama streams for an answer of these pieces.
pub fn ollama(pieces: &[&str]) -> (u16, String) {
    let mut body = String::new();
    for piece in pieces {
        let message = serde_json::json!({"message": {"role": "assistant", "content": piece}, "done": false});
        body += &format!("{message}\n");
    }
    let end = serde_json::json!({"message": {"content": ""}, "done": true, "done_reason": "stop"});
    (200, body + &format!("{end}\n"))
}
