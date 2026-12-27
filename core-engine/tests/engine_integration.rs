use core_engine::{
    BornoEngine, Candidate, CandidateSource, EngineConfig, TransliterationBackend,
};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;
use tempfile::TempDir;

fn open_test_engine() -> (BornoEngine, TempDir) {
    let base_db = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("workspace root")
        .join("assets")
        .join("dict")
        .join("borno_base.db");
    assert!(
        base_db.exists(),
        "borno_base.db not found at {}. Run Step 2 pipeline first.",
        base_db.display()
    );
    let tmp = TempDir::new().expect("tempdir");
    let user_db = tmp.path().join("borno_user.db");
    let cfg = EngineConfig::new(base_db, user_db);
    let engine = BornoEngine::open(cfg).expect("open BornoEngine");
    (engine, tmp)
}

#[test]
fn top1_english_loanwords_and_banglish_shortcuts() {
    let (engine, _tmp) = open_test_engine();

    let cases = [
        ("prediction", "প্রেডিকশন"),
        ("psychology", "সাইকোলজি"),
        ("knowledge", "নলেজ"),
        ("architecture", "আর্কিটেকচার"),
        ("hospital", "হসপিটাল"),
        ("computer", "কম্পিউটার"),
        ("software", "সফটওয়্যার"),
        ("school", "স্কুল"),
        ("kmn", "কেমন"),
        ("valo", "ভালো"),
        ("ami", "আমি"),
        ("tmi", "তুমি"),
        ("bangladesh", "বাংলাদেশ"),
        ("sundor", "সুন্দর"),
        ("boro", "বড়"),
        ("choto", "ছোট"),
        ("bari", "বাড়ি"),
        ("pora", "পড়া"),
        ("cele", "ছেলে"),
        ("meye", "মেয়ে"),
        ("gari", "গাড়ি"),
    ];

    for (input, expected) in cases {
        let resp = engine.suggest(input, None, 5).expect("suggest ok");
        assert!(
            !resp.candidates.is_empty(),
            "no candidates returned for '{input}'"
        );
        assert_eq!(
            resp.candidates[0].text, expected,
            "expected #1 for '{input}' to be '{expected}', got {:?}",
            resp.candidates
        );
    }
}

#[test]
fn dynamic_bengali_suffix_morphology() {
    let (engine, _tmp) = open_test_engine();

    let cases = [
        ("apper", "অ্যাপের"),
        ("phoneta", "ফোনটা"),
        ("predictionta", "প্রেডিকশনটা"),
        ("serverer", "সার্ভারের"),
        ("filegulo", "ফাইলগুলো"),
        ("cheler", "ছেলের"),
        ("barir", "বাড়ির"),
    ];

    for (input, expected) in cases {
        let resp = engine.suggest(input, None, 5).expect("suggest ok");
        assert!(
            !resp.candidates.is_empty(),
            "no candidates returned for '{input}'"
        );
        assert_eq!(
            resp.candidates[0].text, expected,
            "expected #1 for '{input}' to be '{expected}', got {:?}",
            resp.candidates
        );
    }
}

#[test]
fn typo_fuzzy_tolerance_recovers_intended_word() {
    let (engine, _tmp) = open_test_engine();

    let r1 = engine.suggest("predicton", None, 5).expect("suggest ok");
    assert!(
        r1.candidates.iter().any(|c| c.text == "প্রেডিকশন"),
        "expected 'predicton' to suggest 'প্রেডিকশন', got {:?}",
        r1.candidates
    );
    assert_eq!(r1.candidates[0].text, "প্রেডিকশন");
    assert_eq!(r1.candidates[0].source, CandidateSource::Fuzzy);

    let r2 = engine.suggest("compter", None, 5).expect("suggest ok");
    assert!(
        r2.candidates.iter().any(|c| c.text == "কম্পিউটার"),
        "expected 'compter' to suggest 'কম্পিউটার', got {:?}",
        r2.candidates
    );
}

