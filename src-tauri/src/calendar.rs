//! The Mac's Calendar app as the calendar (build plan, card 6.3): events read
//! through macOS's own calendar access (EventKit), so every account already
//! added to Calendar (Google, Outlook / Microsoft 365, iCloud) works, with no
//! Google or Microsoft app to register and no Apartee server in between.
//! Nothing read here leaves the Mac.
//!
//! Google Calendar signed in on the Mac (card 14.1, `gcal.rs`) adds its events
//! here, so every caller gets both, without duplicates.

use serde::{Deserialize, Serialize};

/// An attendee: their name and email, and whether it's the person using this Mac.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Attendee {
    pub name: Option<String>,
    pub email: Option<String>,
    #[serde(default)]
    pub me: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Event {
    pub id: String,
    pub title: String,
    pub start_ms: u64,
    pub end_ms: u64,
    pub calendar_id: String,
    pub attendees: Vec<Attendee>,
    /// The meeting link, from the event's URL, location or notes.
    pub link: Option<String>,
    /// "zoom", "meet", "teams", "webex", "goto", "skype", "ringcentral", "chime" or "around", from the link.
    pub link_kind: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Calendar {
    pub id: String,
    pub title: String,
    /// The account it belongs to ("dan@acme.com", "iCloud").
    pub account: String,
}

/// "not_determined", "granted", "denied", "restricted" or "write_only".
pub fn status() -> &'static str {
    match ek::status() {
        0 => "not_determined",
        1 => "restricted",
        2 => "denied",
        3 => "granted",
        4 => "write_only",
        _ => "denied",
    }
}

/// Ask macOS for access (shows its dialog the first time). Blocks until answered.
pub fn request() -> bool {
    ek::request()
}

/// Whether there's a calendar to read: the Mac's (allowed), or Google signed in on the Mac.
pub fn readable() -> bool {
    status() == "granted" || !crate::gcal::cached_calendars().is_empty()
}

pub fn calendars() -> Vec<Calendar> {
    let mut out = if status() == "granted" { ek::calendars() } else { vec![] };
    out.extend(crate::gcal::cached_calendars());
    out
}

/// Events between two times (ms since 1970), all-day events left out. `only`: calendar ids to read (None: all).
/// Midnight at the start of the Mac's local day (daylight saving included), for "today and
/// tomorrow" (audit B.11): UTC midnight is hours off outside the UK.
pub fn local_day_start(now_ms: u64) -> u64 {
    ek::day_start(now_ms).unwrap_or(now_ms - now_ms % 86_400_000)
}

/// Bumped when macOS says the calendar changed: the cached events are read again (audit C.1).
static GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

struct Cache {
    day: u64,
    generation: u64,
    at: std::time::Instant,
    events: Vec<Event>,
}
static CACHE: std::sync::Mutex<Option<Cache>> = std::sync::Mutex::new(None);
const DAY: u64 = 86_400_000;
/// Read again at least this often, in case a change notification was missed.
const CACHE_FOR: std::time::Duration = std::time::Duration::from_secs(600);

/// Yesterday to the end of the day after tomorrow, from memory (audit C.1): read from
/// EventKit once, then again when the calendar changes, the day changes, or after 10 minutes.
fn cached(day: u64) -> Vec<Event> {
    let generation = GENERATION.load(std::sync::atomic::Ordering::SeqCst);
    let mut cache = CACHE.lock().unwrap();
    if let Some(c) = cache.as_ref().filter(|c| c.day == day && c.generation == generation && c.at.elapsed() < CACHE_FOR) {
        return c.events.clone();
    }
    let events = ek::events(day.saturating_sub(DAY), day + 3 * DAY);
    *cache = Some(Cache { day, generation, at: std::time::Instant::now(), events: events.clone() });
    events
}

/// Forget the cached events (access was just granted, or a test).
pub fn invalidate() {
    GENERATION.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
}

