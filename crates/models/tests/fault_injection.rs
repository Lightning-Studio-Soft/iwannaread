//! Downloader fault injection against a local HTTP server: truncation and
//! Range resume, corrupted bytes, 5xx and mirror failover, rate limits (429
//! with and without Retry-After), servers without Range support, wrong sizes,
//! offline endpoints, locking and dependencies.
//!
//! Run with `--nocapture --test-threads=1` for a readable transcript; each
//! test prints what the server saw and what the downloader reported.

// Test helpers outside #[test] functions may panic too.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use std::path::Path;
use std::time::Duration;

use iwr_models::download::AttemptError;
use iwr_models::install::partial_path;
use iwr_models::verify::{FileState, ModelState, verify_model};
use iwr_models::{DownloadError, Downloader, ProgressEvent, file_path};
use support::*;

fn downloader(root: &Path, endpoints: &[&str]) -> Downloader {
    Downloader::builder(root)
        .endpoints(endpoints.iter().copied())
        .no_proxy()
        .attempts_per_endpoint(3)
        .backoff(Duration::ZERO)
        .connect_timeout(Duration::from_secs(3))
        .read_timeout(Duration::from_secs(5))
        .build()
        .unwrap()
}

fn assert_no_leftovers(root: &Path, model: &iwr_models::ModelEntry) {
    for f in &model.files {
        let p = file_path(root, model, f);
        assert!(
            !partial_path(&p).exists(),
            "{} left behind",
            partial_path(&p).display()
        );
    }
}

fn header(name: &str) {
    println!("\n== {name}");
}

#[tokio::test]
async fn happy_path_installs_and_skips_verified_files() {
    header("happy path: two files, then a second fetch that downloads nothing");
    let a = content(300_000, 1);
    let b = content(50_000, 2);
    let (a2, b2) = (a.clone(), b.clone());
    let server = Server::start(move |r| {
        if r.path.ends_with("a.onnx") {
            Reply::file(&a2, r.range.as_deref(), true)
        } else {
            Reply::file(&b2, r.range.as_deref(), true)
        }
    })
    .await;
    let m = model("m", &[("a.onnx", &a), ("sub/b.yml", &b)], &[]);
    let dir = tempfile::tempdir().unwrap();
    let dl = downloader(dir.path(), &[&server.url]);
    let mut ev = Events::new();
    let paths = dl.fetch_model(&m, &mut |p| ev.record(p)).await.unwrap();
    server.print_log("server");
    ev.print();
    assert_eq!(std::fs::read(&paths[0]).unwrap(), a);
    assert_eq!(std::fs::read(&paths[1]).unwrap(), b);
    assert_eq!(
        paths[1],
        dir.path()
            .join("m")
            .join(REVISION)
            .join("sub")
            .join("b.yml")
    );
    assert!(ev.monotonic);
    assert_eq!(server.log().len(), 2);
    assert!(server.log().iter().all(|s| s.request.range.is_none()));
    assert_no_leftovers(dir.path(), &m);

    let mut again = Events::new();
    dl.fetch_model(&m, &mut |p| again.record(p)).await.unwrap();
    again.print();
    assert_eq!(server.log().len(), 2, "no new requests");
    assert_eq!(
        again
            .events
            .iter()
            .filter(|(_, e)| *e == ProgressEvent::AlreadyInstalled)
            .count(),
        2
    );
    let reports = verify_model(dir.path(), &m).unwrap();
    assert_eq!(ModelState::of(&reports), ModelState::Installed);
    println!("    result: installed, verified, second fetch made 0 requests");
}

