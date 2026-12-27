"""Generate natural lowercase Banglish (no Shift) spellings for Bengali words.

Uses a lightweight beam-search grapheme/syllable transliterator that handles:
- Canonical Unicode NFC decomposed nukta letters (`ড়` -> r/d, `ঢ়` -> r/rh, `য়` -> y)
- Inherent vowel `অ` -> `o` (primary) and `a` (secondary)
- Everyday lowercase consonant folding (`ট/ত -> t`, `ড/দ -> d`, `ণ/ন -> n`,
  `শ/ষ/স -> sh/s`, `ভ -> bh/v`, `চ/ছ -> ch/chh/c`, `ফ -> f/ph`, `ক্ষ -> kh/kkh/ksh`)
- Word-final schwa retention for common disyllabic endings like `বড় -> boro`, `ছোট -> choto`
- Strict variant cap (default max 6 per word) so the SQLite index stays fast and compact.
"""

from __future__ import annotations

import unicodedata

HASANTA = "\u09CD"
NUKTA = "\u09BC"

INDEPENDENT_VOWELS: dict[str, list[tuple[str, float]]] = {
    "অ": [("o", 0.0), ("a", 1.1)],
    "আ": [("a", 0.0)],
    "ই": [("i", 0.0)],
    "ঈ": [("i", 0.0), ("ee", 1.2)],
    "উ": [("u", 0.0)],
    "ঊ": [("u", 0.0), ("oo", 1.2)],
    "ঋ": [("ri", 0.0)],
    "এ": [("e", 0.0)],
    "ঐ": [("oi", 0.0)],
    "ও": [("o", 0.0)],
    "ঔ": [("ou", 0.0)],
}

MATRAS: dict[str, list[tuple[str, float]]] = {
    "\u09BE": [("a", 0.0)],  # া
    "\u09BF": [("i", 0.0)],  # ি
    "\u09C0": [("i", 0.0), ("ee", 1.4)],  # ী
    "\u09C1": [("u", 0.0)],  # ু
    "\u09C2": [("u", 0.0), ("oo", 1.4)],  # ূ
    "\u09C3": [("ri", 0.0)],  # ৃ
    "\u09C7": [("e", 0.0)],  # ে
    "\u09C8": [("oi", 0.0)],  # ৈ
    "\u09CB": [("o", 0.0)],  # ো
    "\u09CC": [("ou", 0.0)],  # ৌ
}

CONSONANTS: dict[str, list[tuple[str, float]]] = {
    "ক": [("k", 0.0)],
    "খ": [("kh", 0.0)],
    "গ": [("g", 0.0)],
    "ঘ": [("gh", 0.0)],
    "ঙ": [("ng", 0.0)],
    "চ": [("ch", 0.0), ("c", 1.0)],
    "ছ": [("ch", 0.1), ("chh", 0.0), ("c", 0.9)],
    "জ": [("j", 0.0)],
    "ঝ": [("jh", 0.0)],
    "ঞ": [("n", 0.0)],
    "ট": [("t", 0.0)],
    "ঠ": [("th", 0.0)],
    "ড": [("d", 0.0)],
    "ঢ": [("dh", 0.0)],
    "ণ": [("n", 0.0)],
    "ত": [("t", 0.0)],
    "থ": [("th", 0.0)],
    "দ": [("d", 0.0)],
    "ধ": [("dh", 0.0)],
    "ন": [("n", 0.0)],
    "প": [("p", 0.0)],
    "ফ": [("f", 0.0), ("ph", 0.5)],
    "ব": [("b", 0.0)],
    "ভ": [("bh", 0.0), ("v", 0.25)],
    "ম": [("m", 0.0)],
    "য": [("j", 0.0)],
    "র": [("r", 0.0)],
    "ল": [("l", 0.0)],
    "শ": [("sh", 0.0), ("s", 0.6)],
    "ষ": [("sh", 0.0), ("s", 0.7)],
    "স": [("s", 0.0), ("sh", 0.5)],
    "হ": [("h", 0.0)],
    # Canonical decomposed NFC nukta consonants:
    "\u09A1\u09BC": [("r", 0.0), ("d", 1.3)],  # ড়
    "\u09A2\u09BC": [("r", 0.0), ("rh", 0.9)],  # ঢ়
    "\u09AF\u09BC": [("y", 0.0)],  # য়
}

# Precomposed fallback forms just in case unnormalized input arrives.
PRECOMPOSED_MAP = {
    "\u09DC": "\u09A1\u09BC",
    "\u09DD": "\u09A2\u09BC",
    "\u09DF": "\u09AF\u09BC",
}

