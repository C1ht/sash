// SPDX-License-Identifier: Apache-2.0

//! Checking the password for the lock screen through PAM (docs/lock-screen-investigation.md,
//! answer 2: sash-shell's own small FFI, no crate). Five libpam functions and a
//! conversation callback; nothing else of libpam is used.
//!
//! The check runs on a worker thread (`pam_authenticate` blocks: pam_unix forks its
//! setuid helper and PAM adds a delay after a failure), and its answer comes back over
//! a channel with a waker. The password is a [`Secret`]: handed to PAM once, from a
//! copy PAM frees, wiped when dropped; never logged, recorded or kept. PAM's own
//! messages (pam_faillock's "account locked", a fingerprint prompt) come back as
//! client text and are shown, never logged.
//!
//! Only `pam_authenticate` and `pam_setcred(PAM_REFRESH_CRED)` are called: no session,
//! no account management, nothing changes on the system. The service is `login` until
//! packaging brings Sash's own (answer 3).

use std::{
    ffi::{CStr, CString, c_char, c_int, c_void},
    path::Path,
    sync::mpsc,
};

use sash_text::ClientText;

use crate::polkit::Secret;

/// The PAM service checked (owner, 2026-12-14, answer 3).
pub const SERVICE: &str = "login";

/// What a check said.
#[derive(Clone)]
pub enum Answer {
    /// The password is right: unlock.
    Right,
    /// It is not (or PAM refused for another reason): PAM's messages, if it sent any
    /// (pam_faillock's lockout notice, for one).
    Wrong(Vec<ClientText>),
    /// PAM could not start (no libpam configuration for the service).
    Unavailable,
}

impl std::fmt::Debug for Answer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // PAM's messages are client text: never printed.
        match self {
            Answer::Right => f.write_str("Right"),
            Answer::Wrong(m) => write!(f, "Wrong({} messages)", m.len()),
            Answer::Unavailable => f.write_str("Unavailable"),
        }
    }
}

/// Checks `password` for `user` against the service on a new thread; the answer goes
/// to `answers`, then `woken` is called (the shell's loop wakes and reads it).
pub fn check(
    user: String,
    password: Secret,
    service: Service,
    answers: mpsc::Sender<Answer>,
    woken: impl FnOnce() + Send + 'static,
) {
    let spawned = std::thread::Builder::new()
        .name("pam".into())
        .spawn(move || {
            let answer = authenticate(&user, password, &service);
            let _ = answers.send(answer);
            woken();
        });
    if spawned.is_err() {
        eprintln!("sash-shell: the password check could not start a thread");
    }
}

/// Which PAM configuration is used: the system's (`/etc/pam.d`), or a directory of
/// test services (tests only; `pam_start_confdir`).
#[derive(Clone, Debug)]
pub struct Service {
    pub name: String,
    pub confdir: Option<std::path::PathBuf>,
}

impl Service {
    /// The system's `login` service.
    pub fn system() -> Self {
        Self {
            name: SERVICE.into(),
            confdir: None,
        }
    }

    /// A service in a directory of PAM files (tests).
    pub fn in_dir(name: &str, dir: &Path) -> Self {
        Self {
            name: name.into(),
            confdir: Some(dir.to_path_buf()),
        }
    }
}

const PAM_SUCCESS: c_int = 0;
const PAM_BUF_ERR: c_int = 5;
const PAM_CONV_ERR: c_int = 19;
const PAM_REFRESH_CRED: c_int = 0x0010;
const PAM_PROMPT_ECHO_OFF: c_int = 1;
const PAM_PROMPT_ECHO_ON: c_int = 2;
const PAM_ERROR_MSG: c_int = 3;
const PAM_TEXT_INFO: c_int = 4;
/// At most this many of PAM's messages are kept for one check.
const MAX_MESSAGES: usize = 3;

#[repr(C)]
struct PamMessage {
    msg_style: c_int,
    msg: *const c_char,
}