#[tokio::test]
async fn truncated_response_resumes_with_range() {
    header("truncated response, then resume with Range on the same endpoint");
    let data = content(1_000_000, 3);
    let d2 = data.clone();
    let server = Server::start(move |r| {
        if r.n == 0 {
            Reply::file(&d2, None, true).cut(400_000)
        } else {
            Reply::file(&d2, r.range.as_deref(), true)
        }
    })
    .await;
    let m = model("m", &[("big.onnx", &data)], &[]);
    let dir = tempfile::tempdir().unwrap();
    let mut ev = Events::new();
    let paths = downloader(dir.path(), &[&server.url])
        .fetch_model(&m, &mut |p| ev.record(p))
        .await
        .unwrap();
    server.print_log("server");
    ev.print();
    let log = server.log();
    assert_eq!(log.len(), 2);
    assert_eq!(log[0].request.range, None);
    assert_eq!(log[1].request.range.as_deref(), Some("bytes=400000-"));
    assert_eq!(log[1].status, 206);
    assert!(ev.has(
        |e| matches!(e, ProgressEvent::Retry { error, .. } if error.contains("400000 of 1000000"))
    ));
    assert!(ev.has(|e| matches!(
        e,
        ProgressEvent::Request {
            range_from: Some(400_000),
            ..
        }
    )));
    assert_eq!(std::fs::read(&paths[0]).unwrap(), data);
    assert_no_leftovers(dir.path(), &m);
    println!("    result: resumed at byte 400000, hash verified");
}

#[tokio::test]
async fn partial_from_an_earlier_run_resumes() {
    header("a .partial left by a killed process resumes with Range");
    let data = content(500_000, 4);
    let d2 = data.clone();
    let server = Server::start(move |r| Reply::file(&d2, r.range.as_deref(), true)).await;
    let m = model("m", &[("f.bin", &data)], &[]);
    let dir = tempfile::tempdir().unwrap();
    let final_path = file_path(dir.path(), &m, &m.files[0]);
    std::fs::create_dir_all(final_path.parent().unwrap()).unwrap();
    std::fs::write(partial_path(&final_path), &data[..123_456]).unwrap();
    let mut ev = Events::new();
    downloader(dir.path(), &[&server.url])
        .fetch_model(&m, &mut |p| ev.record(p))
        .await
        .unwrap();
    server.print_log("server");
    ev.print();
    let log = server.log();
    assert_eq!(log.len(), 1);
    assert_eq!(log[0].request.range.as_deref(), Some("bytes=123456-"));
    assert_eq!(log[0].body_sent, 500_000 - 123_456);
    assert_eq!(std::fs::read(&final_path).unwrap(), data);
    println!(
        "    result: fetched only the missing {} bytes",
        500_000 - 123_456
    );
}

#[tokio::test]
async fn corrupted_byte_is_rejected_and_removed() {
    header("one corrupted byte: hash mismatch, file removed, error");
    let data = content(200_000, 5);
    let d2 = data.clone();
    let server =
        Server::start(move |r| Reply::file(&d2, r.range.as_deref(), true).corrupt(777)).await;
    let m = model("m", &[("f.onnx", &data)], &[]);
    let dir = tempfile::tempdir().unwrap();
    let mut ev = Events::new();
    let err = downloader(dir.path(), &[&server.url])
        .fetch_model(&m, &mut |p| ev.record(p))
        .await
        .unwrap_err();
    server.print_log("server");
    ev.print();
    println!("    error: {err}");
    assert!(err.is_hash_mismatch(), "{err:?}");
    assert!(
        matches!(&err.attempts()[0].1, AttemptError::HashMismatch { expected, .. } if *expected == m.files[0].sha256)
    );
    assert!(ev.has(|e| matches!(e, ProgressEvent::Rejected { .. })));
    let p = file_path(dir.path(), &m, &m.files[0]);
    assert!(!p.exists(), "never installed");
    assert!(!partial_path(&p).exists(), "corrupt download deleted");
    assert_eq!(
        server.log().len(),
        1,
        "a corrupt file is not retried from the same source"
    );
}

