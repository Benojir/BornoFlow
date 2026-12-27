use crate::config;
use crate::db::{BaseDb, UserDb};
use crate::{
    Candidate, CandidateSource, EngineConfig, EngineError, EngineStats, LearnedWordEntry,
    SnippetEntry, SuggestResponse, TransliterationBackend, UserConfig, emoji, morphology,
    normalize_bangla, phonetic, ranking,
};
use lru::LruCache;
use std::collections::HashMap;
use std::num::NonZeroUsize;
use std::sync::{Arc, Mutex};
use std::time::Instant;

const MAX_CACHED_LIMIT: usize = 10;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct CacheKey {
    raw_input: String,
    prev_word: Option<String>,
}

struct EngineInner {
    engine_config: EngineConfig,
    user_config: UserConfig,
    base_db: BaseDb,
    user_db: UserDb,
    cache: LruCache<CacheKey, Vec<Candidate>>,
    backend: Option<Arc<dyn TransliterationBackend>>,
}

/// Thread-safe, cheaply cloneable, OS-independent BornoFlow transliteration & prediction engine.
#[derive(Clone)]
pub struct BornoEngine {
    inner: Arc<Mutex<EngineInner>>,
}

impl BornoEngine {
    /// Open the engine using `BORNOFLOW_BASE_DB` / workspace discovery and the OS data directory.
    pub fn discover() -> Result<Self, EngineError> {
        Self::open(EngineConfig::discover()?)
    }

    /// Open the engine with explicit configuration paths and LRU capacity.
    pub fn open(engine_config: EngineConfig) -> Result<Self, EngineError> {
        let base_db = BaseDb::open(&engine_config.base_db_path)?;
        let user_db = UserDb::open(&engine_config.user_db_path)?;
        let user_config = config::load_config(&engine_config.config_path);
        let cap = NonZeroUsize::new(engine_config.lru_capacity.max(64)).unwrap();
        Ok(Self {
            inner: Arc::new(Mutex::new(EngineInner {
                engine_config,
                user_config,
                base_db,
                user_db,
                cache: LruCache::new(cap),
                backend: None,
            })),
        })
    }

    /// Optionally plug in a future neural transliteration backend (e.g., INT8 ONNX via `ort`).
    pub fn with_backend(self, backend: Arc<dyn TransliterationBackend>) -> Self {
        if let Ok(mut guard) = self.inner.lock() {
            guard.backend = Some(backend);
            guard.cache.clear();
        }
        self
    }

    /// Return database paths and row counts.
    pub fn stats(&self) -> Result<EngineStats, EngineError> {
        let guard = self.inner.lock().map_err(|_| EngineError::LockPoisoned)?;
        let (base_lexicon_rows, base_bigram_rows) = guard.base_db.row_counts()?;
        let (user_lexicon_rows, user_bigram_rows) = guard.user_db.row_counts()?;
        Ok(EngineStats {
            base_db_path: guard.engine_config.base_db_path.clone(),
            user_db_path: guard.engine_config.user_db_path.clone(),
            base_lexicon_rows,
            base_bigram_rows,
            user_lexicon_rows,
            user_bigram_rows,
        })
    }

    // --- Persistent Settings ---

    pub fn get_config(&self) -> Result<UserConfig, EngineError> {
        let guard = self.inner.lock().map_err(|_| EngineError::LockPoisoned)?;
        Ok(guard.user_config.clone())
    }

    pub fn save_config(&self, cfg: UserConfig) -> Result<UserConfig, EngineError> {
        let mut guard = self.inner.lock().map_err(|_| EngineError::LockPoisoned)?;
        let saved = config::save_config(&guard.engine_config.config_path, &cfg)?;
        guard.user_config = saved.clone();
        guard.cache.clear();
        Ok(saved)
    }

    pub fn config_path(&self) -> Result<std::path::PathBuf, EngineError> {
        let guard = self.inner.lock().map_err(|_| EngineError::LockPoisoned)?;
        Ok(guard.engine_config.config_path.clone())
    }

    // --- Custom Text Expansion Snippets ---

