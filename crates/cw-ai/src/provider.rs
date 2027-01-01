//! The servers a model runs on: Ollama, by its own protocol, and all those
//! that speak OpenAI's.

use std::io::{BufRead, BufReader};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Which protocol a server speaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    /// Ollama's own. Its OpenAI-like one has no way to ask for a larger
    /// context, and what does not fit is cut without a word.
    #[default]
    Ollama,
    #[serde(rename = "openai")]
    OpenAi,
}

/// A model and where it is.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Provider {
    pub kind: Kind,
    /// The address; for an OpenAI-like server up to the `/v1`.
    pub url: String,
    pub model: String,
    /// Sent to the server when it is not empty.
    pub key: String,
    /// How many tokens the question, all that goes with it and the answer
    /// may have together.
    pub context: usize,
    /// Whether it may have the web searched and data sheets fetched.
    pub web: bool,
}

impl Default for Provider {
    fn default() -> Self {
        Self {
            kind: Kind::Ollama,
            url: Kind::Ollama.usual_url().into(),
            model: String::new(),
            key: String::new(),
            context: 16_384,
            web: true,
        }
    }
}

/// Without the key, which has no place in a log.
impl std::fmt::Debug for Provider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?} {} at {}", self.kind, self.model, self.url)
    }
}

impl Kind {
    pub fn usual_url(self) -> &'static str {
        match self {
            Kind::Ollama => "http://localhost:11434",
            Kind::OpenAi => "https://api.openai.com/v1",
        }
    }
}

impl Provider {
    /// The name of the computer the server is on.
    pub fn host(&self) -> &str {
        let rest = self.url.split_once("://").map_or(self.url.as_str(), |parts| parts.1);
        let rest = rest.split(['/', '?', '#']).next().unwrap_or_default();
        let rest = rest.rsplit('@').next().unwrap_or_default();
        match rest.strip_prefix('[') {
            Some(v6) => v6.split(']').next().unwrap_or_default(),
            None => rest.split(':').next().unwrap_or_default(),
        }
    }

    /// Whether what is sent stays on this computer.
    pub fn is_local(&self) -> bool {
        let host = self.host();
        let loopback = |ip: std::net::IpAddr| ip.is_loopback();
        host.eq_ignore_ascii_case("localhost") || host.parse().is_ok_and(loopback)
    }

    fn at(&self, path: &str) -> String {
        format!("{}/{path}", self.url.trim().trim_end_matches('/'))
    }

    fn authorization(&self) -> Option<String> {
        let key = self.key.trim();
        (!key.is_empty()).then(|| format!("Bearer {key}"))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    System,
    User,
    Assistant,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Message {
    pub role: Role,
    pub content: String,
    /// Pictures that go with it, as PNG. Not every model sees them.
    pub pictures: Vec<Vec<u8>>,
}

impl Message {
    pub fn system(content: impl Into<String>) -> Self {
        Self { role: Role::System, content: content.into(), pictures: Vec::new() }
    }

    pub fn user(content: impl Into<String>) -> Self {
        Self { role: Role::User, content: content.into(), pictures: Vec::new() }
    }

    pub fn assistant(content: impl Into<String>) -> Self {
        Self { role: Role::Assistant, content: content.into(), pictures: Vec::new() }
    }

    /// As the server wants it.
    fn sent(&self, kind: Kind) -> Value {
        let pictures = self.pictures.iter().map(|picture| base64(picture));
        match kind {
            _ if self.pictures.is_empty() => json!({ "role": self.role, "content": self.content }),
            Kind::Ollama => json!({
                "role": self.role,
                "content": self.content,
                "images": pictures.collect::<Vec<_>>(),
            }),
            Kind::OpenAi => {
                let mut content = vec![json!({ "type": "text", "text": self.content })];
                content.extend(pictures.map(|picture| {
                    let url = format!("data:image/png;base64,{picture}");
                    json!({ "type": "image_url", "image_url": { "url": url } })
                }));
                json!({ "role": self.role, "content": content })
            }
        }
    }
}

/// Bytes as text, as JSON needs them.
pub fn base64(bytes: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for three in bytes.chunks(3) {
        let byte = |at: usize| u32::from(three.get(at).copied().unwrap_or(0));
        let all = byte(0) << 16 | byte(1) << 8 | byte(2);
        for at in 0..4 {
            match at <= three.len() {
                true => text.push(LETTERS[(all >> (18 - 6 * at)) as usize & 63] as char),
                false => text.push('='),
            }
        }
    }
    text
}

/// A piece of what a model says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Heard<'a> {
    /// Of the answer.
    Text(&'a str),
    /// Of what it reasons before that, where the server tells it apart.
    Thought(&'a str),
}

/// How an answer ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Finish {
    Complete,
    /// The model ran out of room.
    CutOff,
    /// By the user.
    Stopped,
}

/// Only connecting has a limit: a model may be loaded and think for minutes.
fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(10)))
        .http_status_as_error(false)
        .build()
        .into()
}

