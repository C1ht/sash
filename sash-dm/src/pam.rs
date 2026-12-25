// SPDX-License-Identifier: Apache-2.0

//! libpam, the calls a login needs (pam(3), pam_conv(3)); no crate. One transaction at a
//! time, in the worker process only (worker.rs). PAM's questions go to a [`Talk`], which
//! relays them to the login screen; nothing PAM says or is told is logged.

use std::{
    cell::RefCell,
    ffi::{CStr, CString, c_char, c_int, c_void},
    rc::Rc,
};

use sash_dm::{Kind, Secret};

/// PAM's return codes used here (_pam_types.h).
pub const SUCCESS: i32 = 0;
pub const SYSTEM_ERR: i32 = 4;
pub const BUF_ERR: i32 = 5;
#[cfg(test)]
pub const AUTH_ERR: i32 = 7;
pub const NEW_AUTHTOK_REQD: i32 = 12;
pub const ACCT_EXPIRED: i32 = 13;
pub const CONV_ERR: i32 = 19;
#[cfg(test)]
pub const AUTHTOK_ERR: i32 = 20;

const PROMPT_ECHO_OFF: c_int = 1;
const PROMPT_ECHO_ON: c_int = 2;
const ERROR_MSG: c_int = 3;
const TEXT_INFO: c_int = 4;
const ESTABLISH_CRED: c_int = 0x0002;
const DELETE_CRED: c_int = 0x0004;
const CHANGE_EXPIRED_AUTHTOK: c_int = 0x0020;
const ITEM_USER: c_int = 2;
const ITEM_TTY: c_int = 3;
/// PAM_MAX_NUM_MSG.
const MAX_MESSAGES: usize = 32;

/// Who answers PAM's questions.
pub trait Talk {
    /// Shows `text`; the answer for a question, None for words. Err: nobody answers.
    fn ask(&mut self, kind: Kind, text: &str) -> Result<Option<Secret>, ()>;
}

#[repr(C)]
struct Message {
    style: c_int,
    msg: *const c_char,
}

#[repr(C)]
struct Response {
    resp: *mut c_char,
    retcode: c_int,
}

#[repr(C)]
struct Conv {
    conv:
        unsafe extern "C" fn(c_int, *mut *const Message, *mut *mut Response, *mut c_void) -> c_int,
    appdata: *mut c_void,
}

#[repr(C)]
struct Handle {
    _private: [u8; 0],
}

#[link(name = "pam")]
unsafe extern "C" {
    fn pam_start(
        service: *const c_char,
        user: *const c_char,
        conv: *const Conv,
        handle: *mut *mut Handle,
    ) -> c_int;
    fn pam_end(handle: *mut Handle, status: c_int) -> c_int;
    fn pam_authenticate(handle: *mut Handle, flags: c_int) -> c_int;
    fn pam_acct_mgmt(handle: *mut Handle, flags: c_int) -> c_int;
    fn pam_chauthtok(handle: *mut Handle, flags: c_int) -> c_int;
    fn pam_setcred(handle: *mut Handle, flags: c_int) -> c_int;
    fn pam_open_session(handle: *mut Handle, flags: c_int) -> c_int;
    fn pam_close_session(handle: *mut Handle, flags: c_int) -> c_int;
    fn pam_set_item(handle: *mut Handle, item: c_int, value: *const c_void) -> c_int;
    fn pam_get_item(handle: *const Handle, item: c_int, value: *mut *const c_void) -> c_int;
    fn pam_putenv(handle: *mut Handle, name_value: *const c_char) -> c_int;
    fn pam_getenvlist(handle: *mut Handle) -> *mut *mut c_char;
}

/// What the callback is given: a stable address for the shared talker.
type Shared = Rc<RefCell<dyn Talk>>;

