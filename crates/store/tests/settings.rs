//! Settings: defaults, round trips, atomic saves, migration and refusal of
//! newer files.

// Test helpers outside #[test] functions may panic too.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::Path;

use iwr_store::settings::{DEFAULT_LOCAL_MODEL, default_hotkeys};
use iwr_store::{
    Advanced, Background, Console, DisplayMode, Engine, LocalWay, Phone, Preset, Provider,
    SETTINGS_VERSION, Settings, SettingsError, ShowOriginal,
};
use proptest::prelude::*;

fn fixture(name: &str) -> String {
    std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(name),
    )
    .unwrap()
}

#[test]
fn missing_file_gives_defaults_without_creating_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("iwannaread/config.toml");
    let report = Settings::load_report(&path).unwrap();
    assert!(!report.from_file);
    assert_eq!(report.settings, Settings::default());
    assert!(!path.exists());
}

#[test]
fn documented_defaults() {
    let s = Settings::default();
    assert_eq!(s.version, SETTINGS_VERSION);
    assert_eq!(s.target_language, "en");
    assert_eq!(s.mode, DisplayMode::SubtitleBar);
    assert_eq!(s.text_size, 46.0);
    assert_eq!(s.background_opacity, 0.55);
    assert_eq!(s.font, "Noto Sans CJK JP");
    assert_eq!(s.show_original, ShowOriginal::Off);
    assert_eq!(s.hotkeys, default_hotkeys());
    assert_eq!(
        s.engine,
        Engine::Local {
            model: DEFAULT_LOCAL_MODEL.into()
        }
    );
    let a = &s.advanced;
    assert_eq!((a.settle_ms, a.settle_cap_ms), (150, 1000));
    assert_eq!(
        (a.dedup_threshold_alphabetic, a.dedup_threshold_cjk),
        (0.65, 0.55)
    );
    assert_eq!(a.ocr_threads, 4);
    assert_eq!(a.anthropic_model, "claude-haiku-5-5");
    assert_eq!(a.snap_distance, 10.0);
    assert_eq!(a.textractor_port, 6677);
}

#[test]
fn save_then_load_round_trips_and_is_atomic() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cfg/iwannaread/config.toml");
    let mut s = Settings {
        target_language: "pt-BR".into(),
        mode: DisplayMode::Cover,
        show_original: ShowOriginal::Hover,
        engine: Engine::ApiKey {
            provider: Provider::Deepl,
        },
        ..Settings::default()
    };
    s.hotkeys.insert("snapshot".into(), String::new());
    s.advanced.model_mirrors = vec!["https://mirror.example/hf".into()];
    s.advanced.openai_compatible_url = Some("http://127.0.0.1:8080/v1".into());
    s.save(&path).unwrap();
    s.save(&path).unwrap();

    let report = Settings::load_report(&path).unwrap();
    assert!(report.from_file);
    assert_eq!(report.settings, s);
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    let entries: Vec<_> = std::fs::read_dir(path.parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(
        entries,
        vec![std::ffi::OsString::from("config.toml")],
        "no temp files left"
    );
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains(&format!("version = {SETTINGS_VERSION}")));
    assert!(
        !text.to_lowercase().contains("api_key ="),
        "keys never go in the file"
    );
}

#[test]
fn partial_file_fills_in_defaults() {
    let report = Settings::from_toml_str(
        "version = 2\ntarget_language = \"fr\"\n[advanced]\nsettle_ms = 300\n",
    )
    .unwrap();
    let s = report.settings;
    assert_eq!(s.target_language, "fr");
    assert_eq!(s.advanced.settle_ms, 300);
    assert_eq!(s.advanced.settle_cap_ms, Advanced::default().settle_cap_ms);
    assert_eq!(s.text_size, Settings::default().text_size);
    assert_eq!(s.hotkeys, default_hotkeys());
}

#[test]
fn missing_hotkeys_are_restored_but_disabled_ones_stay_disabled() {
    let s = Settings::from_toml_str(
        "version = 2\n[hotkeys]\nretranslate = \"\"\ncustom = \"Ctrl+1\"\n",
    )
    .unwrap()
    .settings;
    assert_eq!(s.hotkeys["retranslate"], "");
    assert_eq!(s.hotkeys["custom"], "Ctrl+1");
    assert_eq!(
        s.hotkeys["toggle-arrange"],
        default_hotkeys()["toggle-arrange"]
    );
}

