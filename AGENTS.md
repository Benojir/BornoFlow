# AGENTS.md — BornoFlow Engineering Rules

These rules are mandatory for every future session, contributor, and AI agent working in this repository.

## 1. Never Fake Intelligence
- Do **not** substitute real linguistic data structures or models with tiny hardcoded word lists, toy regex hacks, or stub lookup maps pretending to be transliteration or prediction.
- Build scalable, real data structures from the start:
  - Layer 1 must use a real compiled in-memory Prefix/FST dictionary (Bengla words, English-to-Bangla loanwords, and Banglish shortcuts sourced via `data-pipeline/`).
  - Layer 2 must implement a complete, deterministic Avro-style phonetic rule engine with documented edge cases and golden test vectors.
  - Layer 3 must use a real, reproducible INT8 quantized ONNX neural transliteration model loaded via `ort` with a bounded LRU cache.
  - Layer 4 must persist real user word frequencies and bigram counts in local SQLite.
- Any small fixture used strictly inside unit tests must live in test code only and be clearly labeled as a test fixture.

## 2. Latency Is Sacred
- End-to-end keystroke-to-candidate latency target is **< 15 ms on a standard CPU** (`< 1 ms` for Layer 1 FST lookup, `< 1 ms` for Layer 2 rule fallback, `< 0.1 ms` LRU cache hit, `< 15 ms` for Layer 3 INT8 ONNX inference).
- **UI threads and OS keyboard hook threads MUST NEVER block** on ONNX inference, SQLite writes, dictionary loading, or IPC waits.
- Run neural inference, disk I/O, and adaptive learning writes off the hot path (dedicated worker thread/async executor, bounded channels, non-blocking try-send, and stale-request cancellation/generation IDs so fast typists always see results for the latest buffer).
- Measure performance with reproducible benchmarks (reporting p50 / p95 / p99 latencies) whenever modifying `core-engine/` hot paths.

## 3. Safety First (Never Lock Up Typing)
- **Windows (`WH_KEYBOARD_LL`)**:
  - Always guarantee clean hook installation and deterministic release/unhook on normal exit, errors, panics, and OS shutdown signals (use RAII guards).
  - Never swallow modifier-up events (`Shift`, `Ctrl`, `Alt`, `Win`), system shortcuts, or non-text keys in a way that can leave stuck modifiers or dead keyboards.
  - Include an explicit fail-safe/emergency bypass hotkey and watchdog logic so the hook always yields to Windows (`LowLevelHooksTimeout`) and can immediately restore raw passthrough typing if the engine or daemon stalls.
  - Guard all FFI callbacks against Rust panics crossing the C ABI boundary.
- **Linux (IBus / Wayland & X11)**:
  - Gracefully fall back to direct key passthrough if `borno-daemon` disconnects, crashes, or exceeds its response deadline, and support clean daemon restart/reconnection.
- **Privacy & Offline-First**:
  - Core typing, transliteration, next-word prediction, and personal learning must remain **100% offline** with zero runtime network calls.
  - Never log raw keystrokes or personal typing history in release logs.

## 4. Architecture & Repository Hygiene
- Keep `core-engine/` strictly OS-independent. Do not leak Windows APIs, X11, Wayland, or IBus types into the shared Rust core.
- Keep platform-specific hooks, tray apps, popups, and IME glue strictly inside `platform-windows/` and `platform-linux/`.
- Keep dataset downloads, preprocessing, dictionary/bigram compilation, and ONNX export/quantization scripts inside `data-pipeline/`.
- Never commit large model binaries, raw datasets, compiled FST/SQLite artifacts, virtual environments, or build outputs (`target/`, `.venv/`, `assets/models/*`, `assets/dict/*` except `.gitkeep`).
- Avoid speculative abstractions; keep IPC schemas (`borno-daemon` JSON-RPC over stdio) versioned, typed, and well-tested.

## 5. Strict Phase-by-Phase Execution & Verification
- Work strictly **one phase at a time** as defined in `PROJECT_CONTEXT.md`. Do not write code for future phases until the current phase is complete and explicitly approved.
- Verify every change with concrete command output (unit tests, integration tests, benchmarks, static checks) before declaring a step or phase done.
- Do not claim a toolchain, test, or feature works without executing it and inspecting the real output.
- Update `PROJECT_CONTEXT.md` checklist status only when the corresponding deliverable is verified.
