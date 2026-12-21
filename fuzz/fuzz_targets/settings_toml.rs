//! config.toml: any text loads or fails cleanly, and loaded settings are
//! always sanitised into range.
#![no_main]
use iwr_store::Settings;
use iwr_store::settings::{MAX_TEXT_SIZE, MIN_TEXT_SIZE};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|text: &str| {
    if let Ok(report) = Settings::from_toml_str(text) {
        let s = report.settings;
        assert!(
            (MIN_TEXT_SIZE..=MAX_TEXT_SIZE).contains(&s.text_size),
            "{}",
            s.text_size
        );
        assert!((0.0..=1.0).contains(&s.background_opacity));
        // Saving what was loaded and loading it again gives the same settings.
        let again =
            Settings::from_toml_str(&s.to_toml_string().expect("serialises")).expect("reloads");
        // An unknown key is kept as it is, and its value may be `nan`, which
        // equals nothing: then what they print must be the same.
        if again.settings != s {
            assert_eq!(format!("{:?}", again.settings), format!("{s:?}"));
        }
    }
});