#[repr(C)]
struct PamResponse {
    resp: *mut c_char,
    resp_retcode: c_int,
}

type ConvFn = unsafe extern "C" fn(
    num_msg: c_int,
    msg: *mut *const PamMessage,
    resp: *mut *mut PamResponse,
    appdata: *mut c_void,
) -> c_int;

#[repr(C)]
struct PamConv {
    conv: ConvFn,
    appdata_ptr: *mut c_void,
}

#[repr(C)]
struct PamHandle {
    _private: [u8; 0],
}

#[link(name = "pam")]
unsafe extern "C" {
    fn pam_start_confdir(
        service_name: *const c_char,
        user: *const c_char,
        pam_conversation: *const PamConv,
        confdir: *const c_char,
        pamh: *mut *mut PamHandle,
    ) -> c_int;
    fn pam_authenticate(pamh: *mut PamHandle, flags: c_int) -> c_int;
    fn pam_setcred(pamh: *mut PamHandle, flags: c_int) -> c_int;
    fn pam_end(pamh: *mut PamHandle, pam_status: c_int) -> c_int;
}

unsafe extern "C" {
    fn calloc(count: usize, size: usize) -> *mut c_void;
    fn free(ptr: *mut c_void);
}

/// What the conversation callback works with.
struct Conversation {
    /// Taken by the first hidden prompt; any later one fails the conversation.
    password: Option<Secret>,
    user: CString,
    messages: Vec<ClientText>,
}

/// PAM's questions, answered: the first hidden prompt gets the password, a visible
/// one the user name; messages are kept. The responses are allocated with calloc
/// (PAM frees them with free).
unsafe extern "C" fn converse(
    num_msg: c_int,
    msg: *mut *const PamMessage,
    resp: *mut *mut PamResponse,
    appdata: *mut c_void,
) -> c_int {
    if num_msg <= 0 || num_msg > 32 || msg.is_null() || resp.is_null() || appdata.is_null() {
        return PAM_CONV_ERR;
    }
    let count = num_msg as usize;
    // SAFETY: appdata is the Conversation `authenticate` passed, alive for the call.
    let conversation = unsafe { &mut *(appdata.cast::<Conversation>()) };
    // SAFETY: calloc of `count` zeroed responses; PAM takes ownership on success.
    let replies =
        unsafe { calloc(count, std::mem::size_of::<PamResponse>()) }.cast::<PamResponse>();
    if replies.is_null() {
        return PAM_BUF_ERR;
    }
    let fail = |replies: *mut PamResponse| {
        // SAFETY: every set reply was calloc'ed here; wiped and freed with the array.
        unsafe {
            for i in 0..count {
                let r = &mut *replies.add(i);
                if !r.resp.is_null() {
                    let len = CStr::from_ptr(r.resp).to_bytes().len();
                    std::ptr::write_bytes(r.resp, 0, len);
                    free(r.resp.cast());
                }
            }
            free(replies.cast());
        }
        PAM_CONV_ERR
    };
    for i in 0..count {
        // Linux-PAM passes an array of pointers to messages.
        // SAFETY: PAM gives `count` valid message pointers.
        let message = unsafe { &**msg.add(i) };
        let text = || {
            if message.msg.is_null() {
                ClientText::from("")
            } else {
                // SAFETY: a NUL-terminated string from PAM.
                let bytes = unsafe { CStr::from_ptr(message.msg) }.to_bytes();
                ClientText::from(String::from_utf8_lossy(bytes).as_ref())
            }
        };
        let answer: Option<&[u8]> = match message.msg_style {
            PAM_PROMPT_ECHO_OFF => {
                let Some(password) = conversation.password.take() else {
                    return fail(replies);
                };
                let reply = copy_out(password.bytes());
                drop(password);
                // SAFETY: within the array.
                unsafe { (*replies.add(i)).resp = reply };
                if reply.is_null() {
                    return fail(replies);
                }
                None
            }
            PAM_PROMPT_ECHO_ON => Some(conversation.user.as_bytes()),
            PAM_ERROR_MSG | PAM_TEXT_INFO => {
                if conversation.messages.len() < MAX_MESSAGES {
                    conversation.messages.push(text());
                }
                None
            }
            _ => return fail(replies),
        };
        if let Some(bytes) = answer {
            let reply = copy_out(bytes);
            if reply.is_null() {
                return fail(replies);
            }
            // SAFETY: within the array.
            unsafe { (*replies.add(i)).resp = reply };
        }
    }
    // SAFETY: resp is PAM's out pointer.
    unsafe { *resp = replies };
    PAM_SUCCESS
}

