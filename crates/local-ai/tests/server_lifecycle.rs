#![allow(clippy::unwrap_used, clippy::expect_used)]
//! The managed llama-server against the fake: start, health, crash,
//! restart, give up, and no child left.

mod common;
use common::*;
use iwr_local_ai::server::{Event, Managed, Spec};
use std::sync::mpsc;
use std::time::Duration;

fn start(
    directives: &str,
    health_timeout: Duration,
) -> (Managed, mpsc::Receiver<Event>, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let model = fake_model(dir.path(), "m.gguf", directives);
    let mut spec = Spec::new(fake_llama(), model, dir.path().join("llama.log"));
    spec.health_timeout = health_timeout;
    let (tx, rx) = mpsc::channel();
    let m = Managed::start(spec, move |e| {
        let _ = tx.send(e);
    })
    .unwrap();
    (m, rx, dir)
}

fn next(rx: &mpsc::Receiver<Event>) -> Event {
    rx.recv_timeout(Duration::from_secs(20)).expect("an event")
}

#[test]
fn it_comes_up_answers_and_leaves_no_child() {
    let (mut m, rx, _d) = start("startup_ms=300", Duration::from_secs(20));
    let Event::Ready { url } = next(&rx) else {
        panic!("not ready")
    };
    assert!(
        url.starts_with("http://127.0.0.1:") && url.ends_with("/v1"),
        "{url}"
    );
    let models = iwr_local_ai::detect::list_models(&url, None).unwrap();
    assert_eq!(models, ["fake"]);
    let pid = m.pid().expect("a child");
    // Whether the child lives is read from /proc, so only on Linux.
    let linux = cfg!(target_os = "linux");
    assert!(!linux || alive(pid));
    m.stop();
    assert!(!linux || !alive(pid), "the child outlived stop()");
}

#[test]
fn dropping_it_kills_the_child_too() {
    let (m, rx, _d) = start("", Duration::from_secs(20));
    assert!(matches!(next(&rx), Event::Ready { .. }));
    let pid = m.pid().unwrap();
    drop(m);
    if cfg!(target_os = "linux") {
        assert!(wait_until(5, || !alive(pid)));
    }
}

#[test]
fn a_crash_is_restarted_once_and_it_comes_back() {
    let (m, rx, _d) = start(
        "die_after_ms=300\ndie_first_only=1",
        Duration::from_secs(20),
    );
    assert!(matches!(next(&rx), Event::Ready { .. }));
    let Event::Restarting { reason } = next(&rx) else {
        panic!("no restart")
    };
    assert!(
        reason.contains("llama-server stopped") && reason.contains("dying on purpose"),
        "{reason}"
    );
    let Event::Ready { url } = next(&rx) else {
        panic!("not back")
    };
    assert!(iwr_local_ai::detect::list_models(&url, None).is_ok());
    drop(m);
}

#[test]
fn dying_twice_gives_up() {
    let (_m, rx, _d) = start("die_after_ms=200", Duration::from_secs(20));
    let mut seen = Vec::new();
    loop {
        let e = next(&rx);
        let done = matches!(e, Event::Failed { .. });
        seen.push(e);
        if done {
            break;
        }
    }
    let kinds: Vec<&str> = seen
        .iter()
        .map(|e| match e {
            Event::Ready { .. } => "ready",
            Event::Restarting { .. } => "restarting",
            Event::Failed { .. } => "failed",
        })
        .collect();
    assert_eq!(kinds, ["ready", "restarting", "ready", "failed"]);
}

#[test]
fn a_server_that_never_answers_health_is_killed_and_retried_once() {
    let (m, rx, _d) = start("startup_ms=60000", Duration::from_secs(1));
    let Event::Restarting { reason } = next(&rx) else {
        panic!("no restart")
    };
    assert!(reason.contains("did not answer in 1 s"), "{reason}");
    assert!(matches!(next(&rx), Event::Failed { .. }));
    drop(m);
}

#[test]
fn a_missing_binary_fails_at_once_with_the_path() {
    let dir = tempfile::tempdir().unwrap();
    let spec = Spec::new(
        "/nonexistent/llama-server".into(),
        "/m.gguf".into(),
        dir.path().join("l.log"),
    );
    let (tx, rx) = mpsc::channel();
    let _m = Managed::start(spec, move |e| {
        let _ = tx.send(e);
    })
    .unwrap();
    let Event::Failed { reason } = next(&rx) else {
        panic!()
    };
    assert!(reason.contains("/nonexistent/llama-server"), "{reason}");
}