pub fn events(from_ms: u64, to_ms: u64, only: Option<&[String]>) -> Vec<Event> {
    let mut all = if status() == "granted" {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
        let day = local_day_start(now);
        // Every caller asks within this window; anything else is read directly.
        if from_ms >= day.saturating_sub(DAY) && to_ms <= day + 3 * DAY { cached(day) } else { ek::events(from_ms, to_ms) }
    } else {
        vec![]
    };
    // Google signed in on the Mac (card 14.1): the same window, read every 5 minutes.
    all.extend(crate::gcal::cached_events());
    let picked = all
        .into_iter()
        .filter(|e| e.end_ms > from_ms && e.start_ms < to_ms)
        .filter(|e| only.is_none_or(|ids| ids.contains(&e.calendar_id)))
        .collect();
    let mut out = without_duplicates(picked);
    out.sort_by_key(|e| e.start_ms);
    out
}

/// The same meeting from two places (a Google account both in the Mac's Calendar app and
/// signed in with Google): kept once, the first seen (the Mac's).
pub fn without_duplicates(events: Vec<Event>) -> Vec<Event> {
    let mut seen = std::collections::HashSet::new();
    events
        .into_iter()
        .filter(|e| seen.insert((e.start_ms, e.end_ms, e.title.trim().to_lowercase())))
        .collect()
}

/// When Apartee runs outside an app bundle (a development run from a terminal),
/// macOS asks the app it was started from for calendar access, and that app
/// may not declare it: then macOS refuses without asking. Returns that app's
/// name ("Visual Studio Code"), or "a terminal"; None for the real app.
pub fn launched_from() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    if exe.to_string_lossy().contains(".app/Contents/MacOS/") {
        return None;
    }
    let mut pid = std::process::id().to_string();
    for _ in 0..12 {
        let out = std::process::Command::new("/bin/ps").args(["-o", "ppid=", "-o", "comm=", "-p", &pid]).output().ok()?;
        let line = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let (ppid, comm) = line.split_once(' ').map(|(a, b)| (a.trim().to_string(), b.trim().to_string()))?;
        if let Some(i) = comm.find(".app/") {
            // The outermost app: "/Applications/Visual Studio Code.app/Contents/Frameworks/Code Helper.app/…" -> "Visual Studio Code".
            let name = comm[..i].rsplit('/').next().unwrap_or("").to_string();
            let outer = comm.split(".app/").next().unwrap_or("").rsplit('/').next().unwrap_or(&name).to_string();
            return Some(if outer.is_empty() { name } else { outer });
        }
        if ppid == "1" || ppid == "0" {
            break;
        }
        pid = ppid;
    }
    Some("a terminal".into())
}

/// The first meeting link in some text, and which service it is.
pub fn meeting_link(text: &str) -> Option<(String, &'static str)> {
    const KINDS: &[(&str, &str)] = &[
        ("meet.google.com/", "meet"),
        ("zoom.us/j/", "zoom"),
        ("zoom.us/my/", "zoom"),
        ("zoomgov.com/j/", "zoom"),
        ("teams.microsoft.com/l/meetup-join", "teams"),
        ("teams.live.com/meet", "teams"),
        ("webex.com/", "webex"),
        // Audit B.11.
        ("gotomeeting.com/join", "goto"),
        ("meet.goto.com/", "goto"),
        ("join.skype.com/", "skype"),
        ("meetings.ringcentral.com/j/", "ringcentral"),
        ("v.ringcentral.com/join", "ringcentral"),
        ("app.chime.aws/meetings", "chime"),
        ("chime.aws/", "chime"),
        ("around.co/", "around"),
    ];
    for word in text.split(|c: char| c.is_whitespace() || c == '<' || c == '>' || c == '"' || c == '\'' || c == '(' || c == ')') {
        let w = word.trim_end_matches(['.', ',', ';']);
        if !(w.starts_with("https://") || w.starts_with("http://")) {
            continue;
        }
        if let Some((_, kind)) = KINDS.iter().find(|(k, _)| w.contains(k)) {
            return Some((w.to_string(), kind));
        }
    }
    None
}

/// The domain of an email address, lower-case.
pub fn domain_of(email: &str) -> Option<String> {
    let d = email.trim().trim_start_matches("mailto:").rsplit_once('@')?.1.trim().to_lowercase();
    (d.contains('.') && !d.is_empty()).then_some(d)
}

