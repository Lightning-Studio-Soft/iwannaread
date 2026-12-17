//! The models Local AI knows by name (`data/models.toml`): plain names and
//! sizes for the main path, and the pinned files part 2 downloads.

use serde::Deserialize;

/// One model: a plain name, and where its file comes from.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Known {
    pub id: String,
    /// What the user reads.
    pub name: String,
    #[serde(default)]
    pub note: String,
    /// The file's name (the thing found on disk).
    pub file: String,
    #[serde(default)]
    pub repo: String,
    #[serde(default)]
    pub rev: String,
    #[serde(default)]
    pub size_bytes: u64,
    #[serde(default)]
    pub sha256: String,
    #[serde(default)]
    pub licence: String,
    /// GPU memory (MiB) it is recommended for.
    #[serde(default)]
    pub min_gpu_mib: u64,
    /// Fine on a PC with no usable graphics card: it then runs on the
    /// processor, and no other model is allowed there (ADR 0004).
    #[serde(default)]
    pub cpu_ok: bool,
    /// The official Ollama library tag of this model, if there is one.
    #[serde(default)]
    pub ollama_tag: Option<String>,
    /// Offered and picked for the user (false: only named when its file is found).
    #[serde(default = "yes")]
    pub recommend: bool,
    /// Whether repo, rev, size and sha256 are set: only then can it be downloaded.
    #[serde(default)]
    pub pinned: bool,
}

fn yes() -> bool {
    true
}

#[derive(Deserialize)]
struct File {
    #[serde(default)]
    model: Vec<Known>,
}

const DATA: &str = include_str!("../data/models.toml");

/// The list (an unreadable file is a bug: the unit test parses it).
pub fn list() -> Vec<Known> {
    toml::from_str::<File>(DATA)
        .map(|f| f.model)
        .unwrap_or_default()
}

/// The entry whose file is `file_name` (case-insensitive).
pub fn by_file(file_name: &str) -> Option<Known> {
    list()
        .into_iter()
        .find(|k| k.file.eq_ignore_ascii_case(file_name))
}

impl Known {
    /// Memory (MiB) this model needs on the graphics card.
    pub fn needed_mib(&self) -> u64 {
        crate::devices::needed_mib(self.size_bytes)
    }

    /// The pinned repo and its one file, so the Hugging Face downloader can
    /// fetch it. `None` for a placeholder that is not pinned.
    pub fn to_repo(&self) -> Option<(crate::hf::Repo, usize)> {
        if !self.pinned {
            return None;
        }
        let file = crate::hf::RepoFile {
            path: self.file.clone(),
            size: self.size_bytes,
            sha256: self.sha256.clone(),
        };
        let choice = crate::hf::Choice {
            label: crate::hf::quant_label(&self.file),
            bytes: self.size_bytes,
            files: vec![file],
        };
        let repo = crate::hf::Repo {
            id: self.repo.clone(),
            rev: self.rev.clone(),
            gated: false,
            licence: self.licence.clone(),
            choices: vec![choice],
        };
        Some((repo, 0))
    }
}

/// The models offered to the user, smallest first.
pub fn recommended() -> Vec<Known> {
    list()
        .into_iter()
        .filter(|k| k.recommend && k.pinned)
        .collect()
}

/// The recommended models that are fine with no usable graphics card (they
/// run on the processor), smallest first.
pub fn cpu_models() -> Vec<Known> {
    recommended().into_iter().filter(|k| k.cpu_ok).collect()
}

impl Known {
    /// The name without its parenthesis: "Hy-MT3 1.8B (small and fast)" is
    /// "Hy-MT3 1.8B", for a sentence.
    pub fn short_name(&self) -> &str {
        self.name.split(" (").next().unwrap_or(&self.name).trim()
    }
}

/// The one model to suggest on this PC: the best of the recommended list that
/// fits the free memory of the best graphics card (the app's own rule,
/// `devices::needed_mib`), "best" being the one made for the most memory.
/// With no usable graphics card, the best model marked `cpu_ok`. `None` only
/// when the list has nothing pinned.
pub fn recommend(devices: &[crate::devices::GpuDevice]) -> Option<Known> {
    pick(&recommended(), devices)
}

fn pick(models: &[Known], devices: &[crate::devices::GpuDevice]) -> Option<Known> {
    let Some(gpu) = crate::devices::best(devices) else {
        return models
            .iter()
            .filter(|k| k.cpu_ok)
            .max_by_key(|k| (k.min_gpu_mib, k.size_bytes))
            .cloned();
    };
    models
        .iter()
        .filter(|k| k.needed_mib() <= gpu.free_mib)
        .max_by_key(|k| (k.min_gpu_mib, k.size_bytes))
        .cloned()
}

