"""Compile BornoFlow's offline SQLite linguistic database (`assets/dict/borno_base.db`).

Merges:
1. Google Dakshina Bengali (`bn`) lexicons (+ Wikipedia unigram & bigram counts)
   [or AI4Bharat Aksharantar Bengali JSONL fallback if Dakshina is unavailable]
2. CMU Pronouncing Dictionary (~134,000 English words via `arpabet_to_bangla.py`)
3. `curated_overrides.json` (Banglish shortcuts, everyday words, loanword refinements)

Output schema:
- `lexicon(roman TEXT, bangla TEXT, freq INTEGER, category TEXT)`
  Indexed on `(roman, freq DESC)` for fast exact and binary-range prefix lookup.
- `bigrams(prev_word TEXT, next_word TEXT, freq INTEGER)`
  Indexed on `(prev_word, freq DESC)` for instant next-word prediction.
- `metadata(key TEXT PRIMARY KEY, value TEXT)`
"""

from __future__ import annotations

import argparse
import gzip
import io
import json
import re
import sqlite3
import sys
import time
import unicodedata
from collections import Counter
from pathlib import Path

from arpabet_to_bangla import arpabet_to_bangla
from bangla_to_banglish import bangla_to_banglish

PIPELINE_DIR = Path(__file__).resolve().parent
REPO_ROOT = PIPELINE_DIR.parent
RAW_DIR = PIPELINE_DIR / "raw_data"
DAKSHINA_DIR = RAW_DIR / "dakshina_bn"
FALLBACK_DIR = RAW_DIR / "fallback" / "aksharantar_ben"
CMUDICT_PATH = RAW_DIR / "cmudict" / "cmudict.dict"
OVERRIDES_PATH = PIPELINE_DIR / "curated_overrides.json"
DEFAULT_DB_PATH = REPO_ROOT / "assets" / "dict" / "borno_base.db"

# Match contiguous Bengali tokens (letters, vowel signs, hasanta, nukta, chandrabindu).
_BN_TOKEN_RE = re.compile(r"[\u0981-\u09E5\u09F0-\u09F1]+")
# Require at least one actual Bengali letter (exclude standalone punctuation/digits).
_BN_LETTER_RE = re.compile(r"[\u0985-\u09B9\u09CE\u09DC-\u09DF\u09F0-\u09F1]")
_ASCII_WORD_RE = re.compile(r"^[a-z]+$")
_CMU_ALT_RE = re.compile(r"\(\d+\)$")

# Category merge priority (higher wins when the exact same (roman, bangla) pair collides).
CATEGORY_PRIORITY: dict[str, int] = {
    "english": 4,
    "banglish": 4,
    "dakshina": 3,
    "bangla_corpus": 3,
    "aksharantar": 2,
    "cmudict": 1,
}

# Frequency caps/scales so curated overrides always sit cleanly at the top,
# common attested Bangla words outrank rare loanwords, and English words cleanly
# fill every word not covered by Bangla lexicons.
CMU_BASE_FREQ = 500
CMU_ALT_FREQ = 250
DAKSHINA_ATTESTED_SCALE = 1500
DAKSHINA_WIKI_CAP = 500_000
AKSHARANTAR_BASE_FREQ = 1000
CORPUS_TOP_N = 60_000
CORPUS_FREQ_SCALE = 12
CORPUS_FREQ_CAP = 3_000_000


def norm_bn(text: str) -> str:
    return unicodedata.normalize("NFC", text.strip())


def norm_roman(text: str) -> str:
    return text.strip().lower()


def _upsert(
    store: dict[tuple[str, str], tuple[int, str]],
    roman: str,
    bangla: str,
    freq: int,
    category: str,
) -> None:
    if not roman or not bangla:
        return
    key = (roman, bangla)
    existing = store.get(key)
    if existing is None:
        store[key] = (freq, category)
        return
    old_freq, old_cat = existing
    new_cat = (
        category
        if CATEGORY_PRIORITY.get(category, 0) >= CATEGORY_PRIORITY.get(old_cat, 0)
        else old_cat
    )
    new_freq = max(old_freq, freq)
    store[key] = (new_freq, new_cat)


