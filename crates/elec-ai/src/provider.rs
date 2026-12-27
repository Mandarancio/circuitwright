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
}

impl Default for Provider {
    fn default() -> Self {
        Self {
            kind: Kind::Ollama,
            url: Kind::Ollama.usual_url().into(),
            model: String::new(),
            key: String::new(),
            context: 16_384,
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

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Message {
    pub role: Role,
    pub content: String,
}

impl Message {
    pub fn system(content: impl Into<String>) -> Self {
        Self { role: Role::System, content: content.into() }
    }

    pub fn user(content: impl Into<String>) -> Self {
        Self { role: Role::User, content: content.into() }
    }

    pub fn assistant(content: impl Into<String>) -> Self {
        Self { role: Role::Assistant, content: content.into() }
    }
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

/// Sends `messages` and hands the answer to `on_text` piece by piece. Waits
/// until it ends; `stop` is looked at between the pieces.
pub fn chat(
    provider: &Provider,
    messages: &[Message],
    stop: &AtomicBool,
    on_text: &mut dyn FnMut(&str),
) -> Result<Finish, String> {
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
        let (text, reason) = match provider.kind {
            Kind::Ollama => (&value["message"]["content"], &value["done_reason"]),
            Kind::OpenAi => {
                let choice = &value["choices"][0];
                (&choice["delta"]["content"], &choice["finish_reason"])
            }
        };
        if let Some(text) = text.as_str().filter(|text| !text.is_empty()) {
            on_text(text);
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
