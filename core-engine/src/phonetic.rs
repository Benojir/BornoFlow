//! Complete deterministic Avro-style Bengali phonetic rule engine.
//!
//! Supports:
//! - Independent vowels (স্বরবর্ণ) and vowel signs (কার: া, ি, ী, ু, ূ, ৃ, ে, ৈ, ো, ৌ)
//! - Case-sensitive consonants (`t`/`T`, `d`/`D`, `n`/`N`, `s`/`S`, `r`/`R`, `o`/`O`,
//!   `Ng`, `NG`, `ng`, `kh`, `gh`, `ch`, `chh`, `jh`, `th`, `Th`, `dh`, `Dh`,
//!   `ph`, `bh`, `sh`, `Sh`, `kSh`, `ksh`, `Rh`, `rh`, etc.)
//! - Consonant clusters / Juktakkhor (যুক্তবর্ণ)
//! - Ref (`rr` before consonant, following OmicronLab Avro Phonetic rules)
//! - Rophola (`C` + `r` -> `C্‍র`)
//! - Jophola (`C` + `y` / `C` + `Z` -> `C্য`, and `rZ`/`ry` -> `র‍্য` with ZWJ)
//! - Bophola (`C` + `w` -> `C্ব`)
//! - Explicit Hasanta (`,,` -> `্`), Chandrabindu (`^` -> `ঁ`), Anusvara (`ng` -> `ং`),
//!   Bisarga (`:` -> `ঃ`), Khanda Ta (``t` `` -> `ৎ`)
//! - Bengali numerals (`0-9` -> `০-৯`) and punctuation (`.` -> `।`, preserving decimals)
//!
//! Output follows canonical Bengali Unicode NFC (decomposed nukta letters `ড়`, `ঢ়`, `য়`).

const HASANTA: char = '\u{09CD}';
const ZWJ: char = '\u{200D}';
const RA_NUKTA: &str = "\u{09A1}\u{09BC}"; // ড়
const RHA_NUKTA: &str = "\u{09A2}\u{09BC}"; // ঢ়
const YA_NUKTA: &str = "\u{09AF}\u{09BC}"; // য়

#[derive(Clone, Copy, PartialEq, Eq)]
enum PrevKind {
    Start,
    Vowel,
    /// A regular consonant that can take a vowel sign (কার) or join with a following consonant via hasanta.
    Consonant,
    /// A special consonant/modifier that takes no implicit trailing hasanta (ং, ঃ, ঁ, ৎ).
    NonJoining,
    /// The letter `r` (র), which uses `rr` for reph and ZWJ before jophola (`র‍্য`).
    Ra,
    /// Explicit hasanta (`,,`) entered by the user; must not be stripped at word end.
    ExplicitHasanta,
}

/// Convert ASCII digits `'0'..='9'` into Bengali digits `'০'..='৯'`.
pub fn to_bengali_numerals(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        out.push(match ch {
            '0'..='9' => char::from_u32(0x09E6 + (ch as u32 - '0' as u32)).unwrap_or(ch),
            other => other,
        });
    }
    out
}

/// Convert ASCII sentence period `.` into Bengali dari `।`, preserving decimal numbers (`3.14`).
pub fn convert_punctuation(input: &str) -> String {
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::with_capacity(input.len());
    for i in 0..chars.len() {
        let ch = chars[i];
        if ch == '.' {
            let prev_digit = i > 0 && is_any_digit(chars[i - 1]);
            let next_digit = i + 1 < chars.len() && is_any_digit(chars[i + 1]);
            if prev_digit && next_digit {
                out.push('.');
            } else {
                out.push('\u{0964}'); // ।
            }
        } else {
            out.push(ch);
        }
    }
    out
}

fn is_any_digit(ch: char) -> bool {
    ch.is_ascii_digit() || ('\u{09E6}'..='\u{09EF}').contains(&ch)
}

