//! Notch mode (build plan, list 9): the copilot docked at the top centre of
//! the screen, around the camera notch of recent MacBooks. Folded, it is a
//! black band the width of the notch plus two "wings" (the status dot on the
//! left, the audio bars on the right); unfolded, it grows down from there.
//! On a screen without a notch (an external display, an older Mac), the same
//! band sits at the top centre.
//!
//! Placement uses AppKit directly (`setFrame:display:animate:`), in AppKit's
//! coordinates, so the panel can sit over the menu bar, where Tauri's
//! positioning would push it below.

use serde::Serialize;
use tauri::WebviewWindow;

/// The notch, or where the band goes on a screen without one (points).
#[derive(Debug, Clone, Copy, Serialize, PartialEq)]
pub struct Area {
    pub has_notch: bool,
    /// Width of the camera notch (or of a band's middle on a screen without one).
    pub width: f64,
    /// Height of the notch, or of the menu bar.
    pub height: f64,
}

/// A window `width` × `height` at the top centre, from `notch_frame`-style screen bounds
/// (x, y, w, h in AppKit coordinates: y up, from the primary screen's bottom-left).
pub fn top_centre(screen: (f64, f64, f64, f64), width: f64, height: f64, from_top: f64) -> (f64, f64, f64, f64) {
    let (sx, sy, sw, sh) = screen;
    let height = height.min(sh * 0.85);
    (sx + ((sw - width) / 2.0).round(), sy + sh - from_top - height, width, height)
}

#[cfg(target_os = "macos")]
mod mac {
    use objc2::encode::{Encode, Encoding};
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject, Bool};
    use objc2::{msg_send, sel};
    use objc2_foundation::NSArray;

    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default)]
    pub struct Point {
        pub x: f64,
        pub y: f64,
    }
    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default)]
    pub struct Size {
        pub w: f64,
        pub h: f64,
    }
    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default)]
    pub struct Rect {
        pub origin: Point,
        pub size: Size,
    }
    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default)]
    pub struct Insets {
        pub top: f64,
        pub left: f64,
        pub bottom: f64,
        pub right: f64,
    }
    // SAFETY: the layouts above are AppKit's CGPoint, CGSize, CGRect and NSEdgeInsets.
    unsafe impl Encode for Point {
        const ENCODING: Encoding = Encoding::Struct("CGPoint", &[f64::ENCODING, f64::ENCODING]);
    }
    unsafe impl Encode for Size {
        const ENCODING: Encoding = Encoding::Struct("CGSize", &[f64::ENCODING, f64::ENCODING]);
    }
    unsafe impl Encode for Rect {
        const ENCODING: Encoding = Encoding::Struct("CGRect", &[Point::ENCODING, Size::ENCODING]);
    }
    unsafe impl Encode for Insets {
        const ENCODING: Encoding = Encoding::Struct("NSEdgeInsets", &[f64::ENCODING, f64::ENCODING, f64::ENCODING, f64::ENCODING]);
    }

    /// The screen to dock on: the first with a notch, else the main screen.
    /// Returns its frame and, with a notch, (notch width, notch height).
    pub fn screen() -> Option<(Rect, Option<(f64, f64)>, f64)> {
        let cls = AnyClass::get(c"NSScreen")?;
        // SAFETY: NSScreen class methods and getters, on the main thread or not (they're read-only).
        unsafe {
            let screens: Retained<NSArray<AnyObject>> = msg_send![cls, screens];
            let mut fallback: Option<(Rect, Option<(f64, f64)>, f64)> = None;
            for s in screens.iter() {
                let frame: Rect = msg_send![&*s, frame];
                let visible: Rect = msg_send![&*s, visibleFrame];
                let menu_bar = (frame.origin.y + frame.size.h) - (visible.origin.y + visible.size.h);
                let has_insets: Bool = msg_send![&*s, respondsToSelector: sel!(safeAreaInsets)];
                if has_insets.as_bool() {
                    let insets: Insets = msg_send![&*s, safeAreaInsets];
                    if insets.top > 0.0 {
                        let left: Rect = msg_send![&*s, auxiliaryTopLeftArea];
                        let right: Rect = msg_send![&*s, auxiliaryTopRightArea];
                        let width = frame.size.w - left.size.w - right.size.w;
                        let notch = (width > 0.0 && width < frame.size.w / 2.0).then_some((width, insets.top));
                        if notch.is_some() {
                            return Some((frame, notch, menu_bar));
                        }
                    }
                }
                if fallback.is_none() {
                    fallback = Some((frame, None, menu_bar));
                }
            }
            // The first screen in the list is the one with the menu bar.
            fallback
        }
    }

    /// Set a window's frame (AppKit coordinates) and its level; main thread only.
    pub fn set_frame(ns_window: *mut std::ffi::c_void, r: Rect, animate: bool, level: isize) {
        // SAFETY: `ns_window` is a live NSWindow, used on the main thread.
        unsafe {
            let w = &*(ns_window as *const AnyObject);
            let _: () = msg_send![w, setLevel: level];
            let _: () = msg_send![w, setFrame: r, display: Bool::YES, animate: Bool::new(animate)];
        }
    }
}

