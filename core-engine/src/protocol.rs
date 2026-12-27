//! Versioned NDJSON IPC protocol shared by `borno-daemon` and platform IME clients.

use crate::{Candidate, EngineStats, LearnedWordEntry, SnippetEntry, SuggestResponse, UserConfig};
use serde::{Deserialize, Serialize};

pub const PROTOCOL_VERSION: u32 = 1;

fn default_limit() -> usize {
    5
}

fn default_learned_limit() -> usize {
    100
}

/// Incoming JSON-lines request accepted by `borno-daemon`.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum DaemonRequest {
    Ping,
    Stats,
    Suggest {
        input: String,
        #[serde(default)]
        prev: Option<String>,
        #[serde(default = "default_limit")]
        limit: usize,
    },
    PredictNext {
        prev: String,
        #[serde(default = "default_limit")]
        limit: usize,
    },
    Commit {
        roman: String,
        bangla: String,
        #[serde(default)]
        prev: Option<String>,
    },
    GetConfig,
    SaveConfig {
        config: UserConfig,
    },
    ListSnippets,
    UpsertSnippet {
        trigger: String,
        expansion: String,
    },
    DeleteSnippet {
        trigger: String,
    },
    ListLearnedWords {
        #[serde(default = "default_learned_limit")]
        limit: usize,
    },
    DeleteLearnedWord {
        roman: String,
        bangla: String,
    },
}

/// Outgoing JSON-lines response emitted by `borno-daemon`.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DaemonResponse {
    Pong {
        ok: bool,
        protocol_version: u32,
        latency_ms: f64,
    },
    Stats {
        ok: bool,
        protocol_version: u32,
        stats: EngineStats,
        latency_ms: f64,
    },
    Suggest {
        ok: bool,
        protocol_version: u32,
        #[serde(flatten)]
        result: SuggestResponse,
    },
    PredictNext {
        ok: bool,
        protocol_version: u32,
        prev: String,
        predictions: Vec<Candidate>,
        latency_ms: f64,
    },
    Commit {
        ok: bool,
        protocol_version: u32,
        latency_ms: f64,
    },
    Config {
        ok: bool,
        protocol_version: u32,
        config: UserConfig,
        latency_ms: f64,
    },
    Snippets {
        ok: bool,
        protocol_version: u32,
        snippets: Vec<SnippetEntry>,
        latency_ms: f64,
    },
    SnippetAck {
        ok: bool,
        protocol_version: u32,
        removed: Option<bool>,
        latency_ms: f64,
    },
    LearnedWords {
        ok: bool,
        protocol_version: u32,
        words: Vec<LearnedWordEntry>,
        latency_ms: f64,
    },
    LearnedWordAck {
        ok: bool,
        protocol_version: u32,
        removed: bool,
        latency_ms: f64,
    },
    Error {
        ok: bool,
        protocol_version: u32,
        error: String,
    },
}

impl DaemonResponse {
    pub fn error(msg: impl Into<String>) -> Self {
        Self::Error {
            ok: false,
            protocol_version: PROTOCOL_VERSION,
            error: msg.into(),
        }
    }
}