SPECIAL_CONJUNCTS: dict[str, list[tuple[str, float]]] = {
    "ক\u09CDষ": [("kh", 0.0), ("kkh", 0.35), ("ksh", 0.7)],  # ক্ষ
    "জ\u09CDঞ": [("gg", 0.0), ("g", 0.6)],  # জ্ঞ
    "হ\u09CDয": [("j", 0.0)],  # হ্য
}

# Disyllabic words ending in these consonants often keep a pronounced final -o (বড় -> boro, ছোট -> choto).
FINAL_O_CONSONANTS = frozenset({"\u09A1\u09BC", "\u09A2\u09BC", "ট", "ঠ"})


def _tokenize_bengali(word: str) -> list[tuple[str, str]]:
    """Tokenize canonical NFC Bengali into (kind, token) units.

    Kinds: 'V' (independent vowel), 'C' (consonant), 'M' (matra), 'H' (hasanta),
           'S' (special modifier: ৎ, ং, ঃ), 'SKIP' (chandrabindu/other mark).
    """
    nfc = unicodedata.normalize("NFC", word.strip())
    for k, v in PRECOMPOSED_MAP.items():
        nfc = nfc.replace(k, v)

    tokens: list[tuple[str, str]] = []
    i = 0
    n = len(nfc)
    while i < n:
        ch = nfc[i]
        # Combine base + nukta atomically.
        if i + 1 < n and nfc[i + 1] == NUKTA and (ch + NUKTA) in CONSONANTS:
            tokens.append(("C", ch + NUKTA))
            i += 2
            continue
        if ch in INDEPENDENT_VOWELS:
            tokens.append(("V", ch))
        elif ch in CONSONANTS:
            tokens.append(("C", ch))
        elif ch in MATRAS:
            tokens.append(("M", ch))
        elif ch == HASANTA:
            tokens.append(("H", ch))
        elif ch in {"ৎ", "ং", "ঃ"}:
            tokens.append(("S", ch))
        elif ch == "ঁ":
            tokens.append(("SKIP", ch))
        else:
            # Skip non-Bengali or stray marks.
            tokens.append(("SKIP", ch))
        i += 1
    return tokens


def _prune_beam(beam: dict[str, float], width: int) -> dict[str, float]:
    if len(beam) <= width:
        return beam
    return dict(sorted(beam.items(), key=lambda kv: (kv[1], len(kv[0])))[:width])


