// SPDX-License-Identifier: Apache-2.0

//! Who may log in here: a person's account (UID 1000 to 59999) with a login shell.
//! Never root and never a system account, whatever PAM says. The login screen lists the
//! same people (sash-shell, greeter/data.rs); this check is the one that counts.

use std::{ffi::CString, path::PathBuf};

pub const FIRST_UID: u32 = 1000;
pub const LAST_UID: u32 = 59999;
/// The account the login screen runs as (data/sysusers.d/sash-dm.conf).
pub const GREETER: &str = "sash-dm";

/// One passwd entry. No Debug: names are client text.
#[derive(Clone, PartialEq, Eq)]
pub struct Account {
    pub name: String,
    pub uid: u32,
    pub gid: u32,
    pub home: PathBuf,
    pub shell: PathBuf,
}

impl Account {
    /// The entry of `name`, from the system's name service.
    pub fn find(name: &str) -> Option<Self> {
        let user = nix::unistd::User::from_name(name).ok()??;
        Some(Self {
            name: user.name,
            uid: user.uid.as_raw(),
            gid: user.gid.as_raw(),
            home: user.dir,
            shell: if user.shell.as_os_str().is_empty() {
                "/bin/sh".into()
            } else {
                user.shell
            },
        })
    }

    /// Whether this account, asked for as `name`, is a person who may log in.
    pub fn may_log_in(&self, name: &str) -> bool {
        let shell = self.shell.file_name().and_then(|s| s.to_str());
        self.name == name
            && (FIRST_UID..=LAST_UID).contains(&self.uid)
            && self.shell.is_absolute()
            && shell.is_some_and(|s| !s.ends_with("nologin") && !s.ends_with("false"))
    }

    /// Whether this is a fit account for the login screen: a system one, never root.
    pub fn may_greet(&self) -> bool {
        self.name == GREETER && (1..FIRST_UID).contains(&self.uid) && self.gid != 0
    }

    pub fn c_name(&self) -> Option<CString> {
        CString::new(self.name.as_str()).ok()
    }
}

#[cfg(test)]
pub fn person(name: &str, uid: u32, shell: &str) -> Account {
    Account {
        name: name.into(),
        uid,
        gid: uid,
        home: format!("/home/{name}").into(),
        shell: shell.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn people_only() {
        assert!(person("alice", 1000, "/usr/bin/fish").may_log_in("alice"));
        assert!(person("alice", 59999, "/bin/sh").may_log_in("alice"));
        for (uid, shell) in [
            (0, "/bin/bash"),
            (999, "/bin/bash"),
            (60000, "/bin/bash"),
            (65534, "/bin/bash"),
            (1000, "/usr/sbin/nologin"),
            (1000, "/bin/false"),
            (1000, "bash"),
        ] {
            assert!(
                !person("alice", uid, shell).may_log_in("alice"),
                "{uid} {shell}"
            );
        }
        // A name service that folds case or follows an alias gives another name.
        assert!(!person("alice", 1000, "/bin/sh").may_log_in("Alice"));
        assert!(person(GREETER, 970, "/usr/bin/nologin").may_greet());
        assert!(!person(GREETER, 0, "/bin/sh").may_greet());
        assert!(!person(GREETER, 1000, "/bin/sh").may_greet());
        assert!(!person("greeter", 970, "/bin/sh").may_greet());
    }
}
