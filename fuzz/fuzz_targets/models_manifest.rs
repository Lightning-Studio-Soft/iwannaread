//! models.toml: any text parses or fails cleanly; a parsed manifest validates
//! without panicking.
#![no_main]
use iwr_models::Manifest;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|text: &str| {
    if let Ok(m) = Manifest::from_toml_str(text) {
        let _ = m.validate();
    }
});