#[test]
fn out_of_range_values_are_clamped_with_warnings() {
    let report = Settings::from_toml_str(
        "version = 2\ntext_size = 4.0\nbackground_opacity = 3.5\nfont = \"  \"\n\
         [advanced]\nocr_threads = 32\nsettle_ms = 5000\nsettle_cap_ms = 1000\ndedup_threshold_cjk = -1.0\n",
    )
    .unwrap();
    let s = &report.settings;
    assert_eq!(s.text_size, 18.0, "floor from the readability defaults");
    assert_eq!(s.background_opacity, 1.0);
    assert_eq!(s.font, Settings::default().font);
    assert_eq!(s.advanced.ocr_threads, 4);
    assert_eq!(s.advanced.settle_ms, 1000);
    assert_eq!(s.advanced.dedup_threshold_cjk, 0.0);
    assert_eq!(report.warnings.len(), 6, "{:#?}", report.warnings);
}

#[test]
fn migrates_v1_file() {
    let report = Settings::from_toml_str(&fixture("settings-v1.toml")).unwrap();
    assert_eq!(report.migrated_from, Some(1));
    let s = report.settings;
    assert_eq!(s.version, SETTINGS_VERSION);
    assert_eq!(s.target_language, "de");
    assert_eq!(s.mode, DisplayMode::SubtitleBar);
    assert_eq!(s.text_size, 52.0);
    assert_eq!(s.background_opacity, 0.7);
    assert_eq!(s.font, "Noto Sans CJK KR");
    assert_eq!(s.show_original, ShowOriginal::Below);
    assert_eq!(
        s.engine,
        Engine::Local {
            model: "sugoi-14b-ultra-q4km".into()
        }
    );
    assert_eq!(s.hotkeys["toggle-arrange"], "Ctrl+Alt+A");
    assert_eq!(s.hotkeys["snapshot"], default_hotkeys()["snapshot"]);
    assert_eq!(s.advanced.source_language, "ja");
    assert_eq!(s.advanced.settle_ms, 200);
    assert_eq!(s.advanced.preset, Preset::VisualNovel);
}

#[test]
fn migrated_file_saves_as_current_version_and_reloads_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, fixture("settings-v1.toml")).unwrap();
    let migrated = Settings::load(&path).unwrap();
    // Loading never writes: the v1 file is still there until the caller saves.
    assert!(
        std::fs::read_to_string(&path)
            .unwrap()
            .contains("font_size")
    );
    migrated.save(&path).unwrap();
    let report = Settings::load_report(&path).unwrap();
    assert_eq!(report.migrated_from, None);
    assert_eq!(report.settings, migrated);
}

#[test]
fn migrates_v1_engine_variants() {
    let cases = [
        ("engine = \"online\"", Engine::Online),
        (
            "engine = \"anthropic\"",
            Engine::ApiKey {
                provider: Provider::Anthropic,
            },
        ),
        (
            "engine = \"openai-compatible\"",
            Engine::ApiKey {
                provider: Provider::OpenaiCompatible,
            },
        ),
        (
            "version = 1\nengine = \"local\"",
            Engine::Local {
                model: DEFAULT_LOCAL_MODEL.into(),
            },
        ),
        ("show_original = false", Engine::default()),
    ];
    for (text, want) in cases {
        let r = Settings::from_toml_str(text).unwrap();
        assert_eq!(r.settings.engine, want, "{text}");
        assert_eq!(r.migrated_from, Some(1));
    }
    let unknown = Settings::from_toml_str("engine = \"babelfish\"").unwrap();
    assert_eq!(unknown.settings.engine, Engine::default());
    assert_eq!(unknown.warnings.len(), 1);
    assert_eq!(
        Settings::from_toml_str("show_original = false")
            .unwrap()
            .settings
            .show_original,
        ShowOriginal::Off
    );
}

#[test]
fn refuses_newer_and_invalid_versions() {
    assert!(matches!(
        Settings::from_toml_str("version = 99"),
        Err(SettingsError::TooNew {
            found: 99,
            supported: SETTINGS_VERSION
        })
    ));
    assert!(matches!(
        Settings::from_toml_str("version = 0"),
        Err(SettingsError::InvalidVersion(_))
    ));
    assert!(matches!(
        Settings::from_toml_str("version = \"2\""),
        Err(SettingsError::InvalidVersion(_))
    ));
}

