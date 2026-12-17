//! The Windows Credential Manager behind `SecretStore::platform()`: a key is
//! saved, read back and deleted under a throwaway provider name, through the
//! same `entry()` the app uses.
//!
//! It writes to the real Credential Manager of the user running it (and
//! removes the entry again), so it is `#[ignore]`d. Run it with `--ignored` in
//! the user's desktop session: an SSH login with a key has no credential vault
//! (`ERROR_NO_SUCH_LOGON_SESSION`). agent-notes/testing.md "Keyring tests".
//! Before the fix in `secrets.rs` it failed on any session with "Value of
//! 'label' is invalid: unknown key".
#![cfg(windows)]
#![allow(clippy::unwrap_used, clippy::expect_used)]

use iwr_store::SecretStore;

#[test]
#[ignore = "writes (and removes) a credential in the real Windows Credential Manager"]
fn a_key_round_trips_through_the_credential_manager() {
    let store = SecretStore::platform().expect("the Windows credential store");
    let provider = format!("iwr-test-{}", std::process::id());
    let secret = "sk-test-not-a-real-key-ключ-鍵";
    store.set(&provider, secret).expect("set");
    let got = store.get(&provider);
    // Remove it before asserting anything, so a failure leaves nothing behind.
    let deleted = store.delete(&provider);
    assert_eq!(got.unwrap().as_deref(), Some(secret));
    assert!(deleted.unwrap(), "deleted");
    assert_eq!(store.get(&provider).unwrap(), None);
    println!("backend: {}", store.backend_name());
}
