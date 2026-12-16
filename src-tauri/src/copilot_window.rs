//! The floating copilot: a frameless heads-up panel over the presenter's
//! desktop. It is a slim pill while there is nothing to answer and grows to
//! fit an answer. The page measures itself and calls `fit`; this module
//! keeps the panel on screen and remembers whether it is folded.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, WebviewWindow};

/// Gap from the screen edges when first placed, in points.
const MARGIN: f64 = 16.0;
/// The panel never takes more than this share of the screen height.
const MAX_SCREEN_SHARE: f64 = 0.85;
/// Width of the unfolded panel; the first placement uses it so unfolding stays on screen.
const PANEL_WIDTH: f64 = 380.0;

static COLLAPSED: AtomicBool = AtomicBool::new(false);
/// Placed in the top-right corner once; after that it stays where the user drags it.
static PLACED: AtomicBool = AtomicBool::new(false);

pub fn is_collapsed() -> bool {
    COLLAPSED.load(Ordering::SeqCst)
}

fn window(app: &AppHandle) -> Option<WebviewWindow> {
    app.get_webview_window("copilot")
}

/// Fold into the pill, or unfold. The page resizes the window in response.
pub fn set_collapsed(app: &AppHandle, collapsed: bool) -> tauri::Result<()> {
    COLLAPSED.store(collapsed, Ordering::SeqCst);
    app.emit("copilot-collapsed", collapsed)
}

/// Resize to the page's content, anchored at the top-left corner, then nudge
/// the panel back inside the screen if it would run off an edge.
pub fn fit(app: &AppHandle, width: f64, height: f64) -> tauri::Result<()> {
    let Some(w) = window(app) else { return Ok(()) };
    // Notch mode (list 9): docked at the top centre, growing down.
    if in_notch(app) {
        crate::notch::place(&w, width, height.max(1.0), None, true);
        return Ok(());
    }
    let scale = w.scale_factor()?;
    let mut height = height.max(1.0);
    let Some(monitor) = w.current_monitor()? else {
        return w.set_size(LogicalSize::new(width, height));
    };
    let area = monitor.work_area();
    let (ax, ay) = (area.position.x as f64 / scale, area.position.y as f64 / scale);
    let (aw, ah) = (area.size.width as f64 / scale, area.size.height as f64 / scale);
    height = height.min(ah * MAX_SCREEN_SHARE);
    let pos = w.outer_position()?.to_logical::<f64>(scale);
    let x = pos.x.min(ax + aw - width).max(ax);
    let y = pos.y.min(ay + ah - height).max(ay);
    w.set_size(LogicalSize::new(width, height))?;
    if (x - pos.x).abs() > 0.5 || (y - pos.y).abs() > 0.5 {
        w.set_position(LogicalPosition::new(x, y))?;
    }
    Ok(())
}

/// First time only: top-right corner of the screen, under the menu bar,
/// away from Meet's controls and the middle of the shared screen.
fn place_once(w: &WebviewWindow) {
    if in_notch(w.app_handle()) {
        return;
    }
    if PLACED.swap(true, Ordering::SeqCst) {
        return;
    }
    // Where it was last on this display (card 4.6), else the top-right corner.
    if let Ok(Some(m)) = w.current_monitor() {
        let dir = w.app_handle().state::<crate::AppState>().data_dir.clone();
        if let Some((x, y)) = load_prefs(&dir).positions.get(&monitor_key(&m)).copied() {
            let _ = w.set_position(LogicalPosition::new(x, y));
            return;
        }
    }
    let (Ok(scale), Ok(Some(monitor))) = (w.scale_factor(), w.current_monitor()) else { return };
    let area = monitor.work_area();
    let x = (area.position.x as f64 + area.size.width as f64) / scale - PANEL_WIDTH - MARGIN;
    let y = area.position.y as f64 / scale + MARGIN;
    let _ = w.set_position(LogicalPosition::new(x, y));
}