#[test]
fn corrupt_file_is_an_error_and_is_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, "target_language = \"en\nmode = [").unwrap();
    assert!(matches!(
        Settings::load(&path),
        Err(SettingsError::Parse(_))
    ));
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "target_language = \"en\nmode = ["
    );
    // A wrongly typed value is also a parse error, not a silent default.
    assert!(matches!(
        Settings::from_toml_str("version = 2\nmode = \"sideways\""),
        Err(SettingsError::Parse(_))
    ));
}

fn arb_settings() -> impl Strategy<Value = Settings> {
    let text = "[^\\x00]{1,24}".prop_filter("not blank", |s: &String| !s.trim().is_empty());
    let engine = prop_oneof![
        text.clone().prop_map(|model| Engine::Local { model }),
        (text.clone(), proptest::option::of(text.clone()), 0usize..3).prop_map(
            |(model, url, w)| {
                Engine::LocalAi {
                    way: [LocalWay::Managed, LocalWay::Ollama, LocalWay::Server][w],
                    model,
                    url,
                }
            }
        ),
        Just(Engine::Online),
        proptest::sample::select(Provider::ALL.to_vec())
            .prop_map(|provider| Engine::ApiKey { provider }),
    ];
    let mode = proptest::sample::select(vec![
        DisplayMode::SubtitleBar,
        DisplayMode::Cover,
        DisplayMode::Snapshot,
        DisplayMode::Reader,
        DisplayMode::Lookup,
        DisplayMode::InPlace,
        DisplayMode::Copy,
    ]);
    let show = proptest::sample::select(vec![
        ShowOriginal::Off,
        ShowOriginal::Below,
        ShowOriginal::Hover,
    ]);
    let hotkeys = proptest::collection::btree_map("[a-z-]{1,12}", "[A-Za-z+0-9]{0,16}", 0..6);
    let advanced = (
        text.clone(),
        0u32..=1000,
        0.0f32..=1.0,
        1u32..=4,
        any::<bool>(),
        proptest::option::of("https?://[a-z.]{1,20}(:[0-9]{2,5})?/v1"),
        proptest::collection::vec("https://[a-z]{1,12}\\.example/[a-z]{0,8}", 0..3),
        0.0f32..=64.0,
        any::<u16>(),
    )
        .prop_map(
            |(src, settle, cjk, threads, outline, url, mirrors, snap, port)| Advanced {
                source_language: src,
                settle_ms: settle,
                dedup_threshold_cjk: cjk,
                ocr_threads: threads,
                outline,
                openai_compatible_url: url,
                model_mirrors: mirrors,
                snap_distance: snap,
                textractor_port: port,
                ..Advanced::default()
            },
        );
    (
        text.clone(),
        mode,
        18.0f32..=200.0,
        0.0f32..=1.0,
        text,
        show,
        hotkeys,
        engine,
        advanced,
        (
            any::<bool>(),
            any::<bool>(),
            proptest::option::of("/dev/[a-z0-9/._-]{1,30}"),
            any::<bool>(),
            any::<u16>(),
            proptest::option::of("[a-z][a-z0-9-]{0,15}"),
        ),
        "[a-z][a-z0-9-]{0,15}",
    )
        .prop_map(
            |(
                lang,
                mode,
                size,
                opacity,
                font,
                show,
                mut hotkeys,
                engine,
                advanced,
                (solid, console, device, phone, port, glossary),
                theme,
            )| {
                for (k, v) in default_hotkeys() {
                    hotkeys.entry(k).or_insert(v);
                }
                Settings {
                    version: SETTINGS_VERSION,
                    setup_complete: true,
                    target_language: lang,
                    mode,
                    text_size: size,
                    background_opacity: opacity,
                    background: if solid {
                        Background::Solid
                    } else {
                        Background::Blurred
                    },
                    font,
                    show_original: show,
                    theme,
                    hotkeys,
                    engine,
                    console: Console {
                        enabled: console,
                        device,
                        ..Console::default()
                    },
                    phone: Phone {
                        enabled: phone,
                        port,
                        ..Phone::default()
                    },
                    glossary,
                    advanced,
                    extra: toml::Table::new(),
                }
            },
        )
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 300, ..ProptestConfig::default() })]

    /// Any valid settings value survives TOML serialisation exactly.
    #[test]
    fn any_settings_round_trip(s in arb_settings()) {
        let text = s.to_toml_string().unwrap();
        let back = Settings::from_toml_str(&text).unwrap();
        prop_assert!(back.warnings.is_empty(), "{:?}", back.warnings);
        prop_assert_eq!(back.settings, s);
    }
}

