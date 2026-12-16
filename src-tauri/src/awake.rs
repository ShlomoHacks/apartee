//! Keeping the Mac awake while it records (pilot audit MAC-17, card 1.14). In a call app the
//! call app holds its own assertion, but a Listen-only recording or an in-person meeting has
//! nobody else: the Mac could idle-sleep mid-meeting. One IOKit power assertion, from the start
//! of a recording to its stop. It never stops a lid being closed: that sleep is noticed and not
//! billed (`store::billable_minutes`). Also keeps App Nap off for the recording (`begin_activity`).

use std::ffi::{c_char, c_void, CString};
use std::sync::Mutex;

type CFStringRef = *const c_void;

#[link(name = "IOKit", kind = "framework")]
extern "C" {
    fn IOPMAssertionCreateWithName(kind: CFStringRef, level: u32, name: CFStringRef, id: *mut u32) -> i32;
    fn IOPMAssertionRelease(id: u32) -> i32;
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFStringCreateWithCString(alloc: *const c_void, s: *const c_char, encoding: u32) -> CFStringRef;
    fn CFRelease(cf: *const c_void);
}

const UTF8: u32 = 0x0800_0100;
const LEVEL_ON: u32 = 255;

static HELD: Mutex<Option<u32>> = Mutex::new(None);
/// The App Nap exemption while recording: macOS's "activity" object, retained (as an address).
static ACTIVITY: Mutex<Option<usize>> = Mutex::new(None);

/// While recording, macOS must not slow Apartee down when its windows are hidden behind the
/// call app (App Nap): it throttles the whole app, and speaker separation, running at a lower
/// priority, stalled for minutes (log of 25 Nov 2026: 127 s and 158 s behind on 0.1.52).
/// `NSActivityUserInitiatedAllowingIdleSystemSleep | NSActivityLatencyCritical`: idle sleep is
/// handled by the power assertion above.
fn begin_activity() {
    use objc2::runtime::{AnyClass, AnyObject};
    use objc2::msg_send;
    let mut held = ACTIVITY.lock().unwrap();
    if held.is_some() {
        return;
    }
    const USER_INITIATED_ALLOWING_IDLE_SLEEP: u64 = 0x00FF_FFFF & !(1 << 20);
    const LATENCY_CRITICAL: u64 = 0xFF_0000_0000;
    let Some(info_class) = AnyClass::get(c"NSProcessInfo") else { return };
    let reason = objc2_foundation::NSString::from_str("Apartee is recording a call");
    objc2::rc::autoreleasepool(|_| {
        // SAFETY: documented NSProcessInfo calls; the returned activity is retained here and
        // released in `end_activity`.
        unsafe {
            let info: *mut AnyObject = msg_send![info_class, processInfo];
            if info.is_null() {
                return;
            }
            let token: *mut AnyObject = msg_send![info, beginActivityWithOptions: USER_INITIATED_ALLOWING_IDLE_SLEEP | LATENCY_CRITICAL, reason: &*reason];
            if !token.is_null() {
                let _: *mut AnyObject = msg_send![token, retain];
                *held = Some(token as usize);
            }
        }
    });
}

fn end_activity() {
    use objc2::runtime::{AnyClass, AnyObject};
    use objc2::msg_send;
    let Some(token) = ACTIVITY.lock().unwrap().take() else { return };
    let Some(info_class) = AnyClass::get(c"NSProcessInfo") else { return };
    objc2::rc::autoreleasepool(|_| {
        // SAFETY: `token` is the activity retained in `begin_activity`, released once here.
        unsafe {
            let info: *mut AnyObject = msg_send![info_class, processInfo];
            let token = token as *mut AnyObject;
            if !info.is_null() {
                let _: () = msg_send![info, endActivity: token];
            }
            let _: () = msg_send![token, release];
        }
    });
}

fn cf(s: &str) -> CFStringRef {
    let c = CString::new(s).unwrap_or_default();
    // SAFETY: a valid C string; the CFString is released by the caller.
    unsafe { CFStringCreateWithCString(std::ptr::null(), c.as_ptr(), UTF8) }
}

/// Hold the Mac awake (idle sleep only) until `release`. Twice is once.
pub fn hold() {
    begin_activity();
    let mut held = HELD.lock().unwrap();
    if held.is_some() {
        return;
    }
    let (kind, name) = (cf("PreventUserIdleSystemSleep"), cf("Apartee is recording a call"));
    if kind.is_null() || name.is_null() {
        return;
    }
    let mut id = 0u32;
    // SAFETY: valid CFStrings and an out pointer; both strings are released right after.
    let r = unsafe { IOPMAssertionCreateWithName(kind, LEVEL_ON, name, &mut id) };
    unsafe {
        CFRelease(kind);
        CFRelease(name);
    }
    if r == 0 {
        *held = Some(id);
    } else {
        log::warn!("couldn't keep the Mac awake during the recording ({r})");
    }
}

/// Let the Mac sleep again.
pub fn release() {
    end_activity();
    if let Some(id) = HELD.lock().unwrap().take() {
        // SAFETY: an id this module created and hasn't released.
        unsafe { IOPMAssertionRelease(id) };
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn hold_and_release() {
        super::hold();
        super::hold();
        assert!(super::HELD.lock().unwrap().is_some());
        assert!(super::ACTIVITY.lock().unwrap().is_some(), "App Nap is off while recording");
        super::release();
        assert!(super::HELD.lock().unwrap().is_none());
        assert!(super::ACTIVITY.lock().unwrap().is_none());
    }
}
