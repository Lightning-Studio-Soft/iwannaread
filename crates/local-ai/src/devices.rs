//! The graphics memory this PC offers a local model, from
//! `llama-server --list-devices` (Vulkan, CUDA, ROCm or Metal, whatever the
//! bundled build was made with).
//!
//! Recorded outputs are under `tests/data`. An iGPU with unified memory
//! (this workstation's Radeon 8060S) reports a share of system memory as its
//! own; the "free" number is what a model can still take, which is what the
//! check uses.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use iwr_core::words::{on_mac, this_pc};

/// Test hook: a file with the text `--list-devices` would print. `none` or an
/// empty file fakes a PC with no usable graphics card.
pub const DEVICES_ENV: &str = "IWR_LOCAL_AI_DEVICES";

/// One graphics device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuDevice {
    /// The backend's id, e.g. `Vulkan0`.
    pub id: String,
    pub name: String,
    pub total_mib: u64,
    pub free_mib: u64,
}

impl GpuDevice {
    /// A CPU renderer posing as a Vulkan device (llvmpipe, lavapipe): the
    /// model would run on the processor, far too slowly.
    pub fn is_software(&self) -> bool {
        let n = self.name.to_ascii_lowercase();
        ["llvmpipe", "lavapipe", "swrast", "software", "softpipe"]
            .iter()
            .any(|s| n.contains(s))
    }
}

/// The devices in `--list-devices`' output.
pub fn parse_list_devices(text: &str) -> Vec<GpuDevice> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        // `Vulkan0: AMD Radeon 8060S Graphics (RADV STRIX_HALO) (64556 MiB, 32569 MiB free)`
        let Some((id, rest)) = line.split_once(": ") else {
            continue;
        };
        if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            continue;
        }
        let Some(open) = rest.rfind(" (") else {
            continue;
        };
        let Some(mem) = rest[open + 2..].strip_suffix(')') else {
            continue;
        };
        let mut nums = mem.split(',').map(|p| {
            p.trim()
                .trim_end_matches("free")
                .trim()
                .strip_suffix("MiB")
                .and_then(|n| n.trim().parse::<u64>().ok())
        });
        let (Some(Some(total)), Some(Some(free))) = (nums.next(), nums.next()) else {
            continue;
        };
        out.push(GpuDevice {
            id: id.to_owned(),
            name: rest[..open].trim().to_owned(),
            total_mib: total,
            free_mib: free,
        });
    }
    out
}

/// The devices `server` finds (or the test hook's), waiting at most 30 s.
pub fn list(server: Option<&Path>) -> Result<Vec<GpuDevice>, String> {
    if let Some(f) = std::env::var_os(DEVICES_ENV) {
        let text = std::fs::read_to_string(&f).unwrap_or_default();
        return Ok(parse_list_devices(&text));
    }
    let server = server.ok_or("llama-server was not found")?;
    let mut cmd = Command::new(server);
    cmd.arg("--list-devices")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    crate::server::no_window(&mut cmd);
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("cannot run {}: {e}", server.display()))?;
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("llama-server --list-devices did not finish".into());
            }
        }
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
    text.push('\n');
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    Ok(parse_list_devices(&text))
}

/// The usable device with the most free memory.
pub fn best(devices: &[GpuDevice]) -> Option<&GpuDevice> {
    devices
        .iter()
        .filter(|d| !d.is_software())
        .max_by_key(|d| d.free_mib)
}

/// Memory a model of `file_bytes` needs: the weights, a fifth more for the
/// context and buffers (two slots of 4,096 tokens), and 2 GiB left for OCR,
/// the overlay and the game. Gemma 4 12B Q4_K_M (7.12 GB) comes to 10 GiB,
/// which fit in 7.9 GiB measured plus the others.
pub fn needed_mib(file_bytes: u64) -> u64 {
    let mib = file_bytes / (1024 * 1024);
    mib + mib / 5 + 2048
}

/// Whether a model of `file_bytes` fits, or the reason in plain words.
pub fn check(devices: &[GpuDevice], file_bytes: u64) -> Result<(), String> {
    let Some(d) = best(devices) else {
        return Err(if devices.is_empty() {
            "no graphics card found".into()
        } else {
            "only a software renderer was found, no graphics card".into()
        });
    };
    let need = needed_mib(file_bytes);
    if d.free_mib >= need {
        Ok(())
    } else {
        Err(format!(
            "needs {} of free memory; {} has {} free ({})",
            mac_or_card(&gib(need)),
            this_pc(),
            gib(d.free_mib),
            d.name
        ))
    }
}

