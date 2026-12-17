//! Hooked-text filters (Textractor/Luna): any text in, no panic.
#![no_main]
use iwr_bus::hooked::FilterChain;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|text: &str| {
    let _ = FilterChain::luna_default().apply(text);
});