def extract_wiki_stats(
    min_bigram_freq: int = 2,
) -> tuple[Counter[str], Counter[tuple[str, str]], int, list[str]]:
    """Extract Bengali unigram and bigram counts from Dakshina native Wikipedia text."""
    wiki_dir = DAKSHINA_DIR / "native_script_wikipedia"
    unigrams: Counter[str] = Counter()
    bigrams: Counter[tuple[str, str]] = Counter()
    sentences = 0
    used_files: list[str] = []

    if not wiki_dir.exists():
        return unigrams, bigrams, 0, used_files

    # Use only the shuffled filtered text splits (avoid double-counting sorted TSV copies).
    candidates = sorted(wiki_dir.glob("bn.wiki-filt.*.text.shuf.txt.gz"))
    if not candidates:
        candidates = sorted(wiki_dir.glob("bn.wiki-filt.*.text.sorted.tsv.gz"))
    if not candidates:
        candidates = sorted(wiki_dir.glob("*.txt.gz"))

    for gz_path in candidates:
        print(f"[corpus] Extracting Bengali unigrams & bigrams from {gz_path.name} ...")
        used_files.append(gz_path.name)
        is_tsv = ".tsv." in gz_path.name
        with gzip.open(gz_path, "rt", encoding="utf-8", errors="ignore") as fh:
            for line in fh:
                if is_tsv:
                    parts = line.rstrip("\n").split("\t")
                    text = parts[0] if len(parts) == 1 else parts[-1]
                else:
                    text = line
                tokens = []
                for tok in _BN_TOKEN_RE.findall(text):
                    if len(tok) > 32 or not _BN_LETTER_RE.search(tok):
                        continue
                    # Drop broken fragments split on ZWNJ/ZWJ or stray combining marks.
                    if tok[0] in "\u09BC\u09BE\u09BF\u09C0\u09C1\u09C2\u09C3\u09C4\u09C7\u09C8\u09CB\u09CC\u09CD\u0981\u0982\u0983":
                        continue
                    if tok.endswith("\u09CD"):
                        continue
                    tokens.append(norm_bn(tok))
                if not tokens:
                    continue
                sentences += 1
                unigrams.update(tokens)
                if len(tokens) >= 2:
                    bigrams.update(zip(tokens, tokens[1:]))

    if min_bigram_freq > 1:
        pruned = Counter({k: v for k, v in bigrams.items() if v >= min_bigram_freq})
    else:
        pruned = bigrams
    print(
        f"  -> {sentences:,} lines, {len(unigrams):,} unique words, "
        f"{len(bigrams):,} raw bigrams ({len(pruned):,} kept with freq >= {min_bigram_freq})"
    )
    return unigrams, pruned, sentences, used_files


def load_dakshina_lexicon(
    store: dict[tuple[str, str], tuple[int, str]],
    unigrams: Counter[str],
) -> tuple[int, list[str]]:
    """Load Google Dakshina `bn.translit.sampled.*.tsv` lexicons."""
    lex_dir = DAKSHINA_DIR / "lexicons"
    if not lex_dir.exists():
        return 0, []

    attested_counts: Counter[tuple[str, str]] = Counter()
    count = 0
    used_files: list[str] = []
    for tsv_path in sorted(lex_dir.glob("bn.translit.sampled.*.tsv")):
        print(f"[lexicon] Loading Dakshina {tsv_path.name} ...")
        used_files.append(tsv_path.name)
        with tsv_path.open("r", encoding="utf-8", errors="ignore") as fh:
            for line in fh:
                parts = line.rstrip("\r\n").split("\t")
                if len(parts) < 2:
                    continue
                bn = norm_bn(parts[0])
                roman = norm_roman(parts[1])
                if not roman or not bn or not _BN_LETTER_RE.search(bn):
                    continue
                # Keep ASCII/simple romanized words only.
                if not _ASCII_WORD_RE.match(roman):
                    continue
                attested = 1
                if len(parts) >= 3:
                    try:
                        attested = max(1, int(parts[2]))
                    except ValueError:
                        attested = 1
                attested_counts[(roman, bn)] += attested
                count += 1

    for (roman, bn), total_attested in attested_counts.items():
        wiki_boost = min(unigrams.get(bn, 0), DAKSHINA_WIKI_CAP)
        freq = total_attested * DAKSHINA_ATTESTED_SCALE + wiki_boost
        _upsert(store, roman, bn, freq, "dakshina")

    print(
        f"  -> processed {count:,} Dakshina lexicon rows "
        f"({len(attested_counts):,} unique pairs)"
    )
    return count, used_files