#[test]
fn prefix_completion_returns_ranked_matches() {
    let (engine, _tmp) = open_test_engine();
    let resp = engine.suggest("pred", None, 5).expect("suggest ok");
    assert!(
        resp.candidates.iter().any(|c| c.text == "প্রেডিকশন"),
        "expected 'pred' to complete to 'প্রেডিকশন', got {:?}",
        resp.candidates
    );
    let bhalo = engine.suggest("bhalo", None, 5).expect("suggest ok");
    assert!(
        bhalo.candidates.iter().any(|c| c.text == "ভালো"),
        "expected 'bhalo' to suggest 'ভালো', got {:?}",
        bhalo.candidates
    );
}

#[test]
fn unseen_proper_nouns_use_avro_phonetic_engine() {
    let (engine, _tmp) = open_test_engine();

    // Known rare/compound words must always return pure Bengali output (either from corpus or Avro).
    for word in ["raghunathganj", "chotobela", "teghari", "monobhab"] {
        let resp = engine.suggest(word, None, 5).expect("suggest ok");
        assert!(!resp.candidates.is_empty(), "empty for {word}");
        assert!(
            resp.candidates[0]
                .text
                .chars()
                .all(|ch| ('\u{0980}'..='\u{09FF}').contains(&ch)),
            "expected pure Bengali top-1 for '{word}', got '{}'",
            resp.candidates[0].text
        );
    }

    // A genuinely unseen synthetic proper noun must always fall back cleanly to Avro Phonetic.
    let synthetic = "bhatparatola";
    let resp = engine.suggest(synthetic, None, 5).expect("suggest ok");
    let ph = resp
        .candidates
        .iter()
        .find(|c| c.source == CandidateSource::Phonetic)
        .expect("phonetic candidate present for unseen synthetic proper noun");
    assert!(
        ph.text.chars().all(|ch| ('\u{0980}'..='\u{09FF}').contains(&ch)),
        "expected pure Bengali output for '{synthetic}', got '{}'",
        ph.text
    );
}

#[test]
fn personal_learning_promotes_committed_choice_and_bigram() {
    let (engine, _tmp) = open_test_engine();

    let custom = "কাস্টমশব্দ";
    engine
        .commit("ami", custom, Some("খুব"))
        .expect("commit ok");

    let resp = engine.suggest("ami", None, 5).expect("suggest ok");
    assert_eq!(resp.candidates[0].text, custom);
    assert_eq!(resp.candidates[0].source, CandidateSource::User);

    let preds = engine.predict_next("খুব", 5).expect("predict_next ok");
    assert_eq!(preds[0].text, custom);
    assert_eq!(preds[0].source, CandidateSource::User);
}

#[test]
fn next_word_prediction_uses_base_bigrams() {
    let (engine, _tmp) = open_test_engine();
    let preds = engine.predict_next("আমি", 5).expect("predict_next ok");
    assert_eq!(preds.len(), 5);
    assert!(preds.iter().all(|c| c.source == CandidateSource::Bigram));
}

#[test]
fn pluggable_transliteration_backend_integrates_cleanly() {
    struct MockNeuralBackend;
    impl TransliterationBackend for MockNeuralBackend {
        fn name(&self) -> &str {
            "mock-onnx-fixture"
        }
        fn transliterate(&self, _input: &str, _limit: usize) -> Vec<Candidate> {
            vec![Candidate {
                text: "নিউরালটেস্ট".into(),
                source: CandidateSource::Neural,
                roman: "xyzq".into(),
                category: Some("mock".into()),
                score: 100,
            }]
        }
    }

    let (engine, _tmp) = open_test_engine();
    let engine = engine.with_backend(Arc::new(MockNeuralBackend));
    let resp = engine.suggest("xyzq", None, 5).expect("suggest ok");
    assert_eq!(resp.candidates[0].text, "নিউরালটেস্ট");
    assert_eq!(resp.candidates[0].source, CandidateSource::Neural);
}

