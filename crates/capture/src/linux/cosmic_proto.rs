//! Client bindings for `zcosmic_toplevel_info_v1`, generated from the
//! vendored XML in `crates/capture/protocols/` (see the note at its top).
//! COSMIC's own crate is a git dependency outside the allowed sources.

#![allow(
    dead_code,
    non_camel_case_types,
    unused_unsafe,
    unused_variables,
    non_upper_case_globals,
    non_snake_case,
    unused_imports,
    missing_docs,
    clippy::all
)]

pub mod toplevel_info {
    // The generated code names `super::wayland_client::ObjectId`, which
    // wayland-client 0.31 keeps private; re-export it here.
    mod wayland_client {
        pub use ::wayland_client::backend::ObjectId;
        pub use ::wayland_client::*;
    }
    use wayland_client::protocol::*;
    use wayland_protocols::ext::foreign_toplevel_list::v1::client::*;

    pub mod __interfaces {
        use wayland_client::protocol::__interfaces::*;
        use wayland_protocols::ext::foreign_toplevel_list::v1::client::__interfaces::*;
        wayland_scanner::generate_interfaces!("protocols/cosmic-toplevel-info-unstable-v1.xml");
    }
    use self::__interfaces::*;

    wayland_scanner::generate_client_code!("protocols/cosmic-toplevel-info-unstable-v1.xml");
}
