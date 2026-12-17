//! `check-remote` against a fake Hugging Face API: it must flag a wrong
//! revision, licence, size, LFS hash, non-LFS hash and a missing file.

// Test helpers outside #[test] functions may panic too.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use iwr_models::Downloader;
use iwr_models::remote::check_remote;
use support::*;

#[tokio::test]
async fn flags_every_kind_of_mismatch() {
    let good_lfs = content(1000, 41);
    let good_small = content(100, 42);
    let served_small = content(100, 43); // differs from what the manifest records
    let mut m = model(
        "m",
        &[
            ("lfs-ok.onnx", &good_lfs),
            ("lfs-bad.onnx", &good_lfs),
            ("small-ok.yml", &good_small),
            ("small-bad.yml", &good_small),
            ("wrong-size.bin", &good_lfs),
            ("missing.bin", &good_lfs),
        ],
        &[],
    );
    m.license = "MIT".into();
    let api = serde_json::json!({
        "sha": REVISION,
        "cardData": { "license": "cc-by-nc-4.0" },
        "siblings": [
            { "rfilename": "lfs-ok.onnx", "size": 1000, "lfs": { "sha256": sha256_hex(&good_lfs), "size": 1000 } },
            { "rfilename": "lfs-bad.onnx", "size": 1000, "lfs": { "sha256": "0".repeat(64), "size": 1000 } },
            { "rfilename": "small-ok.yml", "size": 100 },
            { "rfilename": "small-bad.yml", "size": 100 },
            { "rfilename": "wrong-size.bin", "size": 999, "lfs": { "sha256": sha256_hex(&good_lfs), "size": 999 } },
        ]
    })
    .to_string()
    .into_bytes();
    let (s_ok, s_bad) = (good_small.clone(), served_small.clone());
    let server = Server::start(move |r| {
        if r.path.starts_with("/api/models/") {
            Reply::file(&api, None, false)
        } else if r.path.ends_with("small-ok.yml") {
            Reply::file(&s_ok, None, false)
        } else if r.path.ends_with("small-bad.yml") {
            Reply::file(&s_bad, None, false)
        } else {
            Reply::status(404)
        }
    })
    .await;
    let dl = Downloader::builder(std::env::temp_dir())
        .no_proxy()
        .build()
        .unwrap();
    let checks = check_remote(dl.client(), &server.url, &[&m]).await;
    for c in &checks {
        println!(
            "{} {:<22} {}",
            if c.ok { "ok  " } else { "FAIL" },
            c.what,
            c.detail
        );
    }
    let status = |what: &str| checks.iter().find(|c| c.what == what).map(|c| c.ok);
    assert_eq!(status("revision"), Some(true));
    assert_eq!(status("licence"), Some(false));
    assert_eq!(status("file lfs-ok.onnx"), Some(true));
    assert_eq!(status("file lfs-bad.onnx"), Some(false));
    assert_eq!(status("file small-ok.yml"), Some(true));
    assert_eq!(status("file small-bad.yml"), Some(false));
    assert_eq!(status("file wrong-size.bin"), Some(false));
    assert_eq!(status("file missing.bin"), Some(false));
    assert!(server.log()[0].request.path.ends_with("?blobs=true"));
}

#[tokio::test]
async fn an_unknown_revision_is_a_failure() {
    let m = model("m", &[("f", &content(10, 44))], &[]);
    let server = Server::start(|_| Reply::status(404)).await;
    let dl = Downloader::builder(std::env::temp_dir())
        .no_proxy()
        .build()
        .unwrap();
    let checks = check_remote(dl.client(), &server.url, &[&m]).await;
    assert_eq!(checks.len(), 1);
    assert!(!checks[0].ok && checks[0].what == "api", "{checks:?}");
}

/// transformers.js exports (Xenova/opus-mt-ja-en) carry no licence on their
/// card, only `base_model`: the base model's card is checked instead.
#[tokio::test]
async fn a_card_without_a_licence_answers_to_its_base_model() {
    let file = content(10, 45);
    let mut m = model("m", &[("f", &file)], &[]);
    m.license = "Apache-2.0".into();
    let export = |base: &str| {
        serde_json::json!({
            "sha": REVISION,
            "cardData": { "base_model": base, "library_name": "transformers.js" },
            "siblings": [{ "rfilename": "f", "size": 10 }]
        })
        .to_string()
        .into_bytes()
    };
    let (good, nc_export) = (export("Org/good-base"), export("Org/nc-base"));
    let base_card = |licence: &str| {
        serde_json::json!({ "cardData": { "license": licence } })
            .to_string()
            .into_bytes()
    };
    let (apache, nc) = (base_card("apache-2.0"), base_card("cc-by-nc-4.0"));
    let served = file.clone();
    let server = Server::start(move |r| {
        let p = r.path.as_str();
        if p.starts_with("/api/models/Org/good-base") {
            Reply::file(&apache, None, false)
        } else if p.starts_with("/api/models/Org/nc-base") {
            Reply::file(&nc, None, false)
        } else if p.starts_with("/api/models/good/") {
            Reply::file(&good, None, false)
        } else if p.starts_with("/api/models/nc/") {
            Reply::file(&nc_export, None, false)
        } else if p.ends_with("/f") {
            Reply::file(&served, None, false)
        } else {
            Reply::status(404)
        }
    })
    .await;
    let dl = Downloader::builder(std::env::temp_dir())
        .no_proxy()
        .build()
        .unwrap();
    let licence = |checks: Vec<iwr_models::remote::RemoteCheck>| {
        checks.into_iter().find(|c| c.what == "licence").unwrap()
    };
    m.repo = "good/export".into();
    let c = licence(check_remote(dl.client(), &server.url, &[&m]).await);
    assert!(c.ok, "{c:?}");
    assert!(c.detail.contains("base model Org/good-base"), "{c:?}");
    m.repo = "nc/export".into();
    let c = licence(check_remote(dl.client(), &server.url, &[&m]).await);
    assert!(!c.ok, "{c:?}");
}