    pub fn list_snippets(&self) -> Result<Vec<SnippetEntry>, EngineError> {
        let guard = self.inner.lock().map_err(|_| EngineError::LockPoisoned)?;
        guard.user_db.list_snippets()
    }

    pub fn upsert_snippet(&self, trigger: &str, expansion: &str) -> Result<(), EngineError> {
        let mut guard = self.inner.lock().map_err(|_| EngineError::LockPoisoned)?;
        guard.user_db.upsert_snippet(trigger, expansion)?;
        guard.cache.clear();
        Ok(())
    }

    pub fn delete_snippet(&self, trigger: &str) -> Result<bool, EngineError> {
        let mut guard = self.inner.lock().map_err(|_| EngineError::LockPoisoned)?;
        let removed = guard.user_db.delete_snippet(trigger)?;
        if removed {
            guard.cache.clear();
        }
        Ok(removed)
    }

    // --- Learned Words Management ---

    pub fn list_learned_words(&self, limit: usize) -> Result<Vec<LearnedWordEntry>, EngineError> {
        let guard = self.inner.lock().map_err(|_| EngineError::LockPoisoned)?;
        guard.user_db.list_learned_words(limit)
    }

    pub fn delete_learned_word(&self, roman: &str, bangla: &str) -> Result<bool, EngineError> {
        let mut guard = self.inner.lock().map_err(|_| EngineError::LockPoisoned)?;
        let removed = guard.user_db.delete_learned_word(roman, bangla)?;
        if removed {
            guard.cache.clear();
        }
        Ok(removed)
    }

    /// Compute ranked Top-`limit` Bangla candidates for a Roman input token.
    pub fn suggest(
        &self,
        input: &str,
        prev_word: Option<&str>,
        limit: usize,
    ) -> Result<SuggestResponse, EngineError> {
        let started = Instant::now();
        let trimmed = input.trim();
        let prev_norm = prev_word
            .map(normalize_bangla)
            .filter(|s| !s.is_empty());

        if trimmed.is_empty() || limit == 0 {
            return Ok(SuggestResponse {
                input: trimmed.to_string(),
                prev_word: prev_norm,
                candidates: Vec::new(),
                cache_hit: false,
                latency_ms: started.elapsed().as_secs_f64() * 1000.0,
            });
        }

        let use_cache = limit <= MAX_CACHED_LIMIT;
        let cache_key = CacheKey {
            raw_input: trimmed.to_string(),
            prev_word: prev_norm.clone(),
        };

        let mut guard = self.inner.lock().map_err(|_| EngineError::LockPoisoned)?;

        if use_cache
            && let Some(cached) = guard.cache.get(&cache_key)
        {
            let mut out = cached.clone();
            out.truncate(limit);
            attach_trailing_emoji(trimmed, &mut out, limit, guard.user_config.emoji_suggestions);
            return Ok(SuggestResponse {
                input: trimmed.to_string(),
                prev_word: prev_norm,
                candidates: out,
                cache_hit: true,
                latency_ms: started.elapsed().as_secs_f64() * 1000.0,
            });
        }

        let target_limit = if use_cache { MAX_CACHED_LIMIT } else { limit };
        let candidates = compute_suggestions(&guard, trimmed, prev_norm.as_deref(), target_limit)?;

        if use_cache {
            guard.cache.put(cache_key, candidates.clone());
        }

        let mut out = candidates;
        out.truncate(limit);
        attach_trailing_emoji(trimmed, &mut out, limit, guard.user_config.emoji_suggestions);

        Ok(SuggestResponse {
            input: trimmed.to_string(),
            prev_word: prev_norm,
            candidates: out,
            cache_hit: false,
            latency_ms: started.elapsed().as_secs_f64() * 1000.0,
        })
    }

