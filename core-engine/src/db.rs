use crate::{EngineError, LearnedWordEntry, SnippetEntry, normalize_bangla};
use rusqlite::{Connection, OpenFlags, params};
use std::collections::HashSet;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_FUZZY_VARIANTS: usize = 240;

#[derive(Debug, Clone)]
pub struct LexiconRow {
    pub roman: String,
    pub bangla: String,
    pub freq: i64,
    pub category: String,
}

#[derive(Debug, Clone)]
pub struct UserLexiconRow {
    pub roman: String,
    pub bangla: String,
    pub count: i64,
    pub last_used: i64,
}

#[derive(Debug, Clone)]
pub struct BigramRow {
    pub next_word: String,
    pub freq: i64,
}

/// Read-only connection to `assets/dict/borno_base.db` with mmap & cache PRAGMAs.
pub struct BaseDb {
    conn: Connection,
}

impl BaseDb {
    pub fn open(path: &Path) -> Result<Self, EngineError> {
        if !path.exists() {
            return Err(EngineError::BaseDbNotFound(path.to_path_buf()));
        }
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let conn = Connection::open_with_flags(path, flags)?;
        // Safe read-only speed optimizations (256 MB mmap covers the entire ~106 MB DB).
        conn.execute_batch(
            "PRAGMA query_only = ON;
             PRAGMA mmap_size = 268435456;
             PRAGMA cache_size = -16384;
             PRAGMA temp_store = MEMORY;",
        )?;
        Ok(Self { conn })
    }

