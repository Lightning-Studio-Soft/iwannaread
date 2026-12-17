//! `iwr-models`: manage the models in `models.toml`.
//!
//! ```text
//! iwr-models [--manifest FILE] list
//! iwr-models [--manifest FILE] check-licences
//! iwr-models [--manifest FILE] check-remote [ID...] [--endpoint URL]
//! iwr-models [--manifest FILE] fetch ID... [--dir DIR] [--mirror URL]... [--endpoint URL]...
//! iwr-models [--manifest FILE] verify [ID...] [--dir DIR]
//! iwr-models [--manifest FILE] path ID [FILE]
//! ```
//!
//! Without `--manifest` the copy built into the binary is used. `--dir`
//! defaults to `$IWR_MODELS_DIR`, else `$XDG_DATA_HOME/iwannaread/models`.
//! Exit status: 0 success, 1 a check failed, 2 usage error.

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

use iwr_models::download::HUGGING_FACE;
use iwr_models::remote::{check_remote, select};
use iwr_models::verify::{FileState, ModelState, verify_model};
use iwr_models::{
    Downloader, Manifest, Progress, ProgressEvent, check_licences, default_models_dir, file_path,
    model_dir,
};

const USAGE: &str = "usage: iwr-models [--manifest FILE] <command>
commands:
  list                         every model, its licence, size and install state
  check-licences               fail if a default download is NC or commercial_use = false
  check-remote [ID...]         compare the manifest with the Hugging Face API [--endpoint URL]
  fetch ID...                  download, verify and install [--dir DIR] [--mirror URL]... [--endpoint URL]...
  verify [ID...]               re-hash installed files [--dir DIR]
  path ID [FILE]               print where a model or file is installed [--dir DIR]";

struct Args {
    manifest: Option<PathBuf>,
    dir: Option<PathBuf>,
    mirrors: Vec<String>,
    endpoints: Vec<String>,
    command: String,
    rest: Vec<String>,
}

fn parse_args() -> Result<Args, String> {
    let mut args = Args {
        manifest: None,
        dir: None,
        mirrors: Vec::new(),
        endpoints: Vec::new(),
        command: String::new(),
        rest: Vec::new(),
    };
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        let mut value = |name: &str| it.next().ok_or_else(|| format!("{name} needs a value"));
        match a.as_str() {
            "--manifest" => args.manifest = Some(value("--manifest")?.into()),
            "--dir" => args.dir = Some(value("--dir")?.into()),
            "--mirror" => args.mirrors.push(value("--mirror")?),
            "--endpoint" => args.endpoints.push(value("--endpoint")?),
            "-h" | "--help" => return Err(String::new()),
            s if s.starts_with("--") => return Err(format!("unknown option {s}")),
            _ if args.command.is_empty() => args.command = a,
            _ => args.rest.push(a),
        }
    }
    if args.command.is_empty() {
        return Err("no command".into());
    }
    Ok(args)
}

fn human(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = bytes as f64;
    let mut u = 0;
    while v >= 1000.0 && u < UNITS.len() - 1 {
        v /= 1000.0;
        u += 1;
    }
    if u == 0 {
        format!("{bytes} B")
    } else {
        format!("{v:.1} {}", UNITS[u])
    }
}

fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn")),
        )
        .with_writer(std::io::stderr)
        .init();
    let args = match parse_args() {
        Ok(a) => a,
        Err(e) => {
            if !e.is_empty() {
                eprintln!("iwr-models: {e}");
            }
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    let manifest = match &args.manifest {
        Some(p) => Manifest::load(p),
        None => Manifest::builtin(),
    };
    let manifest = match manifest {
        Ok(m) => m,
        Err(e) => {
            eprintln!("iwr-models: {e}");
            return ExitCode::FAILURE;
        }
    };
    let source = args.manifest.as_ref().map_or_else(
        || "built-in models.toml".to_owned(),
        |p| p.display().to_string(),
    );
    let dir = || {
        args.dir
            .clone()
            .or_else(default_models_dir)
            .ok_or("no data directory; pass --dir")
    };
    let ids: Vec<&str> = args.rest.iter().map(String::as_str).collect();

    let result: Result<bool, String> = match args.command.as_str() {
        "list" => dir()
            .map_err(str::to_owned)
            .and_then(|d| list(&manifest, &d)),
        "check-licences" | "check-licenses" => Ok(licences(&manifest, &source)),
        "check-remote" => remote(&manifest, &ids, &args),
        "fetch" => dir()
            .map_err(str::to_owned)
            .and_then(|d| fetch(&manifest, &ids, &d, &args)),
        "verify" => dir()
            .map_err(str::to_owned)
            .and_then(|d| verify(&manifest, &ids, &d)),
        "path" => dir()
            .map_err(str::to_owned)
            .and_then(|d| path(&manifest, &ids, &d)),
        other => {
            eprintln!("iwr-models: unknown command {other}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => {
            eprintln!("iwr-models: {e}");
            ExitCode::FAILURE
        }
    }
}

fn runtime() -> Result<tokio::runtime::Runtime, String> {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .map_err(|e| e.to_string())
}

fn list(manifest: &Manifest, dir: &std::path::Path) -> Result<bool, String> {
    println!("models dir: {}", dir.display());
    println!(
        "{:<28} {:<10} {:<15} {:>8}  {:<7} state",
        "id", "purpose", "licence", "size", "default"
    );
    for m in &manifest.models {
        let installed = model_dir(dir, m).exists();
        let state = if !installed {
            "not installed".to_owned()
        } else {
            let reports = verify_model(dir, m).map_err(|e| e.to_string())?;
            format!("{:?}", ModelState::of(&reports)).to_lowercase()
        };
        println!(
            "{:<28} {:<10} {:<15} {:>8}  {:<7} {state}",
            m.id,
            format!("{:?}", m.purpose).to_lowercase(),
            m.license,
            human(m.total_size()),
            if m.default_download { "yes" } else { "no" },
        );
    }
    Ok(true)
}

fn licences(manifest: &Manifest, source: &str) -> bool {
    let r = check_licences(manifest);
    println!(
        "licence check of {source}: {} models",
        manifest.models.len()
    );
    for m in &manifest.models {
        println!(
            "  {:<28} {:<15} commercial_use={:<5} default_download={}",
            m.id, m.license, m.commercial_use, m.default_download
        );
    }
    println!("default download set: {}", r.default_set.join(", "));
    for (id, w) in &r.warnings {
        println!("warning: {id}: {w}");
    }
    for (id, v) in &r.violations {
        println!("FAIL: {id}: {v}");
    }
    if r.passed() {
        println!("ok: no default download is non-commercial or has commercial_use = false");
    } else {
        println!("licence check FAILED: {} problem(s)", r.violations.len());
    }
    r.passed()
}

fn remote(manifest: &Manifest, ids: &[&str], args: &Args) -> Result<bool, String> {
    let models = select(manifest, ids).map_err(|e| e.to_string())?;
    let base = args
        .endpoints
        .first()
        .map_or(HUGGING_FACE, String::as_str)
        .to_owned();
    let rt = runtime()?;
    let downloader = Downloader::builder(std::env::temp_dir())
        .build()
        .map_err(|e| e.to_string())?;
    let checks = rt.block_on(check_remote(downloader.client(), &base, &models));
    let mut ok = true;
    for c in &checks {
        ok &= c.ok;
        println!(
            "{} {:<26} {:<48} {}",
            if c.ok { "ok  " } else { "FAIL" },
            c.model,
            c.what,
            c.detail
        );
    }
    println!(
        "{} checks against {base}: {} failed",
        checks.len(),
        checks.iter().filter(|c| !c.ok).count()
    );
    Ok(ok)
}

fn fetch(
    manifest: &Manifest,
    ids: &[&str],
    dir: &std::path::Path,
    args: &Args,
) -> Result<bool, String> {
    if ids.is_empty() {
        return Err("fetch needs at least one model id".into());
    }
    let mut builder = Downloader::for_manifest(dir, manifest);
    if !args.endpoints.is_empty() {
        builder = builder.endpoints(args.endpoints.iter().cloned());
    }
    for m in &args.mirrors {
        builder = builder.mirror(m.clone());
    }
    let downloader = builder.build().map_err(|e| e.to_string())?;
    println!("models dir: {}", dir.display());
    println!("endpoints: {}", downloader.endpoints().join(", "));
    let started = Instant::now();
    let mut last_report = Instant::now();
    let mut last_pct = u64::MAX;
    let mut on_progress = |p: &Progress<'_>| {
        let tag = format!("[{} {}/{}] {}", p.model, p.file_index, p.file_count, p.file);
        match &p.event {
            ProgressEvent::Bytes { done, total } => {
                let pct = done * 100 / (*total).max(1);
                if done == total || (pct != last_pct && last_report.elapsed().as_millis() >= 1000) {
                    println!("{tag}: {} / {} ({pct}%)", human(*done), human(*total));
                    last_report = Instant::now();
                    last_pct = pct;
                }
            }
            ProgressEvent::Request {
                endpoint,
                attempt,
                range_from,
            } => match range_from {
                Some(from) => println!(
                    "{tag}: GET {endpoint} (attempt {attempt}, resuming with Range: bytes={from}-)"
                ),
                None => println!("{tag}: GET {endpoint} (attempt {attempt})"),
            },
            ProgressEvent::AlreadyInstalled => println!("{tag}: already installed and verified"),
            ProgressEvent::Restarted { reason } => println!("{tag}: restarting: {reason}"),
            ProgressEvent::Retry { endpoint, error } => println!("{tag}: {endpoint}: {error}"),
            ProgressEvent::Waiting {
                endpoint,
                delay,
                rate_limited,
                retry_after,
            } => println!(
                "{tag}: {endpoint}: {}waiting {:.1} s before trying again{}",
                if *rate_limited { "rate limited; " } else { "" },
                delay.as_secs_f64(),
                retry_after.map_or(String::new(), |r| format!(
                    " (Retry-After: {} s)",
                    r.as_secs()
                ))
            ),
            ProgressEvent::Verifying => println!("{tag}: verifying SHA-256"),
            ProgressEvent::Rejected { reason } => println!("{tag}: REJECTED: {reason}"),
            ProgressEvent::Installed { path } => println!("{tag}: installed {}", path.display()),
        }
    };
    let rt = runtime()?;
    match rt.block_on(downloader.fetch(manifest, ids, &mut on_progress)) {
        Ok(models) => {
            for (id, files) in &models {
                println!("ok: {id}: {} file(s)", files.len());
            }
            println!("done in {:.1} s", started.elapsed().as_secs_f64());
            Ok(true)
        }
        Err(e) => Err(e.to_string()),
    }
}

fn verify(manifest: &Manifest, ids: &[&str], dir: &std::path::Path) -> Result<bool, String> {
    let explicit = !ids.is_empty();
    let models = select(manifest, ids).map_err(|e| e.to_string())?;
    println!("models dir: {}", dir.display());
    let mut ok = true;
    let mut checked = 0;
    for m in models {
        if !explicit && !model_dir(dir, m).exists() {
            continue;
        }
        checked += 1;
        let reports = verify_model(dir, m).map_err(|e| e.to_string())?;
        let state = ModelState::of(&reports);
        for r in &reports {
            let s = match &r.state {
                FileState::Ok => format!(
                    "ok ({} bytes, sha256 {})",
                    r.file.size,
                    &r.file.sha256[..16]
                ),
                FileState::Missing => "missing".to_owned(),
                FileState::Partial { bytes } => {
                    format!("missing ({bytes} bytes downloaded so far)")
                }
                FileState::WrongSize { actual } => {
                    format!("WRONG SIZE {actual}, expected {}", r.file.size)
                }
                FileState::HashMismatch { actual } => {
                    format!("HASH MISMATCH {actual}, expected {}", r.file.sha256)
                }
            };
            println!("  {}/{}: {s}", m.id, r.file.path);
        }
        println!("{}: {}", m.id, format!("{state:?}").to_lowercase());
        // A requested model must be complete; any model must not be corrupt.
        if state == ModelState::Corrupt || (explicit && state != ModelState::Installed) {
            ok = false;
        }
    }
    if checked == 0 {
        println!("no models installed");
    }
    Ok(ok)
}

fn path(manifest: &Manifest, ids: &[&str], dir: &std::path::Path) -> Result<bool, String> {
    let (id, file) = match ids {
        [id] => (*id, None),
        [id, file] => (*id, Some(*file)),
        _ => return Err("path takes ID [FILE]".into()),
    };
    let m = manifest
        .get(id)
        .ok_or_else(|| format!("unknown model {id:?}"))?;
    match file {
        None => println!("{}", model_dir(dir, m).display()),
        Some(f) => {
            let entry = m
                .files
                .iter()
                .find(|e| e.path == f)
                .ok_or_else(|| format!("{id} has no file {f:?}"))?;
            println!("{}", file_path(dir, m, entry).display());
        }
    }
    Ok(true)
}