/// Transliterate a single Roman/mixed token using strict Avro-style phonetic rules.
pub fn transliterate(input: &str) -> String {
    if input.is_empty() {
        return String::new();
    }

    let chars: Vec<char> = input.chars().collect();
    let n = chars.len();
    let mut out = String::with_capacity(input.len() * 3);
    let mut prev = PrevKind::Start;
    let mut i = 0;

    while i < n {
        // --- Punctuation & escaped sequences ---
        if starts_with_chars(&chars, i, ",,") {
            out.push(HASANTA);
            prev = PrevKind::ExplicitHasanta;
            i += 2;
            continue;
        }
        if starts_with_chars(&chars, i, "::") {
            out.push(':');
            prev = PrevKind::Start;
            i += 2;
            continue;
        }
        if starts_with_chars(&chars, i, "t`") {
            out.push('ৎ');
            prev = PrevKind::NonJoining;
            i += 2;
            continue;
        }
        if chars[i] == ':' {
            out.push('ঃ');
            prev = PrevKind::NonJoining;
            i += 1;
            continue;
        }
        if chars[i] == '^' {
            out.push('ঁ');
            prev = PrevKind::NonJoining;
            i += 1;
            continue;
        }
        if chars[i] == '`' {
            // Avro separator (breaks juktakkhor / resets context without emitting a char).
            prev = PrevKind::Start;
            i += 1;
            continue;
        }
        if chars[i].is_ascii_digit() {
            out.push(char::from_u32(0x09E6 + (chars[i] as u32 - '0' as u32)).unwrap());
            prev = PrevKind::Start;
            i += 1;
            continue;
        }
        if chars[i] == '.' {
            let prev_digit = i > 0 && is_any_digit(chars[i - 1]);
            let next_digit = i + 1 < n && is_any_digit(chars[i + 1]);
            if prev_digit && next_digit {
                out.push('.');
            } else {
                out.push('\u{0964}'); // ।
            }
            prev = PrevKind::Start;
            i += 1;
            continue;
        }
        // Pass through whitespace, punctuation, and already-Bengali characters cleanly.
        if !chars[i].is_ascii_alphabetic() {
            out.push(chars[i]);
            prev = PrevKind::Start;
            i += 1;
            continue;
        }

        // --- Special vowel/glide sequences (longest match first) ---
        if starts_with_chars(&chars, i, "rri") {
            emit_vowel(&mut out, "ঋ", "ৃ", prev);
            prev = PrevKind::Vowel;
            i += 3;
            continue;
        }

        // --- 4-char & 3-char consonant clusters ---
        if let Some((pat, bangla, new_kind)) = match_fixed_consonant(&chars, i) {
            let len = pat.chars().count();
            if should_join_text(prev, &out, bangla, new_kind) {
                out.push(HASANTA);
            }
            out.push_str(bangla);
            prev = new_kind;
            i += len;
            continue;
        }

        // --- Special `rr` (reph when followed by consonant/letter) ---
        if starts_with_chars(&chars, i, "rr") {
            let next_is_cons = i + 2 < n && chars[i + 2].is_ascii_alphabetic() && !is_ascii_vowel(chars[i + 2]);
            if next_is_cons {
                out.push('র');
                out.push(HASANTA);
                prev = PrevKind::ExplicitHasanta; // keep reph joined to next consonant
                i += 2;
                continue;
            }
            // Otherwise emit র (e.g., word-final or before vowel).
            if prev == PrevKind::Consonant {
                out.push(HASANTA);
            }
            out.push('র');
            prev = PrevKind::Ra;
            i += 2;
            continue;
        }

        // --- Special `y` / `Z` (jophola vs য়) ---
        if chars[i] == 'Z' {
            match prev {
                PrevKind::Ra => {
                    out.push(ZWJ);
                    out.push(HASANTA);
                    out.push('য');
                    prev = PrevKind::Consonant;
                }
                PrevKind::Consonant | PrevKind::ExplicitHasanta => {
                    if prev == PrevKind::Consonant {
                        out.push(HASANTA);
                    }
                    out.push('য');
                    prev = PrevKind::Consonant;
                }
                _ => {
                    out.push('য');
                    prev = PrevKind::Consonant;
                }
            }
            i += 1;
            continue;
        }
        if chars[i] == 'y' || chars[i] == 'Y' {
            let prev_is_post_cons = matches!(prev, PrevKind::Consonant | PrevKind::Ra | PrevKind::ExplicitHasanta);
            let next_is_vowel = i + 1 < n && is_ascii_vowel(chars[i + 1]);
            if prev_is_post_cons && next_is_vowel {
                if prev == PrevKind::Ra {
                    out.push(ZWJ);
                    out.push(HASANTA);
                } else if prev == PrevKind::Consonant {
                    out.push(HASANTA);
                }
                out.push('য');
                prev = PrevKind::Consonant;
            } else {
                // Standalone / intervocalic / word-final y -> য় (canonical decomposed NFC).
                out.push_str(YA_NUKTA);
                prev = PrevKind::Consonant;
            }
            i += 1;
            continue;
        }

        // --- Special `w` (bophola after consonant, ওয়/ও otherwise) ---
        if chars[i] == 'w' || chars[i] == 'W' {
            match prev {
                PrevKind::Consonant | PrevKind::Ra => {
                    out.push(HASANTA);
                    out.push('ব');
                    prev = PrevKind::Consonant;
                }
                PrevKind::ExplicitHasanta => {
                    out.push('ব');
                    prev = PrevKind::Consonant;
                }
                _ => {
                    if i + 1 < n && is_ascii_vowel(chars[i + 1]) {
                        out.push('ও');
                        out.push_str(YA_NUKTA);
                        prev = PrevKind::Consonant;
                    } else {
                        out.push('ও');
                        prev = PrevKind::Vowel;
                    }
                }
            }
            i += 1;
            continue;
        }

        // --- Special `x` (ক্স after vowel/consonant, এক্স at word start) ---
        if chars[i] == 'x' || chars[i] == 'X' {
            if prev == PrevKind::Start {
                out.push_str("এক্স");
            } else {
                if prev == PrevKind::Consonant {
                    out.push(HASANTA);
                }
                out.push_str("ক্স");
            }
            prev = PrevKind::Consonant;
            i += 1;
            continue;
        }

        // --- Vowels (multi-char diphthongs & long vowels first) ---
        if starts_with_chars(&chars, i, "oi") || starts_with_chars(&chars, i, "OI") {
            emit_vowel(&mut out, "ঐ", "ৈ", prev);
            prev = PrevKind::Vowel;
            i += 2;
            continue;
        }
        if starts_with_chars(&chars, i, "ou") || starts_with_chars(&chars, i, "OU") {
            emit_vowel(&mut out, "ঔ", "ৌ", prev);
            prev = PrevKind::Vowel;
            i += 2;
            continue;
        }
        if starts_with_chars(&chars, i, "ee") || starts_with_chars(&chars, i, "EE") {
            emit_vowel(&mut out, "ঈ", "ী", prev);
            prev = PrevKind::Vowel;
            i += 2;
            continue;
        }
        if starts_with_chars(&chars, i, "oo") || starts_with_chars(&chars, i, "OO") {
            emit_vowel(&mut out, "উ", "ু", prev);
            prev = PrevKind::Vowel;
            i += 2;
            continue;
        }
        if starts_with_chars(&chars, i, "aa") || starts_with_chars(&chars, i, "AA") {
            emit_vowel(&mut out, "আ", "া", prev);
            prev = PrevKind::Vowel;
            i += 2;
            continue;
        }
        if starts_with_chars(&chars, i, "au") || starts_with_chars(&chars, i, "AU") {
            emit_vowel(&mut out, "ঔ", "ৌ", prev);
            prev = PrevKind::Vowel;
            i += 2;
            continue;
        }
        if starts_with_chars(&chars, i, "az") || starts_with_chars(&chars, i, "AZ") {
            if matches!(prev, PrevKind::Consonant | PrevKind::Ra) {
                out.push(HASANTA);
                out.push('য');
                out.push('া');
            } else {
                out.push_str("অ্যা");
            }
            prev = PrevKind::Vowel;
            i += 2;
            continue;
        }

        match chars[i] {
            'a' | 'A' => {
                emit_vowel(&mut out, "আ", "া", prev);
                prev = PrevKind::Vowel;
                i += 1;
                continue;
            }
            'i' => {
                emit_vowel(&mut out, "ই", "ি", prev);
                prev = PrevKind::Vowel;
                i += 1;
                continue;
            }
            'I' => {
                emit_vowel(&mut out, "ঈ", "ী", prev);
                prev = PrevKind::Vowel;
                i += 1;
                continue;
            }
            'u' => {
                emit_vowel(&mut out, "উ", "ু", prev);
                prev = PrevKind::Vowel;
                i += 1;
                continue;
            }
            'U' => {
                emit_vowel(&mut out, "ঊ", "ূ", prev);
                prev = PrevKind::Vowel;
                i += 1;
                continue;
            }
            'e' | 'E' => {
                emit_vowel(&mut out, "এ", "ে", prev);
                prev = PrevKind::Vowel;
                i += 1;
                continue;
            }
            'o' => {
                // Inherent vowel after consonant (no kar, resets cluster joining).
                if !matches!(prev, PrevKind::Consonant | PrevKind::Ra) {
                    out.push('অ');
                }
                prev = PrevKind::Vowel;
                i += 1;
                continue;
            }
            'O' => {
                emit_vowel(&mut out, "ও", "ো", prev);
                prev = PrevKind::Vowel;
                i += 1;
                continue;
            }
            _ => {}
        }

        // --- Single-char consonants ---
        if let Some((bangla, new_kind)) = match_single_consonant(chars[i]) {
            if should_join_text(prev, &out, bangla, new_kind) {
                out.push(HASANTA);
            }
            out.push_str(bangla);
            prev = new_kind;
            i += 1;
            continue;
        }

        // Fallback passthrough for any unhandled char.
        out.push(chars[i]);
        prev = PrevKind::Start;
        i += 1;
    }

    // Never leave an implicit dangling hasanta at end of word.
    if prev != PrevKind::ExplicitHasanta && out.ends_with(HASANTA) {
        out.pop();
    }
    out
}

