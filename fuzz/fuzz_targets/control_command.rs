//! The control socket's JSON: any bytes parse or fail cleanly, and whatever
//! parses survives a round trip unchanged.
#![no_main]
use iwr_bus::Command;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    // Non-finite numbers are refused before use (Command::validate).
    if let Ok(cmd) = serde_json::from_slice::<Command>(data)
        && cmd.validate().is_ok()
    {
        let json = serde_json::to_string(&cmd).expect("a parsed command serialises");
        let back: Command = serde_json::from_str(&json).expect("and parses again");
        // NaN never equals itself; compare the JSON instead.
        assert_eq!(serde_json::to_string(&back).ok(), Some(json));
    }
});
