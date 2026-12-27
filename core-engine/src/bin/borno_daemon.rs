use core_engine::BornoEngine;
use core_engine::protocol::{DaemonRequest, DaemonResponse, PROTOCOL_VERSION};
use std::io::{self, BufRead, Write};
use std::time::Instant;

fn handle_request(engine: &BornoEngine, line: &str) -> DaemonResponse {
    let req: DaemonRequest = match serde_json::from_str(line) {
        Ok(r) => r,
        Err(e) => return DaemonResponse::error(format!("Invalid request JSON: {e}")),
    };

    match req {
        DaemonRequest::Ping => {
            let t0 = Instant::now();
            DaemonResponse::Pong {
                ok: true,
                protocol_version: PROTOCOL_VERSION,
                latency_ms: t0.elapsed().as_secs_f64() * 1000.0,
            }
        }
        DaemonRequest::Stats => {
            let t0 = Instant::now();
            match engine.stats() {
                Ok(stats) => DaemonResponse::Stats {
                    ok: true,
                    protocol_version: PROTOCOL_VERSION,
                    stats,
                    latency_ms: t0.elapsed().as_secs_f64() * 1000.0,
                },
                Err(e) => DaemonResponse::error(e.to_string()),
            }
        }
        DaemonRequest::Suggest { input, prev, limit } => {
            let clamped = limit.clamp(1, 20);
            match engine.suggest(&input, prev.as_deref(), clamped) {
                Ok(result) => DaemonResponse::Suggest {
                    ok: true,
                    protocol_version: PROTOCOL_VERSION,
                    result,
                },
                Err(e) => DaemonResponse::error(e.to_string()),
            }
        }
        DaemonRequest::PredictNext { prev, limit } => {
            let t0 = Instant::now();
            let clamped = limit.clamp(1, 20);
            match engine.predict_next(&prev, clamped) {
                Ok(predictions) => DaemonResponse::PredictNext {
                    ok: true,
                    protocol_version: PROTOCOL_VERSION,
                    prev,
                    predictions,
                    latency_ms: t0.elapsed().as_secs_f64() * 1000.0,
                },
                Err(e) => DaemonResponse::error(e.to_string()),
            }
        }
        DaemonRequest::Commit {
            roman,
            bangla,
            prev,
        } => {
            let t0 = Instant::now();
            match engine.commit(&roman, &bangla, prev.as_deref()) {
                Ok(()) => DaemonResponse::Commit {
                    ok: true,
                    protocol_version: PROTOCOL_VERSION,
                    latency_ms: t0.elapsed().as_secs_f64() * 1000.0,
                },
                Err(e) => DaemonResponse::error(e.to_string()),
            }
        }
        DaemonRequest::GetConfig => {
            let t0 = Instant::now();
            match engine.get_config() {
                Ok(config) => DaemonResponse::Config {
                    ok: true,
                    protocol_version: PROTOCOL_VERSION,
                    config,
                    latency_ms: t0.elapsed().as_secs_f64() * 1000.0,
                },
                Err(e) => DaemonResponse::error(e.to_string()),
            }
        }
        DaemonRequest::SaveConfig { config } => {
            let t0 = Instant::now();
            match engine.save_config(config) {
                Ok(saved) => DaemonResponse::Config {
                    ok: true,
                    protocol_version: PROTOCOL_VERSION,
                    config: saved,
                    latency_ms: t0.elapsed().as_secs_f64() * 1000.0,
                },
                Err(e) => DaemonResponse::error(e.to_string()),
            }
        }
        DaemonRequest::ListSnippets => {
            let t0 = Instant::now();
            match engine.list_snippets() {
                Ok(snippets) => DaemonResponse::Snippets {
                    ok: true,
                    protocol_version: PROTOCOL_VERSION,
                    snippets,
                    latency_ms: t0.elapsed().as_secs_f64() * 1000.0,
                },
                Err(e) => DaemonResponse::error(e.to_string()),
            }
        }
        DaemonRequest::UpsertSnippet { trigger, expansion } => {
            let t0 = Instant::now();
            match engine.upsert_snippet(&trigger, &expansion) {
                Ok(()) => DaemonResponse::SnippetAck {
                    ok: true,
                    protocol_version: PROTOCOL_VERSION,
                    removed: None,
                    latency_ms: t0.elapsed().as_secs_f64() * 1000.0,
                },
                Err(e) => DaemonResponse::error(e.to_string()),
            }
        }
        DaemonRequest::DeleteSnippet { trigger } => {
            let t0 = Instant::now();
            match engine.delete_snippet(&trigger) {
                Ok(removed) => DaemonResponse::SnippetAck {
                    ok: true,
                    protocol_version: PROTOCOL_VERSION,
                    removed: Some(removed),
                    latency_ms: t0.elapsed().as_secs_f64() * 1000.0,
                },
                Err(e) => DaemonResponse::error(e.to_string()),
            }
        }
        DaemonRequest::ListLearnedWords { limit } => {
            let t0 = Instant::now();
            match engine.list_learned_words(limit.clamp(1, 1000)) {
                Ok(words) => DaemonResponse::LearnedWords {
                    ok: true,
                    protocol_version: PROTOCOL_VERSION,
                    words,
                    latency_ms: t0.elapsed().as_secs_f64() * 1000.0,
                },
                Err(e) => DaemonResponse::error(e.to_string()),
            }
        }
        DaemonRequest::DeleteLearnedWord { roman, bangla } => {
            let t0 = Instant::now();
            match engine.delete_learned_word(&roman, &bangla) {
                Ok(removed) => DaemonResponse::LearnedWordAck {
                    ok: true,
                    protocol_version: PROTOCOL_VERSION,
                    removed,
                    latency_ms: t0.elapsed().as_secs_f64() * 1000.0,
                },
                Err(e) => DaemonResponse::error(e.to_string()),
            }
        }
    }
}

fn main() {
    let engine = match BornoEngine::discover() {
        Ok(e) => e,
        Err(err) => {
            let msg = serde_json::to_string(&DaemonResponse::error(err.to_string()))
                .unwrap_or_else(|_| "{\"ok\":false,\"error\":\"startup failure\"}".into());
            eprintln!("{msg}");
            std::process::exit(1);
        }
    };

    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut out = io::BufWriter::new(stdout.lock());

    for line_res in stdin.lock().lines() {
        let line = match line_res {
            Ok(l) => l,
            Err(e) => {
                let _ = writeln!(
                    out,
                    "{}",
                    serde_json::to_string(&DaemonResponse::error(format!("stdin read error: {e}")))
                        .unwrap()
                );
                let _ = out.flush();
                break;
            }
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let resp = handle_request(&engine, trimmed);
        let serialized = match serde_json::to_string(&resp) {
            Ok(s) => s,
            Err(e) => format!("{{\"ok\":false,\"error\":\"serialization error: {e}\"}}"),
        };
        if writeln!(out, "{serialized}").is_err() || out.flush().is_err() {
            break;
        }
    }
}
