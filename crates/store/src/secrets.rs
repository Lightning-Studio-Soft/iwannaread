//! API keys in the OS keyring.
//!
//! - Linux and the BSDs: the freedesktop Secret Service over the session bus
//!   (gnome-keyring, KWallet 6, KeePassXC, oo7-daemon), with an encrypted
//!   (DH + AES-128) transfer session.
//! - Windows: the Credential Manager. macOS: the login keychain.
//!
//! Keys are stored under service `iwannaread`, user `<provider id>`, so other
//! tools can see what they are (`secret-tool search service iwannaread`).
//! Secrets are never logged and never written to files; [`SecretStore`]'s
//! `Debug` shows only the backend.
//!
//! The keyring calls block on D-Bus. From async code, run them in
//! `spawn_blocking`: the zbus blocking API cannot run inside a tokio runtime
//! thread.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use keyring_core::{CredentialStore, Entry};

/// The keyring "service" every iwannaread secret is stored under.
pub const SERVICE: &str = "iwannaread";

/// What this system calls it, for the errors a person reads.
fn keyring() -> &'static str {
    iwr_core::words::mac_or("the Keychain", "the OS keyring")
}

#[derive(Debug, thiserror::Error)]
pub enum SecretError {
    /// No keyring service could be reached (no Secret Service on the bus,
    /// headless session, sandbox without the portal).
    #[error("{name} is not available: {0}", name = keyring())]
    Unavailable(String),
    /// The keyring exists but is locked or access was refused.
    #[error("{name} refused access (locked?): {0}", name = keyring())]
    Locked(String),
    #[error("invalid provider id {0:?}: use 1-64 characters from a-z, 0-9, '-', '.' and '_'")]
    InvalidProvider(String),
    #[error("the stored secret is not valid UTF-8")]
    NotUtf8,
    #[error("{what}: {0}", what = iwr_core::words::mac_or("Keychain error", "keyring error"))]
    Backend(String),
}

/// Where [`SecretStore::resolve`] found a key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeySource {
    /// An environment variable (it wins over the keyring).
    Environment(&'static str),
    Keyring,
}

/// The environment variable that overrides the keyring for a provider.
pub fn env_var_for(provider: &str) -> Option<&'static str> {
    match provider {
        "anthropic" => Some("ANTHROPIC_API_KEY"),
        "deepl" => Some("DEEPL_API_KEY"),
        "openai-compatible" => Some("OPENAI_API_KEY"),
        "openrouter" => Some("OPENROUTER_API_KEY"),
        _ => None,
    }
}

enum Backend {
    Keyring(Arc<CredentialStore>),
    Memory(Mutex<HashMap<String, String>>),
}

/// Get, set and delete one API key per provider.
pub struct SecretStore {
    backend: Backend,
}

impl std::fmt::Debug for SecretStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SecretStore")
            .field("backend", &self.backend_name())
            .finish_non_exhaustive()
    }
}

impl SecretStore {
    /// Connect to the platform keyring. On Linux this opens a session with
    /// the Secret Service on `$DBUS_SESSION_BUS_ADDRESS` and fails with
    /// [`SecretError::Unavailable`] if nothing provides it.
    pub fn platform() -> Result<Self, SecretError> {
        let store = platform_store()?;
        Ok(Self {
            backend: Backend::Keyring(store),
        })
    }

    /// Use a specific keyring-core credential store.
    pub fn with_store(store: Arc<CredentialStore>) -> Self {
        Self {
            backend: Backend::Keyring(store),
        }
    }

    /// Keys held in process memory only, for tests and for sessions without a
    /// keyring (the user re-enters the key each run).
    pub fn in_memory() -> Self {
        Self {
            backend: Backend::Memory(Mutex::new(HashMap::new())),
        }
    }

    pub fn backend_name(&self) -> String {
        match &self.backend {
            Backend::Keyring(s) => s.vendor(),
            Backend::Memory(_) => "in-memory".to_owned(),
        }
    }

    /// The key for `provider`, or `None` if none is stored.
    pub fn get(&self, provider: &str) -> Result<Option<String>, SecretError> {
        check_provider(provider)?;
        match &self.backend {
            Backend::Memory(m) => Ok(lock(m)?.get(provider).cloned()),
            Backend::Keyring(store) => match entry(store, provider)?.get_password() {
                Ok(s) => Ok(Some(s)),
                Err(keyring_core::Error::NoEntry) => Ok(None),
                Err(keyring_core::Error::BadEncoding(_)) => Err(SecretError::NotUtf8),
                Err(e) => Err(map_err(e)),
            },
        }
    }

    /// Store (or replace) the key for `provider`.
    pub fn set(&self, provider: &str, secret: &str) -> Result<(), SecretError> {
        check_provider(provider)?;
        match &self.backend {
            Backend::Memory(m) => {
                lock(m)?.insert(provider.to_owned(), secret.to_owned());
                Ok(())
            }
            Backend::Keyring(store) => entry(store, provider)?
                .set_password(secret)
                .map_err(map_err),
        }
    }

    /// Delete the key for `provider`. Returns whether one existed.
    pub fn delete(&self, provider: &str) -> Result<bool, SecretError> {
        check_provider(provider)?;
        match &self.backend {
            Backend::Memory(m) => Ok(lock(m)?.remove(provider).is_some()),
            Backend::Keyring(store) => match entry(store, provider)?.delete_credential() {
                Ok(()) => Ok(true),
                Err(keyring_core::Error::NoEntry) => Ok(false),
                Err(e) => Err(map_err(e)),
            },
        }
    }