fn should_join_text(prev: PrevKind, out: &str, next_bangla: &str, next: PrevKind) -> bool {
    if next == PrevKind::NonJoining || prev != PrevKind::Consonant {
        return false;
    }
    let Some(c1) = out.chars().last() else {
        return false;
    };
    let Some(c2) = next_bangla.chars().next() else {
        return false;
    };
    // Explicit `,,` always sets PrevKind::ExplicitHasanta, so this helper only handles
    // implicit Avro consonant joining using valid Bengali conjunct pairs.
    is_valid_bengali_conjunct(c1, c2)
}

fn is_valid_bengali_conjunct(c1: char, c2: char) -> bool {
    // Geminates / doubled consonants (ক্ক, ত্ত, দ্দ, ন্ন, প্প, ব্ব, ম্ম, ল্ল, স্স, ট্ট, ড্ড, চ্চ, জ্জ, গ্গ, শ্শ)
    if c1 == c2 && matches!(c1, 'ক' | 'গ' | 'চ' | 'জ' | 'ট' | 'ড' | 'ণ' | 'ত' | 'দ' | 'ন' | 'প' | 'ব' | 'ম' | 'ল' | 'শ' | 'স') {
        return true;
    }
    // Rophola (প্র, ক্র, ত্র, দ্র, ব্র, গ্র, ফ্র, ভ্র, শ্র, etc.) & Bophola / Jophola handled separately.
    if c2 == 'র' && matches!(c1, 'ক' | 'খ' | 'গ' | 'ঘ' | 'চ' | 'জ' | 'ট' | 'ড' | 'ত' | 'থ' | 'দ' | 'ধ' | 'প' | 'ফ' | 'ব' | 'ভ' | 'ম' | 'শ' | 'স' | 'হ') {
        return true;
    }
    // Nasal + stop / sibilant / nasal conjuncts (ন্ত, ন্দ, ম্প, ম্ব, ঞ্জ, ঞ্চ, ঙ্গ, ন্ঠ, ন্ড, etc.)
    match (c1, c2) {
        ('ঙ', 'ক' | 'খ' | 'গ' | 'ঘ' | 'ম')
        | ('ঞ', 'চ' | 'ছ' | 'জ' | 'ঝ')
        | ('ণ', 'ট' | 'ঠ' | 'ড' | 'ঢ' | 'ণ' | 'ম' | 'য' | 'ব')
        | ('ন', 'ত' | 'থ' | 'দ' | 'ধ' | 'ট' | 'ড' | 'চ' | 'ছ' | 'জ' | 'ঝ' | 'স' | 'শ' | 'ম' | 'ব' | 'য')
        | ('ম', 'প' | 'ফ' | 'ব' | 'ভ' | 'ল' | 'ন' | 'য')
        // Sibilants + stops / nasals / liquids (স্ক, স্ট, স্প, স্থ, স্ত, ক্ষ, ষ্ট, ষ্ণ, শ্চ, স্ম, স্ন, শ্ল, etc.)
        | ('স', 'ক' | 'খ' | 'ট' | 'ত' | 'থ' | 'প' | 'ফ' | 'ন' | 'ম' | 'ল' | 'ব' | 'য')
        | ('শ', 'চ' | 'ছ' | 'ন' | 'ম' | 'ল' | 'ব' | 'য')
        | ('ষ', 'ক' | 'ট' | 'ঠ' | 'ণ' | 'প' | 'ফ' | 'ম' | 'ব' | 'য')
        // Common stop/liquid/h clusters (ক্ত, ক্র, ক্স, গ্দ, গ্ধ, গ্ন, প্ল, ব্ল, ক্ল, গ্ল, ফ্ল, ব্দ, ব্ধ, প্ত, প্ট, ল্প, ল্ক, ল্ট, ল্ড, ল্ম, হ্ন, হ্ম, হ্ল, ইত্যাদি)
        | ('ক', 'ট' | 'ত' | 'ন' | 'ম' | 'ল' | 'ষ' | 'স' | 'ব' | 'য')
        | ('গ', 'দ' | 'ধ' | 'ন' | 'ম' | 'ল' | 'ব' | 'য')
        | ('ঘ', 'ন' | 'য')
        | ('চ', 'ছ' | 'য')
        | ('জ', 'ঝ' | 'ঞ' | 'ব' | 'য')
        | ('ট', 'ম' | 'ব' | 'য')
        | ('ড', 'ব' | 'য')
        | ('ত', 'থ' | 'ন' | 'ম' | 'ব' | 'য')
        | ('থ', 'ব' | 'য')
        | ('দ', 'গ' | 'ঘ' | 'ধ' | 'ন' | 'ভ' | 'ম' | 'ব' | 'য')
        | ('ধ', 'ন' | 'ম' | 'ব' | 'য')
        | ('প', 'ট' | 'ত' | 'ন' | 'ল' | 'স' | 'ব' | 'য')
        | ('ফ', 'ল' | 'ব' | 'য')
        | ('ব', 'জ' | 'দ' | 'ধ' | 'ল' | 'য')
        | ('ভ', 'ল' | 'ব' | 'য')
        | ('ল', 'ক' | 'গ' | 'ট' | 'ড' | 'প' | 'ফ' | 'ব' | 'ম' | 'য')
        | ('হ', 'ণ' | 'ন' | 'ম' | 'ল' | 'ব' | 'য') => true,
        _ => false,
    }
}