#[tokio::test]
async fn corrupted_source_falls_back_to_a_good_mirror() {
    header("corrupt primary, good mirror");
    let data = content(150_000, 6);
    let (d1, d2) = (data.clone(), data.clone());
    let bad = Server::start(move |r| Reply::file(&d1, r.range.as_deref(), true).corrupt(1)).await;
    let good = Server::start(move |r| Reply::file(&d2, r.range.as_deref(), true)).await;
    let m = model("m", &[("f.onnx", &data)], &[]);
    let dir = tempfile::tempdir().unwrap();
    let mut ev = Events::new();
    let paths = downloader(dir.path(), &[&bad.url, &good.url])
        .fetch_model(&m, &mut |p| ev.record(p))
        .await
        .unwrap();
    bad.print_log("primary");
    good.print_log("mirror ");
    ev.print();
    assert_eq!(std::fs::read(&paths[0]).unwrap(), data);
    assert_eq!(
        good.log()[0].request.range,
        None,
        "the mirror starts from zero"
    );
}

#[tokio::test]
async fn server_500_fails_over_to_mirror() {
    header("primary answers 500 every time: 3 attempts, then the mirror");
    let data = content(80_000, 7);
    let d2 = data.clone();
    let primary = Server::start(|_| Reply::status(500)).await;
    let mirror = Server::start(move |r| Reply::file(&d2, r.range.as_deref(), true)).await;
    let m = model("m", &[("f.onnx", &data)], &[]);
    let dir = tempfile::tempdir().unwrap();
    let mut ev = Events::new();
    let paths = downloader(dir.path(), &[&primary.url, &mirror.url])
        .fetch_model(&m, &mut |p| ev.record(p))
        .await
        .unwrap();
    primary.print_log("primary");
    mirror.print_log("mirror ");
    ev.print();
    assert_eq!(primary.log().len(), 3);
    assert_eq!(mirror.log().len(), 1);
    assert_eq!(std::fs::read(&paths[0]).unwrap(), data);
}

#[tokio::test]
async fn transient_500_recovers_on_the_same_endpoint() {
    header("one 503, then success from the same endpoint");
    let data = content(60_000, 8);
    let d2 = data.clone();
    let server = Server::start(move |r| {
        if r.n == 0 {
            Reply::status(503)
        } else {
            Reply::file(&d2, r.range.as_deref(), true)
        }
    })
    .await;
    let m = model("m", &[("f.onnx", &data)], &[]);
    let dir = tempfile::tempdir().unwrap();
    let mut ev = Events::new();
    downloader(dir.path(), &[&server.url])
        .fetch_model(&m, &mut |p| ev.record(p))
        .await
        .unwrap();
    server.print_log("server");
    ev.print();
    assert_eq!(server.log().len(), 2);
}

#[tokio::test]
async fn not_found_moves_to_the_mirror_at_once() {
    header("404 on the primary: no retries there, straight to the mirror");
    let data = content(10_000, 9);
    let d2 = data.clone();
    let primary = Server::start(|_| Reply::status(404)).await;
    let mirror = Server::start(move |r| Reply::file(&d2, r.range.as_deref(), true)).await;
    let m = model("m", &[("f.onnx", &data)], &[]);
    let dir = tempfile::tempdir().unwrap();
    let mut ev = Events::new();
    downloader(dir.path(), &[&primary.url, &mirror.url])
        .fetch_model(&m, &mut |p| ev.record(p))
        .await
        .unwrap();
    primary.print_log("primary");
    mirror.print_log("mirror ");
    ev.print();
    assert_eq!(primary.log().len(), 1);
}

#[tokio::test]
async fn server_without_range_support_restarts_cleanly() {
    header("server ignores Range (200 with the whole file) while a .partial exists");
    let data = content(400_000, 10);
    let d2 = data.clone();
    let server = Server::start(move |r| Reply::file(&d2, r.range.as_deref(), false)).await;
    let m = model("m", &[("f.onnx", &data)], &[]);
    let dir = tempfile::tempdir().unwrap();
    let final_path = file_path(dir.path(), &m, &m.files[0]);
    std::fs::create_dir_all(final_path.parent().unwrap()).unwrap();
    std::fs::write(partial_path(&final_path), &data[..200_000]).unwrap();
    let mut ev = Events::new();
    downloader(dir.path(), &[&server.url])
        .fetch_model(&m, &mut |p| ev.record(p))
        .await
        .unwrap();
    server.print_log("server");
    ev.print();
    let log = server.log();
    assert_eq!(log[0].request.range.as_deref(), Some("bytes=200000-"));
    assert_eq!(log[0].status, 200);
    assert!(ev.has(
        |e| matches!(e, ProgressEvent::Restarted { reason } if reason.contains("ignored Range"))
    ));
    let got = std::fs::read(&final_path).unwrap();
    assert_eq!(got.len(), data.len(), "no duplicated prefix");
    assert_eq!(got, data);
}

