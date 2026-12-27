"""Automated verification suite for `assets/dict/borno_base.db`."""

from __future__ import annotations

import argparse
import io
import sqlite3
import sys
import time
from pathlib import Path

PIPELINE_DIR = Path(__file__).resolve().parent
DEFAULT_DB_PATH = PIPELINE_DIR.parent / "assets" / "dict" / "borno_base.db"

TEST_WORDS = [
    "prediction",
    "psychology",
    "knowledge",
    "architecture",
    "hospital",
    "computer",
    "software",
    "school",
    "bangladesh",
    "bhalobasha",
    "kmn",
    "valo",
    "boro",
    "choto",
    "bari",
    "pora",
    "cele",
    "meye",
    "gari",
    "ami",
    "tmi",
    "sundor",
]

TEST_NEXT_WORD_CONTEXTS = [
    "আমি",
    "বাংলাদেশ",
    "কেমন",
    "খুব",
]

PREFIX_PROBES = ["pred", "psych", "comp", "bhalo"]


def main() -> int:
    parser = argparse.ArgumentParser(description="Verify BornoFlow borno_base.db.")
    parser.add_argument("--db", type=Path, default=DEFAULT_DB_PATH)
    args = parser.parse_args()

    db_path = args.db.resolve()
    if not db_path.exists():
        print(f"[FAIL] Database not found: {db_path}")
        return 1

    size_mb = db_path.stat().st_size / (1024 * 1024)
    conn = sqlite3.connect(f"file:{db_path.as_posix()}?mode=ro", uri=True)
    failures = 0

    try:
        total_lex = conn.execute("SELECT COUNT(*) FROM lexicon;").fetchone()[0]
        unique_roman = conn.execute("SELECT COUNT(DISTINCT roman) FROM lexicon;").fetchone()[0]
        total_bigrams = conn.execute("SELECT COUNT(*) FROM bigrams;").fetchone()[0]
        cat_rows = conn.execute(
            "SELECT category, COUNT(*) FROM lexicon GROUP BY category ORDER BY COUNT(*) DESC;"
        ).fetchall()
        meta_rows = conn.execute("SELECT key, value FROM metadata ORDER BY key;").fetchall()

        print("=== BornoFlow Database Verification ===")
        print(f"Path              : {db_path}")
        print(f"File size         : {size_mb:.2f} MB")
        print(f"Unique Roman keys : {unique_roman:,}")
        print(f"Total lexicon rows: {total_lex:,}")
        print(f"Total bigram rows : {total_bigrams:,}")
        print("Categories        : " + ", ".join(f"{c}={n:,}" for c, n in cat_rows))
        print("\nMetadata:")
        for k, v in meta_rows:
            if v:
                print(f"  {k}: {v}")

        # Warm up SQLite page cache once before timing queries.
        conn.execute(
            "SELECT bangla, freq, category FROM lexicon WHERE roman = ? ORDER BY freq DESC LIMIT 5;",
            ("ami",),
        ).fetchall()

        print("\n=== Top-5 Exact Word Suggestions ===")
        for word in TEST_WORDS:
            t0 = time.perf_counter()
            rows = conn.execute(
                "SELECT bangla, freq, category FROM lexicon "
                "WHERE roman = ? ORDER BY freq DESC LIMIT 5;",
                (word.lower(),),
            ).fetchall()
            dt_ms = (time.perf_counter() - t0) * 1000.0
            if not rows:
                failures += 1
                print(f"  [MISS] {word:14s} ({dt_ms:.3f} ms) -> NO RESULTS")
            else:
                formatted = " | ".join(f"{bn} [{cat}]" for bn, _f, cat in rows)
                print(f"  {word:14s} ({dt_ms:.3f} ms) -> {formatted}")

        print("\n=== Top-5 Prefix Lookup Probes ===")
        for prefix in PREFIX_PROBES:
            upper = prefix[:-1] + chr(ord(prefix[-1]) + 1)
            t0 = time.perf_counter()
            rows = conn.execute(
                "SELECT roman, bangla, freq FROM lexicon "
                "WHERE roman >= ? AND roman < ? ORDER BY freq DESC LIMIT 5;",
                (prefix, upper),
            ).fetchall()
            dt_ms = (time.perf_counter() - t0) * 1000.0
            formatted = " | ".join(f"{r}->{bn}" for r, bn, _f in rows)
            print(f"  {prefix + '*':14s} ({dt_ms:.3f} ms) -> {formatted}")

        print("\n=== Top-5 Next-Word Predictions (Bigrams) ===")
        for ctx in TEST_NEXT_WORD_CONTEXTS:
            t0 = time.perf_counter()
            rows = conn.execute(
                "SELECT next_word, freq FROM bigrams "
                "WHERE prev_word = ? ORDER BY freq DESC LIMIT 5;",
                (ctx,),
            ).fetchall()
            dt_ms = (time.perf_counter() - t0) * 1000.0
            if not rows:
                failures += 1
                print(f"  [MISS] {ctx} ({dt_ms:.3f} ms) -> NO RESULTS")
            else:
                formatted = " | ".join(f"{nw} ({f:,})" for nw, f in rows)
                print(f"  {ctx} ({dt_ms:.3f} ms) -> {formatted}")

        if failures > 0:
            print(f"\n[FAIL] {failures} verification queries returned no results.")
            return 1
        print("\n[PASS] All verification queries returned valid results.")
        return 0
    finally:
        conn.close()


if __name__ == "__main__":
    if isinstance(sys.stdout, io.TextIOWrapper):
        sys.stdout.reconfigure(encoding="utf-8", errors="replace")
    raise SystemExit(main())