/// "a graphics card with 10.0 GB", or on a Mac, whose graphics share the
/// memory, "10.0 GB".
fn mac_or_card(need: &str) -> String {
    if on_mac() {
        need.to_owned()
    } else {
        format!("a graphics card with {need}")
    }
}

fn gib(mib: u64) -> String {
    format!("{:.1} GB", mib as f64 / 1024.0)
}

/// Where a model runs on this PC.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placement {
    /// On the best graphics card (all layers).
    Gpu,
    /// On the processor: there is no usable graphics card, and the model is
    /// one the report found fine without one (`known::Known::cpu_ok`).
    Processor,
}

/// A model this PC will not run, and whether trying again can help.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    /// In plain words; it fits "Local AI is not available: …".
    pub why: String,
    /// A card with too little free memory may have room later; a PC with no
    /// card stays that way.
    pub retry_helps: bool,
}

/// Where the model file `file_name` (`file_bytes` long) runs on this PC, or
/// why it does not. With a usable card it is the memory check, as ever. With
/// none (ADR 0004, amended 2026-12-05) only a model marked `cpu_ok` runs, on
/// the processor; any other is refused with the reason naming the one that works.
pub fn place(
    devices: &[GpuDevice],
    file_name: &str,
    file_bytes: u64,
) -> Result<Placement, Refusal> {
    if best(devices).is_some() {
        return check(devices, file_bytes)
            .map(|()| Placement::Gpu)
            .map_err(|why| Refusal {
                why,
                retry_helps: true,
            });
    }
    if crate::known::by_file(file_name).is_some_and(|k| k.cpu_ok) {
        return Ok(Placement::Processor);
    }
    Err(Refusal {
        why: no_card_reason(devices.is_empty()),
        retry_helps: false,
    })
}

/// Why a PC with no usable card cannot run this model, naming the one that can.
fn no_card_reason(nothing_found: bool) -> String {
    let card = if nothing_found {
        "no graphics card"
    } else {
        "no usable graphics card (only a software renderer)"
    };
    let ok: Vec<String> = crate::known::cpu_models()
        .iter()
        .map(|k| k.short_name().to_owned())
        .collect();
    let ok = if ok.is_empty() {
        "no model".to_owned()
    } else {
        ok.join(" or ")
    };
    format!(
        "{} has {card}, and only {ok} runs without one (on the processor)",
        this_pc()
    )
}

