//! The one-time move of a renamed Flatpak's files (docs/decisions/0005).
//!
//! The Flatpak's app id changed from `io.github.ericky14.iwannaread` to
//! `com.lightningstudiosoft.iwannaread`, and Flatpak keeps an app's files in
//! `~/.var/app/<app id>/`. Flatpak moves that directory itself only when the
//! user updates through the old app's end-of-life rebase (a Flathub update:
//! `common/flatpak-run.c`, the `previous-ids` of the new deployment). A
//! bundle installed by hand has no such link, so the first start under the new
//! id does it:
//!
//! - **What moves:** `config/iwannaread` (settings, profiles, glossaries) and
//!   `data/iwannaread` (translation memory, downloaded models) of the old id
//!   to the same place under the new id, each only when the new one is absent
//!   or empty. The keyring needs nothing: its items are stored under the
//!   service `iwannaread` on the host's Secret Service, which has no app id.
//!   Native packages keep `~/.config/iwannaread` and are never touched.
//! - **How:** the sandbox cannot see another app's directory, so a short
//!   `sh` script runs on the host through `flatpak-spawn --host` (the same
//!   permission the USB power fix uses). `mv` renames inside one file system,
//!   so a multi-gigabyte model folder moves at once and nothing downloads
//!   again.
//! - **Once:** a marker file in the new app's `data/` is written after the host answered, whether it moved
//!   anything or not. If the host could not be asked, the next start tries again.
//!
//! `IWR_ID_MOVE_HOST=CMD` replaces `flatpak-spawn --host` in tests.

use std::path::Path;
use std::process::Command;

/// The app id before docs/decisions/0005.
pub const OLD_APP_ID: &str = "io.github.ericky14.iwannaread";

/// The marker in the new app's `$XDG_DATA_HOME`, not in `iwannaread/` (which
/// the move may replace).
const MARKER: &str = ".moved-from-old-app-id";

/// What one run did.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Not the renamed Flatpak, or already done.
    NotNeeded,
    /// The host answered; its words (what moved, what stayed).
    Done(String),
    /// The host could not be asked; the next start tries again.
    Failed(String),
}

/// The script the host runs. `new_id` and the old id come from constants, not
/// from a user, but are still passed as arguments (`$1`, `$2`), never pasted
/// into the text.
pub fn script() -> &'static str {
    r#"set -eu
old="$HOME/.var/app/$1"
new="$HOME/.var/app/$2"
# No old directory, or Flatpak's own move left a symlink in its place.
if [ ! -d "$old" ] || [ -L "$old" ]; then echo "nothing to move"; exit 0; fi
for sub in config data; do
  src="$old/$sub/iwannaread"
  dst="$new/$sub/iwannaread"
  [ -d "$src" ] || continue
  if [ -d "$dst" ] && [ -n "$(ls -A "$dst")" ]; then echo "kept $sub: the new app already has files"; continue; fi
  mkdir -p "$new/$sub"
  rmdir "$dst" 2>/dev/null || true
  mv "$src" "$dst"
  echo "moved $sub"
done
"#
}

/// Move the old id's files if this is the renamed Flatpak's first start.
/// `host` is the command prefix that runs a program on the host.
pub fn run_with(
    app_id: &str,
    flatpak_id: Option<&str>,
    data_home: &Path,
    host: &[String],
) -> Outcome {
    if flatpak_id != Some(app_id) || !Path::new("/.flatpak-info").exists() {
        return Outcome::NotNeeded;
    }
    ask_host(app_id, data_home, host)
}

fn ask_host(app_id: &str, data_home: &Path, host: &[String]) -> Outcome {
    let marker = data_home.join(MARKER);
    if marker.exists() {
        return Outcome::NotNeeded;
    }
    let Some((program, rest)) = host.split_first() else {
        return Outcome::Failed("no way to reach the host".into());
    };
    let out = Command::new(program)
        .args(rest)
        .args(["sh", "-c", script(), "sh", OLD_APP_ID, app_id])
        .output();
    let out = match out {
        Ok(o) => o,
        Err(e) => return Outcome::Failed(format!("cannot start {program}: {e}")),
    };
    let said = String::from_utf8_lossy(&out.stdout)
        .trim()
        .replace('\n', "; ");
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Outcome::Failed(format!(
            "the host's move failed ({}): {}",
            out.status,
            err.lines().last().unwrap_or_default()
        ));
    }
    let _ = std::fs::create_dir_all(data_home);
    let _ = std::fs::write(&marker, format!("{said}\n"));
    Outcome::Done(said)
}

/// The host command: `IWR_ID_MOVE_HOST`, else `flatpak-spawn --host`.
fn host_command() -> Vec<String> {
    match std::env::var("IWR_ID_MOVE_HOST") {
        Ok(c) if !c.trim().is_empty() => c.split_whitespace().map(str::to_owned).collect(),
        _ => vec!["flatpak-spawn".into(), "--host".into()],
    }
}

