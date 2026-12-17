//! What a debug event costs the pipeline thread, disabled and enabled.
//!
//! ```text
//! cargo run --release -p iwr-bus --example debug_events_bench
//! ```
//!
//! Prints one JSON object: ns per `emit` with events disabled (the shipping
//! default), then with a file sink to /dev/null installed (timestamp plus a
//! channel send on the caller; the writer thread does the rest).

use std::hint::black_box;
use std::time::{Duration, Instant};

use iwr_bus::debug_events::{self, DebugEmitter, Stage};
use iwr_core::Generation;

fn per_call(n: u64, mut f: impl FnMut(u64)) -> f64 {
    let start = Instant::now();
    for i in 0..n {
        f(black_box(i));
    }
    start.elapsed().as_nanos() as f64 / n as f64
}

fn main() {
    const N: u64 = 5_000_000;
    let disabled = per_call(N, |i| {
        debug_events::emit(Generation(i), Stage::OverlayPresented);
    });
    let disabled_with = per_call(N, |i| {
        debug_events::emit_with(Generation(i), || Stage::OcrDone {
            text: "never built".repeat(10),
        });
    });
    let clock = per_call(N, |_| {
        black_box(iwr_bus::clock::monotonic_ns());
    });
    let emitter = DebugEmitter::from_spec("file:/dev/null").unwrap_or_else(|e| panic!("{e}"));
    debug_events::install(emitter).unwrap_or_else(|e| panic!("{e}"));
    const M: u64 = 200_000;
    let enabled = per_call(M, |i| {
        debug_events::emit(Generation(i), Stage::GateSettled { frame: i });
    });
    let drained = debug_events::flush(Duration::from_secs(30));
    println!(
        "{}",
        serde_json::json!({
            "disabled_emit_ns": disabled,
            "disabled_emit_with_ns": disabled_with,
            "monotonic_ns_call_ns": clock,
            "enabled_emit_ns_file_sink": enabled,
            "enabled_events": M,
            "writer_drained": drained,
            "clock": iwr_bus::clock::CLOCK_NAME,
        })
    );
}
