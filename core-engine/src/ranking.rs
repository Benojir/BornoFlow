use crate::{Candidate, CandidateSource};
use std::collections::HashMap;

/// Category priority bonuses ensuring curated Banglish/English and attested Dakshina
/// entries cleanly outrank raw CMUdict conversions when the same Roman key collides.
pub fn category_bonus(category: Option<&str>) -> i64 {
    match category {
        Some("banglish") | Some("english") => 20_000_000,
        Some("dakshina") | Some("bangla_corpus") => 10_000_000,
        Some("aksharantar") => 5_000_000,
        Some("cmudict") => 0,
        _ => 0,
    }
}

pub fn score_snippet() -> i64 {
    // Always #1 when exact trigger matches.
    2_000_000_000
}

pub fn score_emoji_colon(exact: bool) -> i64 {
    if exact { 1_500_000_000 } else { 1_400_000_000 }
}

pub fn score_emoji_hint() -> i64 {
    // Non-intrusive trailing slot hint during normal word typing.
    500_000
}

pub fn score_user_exact(count: i64, last_used: i64) -> i64 {
    // Strongest tier so user commits always beat default dictionary rankings.
    let count_boost = count.clamp(1, 5_000) * 100_000;
    let recency_tiebreak = last_used.rem_euclid(10_000);
    1_000_000_000 + count_boost + recency_tiebreak
}

pub fn score_user_prefix(count: i64, roman_len: usize, input_len: usize) -> i64 {
    let count_boost = count.clamp(1, 2_000) * 50_000;
    let len_penalty = roman_len.saturating_sub(input_len) as i64 * 100_000;
    60_000_000 + count_boost - len_penalty
}

pub fn score_dict_exact(freq: i64, category: &str) -> i64 {
    100_000_000 + category_bonus(Some(category)) + freq.clamp(0, 9_000_000)
}

pub fn score_dict_prefix(freq: i64, category: &str, roman_len: usize, input_len: usize) -> i64 {
    let len_penalty = roman_len.saturating_sub(input_len) as i64 * 100_000;
    20_000_000 + category_bonus(Some(category)) / 2 + freq.clamp(0, 9_000_000) - len_penalty
}

pub fn score_fuzzy(freq: i64, category: &str) -> i64 {
    // Placed above prefix/phonetic fallback when exact matches are missing or weak.
    25_000_000 + category_bonus(Some(category)) / 2 + freq.clamp(0, 9_000_000)
}

/// Combined root + Bengali suffix score: cleanly below true exact dictionary matches
/// (100M+), and well above weak fuzzy guesses (25M–40M) so `apper` picks `অ্যাপের`
/// over fuzzy `পেপার`.
pub fn score_morphology(root_freq: i64, root_category: &str, suffix_len: usize, is_user_root: bool) -> i64 {
    let base = if is_user_root { 85_000_000 } else { 65_000_000 };
    base + category_bonus(Some(root_category)) / 2
        + root_freq.clamp(0, 9_000_000)
        + (suffix_len as i64 * 100_000)
}

pub fn score_neural(raw_score: i64) -> i64 {
    40_000_000 + raw_score.clamp(0, 9_000_000)
}

pub fn score_phonetic() -> i64 {
    1_000_000
}

/// Bigram context boost applied when `prev_word` is present.
pub fn bigram_context_boost(user_bigram_count: i64, base_bigram_freq: i64) -> i64 {
    let user_boost = (user_bigram_count.max(0) * 500_000).min(25_000_000);
    let base_boost = if base_bigram_freq > 0 {
        (((base_bigram_freq + 1) as f64).log2() * 800_000.0) as i64
    } else {
        0
    }
    .min(8_000_000);
    user_boost + base_boost
}

/// Score for standalone next-word predictions (`predict_next`).
pub fn score_next_word(user_count: i64, base_freq: i64) -> i64 {
    if user_count > 0 {
        1_000_000_000 + user_count.clamp(1, 5_000) * 100_000 + base_freq.clamp(0, 99_999)
    } else {
        base_freq.clamp(0, 900_000_000)
    }
}

/// Deduplicate candidates by Bengali text (keeping the highest-scored instance),
/// sort descending, truncate to `limit`, and guarantee the deterministic phonetic
/// fallback appears inside Top-`limit` (if non-empty).
pub fn finalize_candidates(
    raw: Vec<Candidate>,
    phonetic_candidate: Option<Candidate>,
    limit: usize,
) -> Vec<Candidate> {
    if limit == 0 {
        return Vec::new();
    }

    let mut best_by_text: HashMap<String, Candidate> = HashMap::with_capacity(raw.len() + 1);
    for cand in raw {
        if cand.text.is_empty() {
            continue;
        }
        match best_by_text.get(&cand.text) {
            Some(existing) if existing.score >= cand.score => {}
            _ => {
                best_by_text.insert(cand.text.clone(), cand);
            }
        }
    }

    let phonetic_text = phonetic_candidate.as_ref().map(|c| c.text.clone());
    if let Some(ref ph) = phonetic_candidate
        && !ph.text.is_empty()
        && !best_by_text.contains_key(&ph.text)
    {
        best_by_text.insert(ph.text.clone(), ph.clone());
    }

    let mut list: Vec<Candidate> = best_by_text.into_values().collect();
    list.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.text.cmp(&b.text)));

    if list.len() > limit {
        let phonetic_in_top = phonetic_text
            .as_ref()
            .map(|pt| list[..limit].iter().any(|c| &c.text == pt))
            .unwrap_or(true);
        list.truncate(limit);
        // Ensure user is never blocked on rare/custom names: keep phonetic in Top-limit.
        if !phonetic_in_top
            && let Some(ph) = phonetic_candidate
            && list
                .last()
                .is_some_and(|c| !matches!(c.source, CandidateSource::User | CandidateSource::Snippet))
        {
            list[limit - 1] = ph;
        }
    }

    list
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_beats_dict_and_banglish_beats_cmudict() {
        let user_s = score_user_exact(1, 100);
        let banglish_s = score_dict_exact(5_000_000, "banglish");
        let dakshina_s = score_dict_exact(500_000, "dakshina");
        let cmu_s = score_dict_exact(500, "cmudict");
        assert!(user_s > banglish_s);
        assert!(banglish_s > dakshina_s);
        assert!(dakshina_s > cmu_s);
    }

    #[test]
    fn finalize_guarantees_phonetic_slot() {
        let raw = (0..6)
            .map(|i| Candidate {
                text: format!("শব্দ{i}"),
                source: CandidateSource::Dict,
                roman: format!("w{i}"),
                category: Some("dakshina".into()),
                score: 100_000_000 - i,
            })
            .collect();
        let ph = Candidate {
            text: "ফোনেটিক".into(),
            source: CandidateSource::Phonetic,
            roman: "phonetic".into(),
            category: Some("avro".into()),
            score: score_phonetic(),
        };
        let out = finalize_candidates(raw, Some(ph), 5);
        assert_eq!(out.len(), 5);
        assert!(out.iter().any(|c| c.text == "ফোনেটিক"));
    }
}
