use core_engine::{BornoEngine, Candidate};
use std::io::{self, Write};

fn print_candidates(candidates: &[Candidate], latency_ms: f64, cache_hit: bool) {
    let cache_tag = if cache_hit { " [LRU]" } else { "" };
    println!("  Suggestions ({latency_ms:.3} ms{cache_tag}):");
    for (idx, c) in candidates.iter().enumerate() {
        let cat = c.category.as_deref().unwrap_or("-");
        println!(
            "    [{}] {}  ({} / {})",
            idx + 1,
            c.text,
            c.source.as_str(),
            cat
        );
    }
}

fn print_next_predictions(engine: &BornoEngine, prev_word: &str) {
    match engine.predict_next(prev_word, 5) {
        Ok(preds) if !preds.is_empty() => {
            let formatted: Vec<String> = preds
                .iter()
                .map(|p| format!("{} [{}]", p.text, p.source.as_str()))
                .collect();
            println!("  Next after '{}': {}", prev_word, formatted.join(" | "));
        }
        Ok(_) => {
            println!("  Next after '{}': (no bigram predictions)", prev_word);
        }
        Err(e) => eprintln!("  [error] predict_next: {e}"),
    }
}

fn main() {
    let engine = match BornoEngine::discover() {
        Ok(e) => e,
        Err(e) => {
            eprintln!("[error] {e}");
            std::process::exit(1);
        }
    };

    if let Ok(stats) = engine.stats() {
        println!("=== BornoFlow Interactive CLI Playground ===");
        println!("Base DB : {} ({} words, {} bigrams)", stats.base_db_path.display(), stats.base_lexicon_rows, stats.base_bigram_rows);
        println!("User DB : {} ({} words, {} bigrams)", stats.user_db_path.display(), stats.user_lexicon_rows, stats.user_bigram_rows);
    }
    println!("Commands: type a Roman word or sentence | 1-5 to commit & learn | :next | :reset | :quit\n");

    let stdin = io::stdin();
    let mut line = String::new();
    let mut last_roman = String::new();
    let mut last_candidates: Vec<Candidate> = Vec::new();
    let mut prev_word: Option<String> = None;
    let mut sentence: Vec<String> = Vec::new();

    loop {
        if !sentence.is_empty() {
            println!("Buffer: {}", sentence.join(" "));
        }
        print!("bornoflow> ");
        let _ = io::stdout().flush();

        line.clear();
        match stdin.read_line(&mut line) {
            Ok(0) => break,
            Ok(_) => {}
            Err(e) => {
                eprintln!("[error] {e}");
                break;
            }
        }

        let input = line.trim();
        if input.is_empty() {
            continue;
        }
        if matches!(input, ":quit" | ":exit" | ":q") {
            break;
        }
        if input == ":reset" {
            sentence.clear();
            prev_word = None;
            last_roman.clear();
            last_candidates.clear();
            println!("  [reset] cleared buffer & context.");
            continue;
        }
        if input == ":next" {
            if let Some(ref p) = prev_word {
                print_next_predictions(&engine, p);
            } else {
                println!("  (no previous word yet — commit a word first)");
            }
            continue;
        }

        // Selecting 1-5 commits the candidate and updates personal learning DB.
        if input.len() == 1
            && let Some(d) = input.chars().next().and_then(|c| c.to_digit(10))
            && (1..=5).contains(&d)
            && !last_candidates.is_empty()
        {
            let idx = (d - 1) as usize;
            if let Some(chosen) = last_candidates.get(idx) {
                let ctx = prev_word.as_deref();
                if let Err(e) = engine.commit(&last_roman, &chosen.text, ctx) {
                    eprintln!("  [error] commit failed: {e}");
                } else {
                    println!(
                        "  [committed] '{}' -> '{}' (learned in borno_user.db)",
                        last_roman, chosen.text
                    );
                    sentence.push(chosen.text.clone());
                    prev_word = Some(chosen.text.clone());
                    print_next_predictions(&engine, &chosen.text);
                }
                last_candidates.clear();
                last_roman.clear();
            } else {
                println!("  Only {} candidates available.", last_candidates.len());
            }
            continue;
        }

        let tokens: Vec<&str> = input.split_whitespace().collect();
        if tokens.len() == 1 {
            let word = tokens[0];
            match engine.suggest(word, prev_word.as_deref(), 5) {
                Ok(resp) => {
                    print_candidates(&resp.candidates, resp.latency_ms, resp.cache_hit);
                    if let Some(top) = resp.candidates.first() {
                        print_next_predictions(&engine, &top.text);
                    }
                    last_roman = word.to_string();
                    last_candidates = resp.candidates;
                }
                Err(e) => eprintln!("  [error] {e}"),
            }
        } else {
            // Sentence mode: translate word-by-word using top-1 with flowing context.
            let mut local_prev = prev_word.clone();
            let mut rendered = Vec::with_capacity(tokens.len());
            let mut total_ms = 0.0;
            for (pos, word) in tokens.iter().enumerate() {
                match engine.suggest(word, local_prev.as_deref(), 5) {
                    Ok(resp) => {
                        total_ms += resp.latency_ms;
                        if let Some(top) = resp.candidates.first() {
                            rendered.push(top.text.clone());
                            local_prev = Some(top.text.clone());
                        }
                        if pos + 1 == tokens.len() {
                            println!("  Output ({total_ms:.3} ms total): {}", rendered.join(" "));
                            print_candidates(&resp.candidates, resp.latency_ms, resp.cache_hit);
                            if let Some(ref last) = local_prev {
                                print_next_predictions(&engine, last);
                            }
                            last_roman = (*word).to_string();
                            last_candidates = resp.candidates;
                        }
                    }
                    Err(e) => eprintln!("  [error] {e}"),
                }
            }
        }
        println!();
    }
}