/// The answer to a request, or what is wrong, for people.
fn checked(
    provider: &Provider,
    sent: Result<ureq::http::Response<ureq::Body>, ureq::Error>,
) -> Result<ureq::Body, String> {
    let response = sent.map_err(|error| format!("Cannot reach {}: {error}", provider.url))?;
    let status = response.status();
    let mut body = response.into_body();
    if status.is_success() {
        return Ok(body);
    }
    let text = body.read_to_string().unwrap_or_default();
    let said = serde_json::from_str(&text).ok().and_then(|value: Value| complaint(&value));
    let said = said.unwrap_or_else(|| text.chars().take(300).collect());
    Err(format!("{} answered {}: {}", provider.host(), status.as_u16(), said.trim()))
}

/// What an answer says went wrong.
fn complaint(value: &Value) -> Option<String> {
    let error = value.get("error").filter(|error| !error.is_null())?;
    let text = error.as_str().or_else(|| error.get("message")?.as_str());
    Some(text.map_or_else(|| error.to_string(), str::to_owned))
}

/// Sends `messages` and hands the answer to `hear` piece by piece. Waits
/// until it ends; `stop` is looked at between the pieces.
pub fn chat(
    provider: &Provider,
    messages: &[Message],
    stop: &AtomicBool,
    hear: &mut dyn FnMut(Heard),
) -> Result<Finish, String> {
    let messages: Vec<Value> = messages.iter().map(|message| message.sent(provider.kind)).collect();
    let (path, body) = match provider.kind {
        Kind::Ollama => (
            "api/chat",
            json!({
                "model": provider.model,
                "messages": messages,
                "stream": true,
                "options": { "num_ctx": provider.context },
            }),
        ),
        Kind::OpenAi => (
            "chat/completions",
            json!({ "model": provider.model, "messages": messages, "stream": true }),
        ),
    };
    let mut request = agent().post(provider.at(path));
    if let Some(authorization) = provider.authorization() {
        request = request.header("Authorization", authorization);
    }
    let body = checked(provider, request.send_json(&body))?;

    let mut finish = None;
    for line in BufReader::new(body.into_reader()).lines() {
        if stop.load(Ordering::Relaxed) {
            return Ok(Finish::Stopped);
        }
        let line = line.map_err(|error| format!("The answer broke off: {error}"))?;
        let data = match provider.kind {
            Kind::Ollama => line.trim(),
            // The other fields of an event, and comments, say nothing.
            Kind::OpenAi => match line.strip_prefix("data:") {
                Some(data) => data.trim(),
                None => continue,
            },
        };
        if data.is_empty() {
            continue;
        }
        if data == "[DONE]" {
            return Ok(finish.unwrap_or(Finish::Complete));
        }
        let value: Value = serde_json::from_str(data)
            .map_err(|_| format!("{} does not answer as expected", provider.host()))?;
        if let Some(error) = complaint(&value) {
            return Err(format!("{}: {error}", provider.host()));
        }
        let (said, reason) = match provider.kind {
            Kind::Ollama => (&value["message"], &value["done_reason"]),
            Kind::OpenAi => {
                let choice = &value["choices"][0];
                (&choice["delta"], &choice["finish_reason"])
            }
        };
        let part = |name: &str| said[name].as_str().filter(|text| !text.is_empty());
        // Each server has its own word for it, and some send it under two.
        if let Some(text) = ["reasoning_content", "reasoning", "thinking"].into_iter().find_map(part) {
            hear(Heard::Thought(text));
        }
        if let Some(text) = part("content") {
            hear(Heard::Text(text));
        }
        if let Some(reason) = reason.as_str() {
            finish = Some(if reason == "length" { Finish::CutOff } else { Finish::Complete });
        }
        if provider.kind == Kind::Ollama && value["done"] == true {
            return Ok(finish.unwrap_or(Finish::Complete));
        }
    }
    // Some OpenAI-like servers leave out the `[DONE]`.
    finish.ok_or_else(|| "The answer broke off".into())
}