    /// Predict the next Bengali word given `prev_word`, combining `user_bigrams` + `base_bigrams`.
    pub fn predict_next(
        &self,
        prev_word: &str,
        limit: usize,
    ) -> Result<Vec<Candidate>, EngineError> {
        let prev = normalize_bangla(prev_word);
        if prev.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let guard = self.inner.lock().map_err(|_| EngineError::LockPoisoned)?;
        if !guard.user_config.next_word_prediction {
            return Ok(Vec::new());
        }
        let fetch_limit = (limit * 3).max(15);

        let user_rows = guard.user_db.bigram_lookup(&prev, fetch_limit)?;
        let base_rows = guard.base_db.bigram_lookup(&prev, fetch_limit)?;

        let mut merged: HashMap<String, (i64, i64)> = HashMap::new();
        for r in user_rows {
            merged.entry(r.next_word).or_insert((0, 0)).0 += r.freq;
        }
        for r in base_rows {
            merged.entry(r.next_word).or_insert((0, 0)).1 += r.freq;
        }

        let mut candidates: Vec<Candidate> = merged
            .into_iter()
            .map(|(text, (user_count, base_freq))| {
                let source = if user_count > 0 {
                    CandidateSource::User
                } else {
                    CandidateSource::Bigram
                };
                Candidate {
                    text,
                    source,
                    roman: String::new(),
                    category: Some(if user_count > 0 { "user_bigram" } else { "bigram" }.into()),
                    score: ranking::score_next_word(user_count, base_freq),
                }
            })
            .collect();

        candidates.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.text.cmp(&b.text)));
        candidates.truncate(limit);
        Ok(candidates)
    }

    /// Persist a user-selected `(roman -> bangla)` choice and optional bigram `(prev -> bangla)`.
    /// Respects `UserConfig::auto_learn`.
    pub fn commit(
        &self,
        roman: &str,
        bangla: &str,
        prev_word: Option<&str>,
    ) -> Result<(), EngineError> {
        let mut guard = self.inner.lock().map_err(|_| EngineError::LockPoisoned)?;
        if !guard.user_config.auto_learn {
            return Ok(());
        }
        guard.user_db.record_commit(roman, bangla, prev_word)?;
        // Invalidate cache so subsequent keystrokes immediately reflect personal learning.
        guard.cache.clear();
        Ok(())
    }
}

