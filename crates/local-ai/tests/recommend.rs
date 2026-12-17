//! The model Local AI recommends for each size of graphics card, through
//! `IWR_LOCAL_AI_DEVICES` fakes (the same text `llama-server --list-devices`
//! prints) and the app's own memory rule (file size * 1.2 + 2048 MiB).
//!
//! The answer to check against is docs/phase2/local-models-2026-12.md
//! "Answer": 6 GB Hy-MT3 1.8B, 8 GB Gemma 4 E4B, 12 and 16 GB Gemma 4 12B,
//! 20 GB or more Gemma 4 26B, no card Hy-MT3 1.8B.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use iwr_local_ai::{devices, known};

/// The environment is shared by every test in this process: one at a time.
static ENV: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn recommended_with(text: &str) -> String {
    let _one = ENV
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("devices.txt");
    std::fs::write(&f, text).unwrap();
    // SAFETY: `ENV` keeps the tests of this binary from touching it together.
    unsafe { std::env::set_var(devices::DEVICES_ENV, &f) };
    let found = devices::list(None).unwrap();
    known::recommend(&found).map(|k| k.id).unwrap_or_default()
}

fn card(total_mib: u64, free_mib: u64) -> String {
    format!("Available devices:\n  Vulkan0: Test Card ({total_mib} MiB, {free_mib} MiB free)\n")
}

#[test]
fn each_tier_gets_the_reports_model() {
    // Free memory is a little under the total, as on a PC with a desktop open
    // (the 8 GB case is the tight one: see the next test).
    let tiers = [
        ("6 GB", card(6144, 5700), "hy-mt3-1.8b"),
        ("8 GB, idle", card(8192, 8100), "gemma-4-e4b"),
        ("12 GB", card(12288, 11500), "gemma-4-12b"),
        ("16 GB", card(16384, 15600), "gemma-4-12b"),
        ("24 GB", card(24576, 23600), "gemma-4-26b"),
        ("no card", "Available devices:\n".to_owned(), "hy-mt3-1.8b"),
        ("none", "none".to_owned(), "hy-mt3-1.8b"),
        (
            "a software renderer only",
            "  Vulkan0: llvmpipe (LLVM 19, 256 bits) (30000 MiB, 30000 MiB free)".to_owned(),
            "hy-mt3-1.8b",
        ),
    ];
    for (what, text, want) in tiers {
        assert_eq!(recommended_with(&text), want, "{what}");
    }

    // The rule's own numbers for the four files, so a change to either the
    // rule or the sizes shows here.
    let need = |id: &str| {
        known::list()
            .into_iter()
            .find(|k| k.id == id)
            .unwrap()
            .needed_mib()
    };
    assert_eq!(need("hy-mt3-1.8b"), 3590);
    assert_eq!(need("gemma-4-e4b"), 7947);
    assert_eq!(need("gemma-4-12b"), 10030);
    assert_eq!(need("gemma-4-26b"), 18572);

    // The edges of each step: one MiB short of a model's need falls back to
    // the one below.
    assert_eq!(recommended_with(&card(8192, 7946)), "hy-mt3-1.8b");
    assert_eq!(recommended_with(&card(8192, 7947)), "gemma-4-e4b");
    assert_eq!(recommended_with(&card(12288, 10029)), "gemma-4-e4b");
    assert_eq!(recommended_with(&card(12288, 10030)), "gemma-4-12b");
    assert_eq!(recommended_with(&card(20480, 18571)), "gemma-4-12b");
    assert_eq!(recommended_with(&card(20480, 18572)), "gemma-4-26b");

    // The best card wins when there are two, and a software renderer beside a
    // small card does not count.
    let two = "  Vulkan0: Small (4096 MiB, 4000 MiB free)\n  CUDA0: Big (12288 MiB, 11500 MiB free)\n  Vulkan1: llvmpipe (LLVM 19, 256 bits) (60000 MiB, 60000 MiB free)\n";
    assert_eq!(recommended_with(two), "gemma-4-12b");

    // The real 8060S fixture (32 GB free) is a 26B machine.
    let real = include_str!("data/list-devices-8060s.txt");
    assert_eq!(recommended_with(real), "gemma-4-26b");

    // A card too small for even Hy-MT3 gets no recommendation.
    assert_eq!(recommended_with(&card(2048, 1900)), "");
}

