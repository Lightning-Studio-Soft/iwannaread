//! The licence gate: nothing non-commercial ships or downloads by default.
//!
//! Rules, for every model a default download would fetch (the
//! `default_download` models and everything they `require`):
//!
//! - `commercial_use` must be true;
//! - the licence must not be non-commercial (any `-NC` SPDX id);
//! - every id in the licence expression must be on [`PERMISSIVE`]. A copyleft
//!   licence such as meikiocr's LGPL-3.0 needs a decision first, so it fails
//!   here until the manifest is changed on purpose.
//!
//! For every model: a non-commercial licence with `commercial_use = true` is a
//! contradiction and fails. Optional NC or copyleft models produce warnings.

use std::collections::HashSet;

use crate::manifest::{Manifest, ModelEntry};

/// Licences a model may carry and still download by default.
pub const PERMISSIVE: &[&str] = &[
    "Apache-2.0",
    "MIT",
    "BSD-2-Clause",
    "BSD-3-Clause",
    "ISC",
    "CC0-1.0",
    "CC-BY-4.0",
    "Unlicense",
    "Zlib",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LicenceReport {
    /// `(model id, problem)`; any entry fails the check.
    pub violations: Vec<(String, String)>,
    /// `(model id, note)` for optional models worth a second look.
    pub warnings: Vec<(String, String)>,
    /// Ids a default download would fetch.
    pub default_set: Vec<String>,
}

impl LicenceReport {
    pub fn passed(&self) -> bool {
        self.violations.is_empty()
    }
}

/// The SPDX ids in an expression, without operators or parentheses.
pub fn licence_ids(expr: &str) -> Vec<&str> {
    expr.split(|c: char| c.is_whitespace() || c == '(' || c == ')')
        .filter(|t| !t.is_empty() && !matches!(*t, "AND" | "OR" | "WITH" | "and" | "or" | "with"))
        .collect()
}

/// True for non-commercial licences: `CC-BY-NC-4.0`, `cc-by-nc-sa-4.0`,
/// `LicenseRef-...-NonCommercial`, and similar.
pub fn is_non_commercial(expr: &str) -> bool {
    licence_ids(expr).iter().any(|id| {
        let u = id.to_ascii_uppercase();
        u.contains("-NC-")
            || u.ends_with("-NC")
            || u.contains("NONCOMMERCIAL")
            || u.contains("NON-COMMERCIAL")
    })
}

/// True if every id in the expression is on [`PERMISSIVE`] (case-insensitive).
pub fn is_permissive(expr: &str) -> bool {
    let ids = licence_ids(expr);
    !ids.is_empty()
        && ids
            .iter()
            .all(|id| PERMISSIVE.iter().any(|p| p.eq_ignore_ascii_case(id)))
}

fn is_copyleft(expr: &str) -> bool {
    licence_ids(expr).iter().any(|id| {
        let u = id.to_ascii_uppercase();
        u.starts_with("GPL") || u.starts_with("LGPL") || u.starts_with("AGPL") || u.contains("-SA-")
    })
}

pub fn check_licences(manifest: &Manifest) -> LicenceReport {
    let defaults: Vec<&str> = manifest
        .models
        .iter()
        .filter(|m| m.default_download)
        .map(|m| m.id.as_str())
        .collect();
    let default_set: Vec<&ModelEntry> = manifest.resolve(&defaults).unwrap_or_default();
    let in_default: HashSet<&str> = default_set.iter().map(|m| m.id.as_str()).collect();

    let mut violations = Vec::new();
    let mut warnings = Vec::new();
    for m in &manifest.models {
        let id = m.id.clone();
        let nc = is_non_commercial(&m.license);
        if nc && m.commercial_use {
            violations.push((
                id.clone(),
                format!(
                    "licence {} is non-commercial but commercial_use = true",
                    m.license
                ),
            ));
        }
        if in_default.contains(m.id.as_str()) {
            let why = if m.default_download {
                "default_download".to_owned()
            } else {
                "required by a default model".to_owned()
            };
            if !m.commercial_use {
                violations.push((id.clone(), format!("{why}, but commercial_use = false")));
            }
            if nc {
                violations.push((
                    id.clone(),
                    format!("{why}, but licence {} is non-commercial", m.license),
                ));
            }
            if !nc && !is_permissive(&m.license) {
                violations.push((
                    id.clone(),
                    format!(
                        "{why}, but licence {} is not on the permissive list ({}); \
                         decide explicitly before it downloads by default",
                        m.license,
                        PERMISSIVE.join(", ")
                    ),
                ));
            }
        } else if nc || !m.commercial_use {
            warnings.push((
                id,
                format!(
                    "{}: optional, non-commercial; user-initiated download only",
                    m.license
                ),
            ));
        } else if is_copyleft(&m.license) {
            warnings.push((
                id,
                format!(
                    "{}: optional, copyleft; bundling or a default download needs a decision",
                    m.license
                ),
            ));
        }
    }
    LicenceReport {
        violations,
        warnings,
        default_set: default_set.iter().map(|m| m.id.clone()).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spdx_classification() {
        for nc in [
            "CC-BY-NC-4.0",
            "cc-by-nc-sa-4.0",
            "CC-BY-NC-ND-4.0",
            "MIT OR CC-BY-NC-4.0",
            "LicenseRef-Foo-NonCommercial",
        ] {
            assert!(is_non_commercial(nc), "{nc}");
        }
        for ok in [
            "Apache-2.0",
            "MIT",
            "LGPL-3.0-only",
            "CC-BY-4.0",
            "BSD-3-Clause",
        ] {
            assert!(!is_non_commercial(ok), "{ok}");
        }
        assert!(is_permissive("Apache-2.0"));
        assert!(is_permissive("(MIT OR Apache-2.0)"));
        assert!(is_permissive("apache-2.0"));
        assert!(!is_permissive("LGPL-3.0-only"));
        assert!(!is_permissive("MIT AND GPL-3.0-only"));
        assert!(!is_permissive(""));
        assert!(!is_permissive("NOASSERTION"));
    }

    #[test]
    fn builtin_manifest_passes_with_lgpl_warnings() {
        let m = Manifest::builtin().unwrap();
        let r = check_licences(&m);
        assert!(r.passed(), "{:?}", r.violations);
        assert_eq!(
            r.default_set,
            [
                "ppocrv6-tiny-det",
                "ppocrv6-small-rec",
                "korean-ppocrv5-mobile-rec",
                "opus-mt-ja-en"
            ]
        );
        let warned: Vec<_> = r.warnings.iter().map(|w| w.0.as_str()).collect();
        assert_eq!(warned, ["meikiocr-det", "meikiocr-rec"]);
    }

    #[test]
    fn dependencies_of_default_models_are_gated_too() {
        let mut m = Manifest::builtin().unwrap();
        // Make manga-ocr default: its tokenizer comes along and is checked.
        for e in &mut m.models {
            if e.id == "manga-ocr-base-onnx" {
                e.default_download = true;
            }
            if e.id == "manga-ocr-base-tokenizer" {
                e.license = "CC-BY-NC-4.0".into();
                e.commercial_use = false;
            }
        }
        let r = check_licences(&m);
        assert!(!r.passed());
        assert!(
            r.violations
                .iter()
                .all(|v| v.0 == "manga-ocr-base-tokenizer"),
            "{:?}",
            r.violations
        );
        assert!(
            r.violations
                .iter()
                .any(|v| v.1.contains("required by a default model"))
        );
    }

    #[test]
    fn contradictory_flags_fail_even_for_optional_models() {
        let mut m = Manifest::builtin().unwrap();
        for e in &mut m.models {
            if e.id == "sugoi-14b-ultra-q4km" {
                e.license = "CC-BY-NC-SA-4.0".into();
            }
        }
        let r = check_licences(&m);
        assert_eq!(r.violations.len(), 1);
        assert!(r.violations[0].1.contains("commercial_use = true"));
    }
}