fn compute_suggestions(
    state: &EngineInner,
    raw_input: &str,
    prev_word: Option<&str>,
    limit: usize,
) -> Result<Vec<Candidate>, EngineError> {
    // Explicit `:keyword` emoji search mode (e.g., `:hasi`, `:smile`, `:love`).
    if let Some(emoji_query) = raw_input.strip_prefix(':') {
        if state.user_config.emoji_suggestions && !emoji_query.is_empty() {
            let matches = emoji::search_emoji_prefix(emoji_query, limit);
            if !matches.is_empty() {
                let q_lower = emoji_query.to_ascii_lowercase();
                return Ok(matches
                    .into_iter()
                    .enumerate()
                    .map(|(i, glyph)| Candidate {
                        text: glyph.to_string(),
                        source: CandidateSource::Emoji,
                        roman: raw_input.to_string(),
                        category: Some(format!("emoji:{q_lower}")),
                        score: ranking::score_emoji_colon(i == 0) - i as i64,
                    })
                    .collect());
            }
        }
        // Keep raw `:query` fallback or bisarga `ঃ` for lone `:`.
        if emoji_query.is_empty() {
            return Ok(vec![Candidate {
                text: "ঃ".into(),
                source: CandidateSource::Phonetic,
                roman: ":".into(),
                category: Some("avro".into()),
                score: ranking::score_phonetic(),
            }]);
        }
        return Ok(vec![Candidate {
            text: raw_input.to_string(),
            source: CandidateSource::Phonetic,
            roman: raw_input.to_string(),
            category: Some("raw".into()),
            score: ranking::score_phonetic(),
        }]);
    }

    let lower = raw_input.to_ascii_lowercase();
    let is_ascii_word = lower.bytes().all(|b| b.is_ascii_alphabetic());
    let mut pool: Vec<Candidate> = Vec::with_capacity(limit * 4);

    if is_ascii_word {
        // Custom user text-expansion snippets always rank #1 on exact trigger match.
        if let Some(snip) = state.user_db.get_snippet(&lower)? {
            pool.push(Candidate {
                text: snip.expansion,
                source: CandidateSource::Snippet,
                roman: snip.trigger,
                category: Some("snippet".into()),
                score: ranking::score_snippet(),
            });
        }

        // Layer 3 (personal): User exact & prefix matches.
        for row in state.user_db.exact_lookup(&lower, limit)? {
            pool.push(Candidate {
                text: row.bangla,
                source: CandidateSource::User,
                roman: row.roman,
                category: Some("user".into()),
                score: ranking::score_user_exact(row.count, row.last_used),
            });
        }
        if lower.len() >= 2 {
            for row in state.user_db.prefix_lookup(&lower, limit)? {
                let rlen = row.roman.len();
                pool.push(Candidate {
                    text: row.bangla,
                    source: CandidateSource::User,
                    roman: row.roman,
                    category: Some("user_prefix".into()),
                    score: ranking::score_user_prefix(row.count, rlen, lower.len()),
                });
            }
        }

        // Layer 1 (dictionary): Exact match lookup.
        let exact_rows = state.base_db.exact_lookup(&lower, (limit * 2).max(10))?;
        let has_strong_exact = exact_rows.iter().any(|r| {
            matches!(
                r.category.as_str(),
                "banglish" | "english" | "dakshina" | "bangla_corpus"
            )
        });
        let exact_count = exact_rows.len();
        for row in exact_rows {
            pool.push(Candidate {
                text: row.bangla,
                source: CandidateSource::Dict,
                roman: row.roman,
                score: ranking::score_dict_exact(row.freq, &row.category),
                category: Some(row.category),
            });
        }

        // Layer 1b (morphology): Dynamic Bengali suffix combiner over all 200k+ roots.
        // Triggered when exact match is missing or weak (e.g., apper, phoneta, filegulo).
        if lower.len() >= 4 && !has_strong_exact {
            let splits = morphology::candidate_splits(&lower);
            if !splits.is_empty() {
                let unique_roots: Vec<String> = {
                    let mut seen = std::collections::HashSet::new();
                    splits
                        .iter()
                        .filter_map(|s| seen.insert(s.root).then(|| s.root.to_string()))
                        .collect()
                };
                let user_roots = state.user_db.exact_lookup_many(&unique_roots)?;
                let base_roots = state.base_db.exact_lookup_many(&unique_roots)?;

                for split in &splits {
                    for urow in user_roots.iter().filter(|r| r.roman == split.root) {
                        let combined = morphology::attach_suffix(
                            &urow.bangla,
                            split.suffix_roman,
                            split.suffix_bn,
                        );
                        pool.push(Candidate {
                            text: combined,
                            source: CandidateSource::Morphology,
                            roman: lower.clone(),
                            category: Some(format!("user+{}", split.suffix_roman)),
                            score: ranking::score_morphology(
                                (urow.count * 100_000).min(9_000_000),
                                "banglish",
                                split.suffix_roman.len(),
                                true,
                            ),
                        });
                    }
                    let mut matched_for_root = 0usize;
                    for brow in base_roots.iter().filter(|r| r.roman == split.root) {
                        let is_strong_root = matches!(
                            brow.category.as_str(),
                            "banglish" | "english" | "dakshina" | "bangla_corpus"
                        );
                        if split.is_single_char_suffix() && !is_strong_root {
                            continue;
                        }
                        let combined = morphology::attach_suffix(
                            &brow.bangla,
                            split.suffix_roman,
                            split.suffix_bn,
                        );
                        pool.push(Candidate {
                            text: combined,
                            source: CandidateSource::Morphology,
                            roman: lower.clone(),
                            category: Some(format!("{}+{}", brow.category, split.suffix_roman)),
                            score: ranking::score_morphology(
                                brow.freq,
                                &brow.category,
                                split.suffix_roman.len(),
                                false,
                            ),
                        });
                        matched_for_root += 1;
                        if matched_for_root >= 2 {
                            break;
                        }
                    }
                }
            }
        }

        // Layer 1 (dictionary): Prefix completion lookup.
        if lower.len() >= 2 {
            let prefix_rows = state.base_db.prefix_lookup(&lower, (limit * 2).max(10))?;
            for row in prefix_rows {
                let rlen = row.roman.len();
                pool.push(Candidate {
                    text: row.bangla,
                    source: CandidateSource::Dict,
                    roman: row.roman,
                    score: ranking::score_dict_prefix(row.freq, &row.category, rlen, lower.len()),
                    category: Some(row.category),
                });
            }
        }

        // Layer 1 (fuzzy typo tolerance): Triggered when exact matches are missing or weak.
        if lower.len() >= 4 && (!has_strong_exact || exact_count == 0) {
            let fuzzy_rows = state.base_db.fuzzy_lookup(&lower, limit)?;
            for row in fuzzy_rows {
                pool.push(Candidate {
                    text: row.bangla,
                    source: CandidateSource::Fuzzy,
                    roman: row.roman,
                    score: ranking::score_fuzzy(row.freq, &row.category),
                    category: Some(row.category),
                });
            }
        }

        // Optional pluggable neural backend (e.g., future INT8 ONNX model via `ort`).
        if let Some(ref backend) = state.backend {
            for mut cand in backend.transliterate(raw_input, limit) {
                cand.source = CandidateSource::Neural;
                cand.score = ranking::score_neural(cand.score);
                pool.push(cand);
            }
        }
    }

    // Layer 2 (deterministic Avro-style phonetic fallback, always case-sensitive).
    let phonetic_text = phonetic::transliterate(raw_input);
    let phonetic_cand = (!phonetic_text.is_empty()).then(|| Candidate {
        text: phonetic_text,
        source: CandidateSource::Phonetic,
        roman: raw_input.to_string(),
        category: Some("avro".into()),
        score: ranking::score_phonetic(),
    });

    // Apply bigram context re-ranking when `prev_word` is supplied.
    if let Some(prev) = prev_word {
        // First deduplicate to avoid querying SQLite multiple times for the same Bangla word.
        let mut seen_texts = std::collections::HashSet::new();
        let mut boost_map: HashMap<String, i64> = HashMap::new();
        for cand in &pool {
            if seen_texts.insert(cand.text.clone()) {
                let u_cnt = state.user_db.bigram_freq(prev, &cand.text)?;
                let b_freq = state.base_db.bigram_freq(prev, &cand.text)?;
                let boost = ranking::bigram_context_boost(u_cnt, b_freq);
                if boost > 0 {
                    boost_map.insert(cand.text.clone(), boost);
                }
            }
        }
        for cand in &mut pool {
            if let Some(&boost) = boost_map.get(&cand.text) {
                cand.score += boost;
            }
        }
    }

    Ok(ranking::finalize_candidates(pool, phonetic_cand, limit))
}

