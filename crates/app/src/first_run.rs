//! First run of an installed package: the models `iwannaread run` needs are
//! downloaded before the pipeline starts, so the Flatpak, the Nix package and
//! the AppImage work with no developer setup.
//!
//! - **What:** PP-OCRv6 tiny det and small rec (OCR) and OPUS-MT ja→en (tier
//!   0, the offline translator and every LLM engine's fallback), 134 MB,
//!   as pinned in `models.toml`.
//! - **When:** only if the pipeline would not find them already
//!   ([`iwr_pipeline::models::resolve`]: the explicit directory, the
//!   platform models directory, a developer `.cache/models`).
//! - **Where:** the models directory: `--models DIR`, else
//!   `advanced.models_dir`, else `$IWR_MODELS_DIR`, else
//!   `$XDG_DATA_HOME/iwannaread/models`. In the Flatpak that is
//!   `~/.var/app/com.lightningstudiosoft.iwannaread/data/iwannaread/models`.
//! - **How:** `iwr-models`' downloader (Hugging Face at the pinned commit,
//!   resumable, SHA-256 verified, atomic rename), in a child process
//!   (`iwannaread download-models`). The pipeline finds what it installed
//!   in the models directory (`iwr_pipeline::models`), OPUS-MT included.
//! - **Seen:** progress goes to stderr, and, since a desktop launch has no
//!   terminal, to the overlay alone (`iwannaread overlay`, a second child),
//!   which quits before the real overlay starts. A failed download stays on
//!   screen for 10 s.
//!
//! `IWR_NO_MODEL_DOWNLOAD=1` turns the download off (offline tests).

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use iwr_models::{Manifest, ModelEntry, Progress, ProgressEvent};

/// The OCR models the pipeline loads (`iwr_pipeline::models`).
const OCR: [&str; 2] = ["ppocrv6-tiny-det", "ppocrv6-small-rec"];
/// Tier 0.
const OPUS_MT: &str = "opus-mt-ja-en";

/// What a run still needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// Where downloads go.
    pub root: PathBuf,
    /// Model ids to download, in order.
    pub fetch: Vec<String>,
}

/// Every file of `model` is under `root` with its recorded size. (The
/// downloader verified the hash before it renamed the file into place.)
pub fn installed(root: &Path, model: &ModelEntry) -> bool {
    model.files.iter().all(|f| {
        std::fs::metadata(iwr_models::file_path(root, model, f)).is_ok_and(|m| m.len() == f.size)
    })
}

/// The models directory for this run (see the module docs).
pub fn models_root(explicit: Option<&Path>) -> Option<PathBuf> {
    explicit
        .map(Path::to_path_buf)
        .or_else(iwr_models::default_models_dir)
}

/// What `iwannaread run` with this models directory still needs.
pub fn plan(manifest: &Manifest, explicit: Option<&Path>) -> Result<Plan, String> {
    let root = models_root(explicit).ok_or("no data directory for models; pass --models DIR")?;
    let found = iwr_pipeline::models::resolve(explicit).ok();
    let opus = manifest
        .get(OPUS_MT)
        .ok_or("models.toml has no opus-mt-ja-en")?;
    let mut fetch = Vec::new();
    if found.is_none() {
        fetch.extend(OCR.iter().map(|s| s.to_string()));
    }
    let opus_found = found.as_ref().is_some_and(|p| p.opus_mt.is_some());
    if !opus_found && !installed(&root, opus) {
        fetch.push(OPUS_MT.to_owned());
    }
    Ok(Plan { root, fetch })
}

/// `--models DIR` from `iwannaread run`'s arguments.
fn models_flag(args: &[String]) -> Option<PathBuf> {
    args.windows(2)
        .rev()
        .find(|w| w[0] == "--models")
        .map(|w| PathBuf::from(&w[1]))
}

fn settings() -> iwr_store::Settings {
    iwr_store::Settings::load_default_location()
        .map(|r| r.settings)
        .unwrap_or_default()
}