#[tokio::test]
async fn server_without_range_support_survives_a_truncated_transfer() {
    header("no Range support and the first transfer is cut: start over, succeed");
    let data = content(400_000, 11);
    let d2 = data.clone();
    let server = Server::start(move |r| {
        let reply = Reply::file(&d2, r.range.as_deref(), false);
        if r.n == 0 { reply.cut(300_000) } else { reply }
    })
    .await;
    let m = model("m", &[("f.onnx", &data)], &[]);
    let dir = tempfile::tempdir().unwrap();
    let mut ev = Events::new();
    let paths = downloader(dir.path(), &[&server.url])
        .fetch_model(&m, &mut |p| ev.record(p))
        .await
        .unwrap();
    server.print_log("server");
    ev.print();
    let log = server.log();
    assert_eq!(log.len(), 2);
    assert_eq!(log[1].request.range.as_deref(), Some("bytes=300000-"));
    assert_eq!(log[1].status, 200);
    assert_eq!(std::fs::read(&paths[0]).unwrap(), data);
}

#[tokio::test]
async fn server_that_always_truncates_without_range_gives_up() {
    header("no Range support and every transfer is cut at the same point: bounded retries");
    let data = content(100_000, 12);
    let d2 = data.clone();
    let server =
        Server::start(move |r| Reply::file(&d2, r.range.as_deref(), false).cut(50_000)).await;
    let m = model("m", &[("f.onnx", &data)], &[]);
    let dir = tempfile::tempdir().unwrap();
    let mut ev = Events::new();
    let err = downloader(dir.path(), &[&server.url])
        .fetch_model(&m, &mut |p| ev.record(p))
        .await
        .unwrap_err();
    server.print_log("server");
    ev.print();
    println!("    error: {err}");
    assert!(matches!(err, DownloadError::Failed { .. }));
    assert_eq!(
        server.log().len(),
        4,
        "1 attempt that made progress + 3 that did not"
    );
}

#[tokio::test]
async fn wrong_content_range_starts_over() {
    header("206 with a Content-Range that does not start where we asked");
    let data = content(300_000, 13);
    let d2 = data.clone();
    let server = Server::start(move |r| {
        if r.n == 0 {
            // Claims to resume but sends from byte 0.
            Reply::file(&d2, None, true)
                .header(
                    "Content-Range",
                    &format!("bytes 0-{}/{}", d2.len() - 1, d2.len()),
                )
                .with_status(206)
        } else {
            Reply::file(&d2, r.range.as_deref(), true)
        }
    })
    .await;
    let m = model("m", &[("f.onnx", &data)], &[]);
    let dir = tempfile::tempdir().unwrap();
    let final_path = file_path(dir.path(), &m, &m.files[0]);
    std::fs::create_dir_all(final_path.parent().unwrap()).unwrap();
    std::fs::write(partial_path(&final_path), &data[..100_000]).unwrap();
    let mut ev = Events::new();
    downloader(dir.path(), &[&server.url])
        .fetch_model(&m, &mut |p| ev.record(p))
        .await
        .unwrap();
    server.print_log("server");
    ev.print();
    let log = server.log();
    assert_eq!(log[0].request.range.as_deref(), Some("bytes=100000-"));
    assert_eq!(log[1].request.range, None, "restarted from zero");
    assert_eq!(std::fs::read(&final_path).unwrap(), data);
}

