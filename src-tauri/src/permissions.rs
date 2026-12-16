//! The two permissions Apartee needs, asked during set-up with their reason
//! (build plan, card 7.2), never in the middle of a first real call:
//! the microphone (to hear the rep) and system audio recording (to hear the
//! customer). Apartee never asks for Accessibility or screen recording.
//!
//! The microphone goes through AVFoundation. System audio recording has no
//! public status call: it's read through macOS's TCC preflight, loaded at run
//! time; when that isn't available the state is "unknown" and the helper
//! beside System Settings (card 7.3) stays until closed.

use serde::Serialize;

#[derive(Debug, Clone, Copy, Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Granted,
    Denied,
    NotDetermined,
    Unknown,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq)]
pub struct Permissions {
    pub microphone: State,
    pub system_audio: State,
}

pub fn status() -> Permissions {
    Permissions { microphone: mac::microphone(), system_audio: mac::system_audio() }
}

/// Ask macOS (its dialog the first time). Blocks until answered.
pub fn request_microphone() -> bool {
    mac::request_microphone()
}

/// Ask for system audio recording; true when macOS says it's granted.
pub fn request_system_audio() -> bool {
    mac::request_system_audio()
}

#[cfg(target_os = "macos")]
mod mac {
    use std::ffi::{c_char, c_int, c_void, CString};
    use std::sync::mpsc;
    use std::time::Duration;

    use block2::RcBlock;
    use objc2::runtime::{AnyClass, Bool};
    use objc2::msg_send;
    use objc2_foundation::NSString;

    use super::State;

    #[link(name = "AVFoundation", kind = "framework")]
    extern "C" {}

    extern "C" {
        fn dlopen(path: *const c_char, mode: c_int) -> *mut c_void;
        fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        fn CFStringCreateWithCString(alloc: *const c_void, s: *const c_char, encoding: u32) -> *const c_void;
        fn CFRelease(o: *const c_void);
    }

    /// AVMediaTypeAudio.
    fn audio_type() -> objc2::rc::Retained<NSString> {
        NSString::from_str("soun")
    }

    pub fn microphone() -> State {
        let Some(cls) = AnyClass::get(c"AVCaptureDevice") else { return State::Unknown };
        // SAFETY: class method taking an AVMediaType, returning AVAuthorizationStatus (NSInteger).
        let s: isize = unsafe { msg_send![cls, authorizationStatusForMediaType: &*audio_type()] };
        match s {
            0 => State::NotDetermined,
            3 => State::Granted,
            _ => State::Denied,
        }
    }

    pub fn request_microphone() -> bool {
        let Some(cls) = AnyClass::get(c"AVCaptureDevice") else { return false };
        let (tx, rx) = mpsc::channel::<bool>();
        let block = RcBlock::new(move |granted: Bool| {
            let _ = tx.send(granted.as_bool());
        });
        // SAFETY: AVFoundation copies the block and calls it once.
        unsafe {
            let _: () = msg_send![cls, requestAccessForMediaType: &*audio_type(), completionHandler: &*block];
        }
        rx.recv_timeout(Duration::from_secs(300)).unwrap_or(false)
    }

    const RTLD_LAZY: c_int = 1;
    const UTF8: u32 = 0x0800_0100;
    type Preflight = unsafe extern "C" fn(service: *const c_void, options: *const c_void) -> c_int;
    type Request = unsafe extern "C" fn(service: *const c_void, options: *const c_void, done: *const c_void);

    /// A function from macOS's TCC framework, if it's there.
    fn tcc(name: &str) -> Option<*mut c_void> {
        let path = CString::new("/System/Library/PrivateFrameworks/TCC.framework/Versions/A/TCC").ok()?;
        let sym = CString::new(name).ok()?;
        // SAFETY: dlopen/dlsym with valid C strings; a null result means "not available".
        unsafe {
            let h = dlopen(path.as_ptr(), RTLD_LAZY);
            if h.is_null() {
                return None;
            }
            let f = dlsym(h, sym.as_ptr());
            (!f.is_null()).then_some(f)
        }
    }

    fn service() -> *const c_void {
        let s = CString::new("kTCCServiceAudioCapture").expect("no NUL");
        // SAFETY: creates a CFString the caller releases.
        unsafe { CFStringCreateWithCString(std::ptr::null(), s.as_ptr(), UTF8) }
    }

    pub fn system_audio() -> State {
        let Some(f) = tcc("TCCAccessPreflight") else { return State::Unknown };
        let svc = service();
        // SAFETY: TCCAccessPreflight(CFStringRef service, CFDictionaryRef options) -> int; the CFString is released after.
        let r = unsafe {
            let f: Preflight = std::mem::transmute(f);
            let r = f(svc, std::ptr::null());
            CFRelease(svc);
            r
        };
        match r {
            0 => State::Granted,
            1 => State::Denied,
            _ => State::NotDetermined,
        }
    }

    pub fn request_system_audio() -> bool {
        let Some(f) = tcc("TCCAccessRequest") else { return false };
        let (tx, rx) = mpsc::channel::<bool>();
        let block = RcBlock::new(move |granted: Bool| {
            let _ = tx.send(granted.as_bool());
        });
        let svc = service();
        // SAFETY: TCCAccessRequest(CFStringRef service, CFDictionaryRef options, void (^)(BOOL)); TCC copies the block.
        unsafe {
            let f: Request = std::mem::transmute(f);
            f(svc, std::ptr::null(), &*block as *const _ as *const c_void);
            CFRelease(svc);
        }
        rx.recv_timeout(Duration::from_secs(300)).unwrap_or(false)
    }
}

#[cfg(not(target_os = "macos"))]
mod mac {
    use super::State;
    pub fn microphone() -> State {
        State::Unknown
    }
    pub fn request_microphone() -> bool {
        false
    }
    pub fn system_audio() -> State {
        State::Unknown
    }
    pub fn request_system_audio() -> bool {
        false
    }
}

#[cfg(test)]
mod live {
    /// Read-only: the permission states on this Mac (no prompt).
    ///   cargo test --lib permissions::live -- --ignored --nocapture
    #[test]
    #[ignore]
    fn states_on_this_mac() {
        println!("permissions: {:?}", super::status());
    }
}