fn explicit_dir(args: &[String], settings: &iwr_store::Settings) -> Option<PathBuf> {
    models_flag(args).or_else(|| settings.advanced.models_dir.clone())
}

fn human(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / 1e6)
}

/// Set on `download-models` when `prepare` shows the download in an overlay:
/// the child then sends its progress there (never to a translating overlay).
const NOTICE_ENV: &str = "IWR_DOWNLOAD_NOTICE";

/// `download-models`' exit status when the server kept limiting requests
/// (HTTP 429) past the downloader's waiting budget (EX_TEMPFAIL).
const RATE_LIMITED_EXIT: u8 = 75;

/// Show `text` in the overlay listening on the control socket. Best effort.
fn send_text(text: String) {
    let _ = iwr_bus::control::send(
        &iwr_bus::control::socket_path(),
        &iwr_bus::Command::SetText { text },
    );
}

/// Show `text` in the notice overlay, if `prepare` opened one.
fn notice_text(text: String) {
    if std::env::var_os(NOTICE_ENV).is_some() {
        send_text(text);
    }
}

/// Quit the notice overlay and wait (up to 5 s) until it has released the
/// control socket, which the real overlay binds next.
fn close_notice(mut notice: std::process::Child) {
    let _ = iwr_bus::control::send(&iwr_bus::control::socket_path(), &iwr_bus::Command::Quit);
    let deadline = Instant::now() + std::time::Duration::from_secs(5);
    while Instant::now() < deadline {
        if !matches!(notice.try_wait(), Ok(None)) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let _ = notice.kill();
    let _ = notice.wait();
}

/// Windows: a child of a desktop-started app opens no console window of
/// its own (`CREATE_NO_WINDOW`); its stderr still reaches ours.
fn no_console_window(cmd: &mut std::process::Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    let _ = cmd;
}

/// Before `iwannaread run`: download what is missing (in a child process,
/// with the overlay showing a notice), then check what is installed. Missing
/// OCR models are an error; a missing OPUS-MT only a warning (an LLM engine
/// still works). The pipeline finds the models itself.
pub fn prepare(args: &[String]) -> Result<(), String> {
    let manifest = Manifest::builtin().map_err(|e| e.to_string())?;
    let settings = settings();
    let explicit = explicit_dir(args, &settings);
    let mut plan = plan(&manifest, explicit.as_deref())?;
    let off = std::env::var_os("IWR_NO_MODEL_DOWNLOAD").is_some_and(|v| v != "0");
    if !plan.fetch.is_empty() && !off {
        let exe = std::env::current_exe().map_err(|e| format!("cannot find myself: {e}"))?;
        let total: u64 = plan
            .fetch
            .iter()
            .filter_map(|id| manifest.get(id))
            .map(ModelEntry::total_size)
            .sum();
        // Started from the desktop there is no terminal: the overlay alone
        // shows the download (the child updates its text), and quits before
        // the real overlay starts.
        let mut notice = std::process::Command::new(&exe);
        notice
            .args(["overlay", "--speaker", "iwannaread", "--text"])
            .arg(format!(
                "Downloading the text-recognition and translation models ({})…",
                human(total)
            ))
            .env("IWR_NO_TRAY", "1")
            .env("IWR_NO_HOTKEYS", "1")
            .stdin(std::process::Stdio::null());
        no_console_window(&mut notice);
        let notice = notice.spawn().ok();
        let mut child = std::process::Command::new(&exe);
        child.arg("download-models").env(NOTICE_ENV, "1");
        no_console_window(&mut child);
        if let Some(d) = &explicit {
            child.arg("--models").arg(d);
        }
        // The child's progress goes to our stderr (the terminal or the journal).
        let mut rate_limited = false;
        match child.status() {
            Ok(s) if s.success() => {}
            Ok(s) => {
                rate_limited = s.code() == Some(i32::from(RATE_LIMITED_EXIT));
                eprintln!("iwannaread: the model download failed ({s})");
            }
            Err(e) => eprintln!("iwannaread: cannot start the model download: {e}"),
        }
        plan = self::plan(&manifest, explicit.as_deref())?;
        if let Some(notice) = notice {
            if plan.fetch.iter().any(|id| OCR.contains(&id.as_str())) {
                // Leave the reason on screen for a moment: there is no terminal.
                send_text(if rate_limited {
                    "The download server is limiting downloads right now. \
                     Start iwannaread again in a few minutes; the download resumes."
                        .into()
                } else {
                    "Could not download the models. Is the computer online? \
                     Start iwannaread again to retry."
                        .into()
                });
                std::thread::sleep(std::time::Duration::from_secs(10));
            }
            close_notice(notice);
        }
    }
    if plan.fetch.iter().any(|id| OCR.contains(&id.as_str())) {
        return Err(format!(
            "the OCR models are not installed in {} (run `iwannaread download-models`; \
             it needs the network once)",
            plan.root.display()
        ));
    }
    if plan.fetch.iter().any(|id| id == OPUS_MT) {
        eprintln!(
            "iwannaread: OPUS-MT is not installed; only an LLM engine can translate \
             (run `iwannaread download-models`)"
        );
    }
    Ok(())
}

/// `iwannaread download-models [--models DIR] [--all]`: download what `run`
/// needs (with `--all`, every model `models.toml` downloads by default).
/// Progress goes to stderr.
pub fn download(args: &[String]) -> ExitCode {
    let mut rest = args.iter();
    while let Some(a) = rest.next() {
        let ok = match a.as_str() {
            "--models" => rest.next().is_some(),
            "--all" => true,
            _ => false,
        };
        if !ok {
            eprintln!("usage: iwannaread download-models [--models DIR] [--all]");
            return ExitCode::from(2);
        }
    }
    let manifest = match Manifest::builtin() {
        Ok(m) => m,
        Err(e) => {
            eprintln!("iwannaread: {e}");
            return ExitCode::FAILURE;
        }
    };
    let settings = settings();
    let explicit = explicit_dir(args, &settings);
    let plan = match plan(&manifest, explicit.as_deref()) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("iwannaread: {e}");
            return ExitCode::FAILURE;
        }
    };
    let ids: Vec<String> = if args.iter().any(|a| a == "--all") {
        manifest
            .models
            .iter()
            .filter(|m| m.default_download)
            .map(|m| m.id.clone())
            .collect()
    } else {
        plan.fetch.clone()
    };
    if ids.is_empty() {
        eprintln!(
            "iwannaread: the models are installed (models directory: {})",
            plan.root.display()
        );
        return ExitCode::SUCCESS;
    }
    let total: u64 = ids
        .iter()
        .filter_map(|id| manifest.get(id))
        .map(ModelEntry::total_size)
        .sum();
    eprintln!(
        "iwannaread: downloading {} ({}) into {}",
        ids.join(", "),
        human(total),
        plan.root.display()
    );
    let mut builder = iwr_models::Downloader::for_manifest(&plan.root, &manifest);
    for m in &settings.advanced.model_mirrors {
        builder = builder.mirror(m.clone());
    }
    let downloader = match builder.build() {
        Ok(d) => d,
        Err(e) => {
            eprintln!("iwannaread: {e}");
            return ExitCode::FAILURE;
        }
    };
    let rt = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("iwannaread: {e}");
            return ExitCode::FAILURE;
        }
    };
    let started = Instant::now();
    let mut last = Instant::now();
    // Bytes of the files already finished, for the overall percentage.
    let mut finished: u64 = 0;
    let mut on_progress = |p: &Progress<'_>| {
        let tag = format!(
            "iwannaread: [{} {}/{}] {}",
            p.model, p.file_index, p.file_count, p.file
        );
        match &p.event {
            ProgressEvent::Bytes { done, total: size } => {
                if done == size || last.elapsed().as_millis() >= 1000 {
                    eprintln!(
                        "{tag}: {} of {} ({}%)",
                        human(*done),
                        human(*size),
                        done * 100 / (*size).max(1)
                    );
                    let all = (finished + done).min(total);
                    notice_text(format!(
                        "Downloading the text-recognition and translation models: {} of {} ({}%)",
                        human(all),
                        human(total),
                        all * 100 / total.max(1)
                    ));
                    if done == size {
                        finished += size;
                    }
                    last = Instant::now();
                }
            }
            ProgressEvent::Retry { endpoint, error } => eprintln!("{tag}: {endpoint}: {error}"),
            ProgressEvent::Waiting {
                endpoint,
                delay,
                rate_limited,
                ..
            } => {
                let secs = delay.as_secs_f64().ceil() as u64;
                eprintln!("{tag}: {endpoint}: waiting {secs} s before trying again");
                let all = finished.min(total);
                let done = format!("{} of {}", human(all), human(total));
                notice_text(if *rate_limited {
                    format!(
                        "The download server is busy and asked us to wait. \
                         Trying again in {secs} s ({done} downloaded)…"
                    )
                } else {
                    format!(
                        "The download did not go through. Trying again in {secs} s \
                         ({done} downloaded)…"
                    )
                });
            }
            ProgressEvent::Rejected { reason } => eprintln!("{tag}: rejected: {reason}"),
            ProgressEvent::Installed { .. } => eprintln!("{tag}: verified and installed"),
            _ => {}
        }
    };
    let id_refs: Vec<&str> = ids.iter().map(String::as_str).collect();
    match rt.block_on(downloader.fetch(&manifest, &id_refs, &mut on_progress)) {
        Ok(models) => {
            eprintln!(
                "iwannaread: {} model(s) installed in {:.1} s",
                models.len(),
                started.elapsed().as_secs_f64()
            );
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("iwannaread: download failed: {e}");
            if e.is_rate_limited() {
                eprintln!(
                    "iwannaread: the download server is limiting downloads; \
                     start again in a few minutes (the download resumes)."
                );
                return ExitCode::from(RATE_LIMITED_EXIT);
            }
            if e.is_offline() {
                eprintln!(
                    "iwannaread: no network? The models are fetched from huggingface.co once."
                );
            }
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn the_run_models_are_in_the_manifest() {
        let m = Manifest::builtin().unwrap();
        for id in OCR.iter().chain([&OPUS_MT]) {
            let e = m.get(id).unwrap();
            assert!(e.default_download, "{id}");
        }
        // The pipeline loads the int8 OPUS-MT files and its tokenizer inputs.
        let opus: Vec<_> = m
            .get(OPUS_MT)
            .unwrap()
            .files
            .iter()
            .map(|f| f.path.as_str())
            .collect();
        for f in [
            "config.json",
            "vocab.json",
            "source.spm",
            "onnx/encoder_model_quantized.onnx",
            "onnx/decoder_model_merged_quantized.onnx",
        ] {
            assert!(opus.contains(&f), "{f}");
        }
    }

    #[test]
    fn models_flag_is_found_anywhere_and_the_last_wins() {
        let a = |s: &[&str]| s.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(models_flag(&a(&["--window", "x"])), None);
        assert_eq!(
            models_flag(&a(&["--models", "/a", "--window", "x", "--models", "/b"])),
            Some(PathBuf::from("/b"))
        );
        assert_eq!(models_flag(&a(&["--models"])), None);
    }

    #[test]
    fn installed_needs_every_file_at_its_size() {
        let m = Manifest::builtin().unwrap();
        let opus = m.get(OPUS_MT).unwrap();
        let dir = tempfile::tempdir().unwrap();
        assert!(!installed(dir.path(), opus));
        for f in &opus.files {
            let p = iwr_models::file_path(dir.path(), opus, f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            let len = if f.path == "config.json" {
                f.size - 1
            } else {
                f.size
            };
            std::fs::File::create(&p).unwrap().set_len(len).unwrap();
        }
        assert!(!installed(dir.path(), opus));
        let cfg = opus.files.iter().find(|f| f.path == "config.json").unwrap();
        std::fs::File::create(iwr_models::file_path(dir.path(), opus, cfg))
            .unwrap()
            .set_len(cfg.size)
            .unwrap();
        assert!(installed(dir.path(), opus));
    }
}