def load_aksharantar_fallback(
    store: dict[tuple[str, str], tuple[int, str]],
) -> tuple[int, list[str]]:
    """Load AI4Bharat Aksharantar Bengali JSONL fallback pairs if present."""
    if not FALLBACK_DIR.exists():
        return 0, []
    json_files = sorted(FALLBACK_DIR.rglob("*.json"))
    if not json_files:
        return 0, []
    count = 0
    used_files: list[str] = []
    for jf in json_files:
        print(f"[fallback] Loading Aksharantar {jf.name} ...")
        used_files.append(jf.name)
        with jf.open("r", encoding="utf-8", errors="ignore") as fh:
            for line in fh:
                line = line.strip()
                if not line:
                    continue
                try:
                    obj = json.loads(line)
                except json.JSONDecodeError:
                    continue
                bn = norm_bn(str(obj.get("native word", "")))
                roman = norm_roman(str(obj.get("english word", "")))
                if not roman or not bn or not _ASCII_WORD_RE.match(roman):
                    continue
                if not _BN_LETTER_RE.search(bn):
                    continue
                score = obj.get("score")
                freq = AKSHARANTAR_BASE_FREQ
                if isinstance(score, (int, float)) and score > 0:
                    freq = int(AKSHARANTAR_BASE_FREQ + min(score, 100) * 10)
                _upsert(store, roman, bn, freq, "aksharantar")
                count += 1
    print(f"  -> processed {count:,} Aksharantar fallback rows")
    return count, used_files


def load_corpus_reverse_index(
    store: dict[tuple[str, str], tuple[int, str]],
    unigrams: Counter[str],
    top_n: int = CORPUS_TOP_N,
    max_variants: int = 5,
) -> int:
    """Generate lowercase Banglish reverse-index entries for the top-N real Bengali words."""
    if not unigrams:
        return 0
    print(
        f"[corpus-lexicon] Generating Banglish variants for top {top_n:,} Bengali words "
        f"(max {max_variants}/word) ..."
    )
    generated = 0
    words_used = 0
    for word, wiki_freq in unigrams.most_common(top_n):
        if len(word) < 2 or wiki_freq < 2:
            continue
        variants = bangla_to_banglish(word, max_variants=max_variants)
        if not variants:
            continue
        words_used += 1
        for roman, weight in variants:
            freq = min(int(wiki_freq * CORPUS_FREQ_SCALE * weight), CORPUS_FREQ_CAP)
            _upsert(store, roman, word, max(freq, 600), "bangla_corpus")
            generated += 1
    print(
        f"  -> generated {generated:,} reverse-index pairs from {words_used:,} high-frequency Bengali words"
    )
    return generated


