//! Windows: the icon and version of `iwannaread.exe`. Nothing elsewhere.
#![allow(clippy::unwrap_used, clippy::expect_used)]

include!("../cli/windows/resources.rs");

fn main() {
    embed(&Program {
        bin: "iwannaread",
        ships_as: "iwannaread.exe",
        description: "iwannaread",
    });
}
