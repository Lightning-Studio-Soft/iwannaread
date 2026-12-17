//! The streaming answer cleaner: what it shows is exactly its outcome (append-
//! only), and it never depends on how the answer was chunked.
#![no_main]
use arbitrary::Arbitrary;
use iwr_translate::clean::{CleanContext, StreamCleaner};
use libfuzzer_sys::fuzz_target;

#[derive(Debug, Arbitrary)]
struct Input {
    answer: String,
    source: String,
    cuts: Vec<u16>,
    labels: Vec<String>,
}

fn run(cx: CleanContext, chunks: &[&str]) -> (String, String) {
    let mut c = StreamCleaner::new(cx);
    let mut shown = String::new();
    for chunk in chunks {
        shown.push_str(&c.push(chunk));
    }
    let (last, outcome) = c.finish();
    shown.push_str(&last);
    (shown, outcome.text)
}

fuzz_target!(|input: Input| {
    let mut cx = CleanContext::plain(&input.source);
    cx.labels = input.labels;
    let s = &input.answer;
    // Cut on char boundaries only.
    let mut cuts: Vec<usize> = input
        .cuts
        .iter()
        .map(|c| *c as usize % (s.len() + 1))
        .filter(|c| s.is_char_boundary(*c))
        .collect();
    cuts.sort_unstable();
    cuts.dedup();
    let mut chunks = Vec::new();
    let mut at = 0;
    for cut in cuts.into_iter().chain([s.len()]) {
        chunks.push(&s[at..cut]);
        at = cut;
    }
    let (shown, text) = run(cx.clone(), &chunks);
    assert_eq!(shown, text, "shown text is the outcome");
    let (whole, _) = run(cx, &[s.as_str()]);
    assert_eq!(shown, whole, "chunking changed what is shown");
});