def load_cmudict(
    store: dict[tuple[str, str], tuple[int, str]],
) -> int:
    """Convert CMUdict English ARPAbet entries into Bengali loanword candidates."""
    if not CMUDICT_PATH.exists():
        raise FileNotFoundError(
            f"CMUdict not found at {CMUDICT_PATH}. Run fetch_sources.py first."
        )
    print(f"[lexicon] Converting CMUdict ({CMUDICT_PATH.name}) via arpabet_to_bangla ...")
    count = 0
    with CMUDICT_PATH.open("r", encoding="utf-8", errors="ignore") as fh:
        for line in fh:
            line = line.strip()
            if not line or line.startswith(";;;"):
                continue
            # Strip inline comments if present (cmudict.dict uses '#').
            if "#" in line:
                line = line.split("#", 1)[0].strip()
            parts = line.split()
            if len(parts) < 2:
                continue
            raw_word = parts[0]
            is_alt = bool(_CMU_ALT_RE.search(raw_word))
            word = _CMU_ALT_RE.sub("", raw_word).lower()
            # Keep clean English alphabetic words (skip punctuation tokens and single chars).
            if len(word) < 2 or not _ASCII_WORD_RE.match(word):
                continue
            phones = parts[1:]
            bn = arpabet_to_bangla(phones, word=word)
            if not bn:
                continue
            _upsert(store, word, bn, CMU_ALT_FREQ if is_alt else CMU_BASE_FREQ, "cmudict")
            count += 1
    print(f"  -> processed {count:,} CMUdict pronunciation rows")
    return count


def load_curated_overrides(
    store: dict[tuple[str, str], tuple[int, str]],
) -> int:
    """Load high-priority Banglish shortcuts & loanword refinements."""
    if not OVERRIDES_PATH.exists():
        raise FileNotFoundError(f"Overrides file not found: {OVERRIDES_PATH}")
    data = json.loads(OVERRIDES_PATH.read_text(encoding="utf-8"))
    entries = data.get("entries", {})
    count = 0
    for raw_roman, items in entries.items():
        roman = norm_roman(raw_roman)
        for item in items:
            bn = norm_bn(item["bangla"])
            freq = int(item.get("freq", 5_000_000))
            category = str(item.get("category", "banglish"))
            _upsert(store, roman, bn, freq, category)
            count += 1
    print(f"[overrides] Loaded {count:,} curated override rows across {len(entries):,} keys")
    return count


def write_sqlite_db(
    db_path: Path,
    store: dict[tuple[str, str], tuple[int, str]],
    bigrams: Counter[tuple[str, str]],
    metadata: dict[str, str],
) -> None:
    """Atomically build, index, analyze, and vacuum the final SQLite DB."""
    db_path.parent.mkdir(parents=True, exist_ok=True)
    tmp_path = db_path.with_suffix(".db.tmp")
    if tmp_path.exists():
        tmp_path.unlink()

    print(f"[sqlite] Writing {db_path} ...")
    conn = sqlite3.connect(str(tmp_path))
    try:
        conn.execute("PRAGMA page_size = 4096;")
        conn.execute("PRAGMA journal_mode = OFF;")
        conn.execute("PRAGMA synchronous = OFF;")
        conn.execute("PRAGMA temp_store = MEMORY;")

        conn.executescript(
            """
            CREATE TABLE lexicon (
                roman TEXT NOT NULL,
                bangla TEXT NOT NULL,
                freq INTEGER NOT NULL,
                category TEXT NOT NULL
            );

            CREATE TABLE bigrams (
                prev_word TEXT NOT NULL,
                next_word TEXT NOT NULL,
                freq INTEGER NOT NULL
            );

            CREATE TABLE metadata (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );
            """
        )

        # Insert lexicon rows sorted by (roman, -freq) for maximum B-tree locality.
        lex_rows = sorted(
            ((r, b, f, c) for (r, b), (f, c) in store.items()),
            key=lambda x: (x[0], -x[2], x[1]),
        )
        conn.executemany(
            "INSERT INTO lexicon (roman, bangla, freq, category) VALUES (?, ?, ?, ?);",
            lex_rows,
        )

        # Insert bigrams sorted by (prev_word, -freq) for fast next-word lookups.
        bigram_rows = sorted(
            ((p, n, f) for (p, n), f in bigrams.items()),
            key=lambda x: (x[0], -x[2], x[1]),
        )
        conn.executemany(
            "INSERT INTO bigrams (prev_word, next_word, freq) VALUES (?, ?, ?);",
            bigram_rows,
        )

        conn.executemany(
            "INSERT INTO metadata (key, value) VALUES (?, ?);",
            sorted(metadata.items()),
        )

        # Build covering lookup indexes after bulk load.
        print("[sqlite] Creating indexes, running ANALYZE & VACUUM ...")
        conn.execute(
            "CREATE INDEX idx_lexicon_roman_freq ON lexicon (roman, freq DESC, bangla);"
        )
        conn.execute(
            "CREATE INDEX idx_bigrams_prev_freq ON bigrams (prev_word, freq DESC, next_word);"
        )
        conn.commit()
        conn.execute("ANALYZE;")
        conn.execute("PRAGMA journal_mode = DELETE;")
        conn.execute("VACUUM;")
    finally:
        conn.close()

    tmp_path.replace(db_path)
    size_mb = db_path.stat().st_size / (1024 * 1024)
    print(f"[ok] Built {db_path} ({size_mb:.2f} MB)")