/// The official Ollama tags that fit this PC's memory, the best first: the
/// same tiers as [`recommend`] (a tag is the recommended model's own entry).
/// With no usable graphics card there is none (Ollama would run a Gemma on the
/// processor, which is too slow: docs/phase2/local-models-2026-12.md "CPU only").
pub fn ollama_tags(devices: &[crate::devices::GpuDevice]) -> Vec<(String, Known)> {
    let Some(gpu) = crate::devices::best(devices) else {
        return Vec::new();
    };
    let mut fits: Vec<Known> = recommended()
        .into_iter()
        .filter(|k| k.ollama_tag.is_some() && k.needed_mib() <= gpu.free_mib)
        .collect();
    fits.sort_by_key(|k| std::cmp::Reverse((k.min_gpu_mib, k.size_bytes)));
    fits.into_iter()
        .filter_map(|k| k.ollama_tag.clone().map(|t| (t, k)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_parses_and_pinned_entries_are_complete() {
        let all = list();
        assert!(!all.is_empty());
        for k in all.iter().filter(|k| k.pinned) {
            assert!(
                !k.repo.is_empty() && k.rev.len() == 40 && k.size_bytes > 0,
                "{}",
                k.id
            );
            assert_eq!(k.sha256.len(), 64, "{}", k.id);
            assert!(k.file.ends_with(".gguf"), "{}", k.id);
        }
        assert_eq!(
            by_file("qwen3-0.6b-q4_k_m.gguf").map(|k| k.id),
            Some("qwen3-0.6b".into())
        );
        assert!(by_file("nothing.gguf").is_none());
    }

    #[test]
    fn the_picks_are_the_surveys_files_and_read_plainly() {
        let ids: Vec<String> = recommended().into_iter().map(|k| k.id).collect();
        assert_eq!(
            ids,
            ["hy-mt3-1.8b", "gemma-4-e4b", "gemma-4-12b", "gemma-4-26b"]
        );
        for k in recommended() {
            assert_eq!(k.licence, "Apache-2.0", "{}", k.id);
            let shown = format!("{} {}", k.name, k.note).to_ascii_lowercase();
            for jargon in ["qat", "q4", "moe", "gguf", "quant", "mixture"] {
                assert!(!shown.contains(jargon), "{}: {jargon}", k.id);
            }
            let (repo, idx) = k.to_repo().unwrap();
            assert_eq!(repo.choices[idx].main_file().path, k.file);
            assert_eq!(repo.choices[idx].bytes, k.size_bytes);
        }
        // The tiny placeholder is still known by its file but never offered.
        assert!(by_file("Qwen3-0.6B-Q4_K_M.gguf").is_some());
        assert!(recommended().iter().all(|k| k.id != "qwen3-0.6b"));
        // From the smallest to the best, by memory.
        let tiers: Vec<u64> = recommended().iter().map(|k| k.min_gpu_mib).collect();
        assert!(tiers.windows(2).all(|w| w[0] < w[1]), "{tiers:?}");
    }

    #[test]
    fn the_placeholder_is_never_picked_over_hy_mt3() {
        use crate::devices::GpuDevice;
        // Even when it is the only thing offered a choice between, the
        // smallest recommended model is Hy-MT3, with or without a card.
        let tiny = GpuDevice {
            id: "Vulkan0".into(),
            name: "Radeon".into(),
            total_mib: 4096,
            free_mib: 4000,
        };
        assert_eq!(recommend(&[tiny]).map(|k| k.id), Some("hy-mt3-1.8b".into()));
        assert_eq!(recommend(&[]).map(|k| k.id), Some("hy-mt3-1.8b".into()));
    }

    #[test]
    fn only_hy_mt3_is_marked_fine_without_a_card_and_gemma_has_the_ollama_tags() {
        let cpu: Vec<String> = cpu_models().into_iter().map(|k| k.id).collect();
        assert_eq!(cpu, ["hy-mt3-1.8b"]);
        assert_eq!(cpu_models()[0].short_name(), "Hy-MT3 1.8B");
        let tags: Vec<(String, Option<String>)> = recommended()
            .into_iter()
            .map(|k| (k.id, k.ollama_tag))
            .collect();
        assert_eq!(
            tags,
            [
                ("hy-mt3-1.8b".into(), None),
                ("gemma-4-e4b".into(), Some("gemma4:e4b-it-qat".into())),
                ("gemma-4-12b".into(), Some("gemma4:12b-it-qat".into())),
                ("gemma-4-26b".into(), Some("gemma4:26b-a4b-it-qat".into())),
            ]
        );
    }
}