/// Above the menu bar (NSPopUpMenuWindowLevel), so the band covers it around the notch.
#[cfg(target_os = "macos")]
const NOTCH_LEVEL: isize = 101;

/// The notch's size, or a band's size on a screen without one.
pub fn area() -> Area {
    #[cfg(target_os = "macos")]
    if let Some((_, notch, menu_bar)) = mac::screen() {
        return match notch {
            Some((w, h)) => Area { has_notch: true, width: w, height: h },
            None => Area { has_notch: false, width: 180.0, height: menu_bar.max(24.0) },
        };
    }
    Area { has_notch: false, width: 180.0, height: 32.0 }
}

/// Put `w` at the top centre of the notch screen: flush with the top, or `below_notch`
/// points under the notch (or the menu bar on a screen without one). The screen is read
/// on the main thread too, as AppKit requires (audit B.9): callers can be on any thread.
pub fn place(w: &WebviewWindow, width: f64, height: f64, below_notch: Option<f64>, animate: bool) {
    #[cfg(target_os = "macos")]
    {
        let w2 = w.clone();
        let _ = w.run_on_main_thread(move || {
            let Some((frame, notch, menu_bar)) = mac::screen() else { return };
            let from_top = below_notch.map(|gap| notch.map(|(_, h)| h).unwrap_or(menu_bar.max(24.0)) + gap).unwrap_or(0.0);
            let (x, y, fw, fh) = top_centre((frame.origin.x, frame.origin.y, frame.size.w, frame.size.h), width, height, from_top);
            if let Ok(ptr) = w2.ns_window() {
                mac::set_frame(ptr, mac::Rect { origin: mac::Point { x, y }, size: mac::Size { w: fw, h: fh } }, animate, NOTCH_LEVEL);
            }
        });
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (w, width, height, below_notch, animate);
}

/// Back to the floating copilot's level (NSStatusWindowLevel).
pub fn restore_level(w: &WebviewWindow) {
    #[cfg(target_os = "macos")]
    {
        let w2 = w.clone();
        let _ = w.run_on_main_thread(move || {
            if let Ok(ptr) = w2.ns_window() {
                // SAFETY: a live NSWindow on the main thread.
                unsafe {
                    let _: () = objc2::msg_send![&*(ptr as *const objc2::runtime::AnyObject), setLevel: 25isize];
                }
            }
        });
    }
    #[cfg(not(target_os = "macos"))]
    let _ = w;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn centred_at_the_top() {
        // A 1512 × 982 screen at the origin: a 400 × 300 panel, flush with the top.
        assert_eq!(top_centre((0.0, 0.0, 1512.0, 982.0), 400.0, 300.0, 0.0), (556.0, 682.0, 400.0, 300.0));
        // A second screen above the first, 40 points down from its top.
        assert_eq!(top_centre((0.0, 982.0, 1920.0, 1080.0), 360.0, 150.0, 40.0), (780.0, 1872.0, 360.0, 150.0));
        // Never taller than 85% of the screen.
        assert_eq!(top_centre((0.0, 0.0, 1000.0, 1000.0), 400.0, 2000.0, 0.0).3, 850.0);
    }

    #[test]
    #[ignore]
    fn live_area() {
        println!("notch: {:?}", area());
    }
}