#[cfg(target_os = "macos")]
mod ek {
    use std::sync::mpsc;
    use std::time::Duration;

    use block2::RcBlock;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject, Bool};
    use objc2::{msg_send, sel};
    use objc2_foundation::{NSArray, NSDate, NSString, NSURL};

    use super::{meeting_link, Attendee, Calendar, Event};

    #[link(name = "EventKit", kind = "framework")]
    extern "C" {}

    /// EKEntityTypeEvent.
    const EVENT: isize = 0;

    fn class() -> Option<&'static AnyClass> {
        AnyClass::get(c"EKEventStore")
    }

    fn new_store() -> Option<Retained<AnyObject>> {
        let cls = class()?;
        // SAFETY: +[EKEventStore new] returns a retained store.
        unsafe { msg_send![cls, new] }
    }

    /// One store for the whole run (audit C.1): Apple advises against creating one per read.
    /// Used under this lock, so from one thread at a time.
    struct Shared(Retained<AnyObject>);
    // SAFETY: the store is only ever used while holding STORE's lock.
    unsafe impl Send for Shared {}
    static STORE: std::sync::Mutex<Option<Shared>> = std::sync::Mutex::new(None);

    fn with_store<T>(f: impl FnOnce(&AnyObject) -> T) -> Option<T> {
        let mut slot = STORE.lock().unwrap();
        if slot.is_none() {
            *slot = Some(Shared(new_store()?));
            watch_changes();
        }
        slot.as_ref().map(|s| f(&s.0))
    }

    /// Calendar changes (an event added, moved, declined) make the cached events stale.
    fn watch_changes() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            let Some(cls) = AnyClass::get(c"NSNotificationCenter") else { return };
            let block = RcBlock::new(|_note: *mut AnyObject| super::invalidate());
            let name = NSString::from_str("EKEventStoreChangedNotification");
            // SAFETY: the default centre; the block is copied, and the observer kept for the run.
            unsafe {
                let centre: Retained<AnyObject> = msg_send![cls, defaultCenter];
                let none: Option<&AnyObject> = None;
                let observer: Option<Retained<AnyObject>> = msg_send![&*centre, addObserverForName: &*name, object: none, queue: none, usingBlock: &*block];
                std::mem::forget(observer);
            }
        });
    }

    fn text(s: Option<Retained<NSString>>) -> Option<String> {
        s.map(|s| s.to_string()).filter(|s| !s.trim().is_empty())
    }

    pub fn status() -> isize {
        let Some(cls) = class() else { return 2 };
        // SAFETY: a class method taking an EKEntityType, returning EKAuthorizationStatus (NSInteger).
        unsafe { msg_send![cls, authorizationStatusForEntityType: EVENT] }
    }

    pub fn request() -> bool {
        let Some(store) = new_store() else { return false };
        let (tx, rx) = mpsc::channel::<bool>();
        let block = RcBlock::new(move |granted: Bool, _error: *mut AnyObject| {
            let _ = tx.send(granted.as_bool());
        });
        // SAFETY: the store is alive for the call; EventKit copies the block.
        unsafe {
            if store.class().instance_method(sel!(requestFullAccessToEventsWithCompletion:)).is_some() {
                let _: () = msg_send![&*store, requestFullAccessToEventsWithCompletion: &*block];
            } else {
                let _: () = msg_send![&*store, requestAccessToEntityType: EVENT, completion: &*block];
            }
        }
        // The person answers macOS's dialog: wait for them, not forever.
        let granted = rx.recv_timeout(Duration::from_secs(300)).unwrap_or(false);
        if granted {
            // A store made before access was given sees no events: start a new one.
            STORE.lock().unwrap().take();
            super::invalidate();
        }
        granted
    }

    pub fn calendars() -> Vec<Calendar> {
        with_store(|store| objc2::rc::autoreleasepool(|_| calendars_in(store))).unwrap_or_default()
    }

    fn calendars_in(store: &AnyObject) -> Vec<Calendar> {
        let mut out = Vec::new();
        // SAFETY: EKEventStore / EKCalendar / EKSource getters returning retained objects or nil.
        unsafe {
            let list: Retained<NSArray<AnyObject>> = msg_send![&*store, calendarsForEntityType: EVENT];
            for cal in list.iter() {
                let id: Option<Retained<NSString>> = msg_send![&*cal, calendarIdentifier];
                let title: Option<Retained<NSString>> = msg_send![&*cal, title];
                let source: Option<Retained<AnyObject>> = msg_send![&*cal, source];
                let account = source.and_then(|s| {
                    let t: Option<Retained<NSString>> = msg_send![&*s, title];
                    text(t)
                });
                if let Some(id) = text(id) {
                    out.push(Calendar { id, title: text(title).unwrap_or_default(), account: account.unwrap_or_default() });
                }
            }
        }
        out
    }

    pub fn day_start(now_ms: u64) -> Option<u64> {
        let cls = AnyClass::get(c"NSCalendar")?;
        // SAFETY: NSCalendar's current calendar and its read-only startOfDayForDate:.
        unsafe {
            let cal: Retained<AnyObject> = msg_send![cls, currentCalendar];
            let now = NSDate::dateWithTimeIntervalSince1970(now_ms as f64 / 1000.0);
            let start: Retained<NSDate> = msg_send![&*cal, startOfDayForDate: &*now];
            Some((start.timeIntervalSince1970() * 1000.0) as u64)
        }
    }

    /// Each read in its own autorelease pool (audit C.1): EventKit's temporary objects are
    /// freed when it ends, not left to the calling thread, which may never drain one.
    pub fn events(from_ms: u64, to_ms: u64) -> Vec<Event> {
        with_store(|store| objc2::rc::autoreleasepool(|_| events_in(store, from_ms, to_ms))).unwrap_or_default()
    }

    fn events_in(store: &AnyObject, from_ms: u64, to_ms: u64) -> Vec<Event> {
        let mut out = Vec::new();
        // SAFETY: EventKit getters on objects retained for the duration of the loop.
        unsafe {
            let start = NSDate::dateWithTimeIntervalSince1970(from_ms as f64 / 1000.0);
            let end = NSDate::dateWithTimeIntervalSince1970(to_ms as f64 / 1000.0);
            let none: Option<&NSArray<AnyObject>> = None;
            let pred: Retained<AnyObject> = msg_send![&*store, predicateForEventsWithStartDate: &*start, endDate: &*end, calendars: none];
            let list: Retained<NSArray<AnyObject>> = msg_send![&*store, eventsMatchingPredicate: &*pred];
            for ev in list.iter() {
                let all_day: Bool = msg_send![&*ev, isAllDay];
                if all_day.as_bool() {
                    continue;
                }
                // Cancelled (EKEventStatusCanceled = 3): no call to prepare for (audit B.11).
                let status: isize = msg_send![&*ev, status];
                if status == 3 {
                    continue;
                }
                let id: Option<Retained<NSString>> = msg_send![&*ev, eventIdentifier];
                let title: Option<Retained<NSString>> = msg_send![&*ev, title];
                let s: Retained<NSDate> = msg_send![&*ev, startDate];
                let e: Retained<NSDate> = msg_send![&*ev, endDate];
                let cal: Option<Retained<AnyObject>> = msg_send![&*ev, calendar];
                let calendar_id = cal
                    .and_then(|c| {
                        let id: Option<Retained<NSString>> = msg_send![&*c, calendarIdentifier];
                        text(id)
                    })
                    .unwrap_or_default();
                let url: Option<Retained<NSURL>> = msg_send![&*ev, URL];
                let url = url.and_then(|u| text(u.absoluteString()));
                let location: Option<Retained<NSString>> = msg_send![&*ev, location];
                let notes: Option<Retained<NSString>> = msg_send![&*ev, notes];
                let place = [url, text(location), text(notes)].into_iter().flatten().collect::<Vec<_>>().join("\n");
                let link = meeting_link(&place);
                let mut attendees = Vec::new();
                let mut declined = false;
                let people: Option<Retained<NSArray<AnyObject>>> = msg_send![&*ev, attendees];
                for p in people.iter().flat_map(|a| a.iter()) {
                    // Rooms (2), resources (3) and groups (4) aren't people (audit B.4).
                    let kind: isize = msg_send![&*p, participantType];
                    if (2..=4).contains(&kind) {
                        continue;
                    }
                    let name: Option<Retained<NSString>> = msg_send![&*p, name];
                    let purl: Option<Retained<NSURL>> = msg_send![&*p, URL];
                    let me: Bool = msg_send![&*p, isCurrentUser];
                    let email = purl.and_then(|u| text(u.absoluteString())).map(|s| s.trim_start_matches("mailto:").to_string()).filter(|s| s.contains('@'));
                    if me.as_bool() {
                        // Declined (EKParticipantStatusDeclined = 3): not going (audit B.11).
                        let answer: isize = msg_send![&*p, participantStatus];
                        declined = answer == 3;
                    }
                    attendees.push(Attendee { name: text(name), email, me: me.as_bool() });
                }
                if declined {
                    continue;
                }
                out.push(Event {
                    id: text(id).unwrap_or_default(),
                    title: text(title).unwrap_or_default(),
                    start_ms: (s.timeIntervalSince1970() * 1000.0) as u64,
                    end_ms: (e.timeIntervalSince1970() * 1000.0) as u64,
                    calendar_id,
                    attendees,
                    link_kind: link.as_ref().map(|(_, k)| k.to_string()),
                    link: link.map(|(l, _)| l),
                });
            }
        }
        out
    }
}