/// Make the copilot a floating overlay that also shows over full-screen apps
/// (Keynote, a full-screen browser, a full-screen Meet).
///
/// A normal window, even "always on top" on all desktops, stays out of another
/// app's full-screen space. A non-activating panel can join it, at a level
/// above that app's windows. Non-activating also means clicking the copilot
/// (Done, Copy, Help) leaves the demo app active: no click needed to get back.
/// Call once, on the main thread, before the window is first shown.
#[cfg(target_os = "macos")]
pub fn make_overlay(app: &AppHandle) {
    if let Some(w) = window(app) {
        make_panel(&w);
    }
}

/// The same for any small floating window (the call card, the permission helper).
#[cfg(target_os = "macos")]
pub fn make_panel(w: &WebviewWindow) {
    use objc2::runtime::AnyObject;
    use objc2_app_kit::{NSPanel, NSStatusWindowLevel, NSWindowCollectionBehavior, NSWindowStyleMask};

    let Ok(ptr) = w.ns_window() else { return };
    // SAFETY: `ptr` is the live NSWindow of the copilot window, used on the
    // main thread. The panel class is an NSPanel subclass with no extra instance
    // data, so the object stays valid with that class (tauri-nspanel does the same).
    unsafe {
        objc2::ffi::object_setClass(ptr as *mut AnyObject, panel_class());
        let panel = &*(ptr as *const NSPanel);
        panel.setStyleMask(panel.styleMask() | NSWindowStyleMask::NonactivatingPanel);
        panel.setFloatingPanel(true);
        panel.setBecomesKeyOnlyIfNeeded(true);
        panel.setHidesOnDeactivate(false);
        panel.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::FullScreenAuxiliary
                | NSWindowCollectionBehavior::Stationary
                | NSWindowCollectionBehavior::IgnoresCycle,
        );
        panel.setLevel(NSStatusWindowLevel);
        // Audit B.7: text fields in the panel need it to accept keyboard focus.
        let can_type: bool = panel.canBecomeKeyWindow();
        log::info!("{} panel ready (keyboard focus allowed: {can_type})", w.label());
    }
}

/// NSPanel, except that it may take keyboard focus (audit B.7). A borderless NSPanel
/// answers NO to `canBecomeKeyWindow`, and swapping the window's class to plain NSPanel
/// drops the override the window had, so text fields in it (the copilot's ask box, the
/// call card's prospect name) couldn't be typed into. It still never becomes the main
/// window, and only takes focus when a text field needs it (becomesKeyOnlyIfNeeded).
#[cfg(target_os = "macos")]
fn panel_class() -> &'static objc2::runtime::AnyClass {
    use objc2::runtime::{AnyClass, AnyObject, Bool, ClassBuilder, Sel};
    use objc2::{sel, ClassType};
    use objc2_app_kit::NSPanel;
    static CLASS: std::sync::OnceLock<&'static AnyClass> = std::sync::OnceLock::new();
    CLASS.get_or_init(|| {
        extern "C-unwind" fn yes(_this: *mut AnyObject, _cmd: Sel) -> Bool {
            Bool::YES
        }
        extern "C-unwind" fn no(_this: *mut AnyObject, _cmd: Sel) -> Bool {
            Bool::NO
        }
        match ClassBuilder::new(c"AparteePanel", NSPanel::class()) {
            Some(mut b) => {
                // SAFETY: both methods take no arguments and return BOOL, like NSWindow's.
                unsafe {
                    b.add_method(sel!(canBecomeKeyWindow), yes as extern "C-unwind" fn(*mut AnyObject, Sel) -> Bool);
                    b.add_method(sel!(canBecomeMainWindow), no as extern "C-unwind" fn(*mut AnyObject, Sel) -> Bool);
                }
                b.register()
            }
            // Already registered (by this process): use it.
            None => AnyClass::get(c"AparteePanel").unwrap_or(NSPanel::class()),
        }
    })
}

#[cfg(not(target_os = "macos"))]
pub fn make_overlay(_app: &AppHandle) {}

#[cfg(not(target_os = "macos"))]
pub fn make_panel(_w: &WebviewWindow) {}

/// The front System Settings window (global points: x, y, w, h), for the permission helper (card 7.3).
#[cfg(target_os = "macos")]
pub fn system_settings_bounds() -> Option<(f64, f64, f64, f64)> {
    cg::on_screen_windows()
        .into_iter()
        .find(|w| w.layer == 0 && (w.owner == "System Settings" || w.owner == "System Preferences") && w.w > 200.0)
        .map(|w| (w.x, w.y, w.w, w.h))
}

