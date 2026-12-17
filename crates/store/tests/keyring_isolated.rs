//! The real Secret Service, in an isolated session.
//!
//! Every test here is `#[ignore]`d and refuses to run unless
//! `scripts/secrets/isolated-keyring.sh` started it: that script runs a
//! private dbus-daemon and a scratch gnome-keyring-daemon, and exports the
//! private bus address twice so the guard below can check it. These tests must
//! never reach the user's real session bus or keyring.

// Test helpers outside #[test] functions may panic too.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use iwr_store::{SecretError, SecretStore};

/// Panic unless this process is inside the isolated session.
fn assert_isolated() {
    let bus = std::env::var("DBUS_SESSION_BUS_ADDRESS").unwrap_or_default();
    let expected = std::env::var("IWR_KEYRING_PRIVATE_BUS").unwrap_or_default();
    let runtime = std::env::var("XDG_RUNTIME_DIR").unwrap_or_default();
    assert!(
        std::env::var("IWR_KEYRING_ISOLATED").as_deref() == Ok("1"),
        "run this through scripts/secrets/isolated-keyring.sh"
    );
    assert!(
        !bus.is_empty() && bus == expected,
        "session bus {bus:?} is not the private one {expected:?}"
    );
    assert!(
        !bus.contains("/run/user/"),
        "refusing the real session bus {bus:?}"
    );
    assert!(
        runtime.contains("/iwr-rt"),
        "XDG_RUNTIME_DIR {runtime:?} is not a scratch iwr-rt dir"
    );
    for var in ["DISPLAY", "WAYLAND_DISPLAY"] {
        assert!(
            std::env::var_os(var).is_none(),
            "{var} must be unset (no prompts on a real display)"
        );
    }
}

fn probe_value() -> String {
    std::env::var("IWR_KEYRING_PROBE_VALUE").expect("IWR_KEYRING_PROBE_VALUE")
}

/// get/set/replace/delete for every provider; leaves `anthropic` set to the
/// probe value so the script can read it back with `secret-tool`.
#[test]
#[ignore = "needs the isolated Secret Service from scripts/secrets/isolated-keyring.sh"]
fn isolated_round_trip() {
    assert_isolated();
    let store = SecretStore::platform().expect("Secret Service on the private bus");
    println!("backend: {}", store.backend_name());
    for provider in ["anthropic", "deepl", "openai-compatible"] {
        assert_eq!(
            store.get(provider).unwrap(),
            None,
            "{provider} starts empty"
        );
        store.set(provider, "first-value").unwrap();
        assert_eq!(store.get(provider).unwrap().as_deref(), Some("first-value"));
        store.set(provider, "second-value ✓ 日本語").unwrap();
        assert_eq!(
            store.get(provider).unwrap().as_deref(),
            Some("second-value ✓ 日本語")
        );
        assert!(store.delete(provider).unwrap());
        assert!(
            !store.delete(provider).unwrap(),
            "second delete finds nothing"
        );
        assert_eq!(store.get(provider).unwrap(), None);
        println!("{provider}: get/set/replace/delete ok");
    }
    // A second connection sees what the first wrote.
    store.set("anthropic", &probe_value()).unwrap();
    let other = SecretStore::platform().unwrap();
    assert_eq!(other.get("anthropic").unwrap(), Some(probe_value()));
    println!("anthropic: left set for the secret-tool cross-check");
}

/// Reads the `deepl` key that the script stored with `secret-tool`.
#[test]
#[ignore = "needs the isolated Secret Service from scripts/secrets/isolated-keyring.sh"]
fn isolated_reads_secret_tool_item() {
    assert_isolated();
    let store = SecretStore::platform().unwrap();
    assert_eq!(store.get("deepl").unwrap(), Some(probe_value()));
    println!("deepl: value written by secret-tool read back ok");
}

/// Removes everything the other tests left.
#[test]
#[ignore = "needs the isolated Secret Service from scripts/secrets/isolated-keyring.sh"]
fn isolated_cleanup() {
    assert_isolated();
    let store = SecretStore::platform().unwrap();
    for provider in ["anthropic", "deepl", "openai-compatible"] {
        store.delete(provider).unwrap();
        assert_eq!(store.get(provider).unwrap(), None);
    }
    println!("cleanup: no iwannaread items left");
}

/// With the keyring daemon stopped, connecting fails cleanly (no hang, no
/// panic) and says the keyring is unavailable.
#[test]
#[ignore = "needs the isolated session from scripts/secrets/isolated-keyring.sh"]
fn isolated_no_secret_service() {
    assert_isolated();
    let started = std::time::Instant::now();
    let err = SecretStore::platform().expect_err("no Secret Service should be running");
    assert!(matches!(err, SecretError::Unavailable(_)), "{err:?}");
    println!("no daemon: {err} (after {:?})", started.elapsed());
}