/// PAM's conversation callback. Answers are allocated with calloc: PAM wipes and frees
/// them. A panic here cannot unwind into C: the worker aborts, which is a refusal.
unsafe extern "C" fn converse(
    count: c_int,
    messages: *mut *const Message,
    out: *mut *mut Response,
    appdata: *mut c_void,
) -> c_int {
    let Ok(n) = usize::try_from(count) else {
        return CONV_ERR;
    };
    if !(1..=MAX_MESSAGES).contains(&n) || messages.is_null() || out.is_null() || appdata.is_null()
    {
        return CONV_ERR;
    }
    // SAFETY: `appdata` is the `Box<Shared>` of the `Transaction` making this call.
    let talk = unsafe { &*appdata.cast::<Shared>() };
    let Ok(mut talk) = talk.try_borrow_mut() else {
        return CONV_ERR;
    };
    // SAFETY: plain allocation; checked below.
    let replies = unsafe { libc::calloc(n, size_of::<Response>()) }.cast::<Response>();
    if replies.is_null() {
        return BUF_ERR;
    }
    for i in 0..n {
        // SAFETY: Linux-PAM passes `n` pointers to messages (pam_conv(3)).
        let message = unsafe { &**messages.add(i) };
        let text = if message.msg.is_null() {
            String::new()
        } else {
            // SAFETY: a NUL-terminated string PAM keeps for the call.
            String::from_utf8_lossy(unsafe { CStr::from_ptr(message.msg) }.to_bytes()).into_owned()
        };
        let kind = match message.style {
            PROMPT_ECHO_OFF => Some(Kind::Secret),
            PROMPT_ECHO_ON => Some(Kind::Visible),
            ERROR_MSG => Some(Kind::Error),
            TEXT_INFO => Some(Kind::Info),
            _ => None,
        };
        let answer = kind.ok_or(()).and_then(|kind| {
            let answer = talk.ask(kind, &text)?;
            match (kind.is_question(), answer) {
                (true, Some(secret)) => c_copy(secret.bytes()).ok_or(()),
                (false, None) => Ok(std::ptr::null_mut()),
                _ => Err(()),
            }
        });
        match answer {
            // SAFETY: `i` is within the array.
            Ok(resp) => unsafe { (*replies.add(i)).resp = resp },
            Err(()) => {
                // SAFETY: the array and the answers set in it were allocated here.
                unsafe { discard(replies, i) };
                return CONV_ERR;
            }
        }
    }
    // SAFETY: PAM's out pointer, checked above; PAM owns the array from here.
    unsafe { *out = replies };
    SUCCESS
}

/// A calloc'ed C string of `bytes`; None with a NUL inside or no memory.
fn c_copy(bytes: &[u8]) -> Option<*mut c_char> {
    if bytes.contains(&0) {
        return None;
    }
    // SAFETY: zeroed, one byte longer than what is copied, so it ends with a NUL.
    let out = unsafe { libc::calloc(bytes.len() + 1, 1) }.cast::<u8>();
    if out.is_null() {
        return None;
    }
    // SAFETY: `out` holds more than `bytes.len()` bytes and overlaps nothing.
    unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), out, bytes.len()) };
    Some(out.cast())
}

/// Wipes and frees the first `n` answers, and the array.
///
/// # Safety
/// `replies` is an array from `converse` with at least `n` entries, not yet PAM's.
unsafe fn discard(replies: *mut Response, n: usize) {
    for i in 0..n {
        // SAFETY: as the caller promises; each answer is null or from `c_copy`.
        unsafe {
            let resp = (*replies.add(i)).resp;
            if !resp.is_null() {
                for at in 0..libc::strlen(resp) {
                    std::ptr::write_volatile(resp.add(at), 0);
                }
                libc::free(resp.cast());
            }
        }
    }
    // SAFETY: allocated by calloc in `converse`.
    unsafe { libc::free(replies.cast()) };
}

/// One PAM transaction, from pam_start to pam_end.
pub struct Transaction {
    handle: *mut Handle,
    /// The callback's appdata; boxed so its address stays, freed after pam_end.
    _talk: Box<Shared>,
    /// The last code, which pam_end is told.
    last: c_int,
}

