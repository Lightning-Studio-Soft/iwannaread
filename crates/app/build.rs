//! Windows: the icon and version of `iwannaread.exe`.
//! macOS: where the program looks for ONNX Runtime (`@rpath/libonnxruntime.1.dylib`):
//! beside itself, and in an app bundle's `Contents/Frameworks`. A program
//! started from Finder gets no `DYLD_LIBRARY_PATH`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

include!("../cli/windows/resources.rs");

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    embed(&Program {
        bin: "iwannaread",
        ships_as: "iwannaread.exe",
        description: "iwannaread",
    });
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "macos") {
        for dir in ["@executable_path", "@executable_path/../Frameworks"] {
            println!("cargo:rustc-link-arg-bins=-Wl,-rpath,{dir}");
        }
    }
}
