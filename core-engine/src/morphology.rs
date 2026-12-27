//! Dynamic Bengali suffix & morphology combiner.
//!
//! Splits common Romanized Bengali suffixes from the end of any ASCII word and
//! attaches them to Bengali or English-loanword roots found in `borno_base.db`
//! or `borno_user.db` using standard Bengali orthographic rules:
//! - Consonant ending + `er` -> `ের` (`অ্যাপের`, `সার্ভারের`, `ফোনের`)
//! - Vowel/kar ending + `er` / `r` -> `র` (or `য়ের` for monosyllabic `া`/`আ`/`ো`/`ও`, e.g. `মায়ের`)
//! - Consonant ending + `e` -> `ে` (`মোবাইলে`, `সার্ভারে`, `ফোনে`)
//! - Vowel/kar ending + `e` -> `য়` (`া`/`আ`) or `য়ে` (`ছেলেয়ে` etc.)
//! - Classifier / plural / case endings (`গুলো`, `গুলি`, `গুলোর`, `গুলোতে`, `টা`, `টি`, `কে`, `তে`, `দের`, `রা`, `ও`, `ই`)

/// Ordered longest-first so compound endings (`gulote`, `tate`, `er`) match cleanly.
pub const SUFFIXES: &[(&str, &str)] = &[
    ("gulote", "গুলোতে"),
    ("gulor", "গুলোর"),
    ("gulo", "গুলো"),
    ("guli", "গুলি"),
    ("tate", "টাতে"),
    ("take", "টাকে"),
    ("tar", "টার"),
    ("tir", "টির"),
    ("der", "দের"),
    ("ta", "টা"),
    ("ti", "টি"),
    ("ke", "কে"),
    ("te", "তে"),
    ("ra", "রা"),
    ("er", "ের"),
    ("r", "র"),
    ("e", "ে"),
    ("o", "ও"),
    ("i", "ই"),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SuffixSplit<'a> {
    pub root: &'a str,
    pub suffix_roman: &'a str,
    pub suffix_bn: &'a str,
}

impl SuffixSplit<'_> {
    pub fn is_single_char_suffix(&self) -> bool {
        self.suffix_roman.len() == 1
    }
}

/// Generate candidate `(root, suffix)` splits for a lowercase ASCII input word.
pub fn candidate_splits(input: &str) -> Vec<SuffixSplit<'_>> {
    if input.len() < 4 || !input.is_ascii() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for &(s_rom, s_bn) in SUFFIXES {
        if let Some(root) = input.strip_suffix(s_rom) {
            let min_root = if s_rom.len() == 1 { 3 } else { 2 };
            if root.len() >= min_root {
                out.push(SuffixSplit {
                    root,
                    suffix_roman: s_rom,
                    suffix_bn: s_bn,
                });
            }
        }
    }
    out
}

/// Attach a Bengali suffix to a canonical NFC Bengali root word.
pub fn attach_suffix(root_bn: &str, suffix_roman: &str, default_bn: &str) -> String {
    let mut out = String::with_capacity(root_bn.len() + default_bn.len() + 6);
    out.push_str(root_bn);

    let last = root_bn.chars().last();
    let ends_vowel = last.is_some_and(is_bengali_vowel_or_kar);

    match suffix_roman {
        "er" => {
            if ends_vowel {
                if is_monosyllabic_aa_or_o(root_bn, last) {
                    out.push_str("য়ের");
                } else {
                    out.push('র');
                }
            } else {
                out.push_str("ের");
            }
        }
        "r" => {
            if ends_vowel {
                out.push('র');
            } else {
                out.push_str("ের");
            }
        }
        "e" => {
            if ends_vowel {
                if matches!(last, Some('\u{09BE}' | 'আ')) {
                    out.push_str("\u{09AF}\u{09BC}"); // য় (canonical NFC)
                } else {
                    out.push_str("\u{09AF}\u{09BC}\u{09C7}"); // য়ে (canonical NFC)
                }
            } else {
                out.push('ে');
            }
        }
        _ => out.push_str(default_bn),
    }

    out
}

fn is_bengali_vowel_or_kar(ch: char) -> bool {
    matches!(
        ch,
        'অ' | 'আ'
            | 'ই'
            | 'ঈ'
            | 'উ'
            | 'ঊ'
            | 'ঋ'
            | 'এ'
            | 'ঐ'
            | 'ও'
            | 'ঔ'
            | '\u{09BE}' // া
            | '\u{09BF}' // ি
            | '\u{09C0}' // ী
            | '\u{09C1}' // ু
            | '\u{09C2}' // ূ
            | '\u{09C3}' // ৃ
            | '\u{09C7}' // ে
            | '\u{09C8}' // ৈ
            | '\u{09CB}' // ো
            | '\u{09CC}' // ৌ
    )
}

fn is_monosyllabic_aa_or_o(word: &str, last: Option<char>) -> bool {
    if !matches!(last, Some('\u{09BE}' | 'আ' | '\u{09CB}' | 'ও')) {
        return false;
    }
    let vowel_like = word.chars().filter(|&c| is_bengali_vowel_or_kar(c)).count();
    vowel_like <= 1 && word.chars().count() <= 2
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orthographic_suffix_attachment() {
        assert_eq!(attach_suffix("অ্যাপ", "er", "ের"), "অ্যাপের");
        assert_eq!(attach_suffix("সার্ভার", "er", "ের"), "সার্ভারের");
        assert_eq!(attach_suffix("ফোন", "er", "ের"), "ফোনের");
        assert_eq!(attach_suffix("ছেলে", "er", "ের"), "ছেলের");
        assert_eq!(attach_suffix("ছেলে", "r", "র"), "ছেলের");
        assert_eq!(attach_suffix("বাড়ি", "r", "র"), "বাড়ির");
        assert_eq!(attach_suffix("মা", "er", "ের"), "মায়ের");
        assert_eq!(attach_suffix("ঢাকা", "er", "ের"), "ঢাকার");
        assert_eq!(attach_suffix("ঢাকা", "e", "ে"), "ঢাকায়");
        assert_eq!(attach_suffix("ফোন", "ta", "টা"), "ফোনটা");
        assert_eq!(attach_suffix("প্রেডিকশন", "ta", "টা"), "প্রেডিকশনটা");
        assert_eq!(attach_suffix("ফাইল", "gulo", "গুলো"), "ফাইলগুলো");
        assert_eq!(attach_suffix("মোবাইল", "e", "ে"), "মোবাইলে");
        assert_eq!(attach_suffix("অ্যাপ", "ke", "কে"), "অ্যাপকে");
    }

    #[test]
    fn splits_generated_for_common_inflected_words() {
        let s1 = candidate_splits("apper");
        assert!(s1.iter().any(|s| s.root == "app" && s.suffix_roman == "er"));
        let s2 = candidate_splits("filegulo");
        assert!(s2.iter().any(|s| s.root == "file" && s.suffix_roman == "gulo"));
        let s3 = candidate_splits("predictionta");
        assert!(s3.iter().any(|s| s.root == "prediction" && s.suffix_roman == "ta"));
        // Short words should not split spuriously.
        assert!(candidate_splits("ami").is_empty());
    }
}
