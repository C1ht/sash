// SPDX-License-Identifier: Apache-2.0

//! PAM through test services (`pam_start_confdir`): never the owner's password, the
//! `login` service or /etc/pam.d. pam_permit and pam_deny answer without asking;
//! pam_exec with `expose_authtok` asks for the password through the conversation and
//! hands it to a script that compares it, and with `stdout` sends the script's output
//! back as PAM messages.

use std::{os::unix::fs::PermissionsExt, path::PathBuf};

use super::*;

const RIGHT: &str = "correct horse";

/// A directory of test services, removed when dropped.
struct Services(PathBuf);

impl Services {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "sash-pam-{name}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("check.sh");
        std::fs::write(
            &script,
            format!(
                "#!/bin/sh\nIFS= read -r pw || true\n\
                 if [ \"$pw\" = \"{RIGHT}\" ]; then exit 0; fi\n\
                 echo \"That password did not work\"\nexit 1\n"
            ),
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
        let write = |file: &str, text: String| std::fs::write(dir.join(file), text).unwrap();
        write("sash-permit", "auth required pam_permit.so\n".into());
        write("sash-deny", "auth required pam_deny.so\n".into());
        write(
            "sash-exec",
            format!(
                "auth required pam_exec.so type=auth expose_authtok quiet stdout {}\n\
                 auth optional pam_permit.so\n",
                script.display()
            ),
        );
        // A missing service falls back to `other`: deny everything, as Arch does.
        write("other", "auth required pam_deny.so\n".into());
        Self(dir)
    }

    fn service(&self, name: &str) -> Service {
        Service::in_dir(name, &self.0)
    }
}

impl Drop for Services {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn user() -> String {
    login_name()
}

#[test]
fn permit_and_deny() {
    let s = Services::new("permit");
    assert!(matches!(
        authenticate(
            &user(),
            Secret::from("x".to_owned()),
            &s.service("sash-permit")
        ),
        Answer::Right
    ));
    assert!(matches!(
        authenticate(
            &user(),
            Secret::from("x".to_owned()),
            &s.service("sash-deny")
        ),
        Answer::Wrong(_)
    ));
    assert!(
        !matches!(
            authenticate(
                &user(),
                Secret::from("x".to_owned()),
                &s.service("sash-none")
            ),
            Answer::Right
        ),
        "a missing service never unlocks"
    );
}

/// The password goes through the conversation: right unlocks; wrong does not, with
/// PAM's message.
#[test]
fn the_password_reaches_pam_through_the_conversation() {
    let s = Services::new("exec");
    let service = s.service("sash-exec");
    assert!(matches!(
        authenticate(&user(), Secret::from(RIGHT.to_owned()), &service),
        Answer::Right
    ));
    match authenticate(&user(), Secret::from("wrong horse".to_owned()), &service) {
        Answer::Wrong(messages) => {
            assert_eq!(messages.len(), 1);
            let expected = ClientText::from("That password did not work");
            assert_eq!(
                messages[0].cmp_caseless(&expected),
                std::cmp::Ordering::Equal
            );
        }
        other => panic!("{other:?}"),
    }
    // An empty password and one with a NUL never unlock (and never panic).
    for bad in [String::new(), format!("{RIGHT}\0")] {
        assert!(!matches!(
            authenticate(&user(), Secret::from(bad), &service),
            Answer::Right
        ));
    }
}

/// The worker thread answers through the channel, then wakes the loop.
#[test]
fn a_check_on_its_thread_answers_and_wakes() {
    let s = Services::new("thread");
    let (tx, rx) = mpsc::channel();
    let (woke_tx, woke_rx) = mpsc::channel();
    check(
        user(),
        Secret::from(RIGHT.to_owned()),
        s.service("sash-exec"),
        tx,
        move || {
            let _ = woke_tx.send(());
        },
    );
    woke_rx
        .recv_timeout(std::time::Duration::from_secs(10))
        .expect("woken");
    assert!(matches!(rx.try_recv(), Ok(Answer::Right)));
}

/// What a check says is never printed with the password or PAM's text.
#[test]
fn answers_print_no_text() {
    let wrong = Answer::Wrong(vec![ClientText::from("secret message")]);
    assert_eq!(format!("{wrong:?}"), "Wrong(1 messages)");
}
