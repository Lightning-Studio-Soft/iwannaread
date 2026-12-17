//! Tier 0 evaluation: translate the 300-line eval set with OPUS-MT on ONNX
//! Runtime and record per-line output and latency (JSONL readable by
//! `tools/mt-eval score`). Linux only, like the `opus-mt` feature.
//!
//! ```sh
//! nix develop -c cargo run --release -p iwr-translate --example opus_mt_eval -- \
//!   --model-dir /path/to/.cache/models/Xenova__opus-mt-ja-en --precision int8 \
//!   --out opus-mt-int8.jsonl [--threads 4] [--limit N] [--tokens-out ids.jsonl] [--no-loop-guard]
//! ```

#[cfg(all(feature = "opus-mt", target_os = "linux"))]
#[path = "../../tests/common/eval.rs"]
mod eval;
#[cfg(all(feature = "opus-mt", target_os = "linux"))]
mod imp;

#[cfg(all(feature = "opus-mt", target_os = "linux"))]
fn main() -> imp::Res<()> {
    imp::main()
}

#[cfg(not(all(feature = "opus-mt", target_os = "linux")))]
fn main() {
    eprintln!("opus_mt_eval needs the `opus-mt` feature on Linux");
}