impl Transaction {
    /// Starts `service` for `user` on `tty`.
    pub fn start(service: &str, user: &str, tty: &str, talk: Shared) -> Result<Self, i32> {
        let c = |s: &str| CString::new(s).map_err(|_| SYSTEM_ERR);
        let (service, user) = (c(service)?, c(user)?);
        let talk = Box::new(talk);
        let conv = Conv {
            conv: converse,
            appdata: (&raw const *talk).cast_mut().cast(),
        };
        let mut handle = std::ptr::null_mut();
        // SAFETY: valid strings; PAM copies them and `conv` (the struct, not the talker,
        // which the returned value keeps alive).
        let code = unsafe { pam_start(service.as_ptr(), user.as_ptr(), &conv, &mut handle) };
        if code != SUCCESS || handle.is_null() {
            return Err(if code == SUCCESS { SYSTEM_ERR } else { code });
        }
        let mut this = Self {
            handle,
            _talk: talk,
            last: SUCCESS,
        };
        match this.set_tty(tty) {
            SUCCESS => Ok(this),
            code => Err(code),
        }
    }

    /// The terminal the modules are told. logind makes no session when it is another one
    /// than XDG_VTNR says.
    pub fn set_tty(&mut self, tty: &str) -> i32 {
        let Ok(tty) = CString::new(tty) else {
            return SYSTEM_ERR;
        };
        // SAFETY: a started handle and a valid string, which PAM copies.
        self.last = unsafe { pam_set_item(self.handle, ITEM_TTY, tty.as_ptr().cast()) };
        self.last
    }

    fn call(&mut self, f: unsafe extern "C" fn(*mut Handle, c_int) -> c_int, flags: c_int) -> i32 {
        // SAFETY: a started handle, ended only when this value is dropped.
        self.last = unsafe { f(self.handle, flags) };
        self.last
    }

    pub fn authenticate(&mut self) -> i32 {
        self.call(pam_authenticate, 0)
    }

    pub fn account(&mut self) -> i32 {
        self.call(pam_acct_mgmt, 0)
    }

    pub fn change_expired(&mut self) -> i32 {
        self.call(pam_chauthtok, CHANGE_EXPIRED_AUTHTOK)
    }

    pub fn establish(&mut self) -> i32 {
        self.call(pam_setcred, ESTABLISH_CRED)
    }

    pub fn delete(&mut self) -> i32 {
        self.call(pam_setcred, DELETE_CRED)
    }

    pub fn open(&mut self) -> i32 {
        self.call(pam_open_session, 0)
    }

    pub fn close(&mut self) -> i32 {
        self.call(pam_close_session, 0)
    }

    /// The user PAM ended up with (a module may change it).
    pub fn user(&self) -> Option<String> {
        let mut value = std::ptr::null();
        // SAFETY: a started handle; the string stays PAM's and is copied at once.
        unsafe {
            if pam_get_item(self.handle, ITEM_USER, &mut value) != SUCCESS || value.is_null() {
                return None;
            }
            CStr::from_ptr(value.cast()).to_str().ok().map(String::from)
        }
    }

    pub fn put_env(&mut self, name: &str, value: &str) -> i32 {
        let Ok(pair) = CString::new(format!("{name}={value}")) else {
            return SYSTEM_ERR;
        };
        // SAFETY: a started handle; PAM copies the string.
        unsafe { pam_putenv(self.handle, pair.as_ptr()) }
    }

    /// PAM's environment for the session.
    pub fn env(&mut self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        // SAFETY: a malloc'ed, null-terminated array of malloc'ed strings, ours to free
        // (pam_getenvlist(3)).
        unsafe {
            let list = pam_getenvlist(self.handle);
            if list.is_null() {
                return out;
            }
            let mut at = list;
            while !(*at).is_null() {
                if let Ok(pair) = CStr::from_ptr(*at).to_str()
                    && let Some((k, v)) = pair.split_once('=')
                {
                    out.push((k.to_owned(), v.to_owned()));
                }
                libc::free((*at).cast());
                at = at.add(1);
            }
            libc::free(list.cast());
        }
        out
    }
}

