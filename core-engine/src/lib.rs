pub mod config;
pub mod db;
pub mod emoji;
pub mod engine;
pub mod morphology;
pub mod phonetic;
pub mod protocol;
pub mod ranking;

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub use config::{ThemeMode, ToggleHotkey, UserConfig};
pub use engine::BornoEngine;

/// Origin tag for a candidate suggestion shown to the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CandidateSource {
    User,
    Snippet,
    Dict,
    Morphology,
    Fuzzy,
    Phonetic,
    Emoji,
    Neural,
    Bigram,
}

impl CandidateSource {
    pub fn as_str(&self) -> &'static str {
        match self {
            CandidateSource::User => "user",
            CandidateSource::Snippet => "snippet",
            CandidateSource::Dict => "dict",
            CandidateSource::Morphology => "morph",
            CandidateSource::Fuzzy => "fuzzy",
            CandidateSource::Phonetic => "phonetic",
            CandidateSource::Emoji => "emoji",
            CandidateSource::Neural => "neural",
            CandidateSource::Bigram => "bigram",
        }
    }
}

/// Custom user text-expansion snippet stored in `borno_user.db`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnippetEntry {
    pub trigger: String,
    pub expansion: String,
    pub created_at: i64,
}

/// Learned personal word entry stored in `borno_user.db`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LearnedWordEntry {
    pub roman: String,
    pub bangla: String,
    pub count: i64,
    pub last_used: i64,
}

/// A single ranked candidate suggestion or next-word prediction.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Candidate {
    pub text: String,
    pub source: CandidateSource,
    pub roman: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    pub score: i64,
}

/// Response returned by [`BornoEngine::suggest`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SuggestResponse {
    pub input: String,
    pub prev_word: Option<String>,
    pub candidates: Vec<Candidate>,
    pub cache_hit: bool,
    pub latency_ms: f64,
}

/// Basic database statistics for diagnostics and CLI startup banner.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EngineStats {
    pub base_db_path: PathBuf,
    pub user_db_path: PathBuf,
    pub base_lexicon_rows: u64,
    pub base_bigram_rows: u64,
    pub user_lexicon_rows: u64,
    pub user_bigram_rows: u64,
}

/// Pluggable backend trait for future neural transliteration models (e.g., INT8 ONNX via `ort`).
pub trait TransliterationBackend: Send + Sync {
    fn name(&self) -> &str;
    fn transliterate(&self, input: &str, limit: usize) -> Vec<Candidate>;
}

/// Runtime configuration for [`BornoEngine`].
#[derive(Debug, Clone)]
pub struct EngineConfig {
    pub base_db_path: PathBuf,
    pub user_db_path: PathBuf,
    pub config_path: PathBuf,
    pub lru_capacity: usize,
}

impl EngineConfig {
    pub fn new(base_db_path: PathBuf, user_db_path: PathBuf) -> Self {
        let config_path = user_db_path.with_file_name("config.json");
        Self {
            base_db_path,
            user_db_path,
            config_path,
            lru_capacity: 4096,
        }
    }

    /// Discover `borno_base.db` and the OS user data path for `borno_user.db` & `config.json`.
    ///
    /// Supports `BORNOFLOW_BASE_DB` and `BORNOFLOW_USER_DB` environment overrides.
    pub fn discover() -> Result<Self, EngineError> {
        let base_db_path = if let Ok(p) = std::env::var("BORNOFLOW_BASE_DB") {
            let path = PathBuf::from(p);
            if !path.exists() {
                return Err(EngineError::BaseDbNotFound(path));
            }
            path
        } else {
            discover_base_db()?
        };

        let user_db_path = if let Ok(p) = std::env::var("BORNOFLOW_USER_DB") {
            PathBuf::from(p)
        } else {
            let app_folder = if cfg!(windows) {
                "BornoFlow"
            } else {
                "bornoflow"
            };
            dirs::data_local_dir()
                .unwrap_or_else(|| PathBuf::from("."))
                .join(app_folder)
                .join("borno_user.db")
        };

        Ok(Self::new(base_db_path, user_db_path))
    }
}

fn discover_base_db() -> Result<PathBuf, EngineError> {
    let rel = PathBuf::from("assets").join("dict").join("borno_base.db");
    let mut candidates = Vec::new();

    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.join(&rel));
        if let Some(p) = cwd.parent() {
            candidates.push(p.join(&rel));
        }
        if let Some(p) = cwd.parent().and_then(|x| x.parent()) {
            candidates.push(p.join(&rel));
        }
    }

    if let Ok(exe) = std::env::current_exe() {
        let mut dir = exe.parent();
        for _ in 0..5 {
            if let Some(d) = dir {
                candidates.push(d.join(&rel));
                dir = d.parent();
            } else {
                break;
            }
        }
    }

    for path in candidates {
        if path.exists() {
            return Ok(path);
        }
    }

    Err(EngineError::BaseDbNotFound(rel))
}

/// Errors produced by `core-engine`.
#[derive(Debug)]
pub enum EngineError {
    BaseDbNotFound(PathBuf),
    Io(std::io::Error),
    Sqlite(rusqlite::Error),
    LockPoisoned,
}

impl std::fmt::Display for EngineError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            EngineError::BaseDbNotFound(p) => {
                write!(
                    f,
                    "Base dictionary database not found at '{}' (set BORNOFLOW_BASE_DB or run data-pipeline/build_db.py)",
                    p.display()
                )
            }
            EngineError::Io(e) => write!(f, "I/O error: {e}"),
            EngineError::Sqlite(e) => write!(f, "SQLite error: {e}"),
            EngineError::LockPoisoned => write!(f, "Engine mutex poisoned"),
        }
    }
}

impl std::error::Error for EngineError {}

impl From<std::io::Error> for EngineError {
    fn from(err: std::io::Error) -> Self {
        EngineError::Io(err)
    }
}

impl From<rusqlite::Error> for EngineError {
    fn from(err: rusqlite::Error) -> Self {
        EngineError::Sqlite(err)
    }
}

/// Normalize Bengali text to match canonical Unicode NFC forms emitted by `data-pipeline/`.
///
/// Precomposed Bengali nukta letters (`\u{09DC}`, `\u{09DD}`, `\u{09DF}`) are excluded from
/// Unicode NFC composition, so canonical form decomposes them into base + nukta (`\u{09BC}`).
pub fn normalize_bangla(input: &str) -> String {
    let trimmed = input.trim();
    let mut out = String::with_capacity(trimmed.len());
    for ch in trimmed.chars() {
        match ch {
            '\u{09DC}' => {
                out.push('\u{09A1}');
                out.push('\u{09BC}');
            }
            '\u{09DD}' => {
                out.push('\u{09A2}');
                out.push('\u{09BC}');
            }
            '\u{09DF}' => {
                out.push('\u{09AF}');
                out.push('\u{09BC}');
            }
            other => out.push(other),
        }
    }
    out
}