#[cfg(not(target_os = "macos"))]
pub fn system_settings_bounds() -> Option<(f64, f64, f64, f64)> {
    None
}

/// Put text on the clipboard. Done natively: the copilot panel never takes
/// keyboard focus, and the web clipboard can refuse a page without focus.
#[cfg(target_os = "macos")]
pub fn copy_text(text: &str) -> bool {
    use objc2_app_kit::{NSPasteboard, NSPasteboardTypeString};
    use objc2_foundation::NSString;
    // SAFETY: plain AppKit calls on the shared pasteboard.
    unsafe {
        let pb = NSPasteboard::generalPasteboard();
        pb.clearContents();
        pb.setString_forType(&NSString::from_str(text), NSPasteboardTypeString)
    }
}

#[cfg(not(target_os = "macos"))]
pub fn copy_text(_text: &str) -> bool {
    false
}

// ---------------------------------------------------------------- window settings (build plan, cards 4.5–4.7)

const PREFS_FILE: &str = "copilot.json";
/// How far one press of ⌃⌥⇧ + an arrow moves the panel, in points.
const STEP: f64 = 40.0;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Prefs {
    /// Card 4.5: include the copilot in screen shares and recordings (off: hidden from them).
    #[serde(default)]
    pub in_shares: bool,
    /// Card 4.7: hide the floating copilot while Apartee's own window is in front.
    #[serde(default)]
    pub hide_behind_main: bool,
    /// Card 4.6: "this" (where it was last, per display) or "meeting" (the meeting's display when a call starts).
    #[serde(default = "this_display")]
    pub show_on: String,
    /// Where the panel was last on each display (logical points), by display.
    #[serde(default)]
    pub positions: BTreeMap<String, (f64, f64)>,
    /// List 9: "floating" (default) or "notch" (docked at the top centre, around the notch).
    #[serde(default = "floating")]
    pub placement: String,
    /// The notes window closes once a note is saved with Return (off: it stays open for the next).
    #[serde(default = "yes")]
    pub notes_close: bool,
}

fn yes() -> bool {
    true
}

fn floating() -> String {
    "floating".into()
}

/// The copilot is docked in the notch (list 9).
pub fn in_notch(app: &AppHandle) -> bool {
    load_prefs(&app.state::<crate::AppState>().data_dir).placement == "notch"
}

/// Switch between the floating panel and the notch: the page re-measures, the panel moves.
pub fn apply_placement(app: &AppHandle, dir: &Path, notch: bool) {
    if let Some(w) = window(app) {
        if !notch {
            crate::notch::restore_level(&w);
            if let Ok(Some(m)) = w.current_monitor() {
                place_on(&w, dir, &m);
            }
        }
    }
    let _ = app.emit("copilot-placement", if notch { "notch" } else { "floating" });
}

fn this_display() -> String {
    "this".into()
}

impl Default for Prefs {
    fn default() -> Self {
        Self { in_shares: false, hide_behind_main: false, show_on: this_display(), positions: BTreeMap::new(), placement: floating(), notes_close: true }
    }
}

/// The window settings, read from disk once and kept in memory (audit C.6): a drag moves the
/// window about 60 times a second, and every resize asks whether it's in the notch.
static PREFS: std::sync::Mutex<Option<(std::path::PathBuf, Prefs)>> = std::sync::Mutex::new(None);