#[cfg(not(target_os = "macos"))]
mod ek {
    use super::{Calendar, Event};
    pub fn status() -> isize {
        2
    }
    pub fn request() -> bool {
        false
    }
    pub fn calendars() -> Vec<Calendar> {
        vec![]
    }
    pub fn events(_: u64, _: u64) -> Vec<Event> {
        vec![]
    }
    pub fn day_start(_: u64) -> Option<u64> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_local_day_starts_at_or_before_now_and_less_than_a_day_ago() {
        let now = 1_762_867_200_000 + 13 * 3_600_000;
        let start = local_day_start(now);
        assert!(start <= now && now - start < 25 * 3_600_000, "{start} vs {now}");
    }

    #[test]
    fn finds_the_meeting_link_in_notes() {
        let notes = "Join: https://meet.google.com/abc-defg-hij\nOr dial in…";
        assert_eq!(meeting_link(notes), Some(("https://meet.google.com/abc-defg-hij".into(), "meet")));
        assert_eq!(meeting_link("<https://acme.zoom.us/j/123456?pwd=x>").map(|(_, k)| k), Some("zoom"));
        assert_eq!(meeting_link("https://teams.microsoft.com/l/meetup-join/19%3a…").map(|(_, k)| k), Some("teams"));
        assert_eq!(meeting_link("Office, 3rd floor"), None);
    }

    #[test]
    fn the_same_meeting_from_two_calendars_is_kept_once() {
        let ev = |id: &str, title: &str, start: u64| Event {
            id: id.into(),
            title: title.into(),
            start_ms: start,
            end_ms: start + 1,
            calendar_id: "c".into(),
            attendees: vec![],
            link: None,
            link_kind: None,
        };
        let out = without_duplicates(vec![ev("mac", "Acme demo", 10), ev("google:x", "Acme Demo ", 10), ev("google:y", "Acme demo", 20)]);
        assert_eq!(out.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), vec!["mac", "google:y"]);
    }

    #[test]
    fn email_domains() {
        assert_eq!(domain_of("mailto:Ana@Acme.COM").as_deref(), Some("acme.com"));
        assert_eq!(domain_of("no-at-sign"), None);
    }
}

#[cfg(test)]
mod launched {
    /// Read-only: which app this process was started from.
    ///   cargo test --lib calendar::launched -- --ignored --nocapture
    #[test]
    #[ignore]
    fn from_which_app() {
        println!("launched from: {:?}", super::launched_from());
    }
}
