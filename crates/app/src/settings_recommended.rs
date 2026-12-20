//! Local AI's recommended models, in Settings: the models from
//! `iwr_local_ai::known` that this PC's graphics card can run, the best
//! first, each with a plain name, its size and a button: "Use" when its file
//! is already on this PC, "Get" (a pinned download) when it is not.

use iced::widget::{Space, button, column, row, text};
use iced::{Element, Length};
use iwr_core::words::{this_pc, this_pc_start};
use iwr_local_ai::devices;
use iwr_local_ai::hf::size_text;
use iwr_local_ai::known::{self, Known};
use iwr_ui::sheet;
use iwr_ui::theme::Colors;

use crate::settings::{LocalChoice, SettingsForm, SettingsMsg};

/// One row of the list.
#[derive(Debug, Clone, PartialEq)]
pub struct Recommended {
    pub known: Known,
    /// The best of the list for this PC (the one `known::recommend` names).
    pub best: bool,
    /// Where its file is on this PC, if it is.
    pub on_disk: Option<String>,
    /// It runs on the processor: this PC has no usable graphics card.
    pub on_processor: bool,
}

impl SettingsForm {
    /// The recommended models this PC can run, the best first. With no usable
    /// graphics card, the ones fine on the processor. Empty when the graphics
    /// cards are not known or none can run one.
    pub fn recommended_rows(&self) -> Vec<Recommended> {
        let Some(found) = self.local_found.devices.as_deref() else {
            return Vec::new();
        };
        // With no usable card: only the models fine on the processor.
        let (pool, free_mib, on_processor) = match devices::best(found) {
            Some(gpu) => (known::recommended(), gpu.free_mib, false),
            None => (known::cpu_models(), u64::MAX, true),
        };
        let best = known::recommend(found).map(|k| k.id);
        let mut rows: Vec<Recommended> = pool
            .into_iter()
            .filter(|k| k.needed_mib() <= free_mib)
            .map(|k| Recommended {
                best: best.as_deref() == Some(k.id.as_str()),
                on_processor,
                on_disk: self
                    .local_found
                    .files
                    .iter()
                    .find(|(path, _, _)| {
                        std::path::Path::new(path)
                            .file_name()
                            .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(&k.file))
                    })
                    .map(|(path, _, _)| path.clone()),
                known: k,
            })
            .collect();
        rows.sort_by_key(|r| std::cmp::Reverse((r.known.min_gpu_mib, r.known.size_bytes)));
        rows
    }

    /// For `ctl status`.
    pub fn recommended_json(&self) -> serde_json::Value {
        self.recommended_rows()
            .into_iter()
            .map(|r| {
                serde_json::json!({
                    "id": r.known.id, "name": r.known.name, "bytes": r.known.size_bytes,
                    "best": r.best, "on_pc": r.on_disk.is_some(), "on_processor": r.on_processor,
                    "in_use": r.on_disk.as_deref().is_some_and(|p| p == self.local_model),
                })
            })
            .collect()
    }

    /// The list, under "Model" for the way iwannaread runs itself.
    pub fn recommended_controls<'a>(&'a self, c: Colors) -> Option<Element<'a, SettingsMsg>> {
        let rows = self.recommended_rows();
        if rows.is_empty() {
            return None;
        }
        let busy = crate::hf::downloading();
        let on_processor = rows.iter().any(|r| r.on_processor);
        let mut col = column![
            text(format!("Recommended for {}", this_pc())).size(13),
            text(if on_processor {
                format!("{} has no usable graphics card, so the small model runs on its processor. \"Get\" downloads it; \"Use\" is for one already on {}.", this_pc_start(), this_pc())
            } else {
                format!("Best first. \"Get\" downloads one; \"Use\" is for one already on {}.", this_pc())
            })
            .size(12)
            .color(c.muted),
        ]
        .spacing(6);
        for r in rows {
            let in_use = r.on_disk.as_deref().is_some_and(|p| p == self.local_model);
            let tag = if r.on_processor {
                "  ·  runs on the processor".to_owned()
            } else if r.best {
                format!("  ·  best for {}", this_pc())
            } else {
                String::new()
            };
            let action: Element<'a, SettingsMsg> = match (&r.on_disk, in_use) {
                (Some(_), true) => text("In use").size(13).color(c.accent).into(),
                (Some(path), false) => button(text("Use").size(13))
                    .padding([7.0, 12.0])
                    .style(sheet::button_style(c, r.best))
                    .on_press(SettingsMsg::LocalPick(LocalChoice {
                        value: path.clone(),
                        url: None,
                        label: r.known.name.clone(),
                    }))
                    .into(),
                (None, _) => {
                    let mut b = button(text("Get").size(13))
                        .padding([7.0, 12.0])
                        .style(sheet::button_style(c, r.best));
                    if !busy {
                        b = b.on_press(SettingsMsg::LocalGet(r.known.id.clone()));
                    }
                    b.into()
                }
            };
            col = col.push(
                row![
                    column![
                        text(format!(
                            "{}, {}{tag}",
                            r.known.name,
                            size_text(r.known.size_bytes)
                        ))
                        .size(14),
                        text(r.known.note.clone()).size(12).color(c.muted),
                    ]
                    .spacing(2)
                    .width(Length::FillPortion(5)),
                    Space::new().width(Length::Fill),
                    action,
                ]
                .spacing(8)
                .align_y(iced::Alignment::Center),
            );
        }
        if let Some(d) = &self.hf.live.download {
            col = col.push(self.hf_progress(d, c));
        }
        Some(col.into())
    }
}