#[tokio::test]
async fn wrong_size_and_oversized_bodies_are_rejected() {
    header("Content-Length disagrees with the manifest; body longer than the manifest size");
    let data = content(50_000, 14);
    let mut longer = data.clone();
    longer.extend_from_slice(b"trailing garbage");
    let l2 = longer.clone();
    let wrong_len = Server::start(move |_| Reply::file(&l2, None, false)).await;
    let l3 = longer.clone();
    let no_len = Server::start(move |_| Reply::file(&l3, None, false).without_length()).await;
    let m = model("m", &[("f.onnx", &data)], &[]);
    let dir = tempfile::tempdir().unwrap();
    let mut ev = Events::new();
    let err = downloader(dir.path(), &[&wrong_len.url, &no_len.url])
        .fetch_model(&m, &mut |p| ev.record(p))
        .await
        .unwrap_err();
    wrong_len.print_log("content-length");
    no_len.print_log("no-length     ");
    ev.print();
    println!("    error: {err}");
    let attempts = err.attempts();
    assert!(matches!(
        attempts[0].1,
        AttemptError::SizeMismatch {
            expected: 50_000,
            advertised: 50_016
        }
    ));
    assert!(matches!(
        attempts[1].1,
        AttemptError::TooLarge { expected: 50_000 }
    ));
    assert_no_leftovers(dir.path(), &m);
    assert!(!file_path(dir.path(), &m, &m.files[0]).exists());
}

/// A server that answers each request from `reply` and records when it
/// was asked, so a test can measure the waits between tries.
async fn timed_server(
    reply: impl Fn(&Request) -> Reply + Send + Sync + 'static,
) -> (
    Server,
    std::sync::Arc<std::sync::Mutex<Vec<std::time::Instant>>>,
) {
    let times: std::sync::Arc<std::sync::Mutex<Vec<std::time::Instant>>> = Default::default();
    let t2 = times.clone();
    let server = Server::start(move |r| {
        t2.lock().unwrap().push(std::time::Instant::now());
        reply(r)
    })
    .await;
    (server, times)
}

fn gaps(times: &[std::time::Instant]) -> Vec<Duration> {
    times.windows(2).map(|w| w[1] - w[0]).collect()
}

