//! Settings, kept as plain text in `%USERPROFILE%\.deepdive\config.toml`. Keys are never stored here:
//! `key` is only the name of a saved key; the keys themselves are in an encrypted file of their own.

use crate::Mode;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, io, path::PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// The llama-server and model that DeepDive starts itself.
    Bundled,
    LlamaCpp,
    Ollama,
    LmStudio,
    HuggingFace,
    /// One key for the models of many companies, named like "moonshotai/kimi-k3.2-flash".
    OpenRouter,
    /// The models that NVIDIA itself runs, with its own key. For trying out only, and not for personal data.
    Nvidia,
    /// A program on this computer that passes everything on to free models on the internet.
    FreeLlmApi,
    /// OpenAI, Groq, vLLM and anything else with the same API.
    OpenAi,
    Anthropic,
    OpenJarvis,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Provider {
    pub kind: Kind,
    /// Empty means the usual address for this kind.
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub model: String,
    /// Name of the saved key; empty means no key.
    #[serde(default)]
    pub key: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Models {
    /// Which of `providers` picks controls.
    pub choose: String,
    /// Which plans whole tasks and answers questions. Empty turns both off.
    pub plan: String,
    /// Must be true before anything read from the screen may go to a model that is not on this computer.
    pub allow_cloud: bool,
    /// Which one steps in when either of the others fails. It has to be on this computer. Empty turns that off.
    pub fallback: String,
    pub providers: BTreeMap<String, Provider>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Voice {
    pub talk_back: bool,
    pub language: String,
    /// From -10 (slow) to 10 (fast).
    pub rate: i32,
    /// Who reads aloud: "moods" for a KittenTTS voice that fits the moment, the name of one of them, or "windows".
    /// Without the KittenTTS files, or in another language than English, it is always Windows' voice.
    pub speaker: String,
    /// Listens for `name` all the time, on this computer only, and then for a request. Off until the person turns it on.
    pub wake: bool,
    /// What the person calls DeepDive. Only used while `wake` is on.
    pub name: String,
    /// Other ways that name was heard when the person tried it out, which count as the name too.
    pub sounds: Vec<String>,
    /// Starts at once with what was heard, also when it is not sure. Otherwise unsure words wait in the box to be checked.
    pub send: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Apps {
    /// Program names without ".exe". `block` always wins; with a non-empty `only`, all others are blocked.
    pub block: Vec<String>,
    pub ask: Vec<String>,
    pub only: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Look {
    /// "left", "centre" or "right", along the top edge.
    pub place: String,
    /// Follow the screen being worked on; otherwise stay on the main one.
    pub follow_screen: bool,
    /// Off also when Windows' own animation setting is off.
    pub motion: bool,
    pub companion: bool,
    /// Its mark: "dots", "brackets" or "scope".
    pub mark: String,
    /// Nothing is on screen while it has nothing to do.
    pub hide: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Links {
    /// The local HTTP API for scripts. This computer only, and a token is always required.
    pub api: bool,
    pub port: u16,
    pub open_jarvis: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub mode: Mode,
    pub shortcut: String,
    pub models: Models,
    pub voice: Voice,
    pub apps: Apps,
    pub look: Look,
    pub links: Links,
    pub keep_logs_days: u32,
    /// Writes down what each part did (see `trace`), to find out later why something went wrong.
    pub detailed_logs: bool,
}

impl Default for Models {
    fn default() -> Self {
        let bundled = Provider { kind: Kind::Bundled, url: String::new(), model: String::new(), key: String::new() };
        Self { choose: "local".into(), plan: String::new(), allow_cloud: false, fallback: "local".into(), providers: BTreeMap::from([("local".into(), bundled)]) }
    }
}
impl Default for Voice {
    fn default() -> Self {
        Self { talk_back: false, language: "en-US".into(), rate: 1, speaker: "moods".into(), wake: false, name: "Deep Dive".into(), sounds: vec![], send: false }
    }
}
impl Default for Look {
    fn default() -> Self {
        Self { place: "centre".into(), follow_screen: true, motion: true, companion: true, mark: "dots".into(), hide: false }
    }
}
impl Default for Links {
    fn default() -> Self {
        Self { api: false, port: 9932, open_jarvis: String::new() }
    }
}
impl Default for Config {
    fn default() -> Self {
        Self {
            mode: Mode::Preview,
            shortcut: "ctrl+shift+space".into(),
            models: Models::default(),
            voice: Voice::default(),
            apps: Apps::default(),
            look: Look::default(),
            links: Links::default(),
            keep_logs_days: 14,
            detailed_logs: true,
        }
    }
}

/// `%USERPROFILE%\.deepdive`, or `DEEPDIVE_HOME` when set (tests use that).
pub fn home() -> PathBuf {
    std::env::var_os("DEEPDIVE_HOME").map(PathBuf::from).unwrap_or_else(|| {
        PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default()).join(".deepdive")
    })
}

impl Config {
    /// Defaults when there is no file. A file with a mistake is an error, never silently replaced.
    pub fn load() -> io::Result<Self> {
        match std::fs::read_to_string(home().join("config.toml")) {
            Ok(text) => toml::from_str(&text).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string())),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e),
        }
    }

    /// Written to a temporary file first, so a crash cannot leave half a file.
    pub fn save(&self) -> io::Result<()> {
        let text = toml::to_string_pretty(self).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
        std::fs::create_dir_all(home())?;
        let (temp, real) = (home().join("config.toml.new"), home().join("config.toml"));
        std::fs::write(&temp, text)?;
        std::fs::rename(temp, real)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_mistakes() {
        let text = toml::to_string_pretty(&Config::default()).unwrap();
        assert_eq!(toml::from_str::<Config>(&text).unwrap(), Config::default());
        assert_eq!(toml::from_str::<Config>("").unwrap(), Config::default());
        assert!(toml::from_str::<Config>("mdoe = 'live'").is_err());
        let c: Config = toml::from_str("[models]\nchoose='o'\n[models.providers.o]\nkind='ollama'\nmodel='qwen3.5:0.8b'").unwrap();
        assert_eq!(c.models.providers["o"].kind, Kind::Ollama);
    }
}