#[test]
fn average_suggest_latency_under_10ms() {
    let (engine, _tmp) = open_test_engine();
    let words = [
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
        "ami",
        "tmi",
        "sundor",
        "predicton",
        "compter",
        "raghunathganj",
        "chotobela",
        "pred",
    ];

    // Cold pass (fills SQLite mmap page cache & exercises real query path).
    let t0 = Instant::now();
    for w in words {
        let _ = engine.suggest(w, Some("আমি"), 5).expect("suggest ok");
    }
    let cold_avg_ms = (t0.elapsed().as_secs_f64() * 1000.0) / words.len() as f64;

    // Warm pass (exercises LRU cache hits).
    let t1 = Instant::now();
    for w in words {
        let r = engine.suggest(w, Some("আমি"), 5).expect("suggest ok");
        assert!(r.cache_hit);
    }
    let warm_avg_ms = (t1.elapsed().as_secs_f64() * 1000.0) / words.len() as f64;

    eprintln!(
        "Latency check ({} words): cold_avg={cold_avg_ms:.3} ms, lru_avg={warm_avg_ms:.3} ms",
        words.len()
    );
    assert!(
        cold_avg_ms < 10.0,
        "average cold suggest() latency {cold_avg_ms:.3} ms exceeded 10 ms"
    );
    assert!(
        warm_avg_ms < 1.0,
        "average LRU suggest() latency {warm_avg_ms:.3} ms exceeded 1 ms"
    );
}

#[test]
fn config_snippets_emoji_and_learned_word_management() {
    use core_engine::{ThemeMode, ToggleHotkey, UserConfig};

    let (engine, _tmp) = open_test_engine();

    // 1. Config save/load round-trip + auto_learn & next_word_prediction guards.
    let cfg = UserConfig {
        bangla_numerals: false,
        next_word_prediction: false,
        auto_learn: false,
        emoji_suggestions: true,
        theme: ThemeMode::Light,
        popup_font_size: 18,
        toggle_hotkey: ToggleHotkey::CtrlSpace,
        start_with_windows: false,
    };
    let saved = engine.save_config(cfg.clone()).expect("save_config ok");
    assert_eq!(saved, cfg);
    assert_eq!(engine.get_config().expect("get_config ok"), cfg);
    assert!(
        engine.predict_next("আমি", 5).expect("predict ok").is_empty(),
        "next_word_prediction=false should suppress predictions"
    );
    engine.commit("notlearned", "শিখবোনা", None).expect("commit ok");
    assert!(
        engine.list_learned_words(20).expect("list ok").is_empty(),
        "auto_learn=false should skip persisting commits"
    );

    // Re-enable defaults for remaining assertions.
    engine.save_config(UserConfig::default()).expect("reset cfg ok");

    // 2. Custom snippet expansion ranks #1 as CandidateSource::Snippet.
    engine
        .upsert_snippet("myaddr", "তেঘরী, রঘুনাথগঞ্জ, মুর্শিদাবাদ")
        .expect("upsert snippet ok");
    let snip_resp = engine.suggest("myaddr", None, 5).expect("suggest ok");
    assert_eq!(snip_resp.candidates[0].text, "তেঘরী, রঘুনাথগঞ্জ, মুর্শিদাবাদ");
    assert_eq!(snip_resp.candidates[0].source, CandidateSource::Snippet);
    assert_eq!(engine.list_snippets().expect("list snippets").len(), 1);
    assert!(engine.delete_snippet("myaddr").expect("delete snippet"));
    assert!(engine.list_snippets().expect("list snippets").is_empty());

    // 3. Emoji rules: `:hasi` returns 😊 at #1, normal `hasi` keeps Bengali `হাসি` at #1.
    let colon = engine.suggest(":hasi", None, 5).expect("suggest :hasi ok");
    assert_eq!(colon.candidates[0].text, "😊");
    assert_eq!(colon.candidates[0].source, CandidateSource::Emoji);

    let normal = engine.suggest("hasi", None, 5).expect("suggest hasi ok");
    assert_eq!(normal.candidates[0].text, "হাসি");
    assert_ne!(normal.candidates[0].source, CandidateSource::Emoji);
    assert!(
        normal.candidates.iter().any(|c| c.text == "😊"),
        "expected non-intrusive trailing 😊 hint in {:?}",
        normal.candidates
    );

    // 4. Deleting a learned word removes it cleanly from borno_user.db.
    engine.commit("typox", "ভুলশব্দ", None).expect("commit ok");
    let learned = engine.list_learned_words(20).expect("list learned");
    assert!(learned.iter().any(|w| w.roman == "typox" && w.bangla == "ভুলশব্দ"));
    assert!(
        engine
            .delete_learned_word("typox", "ভুলশব্দ")
            .expect("delete learned ok")
    );
    let learned_after = engine.list_learned_words(20).expect("list learned");
    assert!(!learned_after.iter().any(|w| w.roman == "typox"));
}
