// SPDX-License-Identifier: Apache-2.0

//! Generated server code of the native Sash protocols (protocols/*.xml in the
//! repository, versioned).

#![allow(
    missing_docs,
    clippy::all,
    clippy::pedantic,
    unused_imports,
    non_upper_case_globals,
    non_camel_case_types
)]

/// sash_shell_v1: window state and actions for the shell (docs/plan.md, "Usable
/// desktop", decision 4).
pub mod shell {
    use smithay::reexports::wayland_server;
    use smithay::reexports::wayland_server::backend as wayland_backend;
    use smithay::reexports::wayland_server::protocol::*;

    pub mod __interfaces {
        use smithay::reexports::wayland_server::backend as wayland_backend;
        use smithay::reexports::wayland_server::protocol::__interfaces::*;
        wayland_scanner::generate_interfaces!("../protocols/sash-shell-v1.xml");
    }
    use self::__interfaces::*;

    wayland_scanner::generate_server_code!("../protocols/sash-shell-v1.xml");
}
