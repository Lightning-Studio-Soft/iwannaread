//! Model files already on this PC: the app's own models folder, the Hugging
//! Face cache, LM Studio's folders.

use std::path::{Path, PathBuf};

/// A `.gguf` found on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub path: PathBuf,
    pub bytes: u64,
    /// Where it came from, in the user's words.
    pub source: &'static str,
}

impl Found {
    /// The name to show: the file name without `.gguf`.
    pub fn name(&self) -> String {
        self.path
            .file_stem()
            .map_or_else(String::new, |s| s.to_string_lossy().into_owned())
    }
}

/// The places to look, from the environment and the home directory.
pub fn usual_places(
    home: Option<&Path>,
    hf_home: Option<&Path>,
    models_dir: Option<&Path>,
) -> Vec<(PathBuf, &'static str)> {
    let mut v = Vec::new();
    if let Some(m) = models_dir {
        v.push((m.to_path_buf(), "iwannaread's models"));
    }
    if let Some(h) = hf_home {
        v.push((h.join("hub"), "the Hugging Face cache"));
    } else if let Some(h) = home {
        v.push((h.join(".cache/huggingface/hub"), "the Hugging Face cache"));
    }
    if let Some(h) = home {
        v.push((h.join(".lmstudio/models"), "LM Studio"));
        v.push((h.join(".cache/lm-studio/models"), "LM Studio"));
    }
    v
}

/// `.gguf` files under `dir`, at most `depth` folders deep (the Hugging Face
/// cache nests `models--x--y/snapshots/<rev>/file`, LM Studio `user/repo/file`),
/// following symlinks (the cache's snapshots are links into `blobs`). Parts of a
/// split model (`-00002-of-00003`) and vision projectors (`mmproj`) are left out.
pub fn scan(dir: &Path, depth: u32, source: &'static str, out: &mut Vec<Found>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        let Ok(meta) = std::fs::metadata(&p) else {
            continue;
        };
        if meta.is_dir() {
            if depth > 0 {
                scan(&p, depth - 1, source, out);
            }
        } else if meta.is_file() {
            let name = p
                .file_name()
                .map(|n| n.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_default();
            let part = name.contains("-of-") && !name.contains("00001-of-");
            if name.ends_with(".gguf") && !name.contains("mmproj") && !part {
                out.push(Found {
                    path: p,
                    bytes: meta.len(),
                    source,
                });
            }
        }
    }
}

/// Everything found in the usual places, smallest first, each file once.
pub fn list(places: &[(PathBuf, &'static str)]) -> Vec<Found> {
    let mut out = Vec::new();
    for (dir, source) in places {
        scan(dir, 6, source, &mut out);
    }
    let mut seen = Vec::new();
    out.retain(|f| {
        let key = std::fs::canonicalize(&f.path).unwrap_or_else(|_| f.path.clone());
        let fresh = !seen.contains(&key);
        seen.push(key);
        fresh
    });
    out.sort_by_key(|f| f.bytes);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_places_and_the_scan() {
        let t = tempfile::tempdir().unwrap();
        let home = t.path();
        let snap = home.join(".cache/huggingface/hub/models--a--b/snapshots/abc");
        std::fs::create_dir_all(&snap).unwrap();
        let blobs = home.join(".cache/huggingface/hub/models--a--b/blobs");
        std::fs::create_dir_all(&blobs).unwrap();
        std::fs::write(blobs.join("sha"), b"GGUFxxxxxxxx").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(blobs.join("sha"), snap.join("m-Q4_K_M.gguf")).unwrap();
        std::fs::write(snap.join("mmproj-F16.gguf"), b"GGUF").unwrap();
        std::fs::write(snap.join("big-00002-of-00003.gguf"), b"GGUF").unwrap();
        std::fs::write(snap.join("readme.md"), b"x").unwrap();
        let lm = home.join(".lmstudio/models/u/r");
        std::fs::create_dir_all(&lm).unwrap();
        std::fs::write(lm.join("small.gguf"), b"GG").unwrap();
        let places = usual_places(Some(home), None, Some(&home.join("none")));
        let found = list(&places);
        let names: Vec<_> = found.iter().map(Found::name).collect();
        #[cfg(unix)]
        assert_eq!(names, ["small", "m-Q4_K_M"]);
        #[cfg(not(unix))]
        assert_eq!(names, ["small"]);
        assert_eq!(found[0].source, "LM Studio");
    }
}
