// SPDX-License-Identifier: Apache-2.0

//! Generated client code of the native Sash protocols, for the test clients only.

#![allow(
    missing_docs,
    clippy::all,
    clippy::pedantic,
    unused_imports,
    non_upper_case_globals,
    non_camel_case_types
)]

pub mod shell {
    use wayland_client;
    use wayland_client::backend as wayland_backend;
    use wayland_client::protocol::*;

    pub mod __interfaces {
        use wayland_client::backend as wayland_backend;
        use wayland_client::protocol::__interfaces::*;
        wayland_scanner::generate_interfaces!("../protocols/sash-shell-v1.xml");
    }
    use self::__interfaces::*;

    wayland_scanner::generate_client_code!("../protocols/sash-shell-v1.xml");
}

pub mod settings {
    use wayland_client;
    use wayland_client::backend as wayland_backend;
    use wayland_client::protocol::*;

    pub mod __interfaces {
        use wayland_client::backend as wayland_backend;
        use wayland_client::protocol::__interfaces::*;
        wayland_scanner::generate_interfaces!("../protocols/sash-settings-v1.xml");
    }
    use self::__interfaces::*;

    wayland_scanner::generate_client_code!("../protocols/sash-settings-v1.xml");
}

pub mod text_editor {
    use wayland_client;
    use wayland_client::backend as wayland_backend;
    use wayland_client::protocol::*;

    pub mod __interfaces {
        use wayland_client::backend as wayland_backend;
        use wayland_client::protocol::__interfaces::*;
        wayland_scanner::generate_interfaces!("../protocols/sash-text-editor-v1.xml");
    }
    use self::__interfaces::*;

    wayland_scanner::generate_client_code!("../protocols/sash-text-editor-v1.xml");
}

pub mod window_bar {
    use wayland_client;
    use wayland_client::backend as wayland_backend;
    use wayland_client::protocol::*;

    pub mod __interfaces {
        use wayland_client::backend as wayland_backend;
        use wayland_client::protocol::__interfaces::*;
        wayland_scanner::generate_interfaces!("../protocols/sash-window-bar-v1.xml");
    }
    use self::__interfaces::*;

    wayland_scanner::generate_client_code!("../protocols/sash-window-bar-v1.xml");
}

pub mod gallery {
    use wayland_client;
    use wayland_client::backend as wayland_backend;
    use wayland_client::protocol::*;

    pub mod __interfaces {
        use wayland_client::backend as wayland_backend;
        use wayland_client::protocol::__interfaces::*;
        wayland_scanner::generate_interfaces!("../protocols/sash-gallery-v1.xml");
    }
    use self::__interfaces::*;

    wayland_scanner::generate_client_code!("../protocols/sash-gallery-v1.xml");
}

/// sash_files_v1, as the shell and Files use it.
pub mod files {
    use wayland_client;
    use wayland_client::backend as wayland_backend;
    use wayland_client::protocol::*;

    pub mod __interfaces {
        use wayland_client::backend as wayland_backend;
        use wayland_client::protocol::__interfaces::*;
        wayland_scanner::generate_interfaces!("../protocols/sash-files-v1.xml");
    }
    use self::__interfaces::*;

    wayland_scanner::generate_client_code!("../protocols/sash-files-v1.xml");
}

/// sash_software_v1, as Settings and Software use it.
pub mod software {
    use wayland_client;
    use wayland_client::backend as wayland_backend;
    use wayland_client::protocol::*;

    pub mod __interfaces {
        use wayland_client::backend as wayland_backend;
        use wayland_client::protocol::__interfaces::*;
        wayland_scanner::generate_interfaces!("../protocols/sash-software-v1.xml");
    }
    use self::__interfaces::*;

    wayland_scanner::generate_client_code!("../protocols/sash-software-v1.xml");
}

pub mod system_monitor {
    use wayland_client;
    use wayland_client::backend as wayland_backend;
    use wayland_client::protocol::*;

    pub mod __interfaces {
        use wayland_client::backend as wayland_backend;
        use wayland_client::protocol::__interfaces::*;
        wayland_scanner::generate_interfaces!("../protocols/sash-system-monitor-v1.xml");
    }
    use self::__interfaces::*;

    wayland_scanner::generate_client_code!("../protocols/sash-system-monitor-v1.xml");
}

pub mod blur {
    use wayland_client;
    use wayland_client::backend as wayland_backend;
    use wayland_client::protocol::*;

    pub mod __interfaces {
        use wayland_client::backend as wayland_backend;
        use wayland_client::protocol::__interfaces::*;
        wayland_scanner::generate_interfaces!("../protocols/sash-blur-v1.xml");
    }
    use self::__interfaces::*;

    wayland_scanner::generate_client_code!("../protocols/sash-blur-v1.xml");
}
