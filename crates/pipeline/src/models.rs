//! Where the OCR and tier 0 models are on disk.
//!
//! Two layouts are understood, in each candidate root:
//! - the installer's (`iwr-models`): `<root>/<model id>/<revision>/<file>`,
//!   for the ids in the built-in `models.toml`;
//! - the developer cache: `<root>/<owner>__<repo>/<revision>/<file>`
//!   (`.cache/models`, as documented in AGENTS.md).
//!
//! Roots, first match wins: the explicit directory, the models directory
//! (`iwr_models::default_models_dir`: `$IWR_MODELS_DIR` when set, which
//! replaces the platform directory, else the platform directory), and the
//! nearest `.cache/models` above the working directory or the executable.

use std::path::{Path, PathBuf};

use iwr_vision::engines::{PpOcrPaths, PpOcrVariant};

/// The models the pipeline runs.
#[derive(Debug, Clone)]
pub struct ModelPaths {
    pub ocr: PpOcrPaths,
    /// Where the OCR files were found, for logs.
    pub ocr_root: PathBuf,
    /// OPUS-MT ja→en (`Xenova/opus-mt-ja-en`), if present.
    pub opus_mt: Option<PathBuf>,
}

/// Candidate roots, in order, without duplicates.
pub fn candidate_roots(explicit: Option<&Path>) -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = Vec::new();
    let mut push = |p: PathBuf| {
        if !roots.contains(&p) {
            roots.push(p);
        }
    };
    if let Some(p) = explicit {
        push(p.to_path_buf());
    }
    if let Some(p) = iwr_models::default_models_dir() {
        push(p);
    }
    let mut starts: Vec<PathBuf> = Vec::new();
    if let Ok(cwd) = std::env::current_dir() {
        starts.push(cwd);
    }
    if let Ok(exe) = std::env::current_exe() {
        starts.push(exe);
    }
    for start in starts {
        if let Some(found) = start
            .ancestors()
            .map(|a| a.join(".cache/models"))
            .find(|p| p.is_dir())
        {
            push(found);
        }
    }
    roots
}

fn installed_ocr(root: &Path) -> Option<PpOcrPaths> {
    let manifest = iwr_models::Manifest::builtin().ok()?;
    let det = iwr_models::model_dir(root, manifest.get("ppocrv6-tiny-det")?);
    let rec = iwr_models::model_dir(root, manifest.get("ppocrv6-small-rec")?);
    let paths = PpOcrPaths::from_dirs(&det, &rec);
    files_exist(&paths).then_some(paths)
}

fn cached_ocr(root: &Path) -> Option<PpOcrPaths> {
    let paths = PpOcrPaths::from_cache(root, PpOcrVariant::General).ok()?;
    files_exist(&paths).then_some(paths)
}

fn files_exist(p: &PpOcrPaths) -> bool {
    p.detector.is_file() && p.recognizer.is_file() && p.dictionary.is_file()
}

/// OPUS-MT as `iwr-models` installs it (`<root>/opus-mt-ja-en/<rev>/`), or
/// in the developer cache layout.
fn opus_mt_in(root: &Path) -> Option<PathBuf> {
    let installed = iwr_models::Manifest::builtin().ok().and_then(|m| {
        m.get("opus-mt-ja-en")
            .map(|e| iwr_models::model_dir(root, e))
    });
    let cached = root.join("Xenova__opus-mt-ja-en");
    installed
        .into_iter()
        .chain([cached])
        .find(|dir| dir.join("source.spm").is_file() && dir.join("onnx").is_dir())
}

/// Find the models. Fails only when no OCR models are found anywhere.
pub fn resolve(explicit: Option<&Path>) -> Result<ModelPaths, String> {
    let roots = candidate_roots(explicit);
    let ocr = roots.iter().find_map(|r| {
        installed_ocr(r)
            .or_else(|| cached_ocr(r))
            .map(|p| (p, r.clone()))
    });
    let opus_mt = std::env::var_os("IWR_OPUS_MT_DIR")
        .map(PathBuf::from)
        .filter(|d| d.is_dir())
        .or_else(|| roots.iter().find_map(|r| opus_mt_in(r)));
    match ocr {
        Some((ocr, ocr_root)) => Ok(ModelPaths {
            ocr,
            ocr_root,
            opus_mt,
        }),
        None => Err(format!(
            "no OCR models (PP-OCRv6 tiny det + small rec) in any of: {}",
            roots
                .iter()
                .map(|r| r.display().to_string())
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::opus_mt_in;

    /// OPUS-MT where `iwannaread download-models` puts it, and in the
    /// developer cache layout.
    #[test]
    fn opus_mt_is_found_where_the_downloader_installs_it() {
        let root = std::env::temp_dir().join(format!("iwr-opus-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(opus_mt_in(&root), None);
        let entry = iwr_models::Manifest::builtin().unwrap();
        let dir = iwr_models::model_dir(&root, entry.get("opus-mt-ja-en").unwrap());
        std::fs::create_dir_all(dir.join("onnx")).unwrap();
        std::fs::write(dir.join("source.spm"), b"").unwrap();
        assert_eq!(opus_mt_in(&root), Some(dir));
        std::fs::remove_dir_all(&root).ok();
    }
}
