//! User themes: `themes/*.toml` next to `config.toml`. Each starts from a
//! built-in theme and overrides colours by name (format in `docs/themes.md`).
//! A bad file is skipped with a warning; it never stops the app.

use std::collections::BTreeMap;
use std::path::Path;

use iwr_ui::Theme;
use iwr_ui::theme::{DEFAULT_THEME, builtin, find};
use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ThemeFile {
    name: Option<String>,
    /// The built-in theme to start from (default: midnight).
    base: Option<String>,
    mark: Option<String>,
    dark: Option<bool>,
    /// none, petals, stars, waves or sparks.
    ornament: Option<String>,
    #[serde(default)]
    colors: BTreeMap<String, String>,
}

/// Parse one theme file's text; `id` is its file name without `.toml`.
pub fn parse(id: &str, text: &str, builtins: &[Theme]) -> Result<Theme, String> {
    let f: ThemeFile = toml::from_str(text).map_err(|e| e.to_string())?;
    let base_id = f.base.as_deref().unwrap_or(DEFAULT_THEME);
    let base = builtins
        .iter()
        .find(|t| t.id == base_id)
        .ok_or_else(|| format!("unknown base theme {base_id:?}"))?;
    Theme::customised(
        base,
        id,
        f.name.as_deref(),
        f.mark.as_deref(),
        f.dark,
        f.ornament.as_deref(),
        &f.colors,
    )
}

/// The built-in themes, then every valid theme in `dir` (sorted by file
/// name). A user theme never replaces a built-in one of the same id.
pub fn load(dir: Option<&Path>) -> (Vec<Theme>, Vec<String>) {
    let mut themes = builtin();
    let mut warnings = Vec::new();
    let Some(dir) = dir else {
        return (themes, warnings);
    };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return (themes, warnings);
    };
    let mut paths: Vec<_> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "toml"))
        .collect();
    paths.sort();
    let builtins = builtin();
    for path in paths {
        let Some(id) = path.file_stem().and_then(|s| s.to_str()).map(str::to_owned) else {
            continue;
        };
        if find(&builtins, &id).is_some_and(|t| t.id == id) {
            warnings.push(format!(
                "{}: {id:?} is a built-in theme; rename the file",
                path.display()
            ));
            continue;
        }
        match std::fs::read_to_string(&path)
            .map_err(|e| e.to_string())
            .and_then(|text| parse(&id, &text, &builtins))
        {
            Ok(t) => themes.push(t),
            Err(e) => warnings.push(format!("{}: {e}", path.display())),
        }
    }
    (themes, warnings)
}

#[cfg(test)]
mod tests {
    use super::*;
    use iwr_ui::theme::to_hex;

    #[test]
    fn a_file_overrides_its_base() {
        let t = parse(
            "neko",
            "name = \"Neko\"\nbase = \"sakura\"\nmark = \"猫\"\n[colors]\naccent = \"#d0306a\"\n",
            &builtin(),
        )
        .unwrap();
        assert_eq!(
            (t.id.as_str(), t.name.as_str(), t.mark.as_str()),
            ("neko", "Neko", "猫")
        );
        assert_eq!(to_hex(t.colors.accent), "#d0306a");
        let sakura = find(&builtin(), "sakura").unwrap().clone();
        assert_eq!(t.colors.surface, sakura.colors.surface);
        assert!(!t.dark);
    }

    #[test]
    fn bad_files_say_why() {
        let b = builtin();
        assert!(
            parse("x", "base = \"nope\"", &b)
                .unwrap_err()
                .contains("nope")
        );
        assert!(
            parse("x", "[colors]\naccnt = \"#fff\"", &b)
                .unwrap_err()
                .contains("accnt")
        );
        assert!(
            parse("x", "[colors]\naccent = \"pink\"", &b)
                .unwrap_err()
                .contains("accent")
        );
        assert!(parse("x", "colour = 1", &b).is_err());
        assert!(parse("x", "not toml [", &b).is_err());
    }

    #[test]
    fn load_skips_bad_files_and_keeps_builtins_first() {
        let dir = std::env::temp_dir().join(format!("iwr-themes-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("b-good.toml"), "base = \"umi\"\n").unwrap();
        std::fs::write(dir.join("a-bad.toml"), "[colors]\nnope = \"#000\"\n").unwrap();
        std::fs::write(dir.join("sakura.toml"), "name = \"Mine\"\n").unwrap();
        std::fs::write(dir.join("notes.txt"), "ignored").unwrap();
        let (themes, warnings) = load(Some(&dir));
        std::fs::remove_dir_all(&dir).unwrap();
        let n = builtin().len();
        assert_eq!(themes.len(), n + 1);
        assert_eq!(themes[n].id, "b-good");
        assert_eq!(find(&themes, "sakura").unwrap().name, "Sakura");
        assert_eq!(warnings.len(), 2, "{warnings:?}");
        assert_eq!(load(None).0.len(), n);
    }
}
