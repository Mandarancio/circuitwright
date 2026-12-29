//! The language model that the user has set up in the assistant.

use std::path::Path;

use cw_ai::Provider;

/// The file with the model's address and key, next to the settings.
pub const FILE: &str = "assistant.toml";
/// The key when the file has none. It is only for servers elsewhere.
const KEY: &str = "CIRCUITWRIGHT_AI_KEY";

/// The model, with the key from the environment when the file has none.
pub fn with_key(mut provider: Provider) -> Provider {
    if provider.key.is_empty() && !provider.is_local() {
        provider.key = std::env::var(KEY).unwrap_or_default();
    }
    provider
}

/// The model in `file`, or why there is none.
pub fn load(file: &Path) -> Result<Provider, String> {
    let none = "no language model is set up: choose one in the application's assistant";
    let text = std::fs::read_to_string(file).map_err(|_| none.to_string())?;
    // The error would quote the line, which may have the key.
    let provider: Provider =
        toml::from_str(&text).map_err(|_| format!("{} is damaged", file.display()))?;
    match provider.model.is_empty() {
        true => Err(none.into()),
        false => Ok(with_key(provider)),
    }
}