impl Drop for Transaction {
    fn drop(&mut self) {
        // SAFETY: started once, ended once; the talker outlives this call.
        unsafe { pam_end(self.handle, self.last) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::offset_of;

    /// The layouts of pam_appl.h's structs on a 64-bit machine (int, then a pointer).
    #[test]
    #[cfg(target_pointer_width = "64")]
    fn layouts() {
        assert_eq!(
            (offset_of!(Message, style), offset_of!(Message, msg)),
            (0, 8)
        );
        assert_eq!(size_of::<Message>(), 16);
        assert_eq!(
            (offset_of!(Response, resp), offset_of!(Response, retcode)),
            (0, 8)
        );
        assert_eq!(size_of::<Response>(), 16);
        assert_eq!((offset_of!(Conv, conv), offset_of!(Conv, appdata)), (0, 8));
        assert_eq!(size_of::<Conv>(), 16);
    }

    struct Script(Vec<(Kind, String)>, Vec<Result<Option<&'static str>, ()>>);
    impl Talk for Script {
        fn ask(&mut self, kind: Kind, text: &str) -> Result<Option<Secret>, ()> {
            self.0.push((kind, text.into()));
            self.1
                .remove(0)
                .map(|a| a.map(|a| Secret::new(a.as_bytes().to_vec())))
        }
    }

    /// The callback, called as PAM calls it (no libpam involved).
    fn call(
        messages: &[(c_int, &CStr)],
        answers: Vec<Result<Option<&'static str>, ()>>,
    ) -> (c_int, Vec<Option<String>>, Vec<(Kind, String)>) {
        let script = Rc::new(RefCell::new(Script(Vec::new(), answers)));
        let shared: Box<Shared> = Box::new(script.clone());
        let structs: Vec<Message> = messages
            .iter()
            .map(|(style, text)| Message {
                style: *style,
                msg: text.as_ptr(),
            })
            .collect();
        let mut pointers: Vec<*const Message> = structs.iter().map(|m| &raw const *m).collect();
        let mut out = std::ptr::null_mut();
        // SAFETY: valid pointers for the length given.
        let code = unsafe {
            converse(
                messages.len() as c_int,
                pointers.as_mut_ptr(),
                &mut out,
                (&raw const *shared).cast_mut().cast(),
            )
        };
        let mut got = Vec::new();
        if code == SUCCESS {
            for i in 0..messages.len() {
                // SAFETY: the callback gave as many responses as messages.
                let resp = unsafe { (*out.add(i)).resp };
                got.push((!resp.is_null()).then(|| {
                    // SAFETY: a C string from `c_copy`.
                    unsafe { CStr::from_ptr(resp) }.to_str().unwrap().to_owned()
                }));
            }
            // SAFETY: what PAM would do with them.
            unsafe { discard(out, messages.len()) };
        }
        let asked = script.borrow().0.clone();
        (code, got, asked)
    }

    #[test]
    fn the_callback_relays_every_style() {
        let (code, got, asked) = call(
            &[
                (TEXT_INFO, c"hello"),
                (PROMPT_ECHO_ON, c"Code:"),
                (PROMPT_ECHO_OFF, c"Password:"),
                (ERROR_MSG, c"oops"),
            ],
            vec![Ok(None), Ok(Some("123")), Ok(Some("pw")), Ok(None)],
        );
        assert_eq!(code, SUCCESS);
        assert_eq!(got, [None, Some("123".into()), Some("pw".into()), None]);
        assert_eq!(asked[2], (Kind::Secret, "Password:".into()));
    }

    #[test]
    fn the_callback_refuses() {
        let p = (PROMPT_ECHO_OFF, c"Password:");
        // Nobody answers; a question answered with nothing; an unknown style; a NUL.
        assert_eq!(call(&[p, p], vec![Ok(Some("pw")), Err(())]).0, CONV_ERR);
        assert_eq!(call(&[p], vec![Ok(None)]).0, CONV_ERR);
        assert_eq!(call(&[(7, c"binary")], vec![]).0, CONV_ERR);
        assert_eq!(call(&[p], vec![Ok(Some("a\0b"))]).0, CONV_ERR);
        assert_eq!(call(&[], vec![]).0, CONV_ERR);
        assert_eq!(call(&[p; 33], vec![]).0, CONV_ERR);
    }
}