/// Called early in `run` and `overlay`: moves the old id's files once and logs
/// what happened.
pub fn move_once() {
    let Some(data_home) =
        iwr_store::paths::data_dir().and_then(|d| d.parent().map(Path::to_path_buf))
    else {
        return;
    };
    let flatpak_id = std::env::var("FLATPAK_ID").ok();
    match run_with(
        crate::shell::APP_ID,
        flatpak_id.as_deref(),
        &data_home,
        &host_command(),
    ) {
        Outcome::NotNeeded => {}
        Outcome::Done(said) => tracing::info!(%said, "files of the old app id"),
        Outcome::Failed(why) => tracing::warn!(%why, "files of the old app id not moved"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn old_dir(home: &Path) -> PathBuf {
        home.join(".var/app").join(OLD_APP_ID)
    }

    fn sh_host() -> Vec<String> {
        // Runs the script locally: the test's own "host".
        vec!["env".into()]
    }

    fn run_script(home: &Path) -> (bool, String) {
        let out = Command::new("sh")
            .args([
                "-c",
                script(),
                "sh",
                OLD_APP_ID,
                "com.lightningstudiosoft.iwannaread",
            ])
            .env("HOME", home)
            .output()
            .expect("sh");
        (
            out.status.success(),
            String::from_utf8_lossy(&out.stdout).trim().to_owned(),
        )
    }

    fn put(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    #[test]
    fn moves_config_and_data_once_and_keeps_the_rest() {
        let home = tempfile::tempdir().unwrap();
        let old = old_dir(home.path());
        let new = home
            .path()
            .join(".var/app/com.lightningstudiosoft.iwannaread");
        put(&old.join("config/iwannaread/config.toml"), "a = 1");
        put(&old.join("config/iwannaread/glossaries/g.toml"), "g");
        put(&old.join("data/iwannaread/models/m.onnx"), "model");
        put(&old.join("cache/other"), "cache");
        // Flatpak creates the new app's directories before the first start.
        std::fs::create_dir_all(new.join("config")).unwrap();
        std::fs::create_dir_all(new.join("data/iwannaread")).unwrap();
        let (ok, said) = run_script(home.path());
        assert!(ok, "{said}");
        assert_eq!(said, "moved config\nmoved data");
        let read = |p: &str| std::fs::read_to_string(new.join(p)).unwrap();
        assert_eq!(read("config/iwannaread/config.toml"), "a = 1");
        assert_eq!(read("config/iwannaread/glossaries/g.toml"), "g");
        assert_eq!(read("data/iwannaread/models/m.onnx"), "model");
        assert!(!old.join("config/iwannaread").exists());
        assert!(
            old.join("cache/other").exists(),
            "only the two folders move"
        );
    }

    #[test]
    fn never_overwrites_files_the_new_app_already_has() {
        let home = tempfile::tempdir().unwrap();
        let old = old_dir(home.path());
        let new = home
            .path()
            .join(".var/app/com.lightningstudiosoft.iwannaread");
        put(&old.join("config/iwannaread/config.toml"), "old");
        put(&new.join("config/iwannaread/config.toml"), "new");
        let (ok, said) = run_script(home.path());
        assert!(ok, "{said}");
        assert!(said.starts_with("kept config"), "{said}");
        assert_eq!(
            std::fs::read_to_string(new.join("config/iwannaread/config.toml")).unwrap(),
            "new"
        );
        assert!(old.join("config/iwannaread/config.toml").exists());
    }

    #[test]
    fn nothing_to_move_without_the_old_directory_or_behind_flatpaks_symlink() {
        let home = tempfile::tempdir().unwrap();
        let (ok, said) = run_script(home.path());
        assert!(ok);
        assert_eq!(said, "nothing to move");
        // Flatpak's own migration renamed the old directory and left a link.
        let new = home
            .path()
            .join(".var/app/com.lightningstudiosoft.iwannaread");
        put(&new.join("data/iwannaread/tm.sqlite3"), "tm");
        std::os::unix::fs::symlink(&new, old_dir(home.path())).unwrap();
        let (ok, said) = run_script(home.path());
        assert!(ok);
        assert_eq!(said, "nothing to move");
        assert!(new.join("data/iwannaread/tm.sqlite3").exists());
    }

    #[test]
    fn only_the_renamed_flatpak_asks_the_host() {
        let data = tempfile::tempdir().unwrap();
        // Not a Flatpak (no FLATPAK_ID): nothing, and no marker.
        assert_eq!(
            run_with(
                "com.lightningstudiosoft.iwannaread",
                None,
                data.path(),
                &sh_host()
            ),
            Outcome::NotNeeded
        );
        // Another app's id.
        assert_eq!(
            run_with(
                "com.lightningstudiosoft.iwannaread",
                Some("org.x.Y"),
                data.path(),
                &sh_host()
            ),
            Outcome::NotNeeded
        );
        assert!(!data.path().join(MARKER).exists());
    }

    #[test]
    fn a_marker_stops_a_second_ask_and_a_failed_host_leaves_none() {
        let data = tempfile::tempdir().unwrap();
        let bad = vec!["/nonexistent/host-runner".to_owned()];
        assert!(matches!(
            ask_host("com.lightningstudiosoft.iwannaread", data.path(), &bad),
            Outcome::Failed(_)
        ));
        assert!(
            !data.path().join(MARKER).exists(),
            "retry on the next start"
        );
        std::fs::write(data.path().join(MARKER), "done").unwrap();
        assert_eq!(
            ask_host("com.lightningstudiosoft.iwannaread", data.path(), &bad),
            Outcome::NotNeeded
        );
    }

    #[test]
    fn a_host_that_answers_leaves_the_marker() {
        let home = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        // `env HOME=… sh -c script`: the host's HOME is the scratch one.
        let host = vec!["env".to_owned(), format!("HOME={}", home.path().display())];
        let out = ask_host("com.lightningstudiosoft.iwannaread", data.path(), &host);
        assert_eq!(out, Outcome::Done("nothing to move".into()));
        assert!(data.path().join(MARKER).exists());
    }
}