fn waits(ev: &Events) -> Vec<(Duration, bool, Option<Duration>)> {
    ev.events
        .iter()
        .filter_map(|(_, e)| match e {
            ProgressEvent::Waiting {
                delay,
                rate_limited,
                retry_after,
                ..
            } => Some((*delay, *rate_limited, *retry_after)),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn rate_limit_with_retry_after_waits_as_asked_then_succeeds() {
    header("429 with Retry-After: 1, then success: one announced 1 s wait, then the file");
    let data = content(40_000, 30);
    let d2 = data.clone();
    let (server, times) = timed_server(move |r| {
        if r.n == 0 {
            Reply::status(429).header("Retry-After", "1")
        } else {
            Reply::file(&d2, r.range.as_deref(), true)
        }
    })
    .await;
    let m = model("m", &[("f.onnx", &data)], &[]);
    let dir = tempfile::tempdir().unwrap();
    let mut ev = Events::new();
    // Backoff zero: the 1 s wait can only come from Retry-After.
    let paths = downloader(dir.path(), &[&server.url])
        .fetch_model(&m, &mut |p| ev.record(p))
        .await
        .unwrap();
    server.print_log("server");
    ev.print();
    let gaps = gaps(&times.lock().unwrap());
    println!("    gaps between requests: {gaps:?}");
    assert_eq!(server.log().len(), 2);
    assert_eq!(
        waits(&ev),
        [(Duration::from_secs(1), true, Some(Duration::from_secs(1)))]
    );
    assert!(gaps[0] >= Duration::from_secs(1), "{gaps:?}");
    assert_eq!(std::fs::read(&paths[0]).unwrap(), data);
    assert_no_leftovers(dir.path(), &m);
}

#[tokio::test]
async fn rate_limit_without_retry_after_backs_off_exponentially_then_succeeds() {
    header(
        "429 four times without Retry-After, then success: more tries than for a 500, growing waits",
    );
    let data = content(40_000, 31);
    let d2 = data.clone();
    let (server, times) = timed_server(move |r| {
        if r.n < 4 {
            Reply::status(429)
        } else {
            Reply::file(&d2, r.range.as_deref(), true)
        }
    })
    .await;
    let m = model("m", &[("f.onnx", &data)], &[]);
    let dir = tempfile::tempdir().unwrap();
    let mut ev = Events::new();
    let base = Duration::from_millis(40);
    // attempts_per_endpoint stays 3: a 500 would have given up after three.
    let paths = Downloader::builder(dir.path())
        .endpoints([server.url.as_str()])
        .no_proxy()
        .attempts_per_endpoint(3)
        .backoff(base)
        .build()
        .unwrap()
        .fetch_model(&m, &mut |p| ev.record(p))
        .await
        .unwrap();
    server.print_log("server");
    ev.print();
    let gaps = gaps(&times.lock().unwrap());
    println!("    gaps between requests: {gaps:?}");
    assert_eq!(server.log().len(), 5);
    let w = waits(&ev);
    assert_eq!(w.len(), 4);
    for (i, (delay, limited, ra)) in w.iter().enumerate() {
        let exp = base * (1 << i);
        assert!(*limited && ra.is_none(), "{w:?}");
        // Exponential, plus up to a quarter of jitter.
        assert!(
            *delay >= exp && *delay <= exp + exp / 4,
            "wait {i}: {delay:?}"
        );
        assert!(gaps[i] >= *delay, "gap {i}: {:?} < {delay:?}", gaps[i]);
    }
    assert_eq!(std::fs::read(&paths[0]).unwrap(), data);
}

#[tokio::test]
async fn rate_limit_that_does_not_end_gives_up_without_spinning() {
    header(
        "429 forever: Retry-After 3600 gives up at once; Retry-After 0 is floored; a bounded number of tries",
    );
    let data = content(10_000, 32);
    let (long, _) = timed_server(|_| Reply::status(429).header("Retry-After", "3600")).await;
    let (zero, times) = timed_server(|_| Reply::status(429).header("Retry-After", "0")).await;
    let m = model("m", &[("f.onnx", &data)], &[]);
    let dir = tempfile::tempdir().unwrap();
    let mut ev = Events::new();
    let started = std::time::Instant::now();
    let err = Downloader::builder(dir.path())
        .endpoints([long.url.as_str(), zero.url.as_str()])
        .no_proxy()
        .rate_limit_attempts(4)
        .backoff(Duration::from_millis(50))
        .build()
        .unwrap()
        .fetch_model(&m, &mut |p| ev.record(p))
        .await
        .unwrap_err();
    long.print_log("long");
    zero.print_log("zero");
    ev.print();
    let gaps = gaps(&times.lock().unwrap());
    println!("    error after {:?}: {err}", started.elapsed());
    println!("    gaps between requests to `zero`: {gaps:?}");
    // Retry-After longer than the 5-minute budget: no waiting, next endpoint.
    assert_eq!(long.log().len(), 1);
    assert!(err.to_string().contains("asked to wait 3600 s"), "{err}");
    // Retry-After: 0: four tries, each wait at least the 50 ms base.
    assert_eq!(zero.log().len(), 4);
    assert_eq!(gaps.len(), 3);
    assert!(
        gaps.iter().all(|g| *g >= Duration::from_millis(50)),
        "{gaps:?}"
    );
    assert!(err.is_rate_limited() && !err.is_offline(), "{err:?}");
    assert!(started.elapsed() < Duration::from_secs(10));
    assert!(!file_path(dir.path(), &m, &m.files[0]).exists());
}

#[tokio::test]
async fn offline_is_reported_as_offline() {
    header("offline: a refused port and an unresolvable host");
    // Port 1 refuses connections. A port taken from a released listener can be
    // handed to another test's server running in parallel.
    let port = 1;
    let refused = format!("http://127.0.0.1:{port}");
    let m = model("m", &[("f.onnx", &content(1000, 15))], &[]);
    let dir = tempfile::tempdir().unwrap();
    let mut ev = Events::new();
    let started = std::time::Instant::now();
    let err = downloader(dir.path(), &[&refused, "http://iwr-download-test.invalid"])
        .fetch_model(&m, &mut |p| ev.record(p))
        .await
        .unwrap_err();
    ev.print();
    println!("    error after {:?}: {err}", started.elapsed());
    assert!(err.is_offline(), "{err:?}");
    assert_eq!(err.attempts().len(), 6, "3 attempts per endpoint");
    assert!(
        err.attempts()
            .iter()
            .all(|(_, e)| matches!(e, AttemptError::Connect(_)))
    );
    assert!(err.to_string().contains("are you offline"));
    assert_no_leftovers(dir.path(), &m);
    assert!(!file_path(dir.path(), &m, &m.files[0]).exists());
}

#[tokio::test]
async fn corrupted_installed_file_is_downloaded_again() {
    header("an installed file was damaged on disk: verify, delete, re-download");
    let data = content(70_000, 16);
    let d2 = data.clone();
    let server = Server::start(move |r| Reply::file(&d2, r.range.as_deref(), true)).await;
    let m = model("m", &[("f.onnx", &data)], &[]);
    let dir = tempfile::tempdir().unwrap();
    let dl = downloader(dir.path(), &[&server.url]);
    let paths = dl.fetch_model(&m, &mut |_| {}).await.unwrap();
    let mut bytes = std::fs::read(&paths[0]).unwrap();
    bytes[42] ^= 1;
    std::fs::write(&paths[0], &bytes).unwrap();
    assert!(matches!(
        verify_model(dir.path(), &m).unwrap()[0].state,
        FileState::HashMismatch { .. }
    ));
    let mut ev = Events::new();
    dl.fetch_model(&m, &mut |p| ev.record(p)).await.unwrap();
    server.print_log("server");
    ev.print();
    assert!(ev.has(|e| matches!(e, ProgressEvent::Restarted { reason } if reason.contains("failed verification"))));
    assert_eq!(std::fs::read(&paths[0]).unwrap(), data);
    assert_eq!(server.log().len(), 2);
}

#[tokio::test]
async fn a_second_process_cannot_download_the_same_model() {
    header("the per-model lock refuses a concurrent download");
    let data = content(1_000, 17);
    let m = model("m", &[("f.onnx", &data)], &[]);
    let dir = tempfile::tempdir().unwrap();
    let lock_dir = iwr_models::model_dir(dir.path(), &m);
    std::fs::create_dir_all(&lock_dir).unwrap();
    let lock = std::fs::File::create(lock_dir.join(".lock")).unwrap();
    lock.lock().unwrap();
    let err = downloader(dir.path(), &["http://127.0.0.1:9"])
        .fetch_model(&m, &mut |_| {})
        .await
        .unwrap_err();
    println!("    error: {err}");
    assert!(matches!(err, DownloadError::Busy { .. }), "{err:?}");
}

#[tokio::test]
async fn dependencies_are_fetched_first() {
    header("requires: fetching a model fetches its dependency first");
    let a = content(5_000, 18);
    let b = content(6_000, 19);
    let (a2, b2) = (a.clone(), b.clone());
    let server = Server::start(move |r| {
        if r.path.ends_with("a.bin") {
            Reply::file(&a2, None, true)
        } else {
            Reply::file(&b2, None, true)
        }
    })
    .await;
    let man = manifest(vec![
        model("main", &[("a.bin", &a)], &["dep"]),
        model("dep", &[("b.bin", &b)], &[]),
    ]);
    let dir = tempfile::tempdir().unwrap();
    let got = downloader(dir.path(), &[&server.url])
        .fetch(&man, &["main"], &mut |_| {})
        .await
        .unwrap();
    server.print_log("server");
    let order: Vec<_> = got.iter().map(|(id, _)| id.as_str()).collect();
    assert_eq!(order, ["dep", "main"]);
    assert_eq!(server.log()[0].request.path, url_path("b.bin"));
}

#[test]
fn verify_reports_each_kind_of_damage() {
    header("verify: ok, wrong size, hash mismatch, missing, partial");
    let files: Vec<(String, Vec<u8>)> = (0..5)
        .map(|i| (format!("f{i}"), content(1000 + i, 20 + i as u64)))
        .collect();
    let refs: Vec<(&str, &[u8])> = files
        .iter()
        .map(|(p, c)| (p.as_str(), c.as_slice()))
        .collect();
    let m = model("m", &refs, &[]);
    let dir = tempfile::tempdir().unwrap();
    for (f, (_, c)) in m.files.iter().zip(&files) {
        let p = file_path(dir.path(), &m, f);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, c).unwrap();
    }
    let p = |i: usize| file_path(dir.path(), &m, &m.files[i]);
    std::fs::write(p(1), &files[1].1[..10]).unwrap();
    let mut flipped = files[2].1.clone();
    flipped[0] ^= 1;
    std::fs::write(p(2), &flipped).unwrap();
    std::fs::remove_file(p(3)).unwrap();
    std::fs::rename(p(4), partial_path(&p(4))).unwrap();
    let states: Vec<_> = verify_model(dir.path(), &m)
        .unwrap()
        .into_iter()
        .map(|r| r.state)
        .collect();
    println!("    {states:?}");
    assert_eq!(states[0], FileState::Ok);
    assert_eq!(states[1], FileState::WrongSize { actual: 10 });
    assert!(matches!(states[2], FileState::HashMismatch { .. }));
    assert_eq!(states[3], FileState::Missing);
    assert_eq!(states[4], FileState::Partial { bytes: 1004 });
}

#[tokio::test]
async fn an_exact_address_downloads_resumes_and_verifies_to_the_place_asked() {
    header("fetch_url: one address that is not the Hugging Face layout");
    let body = content(200_000, 7);
    let want = sha256_hex(&body);
    let b2 = body.clone();
    // The first answer is cut short, so the file arrives by a Range resume.
    let server = Server::start(move |r| {
        let reply = Reply::file(&b2, r.range.as_deref(), true);
        if r.range.is_none() {
            reply.cut(60_000)
        } else {
            reply
        }
    })
    .await;
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("out").join("asset.zip");
    let url = format!("{}/releases/download/b1/asset.zip", server.url);
    let dl = downloader(dir.path(), &["http://unused.invalid"]);
    let mut ev = Events::new();
    let got = dl
        .fetch_url(&url, &dest, body.len() as u64, &want, &mut |p| ev.record(p))
        .await
        .unwrap();
    server.print_log("server");
    ev.print();
    assert_eq!(got, dest);
    assert_eq!(std::fs::read(&dest).unwrap(), body);
    assert!(!partial_path(&dest).exists());
    assert!(
        server
            .log()
            .iter()
            .all(|s| s.request.path.starts_with("/releases/download/b1/"))
    );
    // A second call finds the verified file and fetches nothing.
    let before = server.log().len();
    let mut ev = Events::new();
    dl.fetch_url(&url, &dest, body.len() as u64, &want, &mut |p| ev.record(p))
        .await
        .unwrap();
    assert!(ev.has(|e| matches!(e, ProgressEvent::AlreadyInstalled)));
    assert_eq!(server.log().len(), before);
    // The wrong hash is refused and nothing is left.
    let other = dir.path().join("bad.zip");
    let err = dl
        .fetch_url(
            &url,
            &other,
            body.len() as u64,
            &sha256_hex(b"x"),
            &mut |_| {},
        )
        .await
        .unwrap_err();
    assert!(err.is_hash_mismatch(), "{err}");
    assert!(!other.exists() && !partial_path(&other).exists());
}