def bangla_to_banglish(word: str, max_variants: int = 6) -> list[tuple[str, float]]:
    """Return up to `max_variants` natural lowercase (roman, weight) pairs for `word`.

    Weights are in (0.60, 1.0], where 1.0 is the most natural Banglish spelling.
    """
    tokens = _tokenize_bengali(word)
    if not tokens:
        return []

    n = len(tokens)
    # Count consonant syllables to detect common 2-syllable final-o words (বড়, ছোট).
    syllable_count = sum(1 for k, _ in tokens if k in {"C", "V"})
    beam: dict[str, float] = {"": 0.0}
    i = 0
    beam_width = 18

    def extend(options: list[tuple[str, float]]) -> None:
        nonlocal beam
        nxt: dict[str, float] = {}
        for prefix, cost in beam.items():
            for piece, pcost in options:
                cand = prefix + piece
                total = cost + pcost
                old = nxt.get(cand)
                if old is None or total < old:
                    nxt[cand] = total
        beam = _prune_beam(nxt, beam_width)

    while i < n:
        kind, tok = tokens[i]

        if kind == "SKIP":
            i += 1
            continue

        if kind == "S":
            if tok == "ৎ":
                extend([("t", 0.0)])
            elif tok == "ং":
                extend([("ng", 0.0)])
            elif tok == "ঃ":
                extend([("h", 0.5), ("", 0.8)])
            i += 1
            continue

        if kind == "V":
            extend(INDEPENDENT_VOWELS[tok])
            i += 1
            continue

        if kind == "C":
            # Special common 2-consonant conjuncts (ক্ষ, জ্ঞ, হ্য).
            if i + 2 < n and tokens[i + 1][0] == "H" and tokens[i + 2][0] == "C":
                conj = tok + HASANTA + tokens[i + 2][1]
                if conj in SPECIAL_CONJUNCTS:
                    opts = SPECIAL_CONJUNCTS[conj]
                    # Word-initial ক্ষ -> kh; medial ক্ষ -> kkh/ksh/kh
                    if conj == "ক\u09CDষ" and i == 0:
                        opts = [("kh", 0.0), ("ksh", 0.8)]
                    elif conj == "জ\u09CDঞ" and i == 0:
                        opts = [("g", 0.0), ("gg", 0.9)]
                    extend(opts)
                    i += 3
                    if i < n and tokens[i][0] == "M":
                        extend(MATRAS[tokens[i][1]])
                        i += 1
                    elif i < n and tokens[i][0] == "C":
                        extend([("o", 0.1), ("a", 1.1)])
                    continue

                # Jophola (C + ্ + য)
                if tokens[i + 2][1] == "য":
                    c_opts = CONSONANTS[tok]
                    if i + 3 < n and tokens[i + 3][0] == "M" and tokens[i + 3][1] == "\u09BE":
                        # ক্যা -> kya / ka, ব্যা -> bya / ba / bea
                        extend([(c + "ya", p) for c, p in c_opts] + [(c + "a", p + 0.5) for c, p in c_opts])
                        i += 4
                        continue
                    extend([(c + "y", p) for c, p in c_opts] + [(c, p + 0.6) for c, p in c_opts])
                    i += 3
                    if i < n and tokens[i][0] == "M":
                        extend(MATRAS[tokens[i][1]])
                        i += 1
                    continue

                # Bophola (C + ্ + ব): word-initial silent ব (স্ব -> s/sw), medial keeps b/w.
                if tokens[i + 2][1] == "ব":
                    c_opts = CONSONANTS[tok]
                    if i == 0:
                        extend([(c + "w", p + 0.2) for c, p in c_opts] + [(c, p) for c, p in c_opts])
                    else:
                        extend([(c + "b", p + 0.3) for c, p in c_opts] + [(c + "w", p + 0.6) for c, p in c_opts] + [(c, p + 0.1) for c, p in c_opts])
                    i += 3
                    if i < n and tokens[i][0] == "M":
                        extend(MATRAS[tokens[i][1]])
                        i += 1
                    elif i < n and tokens[i][0] == "C":
                        extend([("o", 0.2), ("a", 1.2)])
                    continue

                # Regular conjunct (C1 + ্ + C2): emit C1 without inherent vowel.
                extend(CONSONANTS[tok])
                i += 2
                continue

            # Regular consonant.
            c_opts = CONSONANTS[tok]
            # Special common contraction: final মেয়ে -> mee (alongside meye).
            if (
                tok == "\u09AF\u09BC"
                and i + 1 < n
                and tokens[i + 1] == ("M", "\u09C7")
                and i + 2 == n
            ):
                extend([("ye", 0.0), ("e", 0.8)])
                i += 2
                continue

            extend(c_opts)
            i += 1

            # Explicit vowel sign (matra) following consonant.
            if i < n and tokens[i][0] == "M":
                extend(MATRAS[tokens[i][1]])
                i += 1
                continue

            # Followed by explicit hasanta (dangling) -> skip vowel.
            if i < n and tokens[i][0] == "H":
                i += 1
                continue

            # Word-final consonant (no matra).
            if i == n:
                if syllable_count == 2 and tok in FINAL_O_CONSONANTS:
                    extend([("o", 0.0), ("", 1.0)])
                continue

            # Non-final consonant with inherent vowel `অ`.
            if tokens[i][0] == "C":
                # Common `বো`/`ব` first-syllable `o` primary, `a` secondary (e.g., বড় -> boro, baro).
                if i == 1:
                    extend([("o", 0.0), ("a", 0.95)])
                else:
                    # Later unstressed inherent vowels are often `o` or omitted in casual Banglish.
                    extend([("o", 0.0), ("a", 1.15), ("", 1.45)])
            continue

        # Stray matra/hasanta without leading consonant.
        i += 1

    # Rank best variants and convert penalty cost into multiplicative frequency weight.
    ranked = sorted(beam.items(), key=lambda kv: (kv[1], len(kv[0])))
    results: list[tuple[str, float]] = []
    seen: set[str] = set()
    for roman, cost in ranked:
        r = roman.strip().lower()
        if len(r) < 2 or not r.isascii() or not r.isalpha() or r in seen:
            continue
        seen.add(r)
        # Penalty 0 -> 1.0, penalty 1 -> 0.85, penalty 2 -> 0.72, floored at 0.60.
        weight = max(0.60, round(1.0 / (1.0 + 0.18 * cost), 3))
        results.append((r, weight))
        if len(results) >= max_variants:
            break
    return results


def _self_test() -> None:
    samples = ["বড়", "ছোট", "বাড়ি", "পড়া", "ছেলে", "মেয়ে", "ভালো", "কথা", "গাড়ি", "মানুষ", "বাংলাদেশ", "ক্ষমা"]
    for w in samples:
        pairs = ", ".join(f"{r}({wt:.2f})" for r, wt in bangla_to_banglish(w))
        print(f"{w:10s} -> {pairs}")


if __name__ == "__main__":
    _self_test()