/// The models the server has, by name.
pub fn models(provider: &Provider) -> Result<Vec<String>, String> {
    let (path, list, name) = match provider.kind {
        Kind::Ollama => ("api/tags", "models", "name"),
        Kind::OpenAi => ("models", "data", "id"),
    };
    let request = agent().get(provider.at(path));
    let request = request.config().timeout_global(Some(Duration::from_secs(20))).build();
    let request = match provider.authorization() {
        Some(authorization) => request.header("Authorization", authorization),
        None => request,
    };
    let mut body = checked(provider, request.call())?;
    let strange = |_| format!("{} does not answer as expected", provider.host());
    let value: Value = body.read_json().map_err(strange)?;
    let entries = value[list].as_array().map(Vec::as_slice).unwrap_or_default();
    let mut names: Vec<String> =
        entries.iter().filter_map(|entry| Some(entry[name].as_str()?.to_owned())).collect();
    names.sort();
    Ok(names)
}

/// Has Ollama fetch a model, which is some gigabytes. `tell` hears what it
/// does and which part of the file it has, 0 to 1. Returns whether it is
/// there; not so when `stop` ended it, and the next time goes on from there.
pub fn pull(provider: &Provider, model: &str, stop: &AtomicBool, tell: &mut dyn FnMut(&str, Option<f64>)) -> Result<bool, String> {
    let request = agent().post(provider.at("api/pull"));
    let body = checked(provider, request.send_json(json!({ "model": model, "stream": true })))?;
    for line in BufReader::new(body.into_reader()).lines() {
        if stop.load(Ordering::Relaxed) {
            return Ok(false);
        }
        let line = line.map_err(|error| format!("The download broke off: {error}"))?;
        let Ok(value) = serde_json::from_str::<Value>(line.trim()) else { continue };
        if let Some(error) = complaint(&value) {
            return Err(error);
        }
        let status = value["status"].as_str().unwrap_or_default();
        if status == "success" {
            return Ok(true);
        }
        let whole = value["total"].as_f64().filter(|total| *total > 0.0);
        tell(status, whole.map(|total| value["completed"].as_f64().unwrap_or(0.0) / total));
    }
    Err("The download broke off".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bytes_as_text() {
        for (bytes, text) in [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foob", "Zm9vYg==")] {
            assert_eq!(base64(bytes.as_bytes()), text);
        }
        assert_eq!(base64(&[0xff, 0xfe, 0xfd]), "//79");
    }

    #[test]
    fn a_picture_goes_as_each_server_wants_it() {
        let mut message = Message::user("what is this?");
        assert_eq!(message.sent(Kind::OpenAi), json!({ "role": "user", "content": "what is this?" }));
        message.pictures.push(b"foo".to_vec());
        assert_eq!(message.sent(Kind::Ollama)["images"], json!(["Zm9v"]));
        assert_eq!(message.sent(Kind::OpenAi)["content"][1]["image_url"]["url"], "data:image/png;base64,Zm9v");
    }
}