def main() -> int:
    parser = argparse.ArgumentParser(description="Build BornoFlow borno_base.db SQLite database.")
    parser.add_argument(
        "--output",
        type=Path,
        default=DEFAULT_DB_PATH,
        help=f"Output SQLite database path (default: {DEFAULT_DB_PATH})",
    )
    parser.add_argument(
        "--min-bigram-freq",
        type=int,
        default=2,
        help="Minimum bigram occurrence count to keep (default: 2).",
    )
    args = parser.parse_args()

    t0 = time.perf_counter()
    store: dict[tuple[str, str], tuple[int, str]] = {}

    unigrams, bigrams, wiki_lines, wiki_files = extract_wiki_stats(
        min_bigram_freq=args.min_bigram_freq
    )
    dakshina_rows, dakshina_files = load_dakshina_lexicon(store, unigrams)
    aksharantar_rows, aksharantar_files = load_aksharantar_fallback(store)
    if dakshina_rows == 0 and aksharantar_rows == 0:
        raise RuntimeError(
            "Neither Dakshina nor Aksharantar Bengali lexicon data was found in raw_data/. "
            "Run fetch_sources.py first."
        )

    corpus_rows = load_corpus_reverse_index(store, unigrams)
    cmu_rows = load_cmudict(store)
    override_rows = load_curated_overrides(store)

    unique_roman = len({r for r, _ in store.keys()})
    metadata = {
        "schema_version": "2",
        "built_at_utc": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
        "dakshina_files": ",".join(dakshina_files),
        "dakshina_rows_read": str(dakshina_rows),
        "wiki_files": ",".join(wiki_files),
        "wiki_lines": str(wiki_lines),
        "corpus_top_n": str(CORPUS_TOP_N),
        "corpus_reverse_rows": str(corpus_rows),
        "aksharantar_files": ",".join(aksharantar_files),
        "aksharantar_rows_read": str(aksharantar_rows),
        "cmudict_rows_read": str(cmu_rows),
        "override_rows_read": str(override_rows),
        "min_bigram_freq": str(args.min_bigram_freq),
        "unique_roman_keys": str(unique_roman),
        "total_lexicon_rows": str(len(store)),
        "total_bigram_rows": str(len(bigrams)),
    }

    write_sqlite_db(args.output, store, bigrams, metadata)
    elapsed = time.perf_counter() - t0
    print(
        f"[summary] unique_roman={unique_roman:,} lexicon_rows={len(store):,} "
        f"bigrams={len(bigrams):,} elapsed={elapsed:.1f}s"
    )
    return 0


if __name__ == "__main__":
    if isinstance(sys.stdout, io.TextIOWrapper):
        sys.stdout.reconfigure(encoding="utf-8", errors="replace")
    raise SystemExit(main())
