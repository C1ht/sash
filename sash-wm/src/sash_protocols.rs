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

/// sash_settings_v1: the settings, kept by the compositor (docs/plan.md, "Usable
/// desktop", decision 2).
pub mod settings {
    use smithay::reexports::wayland_server;
    use smithay::reexports::wayland_server::backend as wayland_backend;
    use smithay::reexports::wayland_server::protocol::*;

    pub mod __interfaces {
        use smithay::reexports::wayland_server::backend as wayland_backend;
        use smithay::reexports::wayland_server::protocol::__interfaces::*;
        wayland_scanner::generate_interfaces!("../protocols/sash-settings-v1.xml");
    }
    use self::__interfaces::*;

    wayland_scanner::generate_server_code!("../protocols/sash-settings-v1.xml");
}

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

/// sash_blur_v1: background blur behind first-party surfaces (docs/design.md,
/// "PANELS").
pub mod blur {
    use smithay::reexports::wayland_server;
    use smithay::reexports::wayland_server::backend as wayland_backend;
    use smithay::reexports::wayland_server::protocol::*;

    pub mod __interfaces {
        use smithay::reexports::wayland_server::backend as wayland_backend;
        use smithay::reexports::wayland_server::protocol::__interfaces::*;
        wayland_scanner::generate_interfaces!("../protocols/sash-blur-v1.xml");
    }
    use self::__interfaces::*;

    wayland_scanner::generate_server_code!("../protocols/sash-blur-v1.xml");
}

/// sash_window_bar_v1: first-party apps' things in the window bar (docs/design.md,
/// "WINDOW BAR").
pub mod window_bar {
    use smithay::reexports::wayland_server;
    use smithay::reexports::wayland_server::backend as wayland_backend;
    use smithay::reexports::wayland_server::protocol::*;

    pub mod __interfaces {
        use smithay::reexports::wayland_server::backend as wayland_backend;
        use smithay::reexports::wayland_server::protocol::__interfaces::*;
        wayland_scanner::generate_interfaces!("../protocols/sash-window-bar-v1.xml");
    }
    use self::__interfaces::*;

    wayland_scanner::generate_server_code!("../protocols/sash-window-bar-v1.xml");
}

/// sash_text_editor_v1: opening files in the Text Editor (CLAUDE.md, "Text Editor").
pub mod text_editor {
    use smithay::reexports::wayland_server;
    use smithay::reexports::wayland_server::backend as wayland_backend;
    use smithay::reexports::wayland_server::protocol::*;

    pub mod __interfaces {
        use smithay::reexports::wayland_server::backend as wayland_backend;
        use smithay::reexports::wayland_server::protocol::__interfaces::*;
        wayland_scanner::generate_interfaces!("../protocols/sash-text-editor-v1.xml");
    }
    use self::__interfaces::*;

    wayland_scanner::generate_server_code!("../protocols/sash-text-editor-v1.xml");
}

/// sash_gallery_v1: opening pictures in Gallery (CLAUDE.md, "Gallery").
pub mod gallery {
    use smithay::reexports::wayland_server;
    use smithay::reexports::wayland_server::backend as wayland_backend;
    use smithay::reexports::wayland_server::protocol::*;

    pub mod __interfaces {
        use smithay::reexports::wayland_server::backend as wayland_backend;
        use smithay::reexports::wayland_server::protocol::__interfaces::*;
        wayland_scanner::generate_interfaces!("../protocols/sash-gallery-v1.xml");
    }
    use self::__interfaces::*;

    wayland_scanner::generate_server_code!("../protocols/sash-gallery-v1.xml");
}

/// sash_files_v1: opening folders in Files (CLAUDE.md, "Files").
pub mod files {
    use smithay::reexports::wayland_server;
    use smithay::reexports::wayland_server::backend as wayland_backend;
    use smithay::reexports::wayland_server::protocol::*;

    pub mod __interfaces {
        use smithay::reexports::wayland_server::backend as wayland_backend;
        use smithay::reexports::wayland_server::protocol::__interfaces::*;
        wayland_scanner::generate_interfaces!("../protocols/sash-files-v1.xml");
    }
    use self::__interfaces::*;

    wayland_scanner::generate_server_code!("../protocols/sash-files-v1.xml");
}

/// sash_software_v1: opening Software at a place (CLAUDE.md, "Software").
pub mod software {
    use smithay::reexports::wayland_server;
    use smithay::reexports::wayland_server::backend as wayland_backend;
    use smithay::reexports::wayland_server::protocol::*;

    pub mod __interfaces {
        use smithay::reexports::wayland_server::backend as wayland_backend;
        use smithay::reexports::wayland_server::protocol::__interfaces::*;
        wayland_scanner::generate_interfaces!("../protocols/sash-software-v1.xml");
    }
    use self::__interfaces::*;

    wayland_scanner::generate_server_code!("../protocols/sash-software-v1.xml");
}

/// sash_system_monitor_v1: which apps do not answer (CLAUDE.md, "System monitor").
pub mod system_monitor {
    use smithay::reexports::wayland_server;
    use smithay::reexports::wayland_server::backend as wayland_backend;
    use smithay::reexports::wayland_server::protocol::*;

    pub mod __interfaces {
        use smithay::reexports::wayland_server::backend as wayland_backend;
        use smithay::reexports::wayland_server::protocol::__interfaces::*;
        wayland_scanner::generate_interfaces!("../protocols/sash-system-monitor-v1.xml");
    }
    use self::__interfaces::*;

    wayland_scanner::generate_server_code!("../protocols/sash-system-monitor-v1.xml");
}