/// One official Ollama tag suggested for this PC.
#[derive(Debug, Clone, PartialEq)]
pub struct OllamaTag {
    pub tag: String,
    pub known: Known,
    /// The best fit for this PC (the first).
    pub best: bool,
    /// Ollama already has it (listed by `ollama list`): "Use" works.
    pub installed: bool,
}

impl SettingsForm {
    /// The official Ollama tags that fit this PC, by the same memory tiers as
    /// the recommended list, the best first. Empty with no usable graphics card
    /// (Ollama would run a Gemma on the processor, far too slowly) or when the
    /// cards are not known.
    pub fn ollama_tags(&self) -> Vec<OllamaTag> {
        let Some(found) = self.local_found.devices.as_deref() else {
            return Vec::new();
        };
        let have: &[String] = self
            .local_found
            .ollama
            .as_ref()
            .map_or(&[], |(_, m)| m.as_slice());
        known::ollama_tags(found)
            .into_iter()
            .enumerate()
            .map(|(i, (tag, known))| OllamaTag {
                best: i == 0,
                installed: have
                    .iter()
                    .any(|m| *m == tag || m.strip_suffix(":latest") == Some(tag.as_str())),
                tag,
                known,
            })
            .collect()
    }

    /// The suggestions, under "Or an Ollama model": a name to pull, or "Use"
    /// when Ollama already has it.
    pub fn ollama_tag_controls<'a>(&'a self, c: Colors) -> Option<Element<'a, SettingsMsg>> {
        let tags = self.ollama_tags();
        if tags.is_empty() {
            return None;
        }
        let url = self.local_found.ollama.as_ref().map(|(u, _)| u.clone());
        let mut col = column![
            text(format!("Suggested for {}", this_pc())).size(13),
            text("Ollama's own names, the best first. Not installed yet: run the command in a terminal, then press Look again.")
                .size(12)
                .color(c.muted),
        ]
        .spacing(6);
        for t in tags {
            let tag = if t.best {
                format!("  ·  best for {}", this_pc())
            } else {
                String::new()
            };
            let in_use = t.installed && self.local_model == t.tag;
            let action: Element<'a, SettingsMsg> = if in_use {
                text("In use").size(13).color(c.accent).into()
            } else if t.installed
                && let Some(url) = url.clone()
            {
                button(text("Use").size(13))
                    .padding([7.0, 12.0])
                    .style(sheet::button_style(c, t.best))
                    .on_press(SettingsMsg::LocalPick(LocalChoice {
                        value: t.tag.clone(),
                        url: Some(url),
                        label: t.tag.clone(),
                    }))
                    .into()
            } else {
                text(format!("ollama pull {}", t.tag))
                    .size(12)
                    .color(c.muted)
                    .into()
            };
            col = col.push(
                row![
                    column![
                        text(format!(
                            "{}, {}{tag}",
                            t.known.short_name(),
                            size_text(t.known.size_bytes)
                        ))
                        .size(14),
                        text(t.tag.clone()).size(12).color(c.muted),
                    ]
                    .spacing(2)
                    .width(Length::FillPortion(5)),
                    Space::new().width(Length::Fill),
                    action,
                ]
                .spacing(8)
                .align_y(iced::Alignment::Center),
            );
        }
        Some(col.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iwr_local_ai::devices::GpuDevice;

    fn form_with(free_mib: u64, files: &[&str]) -> SettingsForm {
        let mut f = SettingsForm::default();
        f.local_found.devices = Some(vec![GpuDevice {
            id: "Vulkan0".into(),
            name: "Test card".into(),
            total_mib: free_mib + 500,
            free_mib,
        }]);
        f.local_found.files = files
            .iter()
            .map(|p| ((*p).to_owned(), (*p).to_owned(), 1))
            .collect();
        f
    }

    #[test]
    fn the_list_is_what_fits_best_first() {
        let ids = |f: &SettingsForm| -> Vec<String> {
            f.recommended_rows()
                .into_iter()
                .map(|r| r.known.id)
                .collect()
        };
        assert_eq!(
            ids(&form_with(32000, &[])),
            ["gemma-4-26b", "gemma-4-12b", "gemma-4-e4b", "hy-mt3-1.8b"]
        );
        assert_eq!(
            ids(&form_with(15000, &[])),
            ["gemma-4-12b", "gemma-4-e4b", "hy-mt3-1.8b"]
        );
        assert_eq!(ids(&form_with(5600, &[])), ["hy-mt3-1.8b"]);
        assert!(ids(&form_with(2000, &[])).is_empty());
        let none = SettingsForm::default();
        assert!(none.recommended_rows().is_empty());
        // The first row is the best, and only it says so.
        let rows = form_with(15000, &[]).recommended_rows();
        assert_eq!(
            rows.iter().map(|r| r.best).collect::<Vec<_>>(),
            [true, false, false]
        );
    }

    #[test]
    fn a_model_already_here_is_found_by_its_file_name() {
        let f = form_with(
            15000,
            &[
                "/models/tencent__Hy-MT3-1.8B-GGUF/hy-mt3-1.8b-q4_k_m.gguf",
                "/x/other.gguf",
            ],
        );
        let rows = f.recommended_rows();
        let hy = rows.iter().find(|r| r.known.id == "hy-mt3-1.8b").unwrap();
        assert!(hy.on_disk.is_some());
        assert!(rows.iter().filter(|r| r.on_disk.is_some()).count() == 1);
        let json = f.recommended_json();
        assert_eq!(json[0]["id"], "gemma-4-12b");
        assert_eq!(json[0]["best"], true);
        assert_eq!(json[2]["on_pc"], true);
    }

    fn form_with_no_card(files: &[&str]) -> SettingsForm {
        let mut f = SettingsForm::default();
        f.local_found.devices = Some(Vec::new());
        f.local_found.files = files
            .iter()
            .map(|p| ((*p).to_owned(), (*p).to_owned(), 1))
            .collect();
        f
    }

    /// ADR 0004 (amended 2026-12-05): no usable card, so the list is the small
    /// model alone, said to run on the processor; a card changes nothing.
    #[test]
    fn with_no_card_the_list_is_the_small_model_on_the_processor() {
        let rows = form_with_no_card(&[]).recommended_rows();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].known.id, "hy-mt3-1.8b");
        assert!(rows[0].best && rows[0].on_processor);
        let j = form_with_no_card(&[]).recommended_json();
        assert_eq!(j[0]["on_processor"], true);
        assert!(form_with_no_card(&[]).local_found.no_card());
        // A software renderer counts as no card.
        let mut sw = SettingsForm::default();
        sw.local_found.devices = Some(iwr_local_ai::devices::parse_list_devices(
            "  Vulkan0: llvmpipe (LLVM 19, 256 bits) (8000 MiB, 8000 MiB free)",
        ));
        assert!(sw.local_found.no_card());
        assert_eq!(sw.recommended_rows()[0].known.id, "hy-mt3-1.8b");
        // With a card: not on the processor, and the card is not "no card".
        let card = form_with(15000, &[]);
        assert!(!card.local_found.no_card());
        assert!(card.recommended_rows().iter().all(|r| !r.on_processor));
        // Devices not known yet: nothing to say.
        assert!(!SettingsForm::default().local_found.no_card());
        // The file already on this PC is "Use", as with a card.
        let f = form_with_no_card(&["/m/Hy-MT3-1.8B-Q4_K_M.gguf"]);
        assert_eq!(
            f.recommended_rows()[0].on_disk.as_deref(),
            Some("/m/Hy-MT3-1.8B-Q4_K_M.gguf")
        );
    }

    #[test]
    fn the_ollama_way_suggests_the_official_tags_for_this_pcs_memory() {
        let tags = |f: &SettingsForm| -> Vec<(String, bool, bool)> {
            f.ollama_tags()
                .into_iter()
                .map(|t| (t.tag, t.best, t.installed))
                .collect()
        };
        let mut f = form_with(12000, &[]);
        assert_eq!(
            tags(&f),
            [
                ("gemma4:12b-it-qat".to_owned(), true, false),
                ("gemma4:e4b-it-qat".to_owned(), false, false)
            ]
        );
        // One Ollama already has (with or without ":latest" noise) says so.
        f.local_found.ollama = Some((
            "http://127.0.0.1:11434".into(),
            vec!["gemma4:e4b-it-qat".into(), "other:1b".into()],
        ));
        assert_eq!(tags(&f)[1], ("gemma4:e4b-it-qat".to_owned(), false, true));
        assert!(!tags(&f)[0].2);
        // No card, or a card too small for any Gemma: no suggestion.
        assert!(form_with_no_card(&[]).ollama_tags().is_empty());
        assert!(form_with(5600, &[]).ollama_tags().is_empty());
        assert!(SettingsForm::default().ollama_tags().is_empty());
    }
}