/// The threads llama-server gets on the processor: one fewer than the PC has,
/// between 2 and 4. Four is what the survey measured (`-t 4` under
/// `taskset -c 0-3`) and more did not help a 1.8B model; one core stays
/// free so OCR, the overlay and the game keep running while a line is translated.
pub fn processor_threads(available: usize) -> u32 {
    available.saturating_sub(1).clamp(2, 4) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    const REAL: &str = include_str!("../tests/data/list-devices-8060s.txt");

    #[test]
    fn this_workstations_igpu_is_parsed() {
        let d = parse_list_devices(REAL);
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].id, "Vulkan0");
        assert_eq!(d[0].name, "AMD Radeon 8060S Graphics (RADV STRIX_HALO)");
        assert_eq!((d[0].total_mib, d[0].free_mib), (64556, 32569));
        assert!(check(&d, 7_121_861_440).is_ok());
    }

    /// Hand-written in the same format (not recorded): a 12 GB card, a small
    /// card next to a software renderer, and the noise llama.cpp prints first.
    #[test]
    fn other_cards_and_noise() {
        let t = "ggml_vulkan: Found 2 Vulkan devices:\nAvailable devices:\n  CUDA0: NVIDIA GeForce RTX 4070 Ti (12288 MiB, 11000 MiB free)\n  Vulkan1: llvmpipe (LLVM 19.1.7, 256 bits) (31000 MiB, 30000 MiB free)\n";
        let d = parse_list_devices(t);
        assert_eq!(d.len(), 2);
        assert!(d[1].is_software());
        assert_eq!(best(&d).map(|d| d.id.as_str()), Some("CUDA0"));
        assert!(check(&d, 7_121_861_440).is_ok());
        let small = parse_list_devices("  Vulkan0: Radeon RX 580 (8192 MiB, 7500 MiB free)");
        let why = check(&small, 7_121_861_440).unwrap_err();
        let needs = format!("needs {} of free memory", mac_or_card("10.0 GB"));
        assert!(why.contains(&needs), "{why}");
        assert!(
            check(&small, 4_624_648_896).is_ok(),
            "the 7B model fits 7.3 GB free"
        );
    }

    /// A Mac's graphics share its memory: it is never told to get a card.
    #[test]
    fn only_a_pc_is_asked_for_a_graphics_card() {
        let words = mac_or_card("10.0 GB");
        if cfg!(target_os = "macos") {
            assert_eq!(words, "10.0 GB");
        } else {
            assert_eq!(words, "a graphics card with 10.0 GB");
        }
    }

    #[test]
    fn no_card_and_software_only_have_their_own_reasons() {
        assert_eq!(check(&[], 1).unwrap_err(), "no graphics card found");
        let sw =
            parse_list_devices("  Vulkan0: llvmpipe (LLVM 19, 256 bits) (8000 MiB, 8000 MiB free)");
        assert!(check(&sw, 1).unwrap_err().contains("software renderer"));
        assert!(parse_list_devices("Available devices:\n").is_empty());
    }

    /// ADR 0004 (amended 2026-12-05): with no usable card only the models
    /// marked fine without one run, on the processor; the rest are refused
    /// with a reason that names the one that works. With a card: as before.
    #[test]
    fn no_card_runs_the_small_model_on_the_processor_and_refuses_the_rest() {
        let hy = "Hy-MT3-1.8B-Q4_K_M.gguf";
        for none in [
            Vec::new(),
            parse_list_devices("  Vulkan0: llvmpipe (LLVM 19, 256 bits) (8000 MiB, 8000 MiB free)"),
        ] {
            assert_eq!(place(&none, hy, 1_348_432_160), Ok(Placement::Processor));
            // The file name is matched without regard to case.
            assert_eq!(
                place(&none, &hy.to_ascii_lowercase(), 1),
                Ok(Placement::Processor)
            );
            for other in [
                "gemma-4-12b-it-qat-q4_0.gguf",
                "Qwen3-0.6B-Q4_K_M.gguf",
                "x.gguf",
            ] {
                let r = place(&none, other, 6_975_879_296).unwrap_err();
                assert!(!r.retry_helps, "a PC with no card stays that way");
                assert!(
                    r.why.contains("Hy-MT3 1.8B") && r.why.contains("runs without one"),
                    "{}",
                    r.why
                );
                assert!(!r.why.contains("(small and fast)"), "{}", r.why);
            }
        }
        assert!(
            place(&[], "x.gguf", 1)
                .unwrap_err()
                .why
                .contains("no graphics card,")
        );
        let sw =
            parse_list_devices("  Vulkan0: llvmpipe (LLVM 19, 256 bits) (8000 MiB, 8000 MiB free)");
        assert!(
            place(&sw, "x.gguf", 1)
                .unwrap_err()
                .why
                .contains("software renderer")
        );

        // A card: the memory check decides, whatever the model is.
        let big = parse_list_devices("  CUDA0: RTX 4070 Ti (12288 MiB, 11000 MiB free)");
        assert_eq!(
            place(&big, "gemma-4-12b-it-qat-q4_0.gguf", 6_975_879_296),
            Ok(Placement::Gpu)
        );
        assert_eq!(place(&big, hy, 1_348_432_160), Ok(Placement::Gpu));
        let small = parse_list_devices("  Vulkan0: Radeon RX 580 (4096 MiB, 3000 MiB free)");
        let r = place(&small, "gemma-4-12b-it-qat-q4_0.gguf", 6_975_879_296).unwrap_err();
        assert!(
            r.retry_helps && r.why.contains(&format!("needs {}", mac_or_card(""))),
            "{}",
            r.why
        );
    }

    #[test]
    fn the_processor_keeps_a_core_free() {
        assert_eq!(processor_threads(1), 2);
        assert_eq!(processor_threads(2), 2);
        assert_eq!(processor_threads(4), 3);
        assert_eq!(processor_threads(8), 4);
        assert_eq!(processor_threads(64), 4);
    }
}