/// "Claude" in the setup takes either key; OpenRouter's is kept and saved
/// under the same name the keyring and `OPENROUTER_API_KEY` use.
#[test]
fn a_claude_key_names_who_serves_it() {
    assert_eq!(
        Provider::for_claude_key("sk-or-v1-0123"),
        Provider::OpenRouter
    );
    assert_eq!(
        Provider::for_claude_key("  sk-or-v1-0123\n"),
        Provider::OpenRouter
    );
    assert_eq!(
        Provider::for_claude_key("sk-ant-api03-0123"),
        Provider::Anthropic
    );
    let s = Settings {
        engine: Engine::ApiKey {
            provider: Provider::OpenRouter,
        },
        ..Settings::default()
    };
    let text = s.to_toml_string().unwrap();
    assert!(text.contains("provider = \"openrouter\""), "{text}");
    assert_eq!(Settings::from_toml_str(&text).unwrap().settings, s);
    assert_eq!(Provider::OpenRouter.id(), "openrouter");
}

/// A newer build's additions (a top-level key, a whole table, a key inside a
/// known table) survive a load and save by this build, and a known optional
/// field that is cleared is not brought back.
#[test]
fn keys_this_build_does_not_know_survive_a_save() {
    let text = r#"
version = 2
target_language = "de"
future_top = "kept"

[future_table]
mode = "fast"
level = 3

[advanced]
models_dir = "/models"
future_advanced = true

[phone]
enabled = true
future_phone = [1, 2]
"#;
    let mut s = Settings::from_toml_str(text).unwrap().settings;
    assert_eq!(s.target_language, "de");
    assert_eq!(
        s.extra.get("future_top").and_then(|v| v.as_str()),
        Some("kept")
    );
    s.advanced.models_dir = None;
    s.target_language = "fr".into();
    let saved = s.to_toml_string().unwrap();
    let back = Settings::from_toml_str(&saved).unwrap();
    assert!(back.warnings.is_empty(), "{:?}", back.warnings);
    let back = back.settings;
    assert_eq!(back.target_language, "fr");
    assert_eq!(back.advanced.models_dir, None, "{saved}");
    assert!(!saved.contains("/models"), "{saved}");
    assert_eq!(
        back.extra.get("future_top").and_then(|v| v.as_str()),
        Some("kept")
    );
    let table = back
        .extra
        .get("future_table")
        .and_then(|v| v.as_table())
        .unwrap();
    assert_eq!(table.get("level").and_then(|v| v.as_integer()), Some(3));
    assert_eq!(
        back.advanced
            .extra
            .get("future_advanced")
            .and_then(|v| v.as_bool()),
        Some(true)
    );
    assert!(back.phone.enabled);
    assert!(back.phone.extra.contains_key("future_phone"), "{saved}");
    assert_eq!(back, s);
}

/// The real-card PC's config (engine "local", a user-run server) loads as the engine it
/// was and saves back with the same engine table, so the old reader still
/// understands it; the new Local AI engine round-trips under its own kind.
#[test]
fn her_own_server_config_is_unchanged_and_local_ai_has_its_own_kind() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, fixture("settings-old-local-server.toml")).unwrap();
    let s = Settings::load(&path).unwrap();
    assert_eq!(
        s.engine,
        Engine::Local {
            model: "gemma4-12b".into()
        }
    );
    s.save(&path).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(
        text.contains("kind = \"local\"") && text.contains("model = \"gemma4-12b\""),
        "{text}"
    );
    assert!(!text.contains("local-ai"));
    assert_eq!(Settings::load(&path).unwrap(), s);

    let mut s = s;
    s.engine = Engine::LocalAi {
        way: LocalWay::Ollama,
        model: "qwen3:0.6b".into(),
        url: Some("http://127.0.0.1:11434".into()),
    };
    s.save(&path).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(
        text.contains("kind = \"local-ai\"") && text.contains("way = \"ollama\""),
        "{text}"
    );
    assert_eq!(Settings::load(&path).unwrap(), s);
}