    pub fn exact_lookup(&self, roman: &str, limit: usize) -> Result<Vec<LexiconRow>, EngineError> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT roman, bangla, freq, category
             FROM lexicon
             WHERE roman = ?1
             ORDER BY freq DESC
             LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![roman, limit as i64], |r| {
            Ok(LexiconRow {
                roman: r.get(0)?,
                bangla: r.get(1)?,
                freq: r.get(2)?,
                category: r.get(3)?,
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    /// Fetch exact lexicon matches for a small batch of candidate root words in one query.
    pub fn exact_lookup_many(&self, romans: &[String]) -> Result<Vec<LexiconRow>, EngineError> {
        if romans.is_empty() {
            return Ok(Vec::new());
        }
        let placeholders = std::iter::repeat_n("?", romans.len())
            .collect::<Vec<_>>()
            .join(",");
        let sql = format!(
            "SELECT roman, bangla, freq, category
             FROM lexicon
             WHERE roman IN ({placeholders})
             ORDER BY freq DESC"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let param_refs: Vec<&dyn rusqlite::ToSql> =
            romans.iter().map(|r| r as &dyn rusqlite::ToSql).collect();
        let rows = stmt.query_map(param_refs.as_slice(), |r| {
            Ok(LexiconRow {
                roman: r.get(0)?,
                bangla: r.get(1)?,
                freq: r.get(2)?,
                category: r.get(3)?,
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    pub fn prefix_lookup(
        &self,
        prefix: &str,
        limit: usize,
    ) -> Result<Vec<LexiconRow>, EngineError> {
        let Some(upper) = prefix_upper_bound(prefix) else {
            return Ok(Vec::new());
        };
        let mut stmt = self.conn.prepare_cached(
            "SELECT roman, bangla, freq, category
             FROM lexicon
             WHERE roman >= ?1 AND roman < ?2 AND roman != ?1
             ORDER BY freq DESC
             LIMIT ?3",
        )?;
        let rows = stmt.query_map(params![prefix, upper, limit as i64], |r| {
            Ok(LexiconRow {
                roman: r.get(0)?,
                bangla: r.get(1)?,
                freq: r.get(2)?,
                category: r.get(3)?,
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    /// Targeted edit-distance-1 + phonetic confusion lookup via a single batched `IN (...)`
    /// index seek (no full table scan, no per-variant VDBE round-trip overhead).
    pub fn fuzzy_lookup(&self, input: &str, limit: usize) -> Result<Vec<LexiconRow>, EngineError> {
        if input.len() < 4 || !input.is_ascii() {
            return Ok(Vec::new());
        }
        let variants = generate_fuzzy_variants(input);
        if variants.is_empty() {
            return Ok(Vec::new());
        }

        let placeholders = std::iter::repeat_n("?", variants.len())
            .collect::<Vec<_>>()
            .join(",");
        let sql = format!(
            "SELECT roman, bangla, freq, category
             FROM lexicon
             WHERE roman IN ({placeholders})
             ORDER BY freq DESC
             LIMIT ?"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let cap = (limit * 4).max(16) as i64;
        let mut param_refs: Vec<&dyn rusqlite::ToSql> = Vec::with_capacity(variants.len() + 1);
        for v in &variants {
            param_refs.push(v);
        }
        param_refs.push(&cap);

        let rows = stmt.query_map(param_refs.as_slice(), |r| {
            Ok(LexiconRow {
                roman: r.get(0)?,
                bangla: r.get(1)?,
                freq: r.get(2)?,
                category: r.get(3)?,
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    pub fn bigram_lookup(
        &self,
        prev_word: &str,
        limit: usize,
    ) -> Result<Vec<BigramRow>, EngineError> {
        let prev = normalize_bangla(prev_word);
        if prev.is_empty() {
            return Ok(Vec::new());
        }
        let mut stmt = self.conn.prepare_cached(
            "SELECT next_word, freq
             FROM bigrams
             WHERE prev_word = ?1
             ORDER BY freq DESC
             LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![prev, limit as i64], |r| {
            Ok(BigramRow {
                next_word: r.get(0)?,
                freq: r.get(1)?,
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    pub fn bigram_freq(&self, prev_word: &str, next_word: &str) -> Result<i64, EngineError> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT freq FROM bigrams WHERE prev_word = ?1 AND next_word = ?2 LIMIT 1",
        )?;
        match stmt.query_row(params![prev_word, next_word], |r| r.get::<_, i64>(0)) {
            Ok(v) => Ok(v),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(0),
            Err(e) => Err(e.into()),
        }
    }

    pub fn row_counts(&self) -> Result<(u64, u64), EngineError> {
        let lex: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM lexicon", [], |r| r.get(0))?;
        let bg: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM bigrams", [], |r| r.get(0))?;
        Ok((lex.max(0) as u64, bg.max(0) as u64))
    }
}

/// Writable personal learning database (`borno_user.db`).
pub struct UserDb {
    conn: Connection,
}

impl UserDb {
    pub fn open(path: &Path) -> Result<Self, EngineError> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA busy_timeout = 1000;
             CREATE TABLE IF NOT EXISTS user_lexicon (
                 roman TEXT NOT NULL,
                 bangla TEXT NOT NULL,
                 count INTEGER NOT NULL DEFAULT 1,
                 last_used INTEGER NOT NULL,
                 PRIMARY KEY (roman, bangla)
             );
             CREATE INDEX IF NOT EXISTS idx_user_lexicon_roman_count
                 ON user_lexicon (roman, count DESC, last_used DESC);
             CREATE TABLE IF NOT EXISTS user_bigrams (
                 prev_word TEXT NOT NULL,
                 next_word TEXT NOT NULL,
                 count INTEGER NOT NULL DEFAULT 1,
                 PRIMARY KEY (prev_word, next_word)
             );
             CREATE INDEX IF NOT EXISTS idx_user_bigrams_prev_count
                 ON user_bigrams (prev_word, count DESC);
             CREATE TABLE IF NOT EXISTS user_snippets (
                 trigger TEXT PRIMARY KEY,
                 expansion TEXT NOT NULL,
                 created_at INTEGER NOT NULL
             );",
        )?;
        Ok(Self { conn })
    }

    pub fn exact_lookup(
        &self,
        roman: &str,
        limit: usize,
    ) -> Result<Vec<UserLexiconRow>, EngineError> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT roman, bangla, count, last_used
             FROM user_lexicon
             WHERE roman = ?1
             ORDER BY count DESC, last_used DESC
             LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![roman, limit as i64], |r| {
            Ok(UserLexiconRow {
                roman: r.get(0)?,
                bangla: r.get(1)?,
                count: r.get(2)?,
                last_used: r.get(3)?,
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    /// Fetch exact personal-learning matches for a batch of candidate roots in one query.
    pub fn exact_lookup_many(&self, romans: &[String]) -> Result<Vec<UserLexiconRow>, EngineError> {
        if romans.is_empty() {
            return Ok(Vec::new());
        }
        let placeholders = std::iter::repeat_n("?", romans.len())
            .collect::<Vec<_>>()
            .join(",");
        let sql = format!(
            "SELECT roman, bangla, count, last_used
             FROM user_lexicon
             WHERE roman IN ({placeholders})
             ORDER BY count DESC, last_used DESC"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let param_refs: Vec<&dyn rusqlite::ToSql> =
            romans.iter().map(|r| r as &dyn rusqlite::ToSql).collect();
        let rows = stmt.query_map(param_refs.as_slice(), |r| {
            Ok(UserLexiconRow {
                roman: r.get(0)?,
                bangla: r.get(1)?,
                count: r.get(2)?,
                last_used: r.get(3)?,
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    pub fn prefix_lookup(
        &self,
        prefix: &str,
        limit: usize,
    ) -> Result<Vec<UserLexiconRow>, EngineError> {
        let Some(upper) = prefix_upper_bound(prefix) else {
            return Ok(Vec::new());
        };
        let mut stmt = self.conn.prepare_cached(
            "SELECT roman, bangla, count, last_used
             FROM user_lexicon
             WHERE roman >= ?1 AND roman < ?2 AND roman != ?1
             ORDER BY count DESC, last_used DESC
             LIMIT ?3",
        )?;
        let rows = stmt.query_map(params![prefix, upper, limit as i64], |r| {
            Ok(UserLexiconRow {
                roman: r.get(0)?,
                bangla: r.get(1)?,
                count: r.get(2)?,
                last_used: r.get(3)?,
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    pub fn bigram_lookup(
        &self,
        prev_word: &str,
        limit: usize,
    ) -> Result<Vec<BigramRow>, EngineError> {
        let prev = normalize_bangla(prev_word);
        if prev.is_empty() {
            return Ok(Vec::new());
        }
        let mut stmt = self.conn.prepare_cached(
            "SELECT next_word, count
             FROM user_bigrams
             WHERE prev_word = ?1
             ORDER BY count DESC
             LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![prev, limit as i64], |r| {
            Ok(BigramRow {
                next_word: r.get(0)?,
                freq: r.get(1)?,
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    pub fn bigram_freq(&self, prev_word: &str, next_word: &str) -> Result<i64, EngineError> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT count FROM user_bigrams WHERE prev_word = ?1 AND next_word = ?2 LIMIT 1",
        )?;
        match stmt.query_row(params![prev_word, next_word], |r| r.get::<_, i64>(0)) {
            Ok(v) => Ok(v),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(0),
            Err(e) => Err(e.into()),
        }
    }

    pub fn record_commit(
        &mut self,
        roman: &str,
        bangla: &str,
        prev_word: Option<&str>,
    ) -> Result<(), EngineError> {
        let roman_norm = roman.trim().to_ascii_lowercase();
        let bangla_norm = normalize_bangla(bangla);
        if roman_norm.is_empty() || bangla_norm.is_empty() {
            return Ok(());
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);

        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT INTO user_lexicon (roman, bangla, count, last_used)
             VALUES (?1, ?2, 1, ?3)
             ON CONFLICT(roman, bangla) DO UPDATE SET
                 count = count + 1,
                 last_used = excluded.last_used",
            params![roman_norm, bangla_norm, now],
        )?;
        if let Some(prev_raw) = prev_word {
            let prev_norm = normalize_bangla(prev_raw);
            if !prev_norm.is_empty() {
                tx.execute(
                    "INSERT INTO user_bigrams (prev_word, next_word, count)
                     VALUES (?1, ?2, 1)
                     ON CONFLICT(prev_word, next_word) DO UPDATE SET
                         count = count + 1",
                    params![prev_norm, bangla_norm],
                )?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn row_counts(&self) -> Result<(u64, u64), EngineError> {
        let lex: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM user_lexicon", [], |r| r.get(0))?;
        let bg: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM user_bigrams", [], |r| r.get(0))?;
        Ok((lex.max(0) as u64, bg.max(0) as u64))
    }

    // --- Custom Text Expansion Snippets ---

    pub fn get_snippet(&self, trigger: &str) -> Result<Option<SnippetEntry>, EngineError> {
        let key = trigger.trim().to_ascii_lowercase();
        if key.is_empty() {
            return Ok(None);
        }
        let mut stmt = self.conn.prepare_cached(
            "SELECT trigger, expansion, created_at FROM user_snippets WHERE trigger = ?1 LIMIT 1",
        )?;
        match stmt.query_row(params![key], |r| {
            Ok(SnippetEntry {
                trigger: r.get(0)?,
                expansion: r.get(1)?,
                created_at: r.get(2)?,
            })
        }) {
            Ok(entry) => Ok(Some(entry)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    pub fn list_snippets(&self) -> Result<Vec<SnippetEntry>, EngineError> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT trigger, expansion, created_at FROM user_snippets ORDER BY trigger ASC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(SnippetEntry {
                trigger: r.get(0)?,
                expansion: r.get(1)?,
                created_at: r.get(2)?,
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    pub fn upsert_snippet(&mut self, trigger: &str, expansion: &str) -> Result<(), EngineError> {
        let key = trigger.trim().to_ascii_lowercase();
        let val = expansion.trim();
        if key.is_empty() || val.is_empty() {
            return Ok(());
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        self.conn.execute(
            "INSERT INTO user_snippets (trigger, expansion, created_at)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(trigger) DO UPDATE SET
                 expansion = excluded.expansion,
                 created_at = excluded.created_at",
            params![key, val, now],
        )?;
        Ok(())
    }

    pub fn delete_snippet(&mut self, trigger: &str) -> Result<bool, EngineError> {
        let key = trigger.trim().to_ascii_lowercase();
        let changed = self
            .conn
            .execute("DELETE FROM user_snippets WHERE trigger = ?1", params![key])?;
        Ok(changed > 0)
    }

    // --- Learned Words Management ---

    pub fn list_learned_words(&self, limit: usize) -> Result<Vec<LearnedWordEntry>, EngineError> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT roman, bangla, count, last_used
             FROM user_lexicon
             ORDER BY count DESC, last_used DESC
             LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit.max(1) as i64], |r| {
            Ok(LearnedWordEntry {
                roman: r.get(0)?,
                bangla: r.get(1)?,
                count: r.get(2)?,
                last_used: r.get(3)?,
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    pub fn delete_learned_word(
        &mut self,
        roman: &str,
        bangla: &str,
    ) -> Result<bool, EngineError> {
        let r = roman.trim().to_ascii_lowercase();
        let b = normalize_bangla(bangla);
        let changed = self.conn.execute(
            "DELETE FROM user_lexicon WHERE roman = ?1 AND bangla = ?2",
            params![r, b],
        )?;
        Ok(changed > 0)
    }
}

/// Compute exclusive upper bound for a binary-collated SQLite prefix range scan.
fn prefix_upper_bound(prefix: &str) -> Option<String> {
    if prefix.is_empty() || !prefix.is_ascii() {
        return None;
    }
    let mut bytes = prefix.as_bytes().to_vec();
    while let Some(last) = bytes.pop() {
        if last < 0x7F {
            bytes.push(last + 1);
            return String::from_utf8(bytes).ok();
        }
    }
    None
}

/// Generate bounded edit-distance-1 & common phonetic confusion variants for fast B-tree lookup.
pub fn generate_fuzzy_variants(input: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    seen.insert(input.to_string());

    let mut push = |cand: String| {
        if out.len() < MAX_FUZZY_VARIANTS && cand.len() >= 2 && seen.insert(cand.clone()) {
            out.push(cand);
        }
    };

    // 1. Common Banglish & English phonetic confusions.
    const SWAPS: &[(&str, &str)] = &[
        ("bh", "v"),
        ("v", "bh"),
        ("sh", "s"),
        ("s", "sh"),
        ("ee", "i"),
        ("oo", "u"),
        ("ph", "f"),
        ("f", "ph"),
        ("kh", "k"),
        ("gh", "g"),
        ("th", "t"),
        ("dh", "d"),
        ("ch", "c"),
        ("j", "z"),
        ("z", "j"),
        ("w", "o"),
        ("c", "k"),
        ("k", "c"),
    ];
    for &(from, to) in SWAPS {
        if let Some(pos) = input.find(from) {
            let mut s = String::with_capacity(input.len() + to.len());
            s.push_str(&input[..pos]);
            s.push_str(to);
            s.push_str(&input[pos + from.len()..]);
            push(s);
        }
        if input.matches(from).count() > 1 {
            push(input.replace(from, to));
        }
    }

    let bytes = input.as_bytes();
    let n = bytes.len();

    // 2. Adjacent transpositions (e.g. `preditcion` -> `prediction`).
    for i in 0..n.saturating_sub(1) {
        if bytes[i] != bytes[i + 1] {
            let mut b = bytes.to_vec();
            b.swap(i, i + 1);
            if let Ok(s) = String::from_utf8(b) {
                push(s);
            }
        }
    }

    // 3. Single-character deletions (e.g. `predicction` -> `prediction`).
    for i in 0..n {
        let mut b = Vec::with_capacity(n - 1);
        b.extend_from_slice(&bytes[..i]);
        b.extend_from_slice(&bytes[i + 1..]);
        if let Ok(s) = String::from_utf8(b) {
            push(s);
        }
    }

    // 4. Single-vowel insertions (e.g. `predicton` -> `prediction`, `compter` -> `computer`).
    for i in 1..=n {
        for &v in b"aeiou" {
            let mut b = Vec::with_capacity(n + 1);
            b.extend_from_slice(&bytes[..i]);
            b.push(v);
            b.extend_from_slice(&bytes[i..]);
            if let Ok(s) = String::from_utf8(b) {
                push(s);
            }
        }
    }

    // 5. Common single-character substitutions (vowel/consonant slips).
    const CHAR_ALTS: &[(u8, &[u8])] = &[
        (b'a', b"eo"),
        (b'e', b"ai"),
        (b'i', b"ey"),
        (b'o', b"au"),
        (b'u', b"oa"),
        (b's', b"cz"),
        (b'c', b"sk"),
        (b'k', b"cq"),
        (b't', b"d"),
        (b'd', b"t"),
        (b'b', b"vp"),
        (b'v', b"b"),
        (b'n', b"m"),
        (b'm', b"n"),
        (b'l', b"r"),
        (b'r', b"l"),
    ];
    for i in 0..n {
        for &(ch, alts) in CHAR_ALTS {
            if bytes[i] == ch {
                for &rep in alts {
                    let mut b = bytes.to_vec();
                    b[i] = rep;
                    if let Ok(s) = String::from_utf8(b) {
                        push(s);
                    }
                }
            }
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefix_upper_bound_basic() {
        assert_eq!(prefix_upper_bound("pred").as_deref(), Some("pree"));
        assert_eq!(prefix_upper_bound("ami").as_deref(), Some("amj"));
        assert_eq!(prefix_upper_bound(""), None);
    }

    #[test]
    fn fuzzy_variants_catch_common_typos() {
        let v1 = generate_fuzzy_variants("predicton");
        assert!(v1.contains(&"prediction".to_string()));
        let v2 = generate_fuzzy_variants("compter");
        assert!(v2.contains(&"computer".to_string()));
        let v3 = generate_fuzzy_variants("valobasha");
        assert!(v3.contains(&"bhalobasha".to_string()));
    }
}
