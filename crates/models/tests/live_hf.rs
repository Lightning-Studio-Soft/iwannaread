//! Live download from Hugging Face. Ignored by default; run with
//! `IWR_LIVE_NET=1 cargo test -p iwr-models --test live_hf -- --ignored --nocapture`.

use std::time::Instant;

use iwr_models::install::partial_path;
use iwr_models::verify::{ModelState, verify_model};
use iwr_models::{Downloader, Manifest, ProgressEvent, file_path};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "downloads from huggingface.co; set IWR_LIVE_NET=1"]
async fn fetch_pp_ocrv6_tiny_det_from_hugging_face() {
    if std::env::var("IWR_LIVE_NET").as_deref() != Ok("1") {
        eprintln!("IWR_LIVE_NET is not 1; skipping");
        return;
    }
    let manifest = Manifest::builtin().unwrap();
    let model = manifest.get("ppocrv6-tiny-det").unwrap().clone();
    let dir = tempfile::tempdir().unwrap();
    let dl = Downloader::for_manifest(dir.path(), &manifest)
        .build()
        .unwrap();
    println!("model: {} ({}@{})", model.id, model.repo, model.revision);
    println!("endpoints: {:?}", dl.endpoints());

    // 1. A fresh download.
    let started = Instant::now();
    let mut log = |p: &iwr_models::Progress<'_>| match &p.event {
        ProgressEvent::Bytes { done, total } if done == total => {
            println!("  {}: {done}/{total} bytes", p.file)
        }
        ProgressEvent::Bytes { .. } => {}
        e => println!("  {}: {e:?}", p.file),
    };
    let paths = dl.fetch_model(&model, &mut log).await.unwrap();
    println!("fresh download: {:.2} s", started.elapsed().as_secs_f64());
    let reports = verify_model(dir.path(), &model).unwrap();
    for r in &reports {
        println!(
            "  verify {}: {:?} (sha256 {})",
            r.file.path, r.state, r.file.sha256
        );
    }
    assert_eq!(ModelState::of(&reports), ModelState::Installed);

    // 2. Resume against the real CDN: keep the first 1,000,000 bytes of the
    //    ONNX file as a .partial and fetch again.
    let onnx = &model.files[0];
    let final_path = file_path(dir.path(), &model, onnx);
    assert_eq!(paths[0], final_path);
    let bytes = std::fs::read(&final_path).unwrap();
    std::fs::remove_file(&final_path).unwrap();
    std::fs::write(partial_path(&final_path), &bytes[..1_000_000]).unwrap();
    let mut first_done = None;
    let mut ranges = Vec::new();
    let mut log2 = |p: &iwr_models::Progress<'_>| match &p.event {
        ProgressEvent::Bytes { done, .. } => {
            first_done.get_or_insert(*done);
        }
        ProgressEvent::Request { range_from, .. } => {
            ranges.push(*range_from);
            println!("  {}: {:?}", p.file, p.event);
        }
        e => println!("  {}: {e:?}", p.file),
    };
    dl.fetch_model(&model, &mut log2).await.unwrap();
    println!(
        "resume: Range requests {ranges:?}; first progress after resume at byte {first_done:?}"
    );
    assert_eq!(ranges, [Some(1_000_000)]);
    let first = first_done.unwrap();
    assert!(
        first > 1_000_000 && first < onnx.size,
        "resumed, not restarted: {first}"
    );
    assert_eq!(std::fs::read(&final_path).unwrap(), bytes);
    assert_eq!(
        ModelState::of(&verify_model(dir.path(), &model).unwrap()),
        ModelState::Installed
    );
    println!("live check passed");
}