fn emit_vowel(out: &mut String, standalone: &str, matra: &str, prev: PrevKind) {
    if matches!(prev, PrevKind::Consonant | PrevKind::Ra | PrevKind::ExplicitHasanta) {
        out.push_str(matra);
    } else {
        out.push_str(standalone);
    }
}

fn is_ascii_vowel(ch: char) -> bool {
    matches!(ch, 'a' | 'A' | 'e' | 'E' | 'i' | 'I' | 'o' | 'O' | 'u' | 'U')
}

fn starts_with_chars(chars: &[char], idx: usize, pattern: &str) -> bool {
    let mut j = idx;
    for pch in pattern.chars() {
        if j >= chars.len() || chars[j] != pch {
            return false;
        }
        j += 1;
    }
    true
}

/// Match multi-character Avro consonant rules in strict longest-first order.
fn match_fixed_consonant(chars: &[char], idx: usize) -> Option<(&'static str, &'static str, PrevKind)> {
    const RULES: &[(&str, &str, PrevKind)] = &[
        // 4-char conjuncts
        ("kShN", "ক্ষ্ণ", PrevKind::Consonant),
        ("kShm", "ক্ষ্ম", PrevKind::Consonant),
        // 3-char digraphs & conjuncts
        ("kSh", "ক্ষ", PrevKind::Consonant),
        ("ksh", "ক্ষ", PrevKind::Consonant),
        ("chh", "ছ", PrevKind::Consonant),
        ("NGc", "ঞ্চ", PrevKind::Consonant),
        ("NGj", "ঞ্জ", PrevKind::Consonant),
        ("NGg", "ঙ্গ", PrevKind::Consonant),
        ("nch", "ঞ্ছ", PrevKind::Consonant),
        ("njh", "ঞ্ঝ", PrevKind::Consonant),
        ("ShT", "ষ্ট", PrevKind::Consonant),
        ("ShN", "ষ্ণ", PrevKind::Consonant),
        ("Shp", "ষ্প", PrevKind::Consonant),
        ("shc", "শ্চ", PrevKind::Consonant),
        // 2-char digraphs (case-sensitive!)
        ("kh", "খ", PrevKind::Consonant),
        ("gh", "ঘ", PrevKind::Consonant),
        ("ch", "চ", PrevKind::Consonant),
        ("jh", "ঝ", PrevKind::Consonant),
        ("Th", "ঠ", PrevKind::Consonant),
        ("th", "থ", PrevKind::Consonant),
        ("Dh", "ঢ", PrevKind::Consonant),
        ("dh", "ধ", PrevKind::Consonant),
        ("ph", "ফ", PrevKind::Consonant),
        ("bh", "ভ", PrevKind::Consonant),
        ("sh", "শ", PrevKind::Consonant),
        ("Sh", "ষ", PrevKind::Consonant),
        ("Rh", RHA_NUKTA, PrevKind::Consonant),
        ("rh", RHA_NUKTA, PrevKind::Consonant),
        ("NG", "ঞ", PrevKind::Consonant),
        ("Ng", "ঙ", PrevKind::Consonant),
        ("ng", "ং", PrevKind::NonJoining),
        ("nc", "ঞ্চ", PrevKind::Consonant),
        ("nj", "ঞ্জ", PrevKind::Consonant),
        // Common shorthand double-consonant digraphs
        ("Kh", "খ", PrevKind::Consonant),
        ("Gh", "ঘ", PrevKind::Consonant),
        ("Ch", "ছ", PrevKind::Consonant),
        ("Jh", "ঝ", PrevKind::Consonant),
        ("Ph", "ফ", PrevKind::Consonant),
        ("Bh", "ভ", PrevKind::Consonant),
        ("SH", "ষ", PrevKind::Consonant),
    ];

    for &(pat, bangla, kind) in RULES {
        if starts_with_chars(chars, idx, pat) {
            return Some((pat, bangla, kind));
        }
    }
    None
}

