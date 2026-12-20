//! The CJK font the Windows packages carry, handed to the app the way
//! `packaging/linux/iwannaread` does on Linux: the app draws with the files
//! `IWR_FONT_REGULAR` and `IWR_FONT_BOLD` name, and with the system's fonts
//! when they are unset.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

const FONTS: [(&str, &str); 2] = [
    ("IWR_FONT_REGULAR", "NotoSansCJK-Regular.ttc"),
    ("IWR_FONT_BOLD", "NotoSansCJK-Bold.ttc"),
];

/// The variables to set for an app in `dir`: each font that is in
/// `<dir>\fonts`, unless the user already set its variable (`set`).
pub fn env_for(dir: &Path, set: impl Fn(&str) -> Option<OsString>) -> Vec<(&'static str, PathBuf)> {
    FONTS
        .iter()
        .filter(|(var, _)| set(var).is_none_or(|v| v.is_empty()))
        .map(|(var, file)| (*var, dir.join("fonts").join(file)))
        .filter(|(_, path)| path.is_file())
        .collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn fonts_beside_the_app_are_named_and_the_users_own_choice_wins() {
        let dir = std::env::temp_dir().join(format!("iwr-cli-fonts-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("fonts")).unwrap();
        assert!(env_for(&dir, |_| None).is_empty(), "no font files yet");
        let regular = dir.join("fonts").join("NotoSansCJK-Regular.ttc");
        let bold = dir.join("fonts").join("NotoSansCJK-Bold.ttc");
        std::fs::write(&regular, b"x").unwrap();
        std::fs::write(&bold, b"x").unwrap();
        let all = env_for(&dir, |_| None);
        let mine = env_for(&dir, |v| (v == "IWR_FONT_BOLD").then(|| "mine.ttc".into()));
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(
            all,
            [
                ("IWR_FONT_REGULAR", regular.clone()),
                ("IWR_FONT_BOLD", bold)
            ]
        );
        assert_eq!(mine, [("IWR_FONT_REGULAR", regular)]);
    }
}