/// Non-intrusive emoji suggestion during normal word typing:
/// applied after truncation to the requested `limit` so it always lands in the
/// visible last slot (e.g., #5) and NEVER steals #1 from a real Bengali word.
fn attach_trailing_emoji(
    raw_input: &str,
    out: &mut Vec<Candidate>,
    limit: usize,
    enabled: bool,
) {
    if !enabled || raw_input.starts_with(':') || out.is_empty() || limit < 2 {
        return;
    }
    let lower = raw_input.to_ascii_lowercase();
    if !lower.bytes().all(|b| b.is_ascii_alphabetic()) {
        return;
    }
    let Some(glyph) = emoji::match_emoji_exact(&lower) else {
        return;
    };
    if out.iter().any(|c| c.text == glyph) {
        return;
    }
    let emoji_cand = Candidate {
        text: glyph.to_string(),
        source: CandidateSource::Emoji,
        roman: lower,
        category: Some("emoji".into()),
        score: ranking::score_emoji_hint(),
    };
    if out.len() < limit {
        out.push(emoji_cand);
    } else {
        let last_idx = limit - 1;
        if !matches!(
            out[last_idx].source,
            CandidateSource::User | CandidateSource::Snippet
        ) {
            out[last_idx] = emoji_cand;
        }
    }
}
