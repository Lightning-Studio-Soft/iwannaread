//! Server-sent events: the events never depend on where the network split
//! the stream.
#![no_main]
use arbitrary::Arbitrary;
use iwr_translate::sse::Parser;
use libfuzzer_sys::fuzz_target;

#[derive(Debug, Arbitrary)]
struct Input {
    stream: Vec<u8>,
    cuts: Vec<u16>,
}

fuzz_target!(|input: Input| {
    let whole = Parser::new().push(&input.stream);
    let mut cuts: Vec<usize> = input
        .cuts
        .iter()
        .map(|c| *c as usize % (input.stream.len() + 1))
        .collect();
    cuts.sort_unstable();
    let mut parser = Parser::new();
    let mut events = Vec::new();
    let mut at = 0;
    for cut in cuts.into_iter().chain([input.stream.len()]) {
        events.extend(parser.push(&input.stream[at..cut]));
        at = cut;
    }
    assert_eq!(events, whole);
});