fn match_single_consonant(ch: char) -> Option<(&'static str, PrevKind)> {
    match ch {
        'k' | 'K' | 'q' | 'Q' => Some(("ক", PrevKind::Consonant)),
        'g' | 'G' => Some(("গ", PrevKind::Consonant)),
        'c' | 'C' => Some(("চ", PrevKind::Consonant)),
        'j' | 'J' => Some(("জ", PrevKind::Consonant)),
        'T' => Some(("ট", PrevKind::Consonant)),
        't' => Some(("ত", PrevKind::Consonant)),
        'D' => Some(("ড", PrevKind::Consonant)),
        'd' => Some(("দ", PrevKind::Consonant)),
        'N' => Some(("ণ", PrevKind::Consonant)),
        'n' => Some(("ন", PrevKind::Consonant)),
        'p' | 'P' => Some(("প", PrevKind::Consonant)),
        'f' | 'F' => Some(("ফ", PrevKind::Consonant)),
        'b' | 'B' => Some(("ব", PrevKind::Consonant)),
        'v' | 'V' => Some(("ভ", PrevKind::Consonant)),
        'm' | 'M' => Some(("ম", PrevKind::Consonant)),
        'z' => Some(("য", PrevKind::Consonant)),
        'r' => Some(("র", PrevKind::Ra)),
        'R' => Some((RA_NUKTA, PrevKind::Consonant)),
        'l' | 'L' => Some(("ল", PrevKind::Consonant)),
        'S' => Some(("শ", PrevKind::Consonant)),
        's' => Some(("স", PrevKind::Consonant)),
        'h' | 'H' => Some(("হ", PrevKind::Consonant)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vowels_and_matras() {
        assert_eq!(transliterate("a"), "আ");
        assert_eq!(transliterate("ami"), "আমি");
        assert_eq!(transliterate("ei"), "এই");
        assert_eq!(transliterate("OI"), "ঐ");
        assert_eq!(transliterate("OU"), "ঔ");
        assert_eq!(transliterate("rri"), "ঋ");
        assert_eq!(transliterate("krriShNo"), "কৃষ্ণ");
        assert_eq!(transliterate("skul"), "স্কুল");
        assert_eq!(transliterate("kolom"), "কলম");
        assert_eq!(transliterate("O"), "ও");
    }

    #[test]
    fn case_sensitive_consonants_and_marks() {
        assert_eq!(transliterate("t"), "ত");
        assert_eq!(transliterate("T"), "ট");
        assert_eq!(transliterate("d"), "দ");
        assert_eq!(transliterate("D"), "ড");
        assert_eq!(transliterate("n"), "ন");
        assert_eq!(transliterate("N"), "ণ");
        assert_eq!(transliterate("s"), "স");
        assert_eq!(transliterate("S"), "শ");
        assert_eq!(transliterate("Sh"), "ষ");
        assert_eq!(transliterate("R"), RA_NUKTA);
        assert_eq!(transliterate("Rh"), RHA_NUKTA);
        assert_eq!(transliterate("ng"), "ং");
        assert_eq!(transliterate("Ng"), "ঙ");
        assert_eq!(transliterate("NG"), "ঞ");
        assert_eq!(transliterate("kSh"), "ক্ষ");
        assert_eq!(transliterate("chh"), "ছ");
        assert_eq!(transliterate("t`"), "ৎ");
        assert_eq!(transliterate("cha^d"), "চাঁদ");
        assert_eq!(transliterate("du:kho"), "দুঃখ");
        assert_eq!(transliterate("k,,"), "ক্");
    }

    #[test]
    fn clusters_reph_rophola_jophola() {
        assert_eq!(transliterate("bangla"), "বাংলা");
        assert_eq!(transliterate("sundor"), "সুন্দর");
        assert_eq!(transliterate("korrmo"), "কর্ম");
        assert_eq!(transliterate("dhorrmo"), "ধর্ম");
        assert_eq!(transliterate("korbo"), "করব");
        assert_eq!(transliterate("prithibi"), "প্রিথিবি");
        assert_eq!(transliterate("bZokti"), "ব্যক্তি");
        assert_eq!(transliterate("kya"), "ক্যা");
        assert_eq!(transliterate("rZa"), "র\u{200D}্যা");
        assert_eq!(transliterate("swadhin"), "স্বাধিন");
    }

    #[test]
    fn numerals_and_punctuation() {
        assert_eq!(to_bengali_numerals("2026"), "২০২৬");
        assert_eq!(convert_punctuation("আমি ভালো আছি."), "আমি ভালো আছি।");
        assert_eq!(convert_punctuation("3.14"), "3.14");
        assert_eq!(transliterate("2026"), "২০২৬");
        assert_eq!(transliterate("3.14"), "৩.১৪");
        assert_eq!(transliterate("."), "।");
    }

    #[test]
    fn unseen_proper_nouns() {
        assert_eq!(transliterate("teghari"), "তেঘারি");
        assert_eq!(transliterate("raghunathganj"), "রাঘুনাথগাঞ্জ");
        assert_eq!(transliterate("monobhab"), "মনভাব");
        assert_eq!(transliterate("chotobela"), "চতবেলা");
    }
}