    /// The key for `provider` from its environment variable
    /// ([`env_var_for`]) if set and non-empty, else from the keyring.
    pub fn resolve(&self, provider: &str) -> Result<Option<(String, KeySource)>, SecretError> {
        if let Some(var) = env_var_for(provider)
            && let Ok(v) = std::env::var(var)
            && !v.trim().is_empty()
        {
            return Ok(Some((v, KeySource::Environment(var))));
        }
        Ok(self.get(provider)?.map(|s| (s, KeySource::Keyring)))
    }
}

fn lock(
    m: &Mutex<HashMap<String, String>>,
) -> Result<std::sync::MutexGuard<'_, HashMap<String, String>>, SecretError> {
    m.lock()
        .map_err(|_| SecretError::Backend("in-memory store poisoned".to_owned()))
}

fn check_provider(provider: &str) -> Result<(), SecretError> {
    let ok = !provider.is_empty()
        && provider.len() <= 64
        && provider.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'.' | b'_')
        });
    if ok {
        Ok(())
    } else {
        Err(SecretError::InvalidProvider(provider.to_owned()))
    }
}

fn entry(store: &Arc<CredentialStore>, provider: &str) -> Result<Entry, SecretError> {
    let label = format!("iwannaread API key ({provider})");
    let mods = HashMap::from([("label", label.as_str())]);
    store
        .build(SERVICE, provider, label_modifier(&mods))
        .map_err(map_err)
}

/// The item label shown by Seahorse and KWallet. Only the Secret Service store
/// takes a `label`; the Windows store accepts only `target` and `persistence`,
/// the macOS one only `keychain`, and both refuse any other key ("Value of
/// 'label' is invalid: unknown key"), which made every key fail to save there
/// (found on Windows, 2026-12-01: `tests/keyring_windows.rs`).
#[cfg(all(
    unix,
    not(any(target_os = "macos", target_os = "ios", target_os = "android"))
))]
fn label_modifier<'a>(
    mods: &'a HashMap<&'a str, &'a str>,
) -> Option<&'a HashMap<&'a str, &'a str>> {
    Some(mods)
}

#[cfg(not(all(
    unix,
    not(any(target_os = "macos", target_os = "ios", target_os = "android"))
)))]
fn label_modifier<'a>(_: &'a HashMap<&'a str, &'a str>) -> Option<&'a HashMap<&'a str, &'a str>> {
    None
}

fn map_err(e: keyring_core::Error) -> SecretError {
    use keyring_core::Error as E;
    match e {
        E::NoStorageAccess(inner) => SecretError::Locked(inner.to_string()),
        E::NoDefaultStore => SecretError::Unavailable("no credential store".to_owned()),
        E::BadEncoding(_) => SecretError::NotUtf8,
        other => SecretError::Backend(other.to_string()),
    }
}

#[cfg(all(
    unix,
    not(any(target_os = "macos", target_os = "ios", target_os = "android"))
))]
fn platform_store() -> Result<Arc<CredentialStore>, SecretError> {
    let store: Arc<CredentialStore> = zbus_secret_service_keyring_store::Store::new()
        .map_err(|e| SecretError::Unavailable(e.to_string()))?;
    Ok(store)
}

#[cfg(target_os = "windows")]
fn platform_store() -> Result<Arc<CredentialStore>, SecretError> {
    let store: Arc<CredentialStore> = windows_native_keyring_store::Store::new()
        .map_err(|e| SecretError::Unavailable(e.to_string()))?;
    Ok(store)
}

#[cfg(target_os = "macos")]
fn platform_store() -> Result<Arc<CredentialStore>, SecretError> {
    let store: Arc<CredentialStore> = apple_native_keyring_store::keychain::Store::new()
        .map_err(|e| SecretError::Unavailable(e.to_string()))?;
    Ok(store)
}

#[cfg(not(any(
    target_os = "windows",
    target_os = "macos",
    all(
        unix,
        not(any(target_os = "macos", target_os = "ios", target_os = "android"))
    )
)))]
fn platform_store() -> Result<Arc<CredentialStore>, SecretError> {
    Err(SecretError::Unavailable(
        "no keyring backend for this platform".to_owned(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn in_memory_get_set_delete() {
        let s = SecretStore::in_memory();
        assert_eq!(s.get("anthropic").unwrap(), None);
        s.set("anthropic", "sk-test").unwrap();
        assert_eq!(s.get("anthropic").unwrap().as_deref(), Some("sk-test"));
        s.set("anthropic", "sk-two").unwrap();
        assert_eq!(s.get("anthropic").unwrap().as_deref(), Some("sk-two"));
        assert!(s.delete("anthropic").unwrap());
        assert!(!s.delete("anthropic").unwrap());
        assert_eq!(s.get("anthropic").unwrap(), None);
    }

    #[test]
    fn rejects_bad_provider_ids() {
        let s = SecretStore::in_memory();
        for bad in ["", "Anthropic", "a b", "a/b", &"x".repeat(65)] {
            assert!(
                matches!(s.get(bad), Err(SecretError::InvalidProvider(_))),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn debug_never_shows_secrets() {
        let s = SecretStore::in_memory();
        s.set("deepl", "very-secret-value").unwrap();
        assert!(!format!("{s:?}").contains("very-secret-value"));
    }

    #[test]
    fn every_settings_provider_is_a_valid_id() {
        for p in crate::settings::Provider::ALL {
            check_provider(p.id()).unwrap();
            assert!(env_var_for(p.id()).is_some());
        }
    }
}