/// A calloc'ed NUL-terminated copy of `bytes` (PAM frees it), or null.
fn copy_out(bytes: &[u8]) -> *mut c_char {
    if bytes.contains(&0) {
        return std::ptr::null_mut();
    }
    // SAFETY: a zeroed buffer one byte longer, so it ends with NUL.
    let out = unsafe { calloc(bytes.len() + 1, 1) }.cast::<u8>();
    if !out.is_null() {
        // SAFETY: `out` holds bytes.len() + 1 bytes.
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), out, bytes.len()) };
    }
    out.cast()
}

/// One check, on the calling thread (blocks for seconds after a wrong password).
pub fn authenticate(user: &str, password: Secret, service: &Service) -> Answer {
    let (Ok(name), Ok(user)) = (CString::new(service.name.as_str()), CString::new(user)) else {
        return Answer::Unavailable;
    };
    let confdir = match &service.confdir {
        Some(dir) => match CString::new(dir.as_os_str().as_encoded_bytes()) {
            Ok(c) => Some(c),
            Err(_) => return Answer::Unavailable,
        },
        None => None,
    };
    let mut conversation = Box::new(Conversation {
        password: Some(password),
        user: user.clone(),
        messages: Vec::new(),
    });
    let conv = PamConv {
        conv: converse,
        appdata_ptr: (&mut *conversation as *mut Conversation).cast(),
    };
    let mut handle: *mut PamHandle = std::ptr::null_mut();
    // SAFETY: valid C strings and conversation, alive until pam_end below.
    let started = unsafe {
        pam_start_confdir(
            name.as_ptr(),
            user.as_ptr(),
            &conv,
            confdir.as_ref().map_or(std::ptr::null(), |c| c.as_ptr()),
            &mut handle,
        )
    };
    if started != PAM_SUCCESS || handle.is_null() {
        return Answer::Unavailable;
    }
    // SAFETY: a started handle.
    let mut status = unsafe { pam_authenticate(handle, 0) };
    if status == PAM_SUCCESS {
        // Refreshes credentials (a Kerberos ticket); failing it does not unlock.
        // SAFETY: as above.
        status = unsafe { pam_setcred(handle, PAM_REFRESH_CRED) };
    }
    // SAFETY: ends the handle started above; the conversation outlives it.
    unsafe { pam_end(handle, status) };
    let messages = std::mem::take(&mut conversation.messages);
    if status == PAM_SUCCESS {
        Answer::Right
    } else {
        Answer::Wrong(messages)
    }
}

/// The login name of the user running the shell: the passwd entry of the real uid,
/// else $USER.
pub fn login_name() -> String {
    unsafe extern "C" {
        fn getuid() -> u32;
    }
    // SAFETY: getuid cannot fail.
    let uid = unsafe { getuid() }.to_string();
    std::fs::read_to_string("/etc/passwd")
        .ok()
        .and_then(|passwd| {
            passwd.lines().find_map(|l| {
                let mut f = l.split(':');
                let name = f.next()?;
                (f.nth(1)? == uid).then(|| name.to_owned())
            })
        })
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| std::env::var("USER").unwrap_or_default())
}

#[cfg(test)]
mod tests;
