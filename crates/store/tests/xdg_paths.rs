//! The XDG base directories decide where files go. This is the only test in
//! its binary, because it changes the process environment.

#![cfg(all(unix, not(target_os = "macos")))]

use iwr_store::{Settings, paths};

#[test]
fn files_follow_xdg_config_and_data_home() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config-home");
    let data = dir.path().join("data-home");
    // SAFETY: this binary runs exactly one test, so no other thread reads the
    // environment while it changes.
    unsafe {
        std::env::set_var("XDG_CONFIG_HOME", &config);
        std::env::set_var("XDG_DATA_HOME", &data);
    }
    assert_eq!(
        paths::settings_file().unwrap(),
        config.join("iwannaread/config.toml")
    );
    assert_eq!(
        paths::profiles_file().unwrap(),
        config.join("iwannaread/profiles.toml")
    );
    assert_eq!(
        paths::translation_memory_file().unwrap(),
        data.join("iwannaread/tm.sqlite3")
    );

    let written = Settings::default().save_default_location().unwrap();
    assert_eq!(written, config.join("iwannaread/config.toml"));
    assert!(written.is_file());
    assert!(Settings::load_default_location().unwrap().from_file);

    // A relative XDG value is invalid per the spec and must be ignored.
    unsafe {
        std::env::set_var("XDG_CONFIG_HOME", "relative/path");
    }
    let fallback = paths::settings_file().unwrap();
    assert!(fallback.is_absolute(), "{}", fallback.display());
    assert!(
        fallback.ends_with(".config/iwannaread/config.toml"),
        "{}",
        fallback.display()
    );
}
