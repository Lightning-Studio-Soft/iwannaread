//! Windows: the icon and version of the programs beside `iwannaread.exe`. Nothing elsewhere.
#![allow(clippy::unwrap_used, clippy::expect_used)]

include!("windows/resources.rs");

fn main() {
    embed(&Program {
        bin: "iwannaread-cli",
        ships_as: "iwannaread.com",
        description: "iwannaread (console)",
    });
    embed(&Program {
        bin: "iwannaread-start",
        ships_as: "iwannaread-start.exe",
        description: "Start iwannaread",
    });
    embed(&Program {
        bin: "iwannaread-setup-helper",
        ships_as: "iwannaread-setup-helper.exe",
        description: "iwannaread setup helper",
    });
}