pub fn load_prefs(dir: &Path) -> Prefs {
    let mut cached = PREFS.lock().unwrap();
    if let Some((_, p)) = cached.as_ref().filter(|(d, _)| d == dir) {
        return p.clone();
    }
    let p: Prefs = std::fs::read(dir.join(PREFS_FILE)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    *cached = Some((dir.to_path_buf(), p.clone()));
    p
}

pub fn save_prefs(dir: &Path, p: &Prefs) -> anyhow::Result<()> {
    *PREFS.lock().unwrap() = Some((dir.to_path_buf(), p.clone()));
    write_prefs(dir, p)
}

fn write_prefs(dir: &Path, p: &Prefs) -> anyhow::Result<()> {
    std::fs::create_dir_all(dir)?;
    std::fs::write(dir.join(PREFS_FILE), serde_json::to_vec_pretty(p)?)?;
    Ok(())
}

/// When the panel last moved (ms), and whether a save is waiting for the drag to end.
static LAST_MOVE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static SAVE_WAITING: AtomicBool = AtomicBool::new(false);

/// Write the settings to disk 300 ms after the last move (audit C.6): one save per drag.
fn save_after_moves(dir: &Path) {
    LAST_MOVE.store(crate::store::now_ms(), Ordering::SeqCst);
    if SAVE_WAITING.swap(true, Ordering::SeqCst) {
        return;
    }
    let dir = dir.to_path_buf();
    std::thread::spawn(move || {
        while crate::store::now_ms().saturating_sub(LAST_MOVE.load(Ordering::SeqCst)) < 300 {
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        SAVE_WAITING.store(false, Ordering::SeqCst);
        if let Err(e) = write_prefs(&dir, &load_prefs(&dir)) {
            log::warn!("copilot position not saved: {e:#}");
        }
    });
}

/// Card 4.5: hidden from screen sharing (the default), or visible in shares and recordings.
pub fn apply_in_shares(app: &AppHandle, in_shares: bool) {
    if let Some(w) = window(app) {
        if let Err(e) = w.set_content_protected(!in_shares) {
            log::warn!("copilot screen-share setting: {e}");
        }
    }
    // The notes window follows the copilot.
    if let Some(w) = app.get_webview_window(crate::popups::NOTES) {
        let _ = w.set_content_protected(!in_shares);
    }
    let _ = app.emit("copilot-in-shares", in_shares);
}

/// A display's key: its name and size, so the same screen plugged in again is recognised.
fn monitor_key(m: &tauri::Monitor) -> String {
    format!("{}·{}x{}", m.name().map(String::as_str).unwrap_or("display"), m.size().width, m.size().height)
}

/// Remember where the panel is on its current display (called when it moves).
pub fn remember_position(app: &AppHandle, dir: &Path) {
    let Some(w) = window(app) else { return };
    if load_prefs(dir).placement == "notch" {
        return;
    }
    let (Ok(scale), Ok(Some(m)), Ok(pos)) = (w.scale_factor(), w.current_monitor(), w.outer_position()) else { return };
    let pos = pos.to_logical::<f64>(scale);
    let mut p = load_prefs(dir);
    let key = monitor_key(&m);
    if p.positions.get(&key) == Some(&(pos.x, pos.y)) {
        return;
    }
    p.positions.insert(key, (pos.x, pos.y));
    *PREFS.lock().unwrap() = Some((dir.to_path_buf(), p));
    save_after_moves(dir);
}

/// The top-right corner of a display's work area, for a panel of `width`.
fn corner(m: &tauri::Monitor, width: f64) -> (f64, f64) {
    let scale = m.scale_factor();
    let area = m.work_area();
    ((area.position.x as f64 + area.size.width as f64) / scale - width - MARGIN, area.position.y as f64 / scale + MARGIN)
}

/// Put the panel on `m`: where it was last on that display, else its top-right corner.
fn place_on(w: &WebviewWindow, dir: &Path, m: &tauri::Monitor) {
    let (x, y) = load_prefs(dir).positions.get(&monitor_key(m)).copied().unwrap_or_else(|| corner(m, PANEL_WIDTH));
    let _ = w.set_position(LogicalPosition::new(x, y));
}

/// When a call starts with "Show on: the display with the meeting" (card 4.6):
/// move the panel to the display showing the meeting app's front window.
pub fn place_for_call(app: &AppHandle, dir: &Path) {
    let p = load_prefs(dir);
    if p.show_on != "meeting" || p.placement == "notch" {
        return;
    }
    let Some(w) = window(app) else { return };
    let Some((cx, cy)) = meeting_window_center() else { return };
    let Ok(monitors) = w.available_monitors() else { return };
    let found = monitors.into_iter().find(|m| {
        let s = m.scale_factor();
        let (x, y) = (m.position().x as f64 / s, m.position().y as f64 / s);
        let (mw, mh) = (m.size().width as f64 / s, m.size().height as f64 / s);
        cx >= x && cx < x + mw && cy >= y && cy < y + mh
    });
    if let Some(m) = found {
        if w.current_monitor().ok().flatten().map(|c| monitor_key(&c)) != Some(monitor_key(&m)) {
            place_on(&w, dir, &m);
        }
    }
}

/// ⌃⌥⇧ + arrows move the panel; ⌃⌥⇧0 puts it back in the top-right corner (card 4.6).
pub fn nudge(app: &AppHandle, dir: &Path, dx: f64, dy: f64, reset: bool) {
    let Some(w) = window(app) else { return };
    if load_prefs(dir).placement == "notch" {
        return;
    }
    let (Ok(scale), Ok(Some(m)), Ok(pos)) = (w.scale_factor(), w.current_monitor(), w.outer_position()) else { return };
    let width = w.outer_size().map(|s| s.width as f64 / scale).unwrap_or(PANEL_WIDTH);
    let (x, y) = if reset {
        corner(&m, width)
    } else {
        let p = pos.to_logical::<f64>(scale);
        let area = m.work_area();
        let (ax, ay) = (area.position.x as f64 / scale, area.position.y as f64 / scale);
        let (aw, ah) = (area.size.width as f64 / scale, area.size.height as f64 / scale);
        ((p.x + dx * STEP).clamp(ax, ax + aw - width), (p.y + dy * STEP).clamp(ay, ay + ah - 44.0))
    };
    let _ = w.set_position(LogicalPosition::new(x, y));
    remember_position(app, dir);
}

/// Meeting apps, native first: their front window is the meeting. Browsers
/// come after (Meet runs in one): their front window is taken as the meeting.
const MEETING_APPS: &[&str] = &["zoom.us", "Microsoft Teams", "Microsoft Teams (work or school)", "Webex", "Cisco Webex Meetings", "Slack", "FaceTime", "Around", "Discord"];
const BROWSERS: &[&str] = &["Google Chrome", "Arc", "Safari", "Microsoft Edge", "Brave Browser", "Firefox", "Opera", "Vivaldi"];

/// The centre of the front meeting window (global points), from the list of
/// on-screen windows: owner and bounds only, which need no permission.
#[cfg(target_os = "macos")]
fn meeting_window_center() -> Option<(f64, f64)> {
    let windows = cg::on_screen_windows();
    let pick = |names: &[&str]| windows.iter().find(|w| w.layer == 0 && w.w >= 400.0 && w.h >= 300.0 && names.contains(&w.owner.as_str())).map(|w| (w.x + w.w / 2.0, w.y + w.h / 2.0));
    pick(MEETING_APPS).or_else(|| pick(BROWSERS))
}

#[cfg(not(target_os = "macos"))]
fn meeting_window_center() -> Option<(f64, f64)> {
    None
}

/// The window list from CoreGraphics (CGWindowListCopyWindowInfo), front to back.
#[cfg(target_os = "macos")]
mod cg {
    use std::ffi::{c_void, CStr};

    type CFTypeRef = *const c_void;
    type CFStringRef = *const c_void;

    #[repr(C)]
    #[derive(Default)]
    struct CGRect {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGWindowListCopyWindowInfo(option: u32, relative_to: u32) -> CFTypeRef;
        fn CGRectMakeWithDictionaryRepresentation(dict: CFTypeRef, rect: *mut CGRect) -> bool;
        static kCGWindowOwnerName: CFStringRef;
        static kCGWindowLayer: CFStringRef;
        static kCGWindowBounds: CFStringRef;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        fn CFArrayGetCount(a: CFTypeRef) -> isize;
        fn CFArrayGetValueAtIndex(a: CFTypeRef, i: isize) -> CFTypeRef;
        fn CFDictionaryGetValue(d: CFTypeRef, key: CFTypeRef) -> CFTypeRef;
        fn CFStringGetCString(s: CFStringRef, buf: *mut i8, size: isize, encoding: u32) -> bool;
        fn CFNumberGetValue(n: CFTypeRef, kind: isize, out: *mut c_void) -> bool;
        fn CFRelease(o: CFTypeRef);
    }

    const ON_SCREEN_ONLY: u32 = 1 << 0;
    const EXCLUDE_DESKTOP: u32 = 1 << 4;
    const UTF8: u32 = 0x0800_0100;
    const SINT32: isize = 3;

    pub struct Win {
        pub owner: String,
        pub layer: i32,
        pub x: f64,
        pub y: f64,
        pub w: f64,
        pub h: f64,
    }

    pub fn on_screen_windows() -> Vec<Win> {
        let mut out = Vec::new();
        // SAFETY: CoreFoundation/CoreGraphics calls on objects they return; the
        // array is released once read, and nothing taken from it outlives it.
        unsafe {
            let list = CGWindowListCopyWindowInfo(ON_SCREEN_ONLY | EXCLUDE_DESKTOP, 0);
            if list.is_null() {
                return out;
            }
            for i in 0..CFArrayGetCount(list) {
                let d = CFArrayGetValueAtIndex(list, i);
                let owner = CFDictionaryGetValue(d, kCGWindowOwnerName);
                let mut buf = [0i8; 256];
                let owner = if !owner.is_null() && CFStringGetCString(owner, buf.as_mut_ptr(), buf.len() as isize, UTF8) {
                    CStr::from_ptr(buf.as_ptr()).to_string_lossy().into_owned()
                } else {
                    continue;
                };
                let mut layer: i32 = -1;
                let l = CFDictionaryGetValue(d, kCGWindowLayer);
                if !l.is_null() {
                    CFNumberGetValue(l, SINT32, &mut layer as *mut i32 as *mut c_void);
                }
                let mut r = CGRect::default();
                let b = CFDictionaryGetValue(d, kCGWindowBounds);
                if b.is_null() || !CGRectMakeWithDictionaryRepresentation(b, &mut r) {
                    continue;
                }
                out.push(Win { owner, layer, x: r.x, y: r.y, w: r.w, h: r.h });
            }
            CFRelease(list);
        }
        out
    }
}

/// Show the copilot, unfolded.
pub fn show(app: &AppHandle) {
    if let Some(w) = window(app) {
        place_once(&w);
        let _ = set_collapsed(app, false);
        let _ = w.show();
    }
}

/// Card 4.7: hidden while Apartee's own window is in front, shown again after.
static HIDDEN_BEHIND_MAIN: AtomicBool = AtomicBool::new(false);

pub fn main_window_focus(app: &AppHandle, dir: &Path, focused: bool) {
    let Some(w) = window(app) else { return };
    if focused {
        if load_prefs(dir).hide_behind_main && w.is_visible().unwrap_or(false) {
            HIDDEN_BEHIND_MAIN.store(true, Ordering::SeqCst);
            let _ = w.hide();
        }
    } else if HIDDEN_BEHIND_MAIN.swap(false, Ordering::SeqCst) {
        let _ = w.show();
    }
}

pub fn hide(app: &AppHandle) {
    HIDDEN_BEHIND_MAIN.store(false, Ordering::SeqCst);
    if let Some(w) = window(app) {
        let _ = w.hide();
    }
}

/// The recording ended while the copilot was hidden behind Apartee's window: it stays
/// hidden when that window loses focus (audit B.11).
pub fn recording_ended() {
    HIDDEN_BEHIND_MAIN.store(false, Ordering::SeqCst);
}

/// The shortcut: hidden → show it; shown → fold or unfold it.
pub fn toggle(app: &AppHandle) {
    let Some(w) = window(app) else { return };
    if !w.is_visible().unwrap_or(false) {
        show(app);
    } else {
        let _ = set_collapsed(app, !is_collapsed());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_settings_default_hidden_from_shares_and_round_trip() {
        let dir = std::env::temp_dir().join("apartee-copilot-prefs");
        let _ = std::fs::remove_dir_all(&dir);
        let p = load_prefs(&dir);
        assert!(!p.in_shares && !p.hide_behind_main);
        assert_eq!(p.show_on, "this");
        let mut p2 = p.clone();
        p2.in_shares = true;
        p2.positions.insert("Built-in·3024x1964".into(), (1200.0, 40.0));
        save_prefs(&dir, &p2).unwrap();
        assert_eq!(load_prefs(&dir), p2);
        // A file from before these settings: defaults.
        std::fs::write(dir.join(PREFS_FILE), "{}").unwrap();
        PREFS.lock().unwrap().take();
        assert_eq!(load_prefs(&dir), Prefs::default());
    }
}
