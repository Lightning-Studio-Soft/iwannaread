//! Span timings for latency reports: a `tracing` layer that writes one JSON
//! line per closed pipeline span (`iwr_core::spans::ALL`) to a file.
//!
//! Enabled by `IWR_SPAN_LOG=FILE` (see [`from_env`]). Each line:
//! `{"span":"ocr.detect","start_ns":…,"dur_ns":…,"busy_ns":…,"pid":…}`, with
//! `start_ns` on the shared clock (`iwr_bus::clock::monotonic_ns`, the clock
//! of every debug event), `dur_ns` from creation to close and `busy_ns` the
//! time the span was entered (they differ for `translate`, which lives across
//! awaits). Lines are appended with one `write` each, so the `run` process and
//! its overlay can share a file. `iwr-pipeline-report spans FILE…` turns the
//! lines into p50/p95 per span.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::sync::Mutex;

use iwr_bus::clock::monotonic_ns;
use tracing::span::{Attributes, Id};
use tracing::{Subscriber, span};
use tracing_subscriber::Layer;
use tracing_subscriber::layer::Context;
use tracing_subscriber::registry::LookupSpan;

/// The layer. Spans other than the fixed pipeline names are ignored.
pub struct SpanLog {
    file: Mutex<File>,
}

/// Per-span state kept in the registry's extensions.
struct Timing {
    start_ns: u64,
    entered_ns: Option<u64>,
    busy_ns: u64,
}

impl SpanLog {
    /// Append to `path`, creating it.
    pub fn open(path: &Path) -> std::io::Result<Self> {
        let file = OpenOptions::new().create(true).append(true).open(path)?;
        Ok(Self {
            file: Mutex::new(file),
        })
    }
}

/// The layer for `$IWR_SPAN_LOG`, if it is set and the file opens.
pub fn from_env() -> Option<SpanLog> {
    let path = std::env::var_os("IWR_SPAN_LOG")?;
    match SpanLog::open(Path::new(&path)) {
        Ok(l) => Some(l),
        Err(e) => {
            eprintln!("IWR_SPAN_LOG: {}: {e}", Path::new(&path).display());
            None
        }
    }
}

fn tracked(name: &str) -> bool {
    iwr_core::spans::ALL.contains(&name)
}

impl<S> Layer<S> for SpanLog
where
    S: Subscriber + for<'a> LookupSpan<'a>,
{
    fn on_new_span(&self, attrs: &Attributes<'_>, id: &Id, ctx: Context<'_, S>) {
        if !tracked(attrs.metadata().name()) {
            return;
        }
        if let Some(span) = ctx.span(id) {
            span.extensions_mut().insert(Timing {
                start_ns: monotonic_ns(),
                entered_ns: None,
                busy_ns: 0,
            });
        }
    }

    fn on_enter(&self, id: &Id, ctx: Context<'_, S>) {
        if let Some(span) = ctx.span(id)
            && let Some(t) = span.extensions_mut().get_mut::<Timing>()
        {
            t.entered_ns = Some(monotonic_ns());
        }
    }

    fn on_exit(&self, id: &Id, ctx: Context<'_, S>) {
        if let Some(span) = ctx.span(id)
            && let Some(t) = span.extensions_mut().get_mut::<Timing>()
            && let Some(at) = t.entered_ns.take()
        {
            t.busy_ns += monotonic_ns().saturating_sub(at);
        }
    }

    fn on_close(&self, id: span::Id, ctx: Context<'_, S>) {
        let Some(span) = ctx.span(&id) else {
            return;
        };
        let Some(t) = span.extensions_mut().remove::<Timing>() else {
            return;
        };
        let line = format!(
            "{{\"span\":\"{}\",\"start_ns\":{},\"dur_ns\":{},\"busy_ns\":{},\"pid\":{}}}\n",
            span.name(),
            t.start_ns,
            monotonic_ns().saturating_sub(t.start_ns),
            t.busy_ns,
            std::process::id()
        );
        if let Ok(mut f) = self.file.lock() {
            let _ = f.write_all(line.as_bytes());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tracing_subscriber::layer::SubscriberExt;

    #[test]
    fn writes_one_line_per_pipeline_span() {
        let dir = std::env::temp_dir().join(format!("iwr-span-log-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("spans.jsonl");
        let _ = std::fs::remove_file(&path);
        let sub = tracing_subscriber::registry().with(SpanLog::open(&path).unwrap());
        tracing::subscriber::with_default(sub, || {
            let _a = tracing::info_span!(iwr_core::spans::OCR_DETECT).entered();
            std::thread::sleep(std::time::Duration::from_millis(2));
            drop(_a);
            let _b = tracing::info_span!("not.a.pipeline.span").entered();
            let s = tracing::info_span!(iwr_core::spans::TRANSLATE);
            s.in_scope(|| {});
        });
        let text = std::fs::read_to_string(&path).unwrap();
        let lines: Vec<serde_json::Value> = text
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(lines.len(), 2, "{text}");
        assert_eq!(lines[0]["span"], "ocr.detect");
        assert!(lines[0]["dur_ns"].as_u64().unwrap() >= 2_000_000);
        assert!(lines[0]["busy_ns"].as_u64().unwrap() >= 2_000_000);
        assert_eq!(lines[1]["span"], "translate");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
