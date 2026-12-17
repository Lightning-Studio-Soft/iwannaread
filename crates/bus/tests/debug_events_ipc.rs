//! Debug events across a process boundary, the way the L3 test uses them: the
//! test binds a socket, starts a child with `IWR_DEBUG_EVENTS` pointing at it
//! (plus a file sink), and the child emits through the process-wide emitter.
//! The child's timestamps must fall between the parent's own readings of
//! `CLOCK_MONOTONIC` before and after the child ran: one clock, two processes.
#![cfg(unix)]
// Helpers outside #[test] fns unwrap too; clippy.toml only exempts test fns.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::process::Command;
use std::time::Duration;

use iwr_bus::clock::{CLOCK_NAME, monotonic_ns};
use iwr_bus::debug_events::{self, DebugEventListener, Stage, StageKind, Timeline, read_jsonl};
use iwr_core::Generation;

const CHILD: &str = "IWR_DEBUG_EVENTS_TEST_CHILD";

fn child() {
    assert!(
        debug_events::init_from_env().unwrap(),
        "IWR_DEBUG_EVENTS was set"
    );
    assert!(debug_events::enabled());
    for g in 1..=3u64 {
        let gen_ = Generation(g);
        debug_events::emit(gen_, Stage::FrameCaptured { frame: g * 10 });
        debug_events::emit(gen_, Stage::GateSettled { frame: g * 10 + 2 });
        std::thread::sleep(Duration::from_millis(5));
        debug_events::emit_with(gen_, || Stage::OcrDone {
            text: format!("行{g}"),
        });
        std::thread::sleep(Duration::from_millis(5));
        debug_events::emit(gen_, Stage::TranslationFirstToken);
        debug_events::emit_with(gen_, || Stage::TranslationDone {
            text: format!("line {g}"),
        });
        debug_events::emit(gen_, Stage::OverlayPresented);
    }
    assert!(debug_events::flush(Duration::from_secs(5)));
}

#[test]
fn child_process_events_share_the_clock() {
    if std::env::var_os(CHILD).is_some() {
        child();
        return;
    }
    let dir = std::env::temp_dir().join(format!("iwr-dbg-ipc-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let sock = dir.join("events.sock");
    let file = dir.join("events.jsonl");
    let mut listener = DebugEventListener::bind(&sock).unwrap();
    let spec = format!("{},file:{}", listener.env_value(), file.display());

    let before = monotonic_ns();
    let status = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "child_process_events_share_the_clock",
            "--test-threads=1",
        ])
        .env(CHILD, "1")
        .env(debug_events::ENV_VAR, &spec)
        .status()
        .unwrap();
    let after = monotonic_ns();
    assert!(status.success(), "child failed: {status}");

    // All 18 events arrive over the socket, in order.
    let mut got = Vec::new();
    while got.len() < 18 {
        let e = listener
            .wait_for(Duration::from_secs(5), |_| true)
            .unwrap_or_else(|| panic!("only {} events arrived", got.len()));
        got.push(e);
    }
    assert!(listener.errors().is_empty());
    for e in &got {
        assert!(
            before <= e.t_ns && e.t_ns <= after,
            "child timestamp {} outside the parent's [{before}, {after}]",
            e.t_ns
        );
    }
    assert!(got.windows(2).all(|w| w[0].t_ns <= w[1].t_ns));

    // The file sink holds the same events.
    assert_eq!(read_jsonl(&file).unwrap(), got);

    let t = Timeline::from_events(&got);
    assert_eq!(t.generations().collect::<Vec<_>>(), vec![1, 2, 3]);
    let mut per_gen = Vec::new();
    for g in 1..=3 {
        let settle_to_present = t
            .latency_ns(g, StageKind::GateSettled, StageKind::OverlayPresented)
            .unwrap();
        // Two 5 ms sleeps sit between gate_settled and overlay_presented.
        assert!(settle_to_present >= 10_000_000, "{settle_to_present}");
        assert!(settle_to_present < 2_000_000_000, "{settle_to_present}");
        per_gen.push(serde_json::json!({
            "generation": g,
            "stages": t.stages(g).iter().map(|(k, ts)| serde_json::json!({"stage": k.name(), "t_ns": ts})).collect::<Vec<_>>(),
            "gate_settled_to_overlay_presented_ns": settle_to_present,
        }));
    }
    if let Some(ev) = common::evidence_dir() {
        std::fs::write(
            ev.join("bus-debug-events-ipc.json"),
            serde_json::to_string_pretty(&serde_json::json!({
                "clock": CLOCK_NAME,
                "IWR_DEBUG_EVENTS": spec,
                "parent_before_ns": before,
                "parent_after_ns": after,
                "events_over_socket": got.len(),
                "file_sink_identical": true,
                "timeline": per_gen,
            }))
            .unwrap(),
        )
        .unwrap();
        std::fs::copy(&file, ev.join("bus-debug-events-ipc.jsonl")).unwrap();
    }
    drop(listener);
    std::fs::remove_dir_all(&dir).ok();
}

/// What `emit` costs when `IWR_DEBUG_EVENTS` is unset (this binary's parent
/// process never installs an emitter). Debug builds are slow; the release
/// number is in docs/phase1/bus.md.
#[test]
fn disabled_emit_costs_next_to_nothing() {
    if std::env::var_os(CHILD).is_some() {
        return;
    }
    assert!(!debug_events::enabled());
    // The fastest of several batches: the machine is shared (loads of 10–100),
    // and a batch that other work slowed down says nothing about the cost.
    const N: u64 = 400_000;
    let per_call = (0..5)
        .map(|batch| {
            let start = std::time::Instant::now();
            for i in 0..N {
                let g = Generation(batch * N + i);
                debug_events::emit(g, Stage::OverlayPresented);
                debug_events::emit_with(g, || Stage::OcrDone {
                    text: "never built".repeat(100),
                });
            }
            start.elapsed().as_nanos() as f64 / (2 * N) as f64
        })
        .fold(f64::INFINITY, f64::min);
    eprintln!("disabled emit: {per_call:.2} ns per call (fastest of 5 batches)");
    assert!(per_call < 50.0, "{per_call} ns per disabled emit");
}