/// Where the rule and the report disagree: an "8 GB" card has to be nearly
/// empty for Gemma 4 E4B, which the report says loads in 5.8 to 6.0 GB. The
/// rule keeps 2 GiB for OCR and the game and asks for 7,947 MiB free; a real
/// 8 GB card with a desktop open has about 7.5 GB free and gets Hy-MT3 instead.
/// The rule is the app's (devices::needed_mib) and the report is a measurement,
/// so neither is changed here; this test records what the rule does.
#[test]
fn an_8gb_card_with_a_desktop_open_falls_to_the_small_model_by_the_rule() {
    assert_eq!(recommended_with(&card(8192, 7500)), "hy-mt3-1.8b");
}

/// ADR 0004 (amended 2026-12-05): with no usable card, Local AI offers only
/// the models marked fine without one, Hy-MT3 1.8B, and refuses the rest.
#[test]
fn no_card_offers_only_the_small_model_and_refuses_the_others() {
    let _one = ENV
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("devices.txt");
    for text in [
        "none",
        "Available devices:\n",
        "  Vulkan0: llvmpipe (LLVM 19, 256 bits) (30000 MiB, 30000 MiB free)",
    ] {
        std::fs::write(&f, text).unwrap();
        // SAFETY: `ENV` keeps the tests of this binary from touching it together.
        unsafe { std::env::set_var(devices::DEVICES_ENV, &f) };
        let found = devices::list(None).unwrap();
        assert_eq!(
            known::cpu_models()
                .into_iter()
                .map(|k| k.id)
                .collect::<Vec<_>>(),
            ["hy-mt3-1.8b"]
        );
        assert_eq!(
            known::recommend(&found).map(|k| k.id),
            Some("hy-mt3-1.8b".into())
        );
        for k in known::recommended() {
            let placed = devices::place(&found, &k.file, k.size_bytes);
            if k.id == "hy-mt3-1.8b" {
                assert_eq!(placed, Ok(devices::Placement::Processor), "{text}");
            } else {
                let why = placed.unwrap_err().why;
                assert!(
                    why.contains("only Hy-MT3 1.8B runs without one"),
                    "{}: {why}",
                    k.id
                );
            }
        }
        assert!(
            known::ollama_tags(&found).is_empty(),
            "no Gemma on the processor"
        );
    }
    // A card changes nothing: every model that fits goes on the card.
    std::fs::write(&f, card(12288, 11500)).unwrap();
    let found = devices::list(None).unwrap();
    for k in known::recommended() {
        let fits = k.needed_mib() <= 11500;
        assert_eq!(
            devices::place(&found, &k.file, k.size_bytes).is_ok(),
            fits,
            "{}",
            k.id
        );
        if fits {
            assert_eq!(
                devices::place(&found, &k.file, k.size_bytes),
                Ok(devices::Placement::Gpu)
            );
        }
    }
}

/// The Ollama way suggests the library's own tags (docs/phase2/local-models-2026-12.md
/// "Ollama") by the same memory tiers as the recommended list.
#[test]
fn ollama_tags_follow_the_memory_tiers() {
    let _one = ENV
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("devices.txt");
    let tags = |text: &str| -> Vec<String> {
        std::fs::write(&f, text).unwrap();
        // SAFETY: `ENV` keeps the tests of this binary from touching it together.
        unsafe { std::env::set_var(devices::DEVICES_ENV, &f) };
        known::ollama_tags(&devices::list(None).unwrap())
            .into_iter()
            .map(|(t, _)| t)
            .collect()
    };
    assert!(
        tags(&card(6144, 5700)).is_empty(),
        "Hy-MT3 has no official tag"
    );
    assert_eq!(tags(&card(8192, 8100)), ["gemma4:e4b-it-qat"]);
    assert_eq!(
        tags(&card(12288, 11500)),
        ["gemma4:12b-it-qat", "gemma4:e4b-it-qat"]
    );
    assert_eq!(
        tags(&card(24576, 23600)),
        [
            "gemma4:26b-a4b-it-qat",
            "gemma4:12b-it-qat",
            "gemma4:e4b-it-qat"
        ]
    );
    assert!(tags("none").is_empty());
    // Each tag goes with the same pick `recommend` makes for that card.
    std::fs::write(&f, card(12288, 11500)).unwrap();
    let found = devices::list(None).unwrap();
    assert_eq!(
        known::recommend(&found).and_then(|k| k.ollama_tag),
        Some("gemma4:12b-it-qat".into())
    );
}
