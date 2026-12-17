//! The `iwr-models` command line: exit codes and output for each command.

// Test helpers outside #[test] functions may panic too.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use std::path::Path;
use std::process::{Command, Output};

use support::*;

fn cli(args: &[&str]) -> Output {
    let out = Command::new(env!("CARGO_BIN_EXE_iwr-models"))
        .args(args)
        .env_remove("IWR_MODELS_DIR")
        .output()
        .unwrap();
    println!(
        "$ iwr-models {}\n{}{}[iwr-models exited with {}]",
        args.join(" "),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr),
        out.status.code().unwrap_or(-1)
    );
    out
}

fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn fixture(name: &str) -> String {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
        .display()
        .to_string()
}

#[test]
fn check_licences_passes_on_the_repo_manifest() {
    let out = cli(&["check-licences"]);
    assert_eq!(out.status.code(), Some(0));
    let s = stdout(&out);
    assert!(s.contains(
        "default download set: ppocrv6-tiny-det, ppocrv6-small-rec, korean-ppocrv5-mobile-rec"
    ));
    assert!(s.contains("warning: meikiocr-det: LGPL-3.0-only"));
    assert!(s.contains("ok: no default download"));

    // The file on disk and the copy built into the binary agree.
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../models.toml");
    let out = cli(&["--manifest", repo.to_str().unwrap(), "check-licences"]);
    assert_eq!(out.status.code(), Some(0));
}

#[test]
fn check_licences_fails_on_nc_or_non_commercial_defaults() {
    let out = cli(&["--manifest", &fixture("nc-default.toml"), "check-licences"]);
    assert_eq!(out.status.code(), Some(1));
    let s = stdout(&out);
    assert!(s.contains("FAIL: nllb-200-distilled-600m: default_download, but licence CC-BY-NC-4.0 is non-commercial"));
    assert!(
        s.contains("FAIL: nllb-200-distilled-600m: default_download, but commercial_use = false")
    );
    assert!(s.contains("FAIL: flag-says-no: default_download, but commercial_use = false"));
    assert!(!s.contains("FAIL: ok-default"));
    assert!(s.contains("licence check FAILED: 3 problem(s)"));
}

#[test]
fn usage_errors_exit_2() {
    assert_eq!(cli(&[]).status.code(), Some(2));
    assert_eq!(cli(&["frobnicate"]).status.code(), Some(2));
    assert_eq!(cli(&["--bogus", "list"]).status.code(), Some(2));
}

#[test]
fn list_and_path() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path().to_str().unwrap();
    let out = cli(&["list", "--dir", d]);
    assert_eq!(out.status.code(), Some(0));
    assert!(stdout(&out).contains("sugoi-14b-ultra-q4km"));
    let out = cli(&["path", "ppocrv6-tiny-det", "inference.onnx", "--dir", d]);
    assert_eq!(
        stdout(&out).trim(),
        dir.path()
            .join("ppocrv6-tiny-det")
            .join("2ba1506c0380b8f0b03dd142459aac66d4421f6c")
            .join("inference.onnx")
            .display()
            .to_string()
    );
    assert_eq!(cli(&["path", "nope", "--dir", d]).status.code(), Some(1));
}

#[test]
fn verify_with_nothing_installed() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path().to_str().unwrap();
    let out = cli(&["verify", "--dir", d]);
    assert_eq!(out.status.code(), Some(0));
    assert!(stdout(&out).contains("no models installed"));
    // Asking for a specific model that is not there is a failure.
    assert_eq!(
        cli(&["verify", "ppocrv6-tiny-det", "--dir", d])
            .status
            .code(),
        Some(1)
    );
}

#[test]
fn fetch_then_verify_then_corrupt() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let a = content(250_000, 31);
    let b = content(9_000, 32);
    let (a2, b2) = (a.clone(), b.clone());
    let server = rt.block_on(Server::start(move |r| {
        if r.path.ends_with("a.onnx") {
            Reply::file(&a2, r.range.as_deref(), true)
        } else {
            Reply::file(&b2, r.range.as_deref(), true)
        }
    }));
    let man = manifest(vec![
        model("cli-model", &[("a.onnx", &a)], &["cli-dep"]),
        model("cli-dep", &[("b.yml", &b)], &[]),
    ]);
    let dir = tempfile::tempdir().unwrap();
    let man_path = dir.path().join("models.toml");
    std::fs::write(&man_path, toml::to_string(&man).unwrap()).unwrap();
    let models = dir.path().join("models");
    let (mp, md) = (man_path.to_str().unwrap(), models.to_str().unwrap());

    let out = cli(&[
        "--manifest",
        mp,
        "fetch",
        "cli-model",
        "--dir",
        md,
        "--endpoint",
        &server.url,
    ]);
    assert_eq!(out.status.code(), Some(0));
    let s = stdout(&out);
    assert!(
        s.contains("ok: cli-dep: 1 file(s)") && s.contains("ok: cli-model: 1 file(s)"),
        "{s}"
    );

    let out = cli(&["--manifest", mp, "verify", "--dir", md]);
    assert_eq!(out.status.code(), Some(0));
    assert!(stdout(&out).contains("cli-model: installed"));

    let installed = models.join("cli-model").join(REVISION).join("a.onnx");
    let mut bytes = std::fs::read(&installed).unwrap();
    bytes[1000] ^= 0x55;
    std::fs::write(&installed, bytes).unwrap();
    let out = cli(&["--manifest", mp, "verify", "--dir", md]);
    assert_eq!(out.status.code(), Some(1));
    assert!(stdout(&out).contains("HASH MISMATCH"));
    assert!(stdout(&out).contains("cli-model: corrupt"));

    // fetch repairs it.
    let out = cli(&[
        "--manifest",
        mp,
        "fetch",
        "cli-model",
        "--dir",
        md,
        "--endpoint",
        &server.url,
    ]);
    assert_eq!(out.status.code(), Some(0));
    assert!(stdout(&out).contains("failed verification"));
    assert_eq!(
        cli(&["--manifest", mp, "verify", "--dir", md])
            .status
            .code(),
        Some(0)
    );
}

#[test]
fn fetch_offline_fails_with_a_clear_message() {
    // Port 1 refuses connections. A port taken from a released listener did
    // not: another test's mock server, started in parallel, was handed the
    // same port and answered (2026-12-02).
    let port = 1;
    let dir = tempfile::tempdir().unwrap();
    let out = cli(&[
        "fetch",
        "ppocrv6-tiny-det",
        "--dir",
        dir.path().to_str().unwrap(),
        "--endpoint",
        &format!("http://127.0.0.1:{port}"),
    ]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("are you offline?"));
}
