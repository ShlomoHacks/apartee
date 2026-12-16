//! Starting calls without thinking (build plan, cards 6.1, 6.2, 6.4, 6.5).
//!
//! - Detection (6.1): a meeting app (Zoom, Teams, Webex, Slack, FaceTime…) or a
//!   browser has been using the microphone for 10 seconds. Read from Core
//!   Audio's list of processes using audio input: no Accessibility, no screen
//!   reading, no window titles. A browser counts too (Meet runs in one); the
//!   calendar match tells the cases apart. The call ends when the app stops
//!   using the microphone for a while.
//! - When a call starts (6.2): "ask" (default), "auto" (start recording) or "nothing".
//! - Matching (6.4): the calendar event happening now, preferring the one whose
//!   meeting link fits the app; the prospect from the attendees' email domain
//!   (a map learned when the rep records a call with them).
//! - Which calls (6.5): "all", or "external" (someone outside the company:
//!   an attendee whose domain isn't the person's own).

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};

use crate::calendar::{self, Event};

const PREFS_FILE: &str = "call-start.json";
/// The microphone must be in use this long before it counts as a call.
pub const CONFIRM_MS: u64 = 10_000;
/// The call ends once the microphone has been free this long.
pub const END_AFTER_MS: u64 = 15_000;
/// A calendar event counts from 10 minutes before its start to its end.
const EARLY_MS: u64 = 10 * 60_000;

pub const WHEN: &[&str] = &["ask", "auto", "nothing"];
pub const WHICH: &[&str] = &["all", "external"];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Prefs {
    /// 6.2: "ask", "auto" or "nothing".
    #[serde(default = "ask")]
    pub when: String,
    /// 6.5: "all" or "external". Outside the company by default (12 Nov 2026): the card was
    /// asking about every internal meeting.
    #[serde(default = "external")]
    pub which: String,
    /// 6.3: the calendars that count (None: all of them).
    #[serde(default)]
    pub calendars: Option<Vec<String>>,
    /// 6.4: email domain → project, learned when a call with them is recorded.
    #[serde(default)]
    pub domains: BTreeMap<String, String>,
    /// Create a prospect for each upcoming meeting with another company's domain (on by default).
    #[serde(default = "yes")]
    pub auto_prospects: bool,
    /// The call card's ✕ "Never in {app}": calls in these apps are never offered (app names).
    #[serde(default)]
    pub ignored_apps: Vec<String>,
    /// ✕ "Never for this meeting": calendar events (a recurring one's every occurrence).
    #[serde(default)]
    pub ignored_meetings: Vec<IgnoredMeeting>,
    /// ✕ "Always start for {prospect}": their calls start without asking (prospect ids).
    #[serde(default)]
    pub always_start: Vec<String>,
}

/// What to do about a call nobody is recording yet (cards 6.2 and 6.6): start it, ask with the
/// call card, or nothing (the menu bar still says "Call detected", one click to start).
#[derive(Debug, PartialEq, Eq)]
pub enum Offer {
    Start,
    Card,
    Nothing,
}

/// Is the app holding the microphone a call at all? Not in an app the person turned off with
/// the card's ✕, and a browser only with a meeting link on the calendar now: dictation, a voice
/// note or a screen recording in a browser isn't a call (audit B.1).
pub fn is_call(prefs: &Prefs, app: &str, kind: &str, event: Option<&Event>) -> bool {
    !prefs.ignores_app(app) && (kind != "browser" || event.is_some_and(|e| e.link.is_some()))
}

/// What to do about a call: decided from the settings and what the calendar says, so it can be
/// tested. `external` is whether someone outside the company is invited (None: no attendees).
pub fn offer(prefs: &Prefs, event: Option<&Event>, external: Option<bool>, project_id: Option<&str>, calendar_connected: bool) -> Offer {
    if prefs.when == "nothing" || (prefs.which == "external" && external == Some(false)) {
        return Offer::Nothing;
    }
    // ✕ "Never for this meeting": a call, but not one to offer.
    if event.is_some_and(|e| prefs.ignores_meeting(&e.id)) {
        return Offer::Nothing;
    }
    // "Start automatically", or ✕ "Always start for {prospect}".
    if prefs.when == "auto" || prefs.always_starts(project_id) {
        return Offer::Start;
    }
    // "Ask me": the card for a meeting on the calendar. A call with none (a quick huddle) isn't
    // asked about, unless no calendar is connected: then every call in a meeting app is.
    if event.is_some() || !calendar_connected {
        Offer::Card
    } else {
        Offer::Nothing
    }
}

/// A meeting the call card no longer asks about, with its title to show in Settings.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct IgnoredMeeting {
    pub id: String,
    pub title: String,
}

impl Prefs {
    pub fn ignores_app(&self, app: &str) -> bool {
        self.ignored_apps.iter().any(|a| a.eq_ignore_ascii_case(app))
    }
    pub fn ignores_meeting(&self, event_id: &str) -> bool {
        self.ignored_meetings.iter().any(|m| m.id == event_id)
    }
    pub fn always_starts(&self, project_id: Option<&str>) -> bool {
        project_id.is_some_and(|p| self.always_start.iter().any(|a| a == p))
    }
}

fn yes() -> bool {
    true
}

fn ask() -> String {
    "ask".into()
}
fn external() -> String {
    "external".into()
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            when: ask(),
            which: external(),
            calendars: None,
            domains: BTreeMap::new(),
            auto_prospects: true,
            ignored_apps: Vec::new(),
            ignored_meetings: Vec::new(),
            always_start: Vec::new(),
        }
    }
}

/// One occurrence of a calendar event: recurring events share their id, so the start time
/// tells this week's call from next week's (audit B.3).
pub fn occurrence_key(e: &Event) -> String {
    format!("{}@{}", e.id, e.start_ms)
}

/// A calendar card that should go away: no call came within 10 minutes of the start, or
/// the meeting is over (audit B.2).
pub fn calendar_card_expired(e: &Event, now_ms: u64) -> bool {
    now_ms >= e.start_ms + 10 * 60_000 || now_ms >= e.end_ms
}

/// A prospect was deleted: forget the email domains learned for it (audit A.11).
pub fn forget_project(dir: &Path, project_id: &str) {
    let mut p = load_prefs(dir);
    let before = p.domains.len();
    p.domains.retain(|_, id| id != project_id);
    if p.domains.len() != before {
        if let Err(e) = save_prefs(dir, &p) {
            log::warn!("learned domains not cleaned: {e:#}");
        }
    }
}

/// "When a call starts" isn't "Do nothing" (audit C.2): call detection only runs then.
/// Kept in memory (0 unknown, 1 on, 2 off), set again whenever the setting is saved.
static DETECTING: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

pub fn detection_on(dir: &Path) -> bool {
    use std::sync::atomic::Ordering;
    match DETECTING.load(Ordering::SeqCst) {
        1 => true,
        2 => false,
        _ => {
            let on = load_prefs(dir).when != "nothing";
            DETECTING.store(if on { 1 } else { 2 }, Ordering::SeqCst);
            on
        }
    }
}

pub fn load_prefs(dir: &Path) -> Prefs {
    crate::vault::read(&dir.join(PREFS_FILE)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

pub fn save_prefs(dir: &Path, p: &Prefs) -> Result<()> {
    if !WHEN.contains(&p.when.as_str()) || !WHICH.contains(&p.which.as_str()) {
        bail!("unknown call setting");
    }
    std::fs::create_dir_all(dir)?;
    crate::vault::write(&dir.join(PREFS_FILE), serde_json::to_vec_pretty(p)?)?;
    DETECTING.store(if p.when == "nothing" { 2 } else { 1 }, std::sync::atomic::Ordering::SeqCst);
    Ok(())
}

// ---------------------------------------------------------------- which app

/// Bundle id prefixes of apps that hold calls, and what to call them.
/// Browsers last: they may be on a call (Meet, Teams on the web) or not.
const APPS: &[(&str, &str, &str)] = &[
    ("us.zoom.", "Zoom", "zoom"),
    ("com.microsoft.teams", "Teams", "teams"),
    ("Cisco-Systems.Spark", "Webex", "webex"),
    ("com.webex.", "Webex", "webex"),
    ("com.cisco.webex", "Webex", "webex"),
    ("com.tinyspeck.slackmacgap", "Slack", "slack"),
    ("com.apple.FaceTime", "FaceTime", "facetime"),
    ("com.apple.avconferenced", "FaceTime", "facetime"),
    ("com.hnc.Discord", "Discord", "discord"),
    // Audit B.11.
    ("com.logmein.", "GoTo Meeting", "goto"),
    ("com.citrixonline.", "GoTo Meeting", "goto"),
    ("com.goto.", "GoTo Meeting", "goto"),
    ("com.skype.", "Skype", "skype"),
    ("com.ringcentral.", "RingCentral", "ringcentral"),
    ("com.amazon.Amazon-Chime", "Amazon Chime", "chime"),
    ("co.teamport.around", "Around", "around"),
    ("com.google.Chrome", "Chrome", "browser"),
    ("company.thebrowser.Browser", "Arc", "browser"),
    ("com.microsoft.edgemac", "Edge", "browser"),
    ("com.brave.Browser", "Brave", "browser"),
    ("org.mozilla.firefox", "Firefox", "browser"),
    ("com.vivaldi.Vivaldi", "Vivaldi", "browser"),
    ("com.operasoftware.Opera", "Opera", "browser"),
    ("com.apple.Safari", "Safari", "browser"),
    ("com.apple.WebKit", "Safari", "browser"),
];

/// The app holding a call, from a bundle id: (name, kind).
pub fn app_of(bundle: &str) -> Option<(&'static str, &'static str)> {
    APPS.iter().find(|(prefix, ..)| bundle.starts_with(prefix)).map(|(_, name, kind)| (*name, *kind))
}

/// Apps using the microphone now, other than Apartee: (name, kind), meeting apps first.
#[cfg(target_os = "macos")]
pub fn apps_using_mic() -> Vec<(&'static str, &'static str)> {
    use cidre::core_audio as ca;
    let me = std::process::id() as i32;
    let mut out: Vec<(&'static str, &'static str)> = Vec::new();
    let Ok(list) = ca::Process::list() else { return out };
    for p in list {
        if !p.is_running_input().unwrap_or(false) || p.pid().map(|pid| pid == me).unwrap_or(false) {
            continue;
        }
        let Ok(bundle) = p.bundle_id() else { continue };
        if let Some(app) = app_of(&bundle.to_string()) {
            if !out.contains(&app) {
                out.push(app);
            }
        }
    }
    out.sort_by_key(|(_, kind)| *kind == "browser");
    out
}

/// Is any microphone in use, by any app? A few property reads, one per input device, instead
/// of asking about every process (audit C.2). Unsure counts as yes.
#[cfg(target_os = "macos")]
pub fn any_mic_running() -> bool {
    use cidre::core_audio as ca;
    static INPUTS: std::sync::Mutex<Option<(std::time::Instant, Vec<u32>)>> = std::sync::Mutex::new(None);
    let ids = {
        let mut slot = INPUTS.lock().unwrap();
        // Devices come and go (headphones): listed again every 20 s.
        if slot.as_ref().is_none_or(|(at, _)| at.elapsed() > std::time::Duration::from_secs(20)) {
            let Ok(devices) = ca::System::devices() else { return true };
            let ids = devices
                .iter()
                .filter(|d| d.prop_size(&ca::PropSelector::DEVICE_STREAMS.input_addr()).is_ok_and(|n| n > 0))
                .map(|d| d.0 .0)
                .collect();
            *slot = Some((std::time::Instant::now(), ids));
        }
        slot.as_ref().map(|(_, ids)| ids.clone()).unwrap_or_default()
    };
    ids.is_empty() || ids.iter().any(|id| ca::Obj(*id).bool_prop(&ca::PropSelector::DEVICE_IS_RUNNING_SOMEWHERE.global_addr()).unwrap_or(true))
}

#[cfg(not(target_os = "macos"))]
pub fn any_mic_running() -> bool {
    false
}

#[cfg(not(target_os = "macos"))]
pub fn apps_using_mic() -> Vec<(&'static str, &'static str)> {
    vec![]
}

// ---------------------------------------------------------------- the call

/// A call seen on this Mac: the app, the matching calendar event, the prospect guessed.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Detected {
    pub app: String,
    pub kind: String,
    pub since_ms: u64,
    pub event: Option<Event>,
    /// Someone outside the company is invited (None: no event to tell).
    pub external: Option<bool>,
    /// The prospect (project id) the attendees' domains point to.
    pub project_id: Option<String>,
}

/// Does an event's meeting link fit the app holding the call?
fn link_fits(link_kind: Option<&str>, app_kind: &str) -> bool {
    match (link_kind, app_kind) {
        (Some(link), app) if link == app => true,
        (Some("meet" | "teams" | "zoom" | "webex" | "goto" | "ringcentral" | "chime"), "browser") => true,
        _ => false,
    }
}

/// The calendar event for a call happening now (6.4): running now (or starting
/// within 10 minutes); one whose link fits the app wins, then the closest start.
pub fn match_event<'a>(events: &'a [Event], now_ms: u64, app_kind: &str) -> Option<&'a Event> {
    events
        .iter()
        .filter(|e| e.start_ms <= now_ms + EARLY_MS && now_ms <= e.end_ms)
        .max_by_key(|e| (link_fits(e.link_kind.as_deref(), app_kind), e.link.is_some(), std::cmp::Reverse(e.start_ms.abs_diff(now_ms))))
}

/// The person's own email domains: the account's, and the attendee marked as them.
pub fn own_domains(event: &Event, account_email: Option<&str>) -> Vec<String> {
    let mut out: Vec<String> = account_email.and_then(calendar::domain_of).into_iter().collect();
    for a in event.attendees.iter().filter(|a| a.me) {
        if let Some(d) = a.email.as_deref().and_then(calendar::domain_of) {
            if !out.contains(&d) {
                out.push(d);
            }
        }
    }
    out
}

/// Email domains shared by many companies (free mail) or used by calendars for rooms and
/// groups: they say nothing about which company someone is from (audit B.4).
const SHARED_DOMAINS: &[&str] = &[
    "gmail.com", "googlemail.com", "outlook.com", "hotmail.com", "live.com", "msn.com", "icloud.com", "me.com", "mac.com",
    "yahoo.com", "ymail.com", "aol.com", "proton.me", "protonmail.com", "gmx.com", "gmx.de", "web.de", "free.fr", "orange.fr",
    "wanadoo.fr", "laposte.net", "yandex.com", "mail.ru", "zoho.com", "hey.com", "fastmail.com", "qq.com", "163.com",
];
const SHARED_SUFFIXES: &[&str] = &["calendar.google.com", "resource.calendar.google.com", "group.calendar.google.com", "onmicrosoft.com"];

pub fn is_shared_domain(d: &str) -> bool {
    SHARED_DOMAINS.contains(&d) || SHARED_SUFFIXES.iter().any(|s| d == *s || d.ends_with(&format!(".{s}")))
}

/// The attendees' company domains outside the company: what tells which prospect a call is
/// with. Free-mail and calendar room domains are left out (audit B.4).
pub fn external_domains(event: &Event, own: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for a in event.attendees.iter().filter(|a| !a.me) {
        if let Some(d) = a.email.as_deref().and_then(calendar::domain_of) {
            if !own.contains(&d) && !out.contains(&d) && !is_shared_domain(&d) {
                out.push(d);
            }
        }
    }
    out
}

/// Someone from outside the company is invited: a company domain that isn't ours, or a
/// person on free mail (often a prospect). Calendar rooms and groups never count (audit B.4).
pub fn has_outside_attendees(event: &Event, own: &[String]) -> bool {
    event.attendees.iter().filter(|a| !a.me).filter_map(|a| a.email.as_deref().and_then(calendar::domain_of)).any(|d| {
        !own.contains(&d) && !SHARED_SUFFIXES.iter().any(|s| d == *s || d.ends_with(&format!(".{s}")))
    })
}

/// You and exactly one other person on the invitation (rooms are already left out): the
/// call audio is that one person, so the call needs no speaker separation, nor its memory.
/// No attendees (a meeting you made alone) says nothing: false.
pub fn is_one_on_one(event: &Event) -> bool {
    event.attendees.len() == 2
}

/// Two-part endings where the company's name is the label before them ("acme.co.uk").
const TWO_PART_SUFFIXES: &[&str] = &[
    "co.uk", "org.uk", "ac.uk", "gov.uk", "me.uk", "ltd.uk", "plc.uk", "com.au", "net.au", "org.au", "co.nz", "co.il", "org.il", "co.jp", "ne.jp", "co.kr",
    "com.br", "com.mx", "com.ar", "com.co", "co.za", "com.sg", "com.hk", "com.tw", "com.cn", "co.in", "com.tr", "com.my", "co.id", "com.ph", "com.vn",
];

/// A company name from its email domain, for a new prospect: "acme.com" → "Acme",
/// "north-wind.co.uk" → "North Wind", "mail.globex.io" → "Globex". None for shared domains.
pub fn company_name(domain: &str) -> Option<String> {
    let d = domain.trim().trim_end_matches('.').to_lowercase();
    if is_shared_domain(&d) {
        return None;
    }
    let labels: Vec<&str> = d.split('.').filter(|l| !l.is_empty()).collect();
    if labels.len() < 2 {
        return None;
    }
    let tail = labels[labels.len() - 2..].join(".");
    let at = if labels.len() >= 3 && TWO_PART_SUFFIXES.contains(&tail.as_str()) { labels.len() - 3 } else { labels.len() - 2 };
    let label = labels[at];
    if label.len() < 2 {
        return None;
    }
    let name = label
        .split(['-', '_'])
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut c = w.chars();
            c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ");
    (!name.is_empty()).then_some(name)
}

/// The prospects to create from these meetings (build plan, card 6.4 extended): each meeting
/// with guests from another company's domain that no prospect matches yet gives one, named
/// after that domain, with the domains that point to it. One per name.
pub fn prospects_to_create(events: &[Event], account_email: Option<&str>, learned: &BTreeMap<String, String>, projects: &[(String, String)]) -> Vec<(String, Vec<String>)> {
    let mut out: Vec<(String, Vec<String>)> = Vec::new();
    for e in events {
        let own = own_domains(e, account_email);
        let ext = external_domains(e, &own);
        if ext.is_empty() || prospect_for(&ext, learned, projects).is_some() {
            continue;
        }
        let Some(name) = ext.iter().find_map(|d| company_name(d)) else { continue };
        // Only this company's domains: a meeting with two outside companies names one of them.
        let mine: Vec<String> = ext.iter().filter(|d| company_name(d).as_deref() == Some(name.as_str())).cloned().collect();
        match out.iter_mut().find(|(n, _)| n.eq_ignore_ascii_case(&name)) {
            Some((_, ds)) => ds.extend(mine.into_iter().filter(|d| !ds.contains(d)).collect::<Vec<_>>()),
            None => out.push((name, mine)),
        }
    }
    out
}

/// The prospect for these domains: one learned before, else a project named like the domain ("acme.com" → "Acme").
pub fn prospect_for(domains: &[String], learned: &BTreeMap<String, String>, projects: &[(String, String)]) -> Option<String> {
    // A learned domain counts only while its prospect exists (audit B.5).
    if let Some(p) = domains.iter().filter_map(|d| learned.get(d)).find(|p| projects.iter().any(|(id, _)| id == *p)) {
        return Some(p.clone());
    }
    let norm = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase();
    domains.iter().find_map(|d| {
        let label = norm(d.split('.').next().unwrap_or(""));
        (label.len() >= 3).then(|| projects.iter().find(|(_, name)| norm(name) == label).map(|(id, _)| id.clone())).flatten()
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn one_on_one_is_two_people_on_the_invitation() {
        let person = |email: &str, me: bool| crate::calendar::Attendee { name: None, email: Some(email.into()), me };
        let mut e = Event { id: "e".into(), title: "Demo".into(), start_ms: 0, end_ms: 1, calendar_id: "c".into(), attendees: vec![], link: None, link_kind: None };
        assert!(!super::is_one_on_one(&e), "no attendees: unknown");
        e.attendees = vec![person("me@apartee.app", true), person("ana@acme.com", false)];
        assert!(super::is_one_on_one(&e));
        e.attendees.push(person("bob@acme.com", false));
        assert!(!super::is_one_on_one(&e), "three people");
    }

    use super::*;
    use crate::calendar::Attendee;

    fn ev(id: &str, start: u64, end: u64, link: Option<&str>, emails: &[(&str, bool)]) -> Event {
        Event {
            id: id.into(),
            title: id.into(),
            start_ms: start,
            end_ms: end,
            calendar_id: "c".into(),
            attendees: emails.iter().map(|(e, me)| Attendee { name: None, email: Some(e.to_string()), me: *me }).collect(),
            link: link.map(|_| "https://x".into()),
            link_kind: link.map(String::from),
        }
    }

    #[test]
    fn what_counts_as_a_call() {
        let prefs = Prefs::default();
        let meet = ev("m", 0, 1, Some("meet"), &[]);
        let lunch = ev("l", 0, 1, None, &[]);
        // A meeting app is a call, with or without a meeting on the calendar.
        assert!(is_call(&prefs, "Zoom", "zoom", None));
        // A browser only with a meeting link on the calendar now (audit B.1).
        assert!(is_call(&prefs, "Chrome", "browser", Some(&meet)));
        assert!(!is_call(&prefs, "Chrome", "browser", None), "dictation, a voice note, a screen recording");
        assert!(!is_call(&prefs, "Chrome", "browser", Some(&lunch)), "a calendar block with no link");
        // ✕ "Never in Slack", whatever the case of its name.
        let off = Prefs { ignored_apps: vec!["Slack".into()], ..Prefs::default() };
        assert!(!is_call(&off, "slack", "slack", Some(&meet)));
        assert!(is_call(&off, "Zoom", "zoom", None));
    }

    #[test]
    fn what_to_do_about_a_call() {
        let ask = Prefs::default();
        let demo = ev("demo", 0, 1, Some("zoom"), &[]);
        // Ask me: the card for a meeting on the calendar; nothing for a huddle when a calendar is connected.
        assert_eq!(offer(&ask, Some(&demo), Some(true), None, true), Offer::Card);
        assert_eq!(offer(&ask, None, None, None, true), Offer::Nothing);
        // No calendar connected: every call is asked about, or nobody would ever see the card.
        assert_eq!(offer(&ask, None, None, None, false), Offer::Card);
        // Only outside the company (the default): an internal meeting isn't offered.
        assert_eq!(ask.which, "external");
        assert_eq!(offer(&ask, Some(&demo), Some(false), None, true), Offer::Nothing);
        let all = Prefs { which: "all".into(), ..Prefs::default() };
        assert_eq!(offer(&all, Some(&demo), Some(false), None, true), Offer::Card);
        // ✕ "Never for this meeting": every occurrence (same event id).
        let never = Prefs { ignored_meetings: vec![IgnoredMeeting { id: "demo".into(), title: "Demo".into() }], ..Prefs::default() };
        assert_eq!(offer(&never, Some(&demo), Some(true), None, true), Offer::Nothing);
        // ✕ "Always start for Acme": that prospect's calls start; others are still asked about.
        let always = Prefs { always_start: vec!["acme".into()], ..Prefs::default() };
        assert_eq!(offer(&always, Some(&demo), Some(true), Some("acme"), true), Offer::Start);
        assert_eq!(offer(&always, Some(&demo), Some(true), Some("nordea"), true), Offer::Card);
        // Start automatically, and Do nothing.
        let auto = Prefs { when: "auto".into(), ..Prefs::default() };
        assert_eq!(offer(&auto, None, None, None, true), Offer::Start);
        let nothing = Prefs { when: "nothing".into(), always_start: vec!["acme".into()], ..Prefs::default() };
        assert_eq!(offer(&nothing, Some(&demo), Some(true), Some("acme"), true), Offer::Nothing);
    }

    #[test]
    fn apps_by_bundle() {
        assert_eq!(app_of("us.zoom.xos"), Some(("Zoom", "zoom")));
        assert_eq!(app_of("com.amazon.Amazon-Chime"), Some(("Amazon Chime", "chime")));
        assert_eq!(app_of("com.ringcentral.glip"), Some(("RingCentral", "ringcentral")));
        assert!(link_fits(Some("goto"), "goto") && link_fits(Some("chime"), "browser") && !link_fits(Some("skype"), "zoom"));
        assert_eq!(app_of("com.google.Chrome.helper"), Some(("Chrome", "browser")));
        assert_eq!(app_of("com.apple.Music"), None);
    }

    #[test]
    fn the_event_happening_now_with_a_fitting_link() {
        let now = 1_000_000_000;
        let events = vec![
            ev("standup", now - 600_000, now + 600_000, None, &[]),
            ev("acme", now - 120_000, now + 1_800_000, Some("zoom"), &[]),
            ev("later", now + 3_600_000, now + 7_200_000, Some("zoom"), &[]),
        ];
        assert_eq!(match_event(&events, now, "zoom").map(|e| e.id.as_str()), Some("acme"));
        // Starting in 5 minutes counts; in an hour doesn't.
        assert_eq!(match_event(&events[2..], now + 3_300_000, "zoom").map(|e| e.id.as_str()), Some("later"));
        assert!(match_event(&events[2..], now, "zoom").is_none());
    }

    #[test]
    fn outside_the_company_and_the_prospect() {
        let e = ev("x", 0, 1, None, &[("dan@apartee.app", true), ("ana@acme.com", false), ("bo@apartee.app", false)]);
        let own = own_domains(&e, Some("dan@apartee.app"));
        assert_eq!(external_domains(&e, &own), vec!["acme.com"]);
        let internal = ev("y", 0, 1, None, &[("dan@apartee.app", true), ("bo@apartee.app", false)]);
        assert!(external_domains(&internal, &own_domains(&internal, None)).is_empty());

        let projects = vec![("p1".to_string(), "Acme".to_string()), ("p2".to_string(), "Northwind".to_string())];
        let mut learned = BTreeMap::new();
        assert_eq!(prospect_for(&["acme.com".into()], &learned, &projects).as_deref(), Some("p1"));
        learned.insert("acme.com".into(), "p2".into());
        assert_eq!(prospect_for(&["acme.com".into()], &learned, &projects).as_deref(), Some("p2"));
        assert_eq!(prospect_for(&["gmail.com".into()], &BTreeMap::new(), &projects), None);
    }

    #[test]
    fn prefs_default_and_check() {
        let dir = std::env::temp_dir().join("apartee-call-start");
        let _ = std::fs::remove_dir_all(&dir);
        let p = load_prefs(&dir);
        assert_eq!((p.when.as_str(), p.which.as_str()), ("ask", "external"));
        assert!(save_prefs(&dir, &Prefs { when: "sometimes".into(), ..Prefs::default() }).is_err());
    }
}

#[cfg(test)]
mod live {
    /// Read-only look at this Mac: apps using the microphone and calendar access (no prompt).
    ///   cargo test --lib calls::live -- --ignored --nocapture
    #[test]
    #[ignore]
    fn what_this_mac_sees() {
        let t = std::time::Instant::now();
        let running = super::any_mic_running();
        let quick = t.elapsed();
        let t = std::time::Instant::now();
        let apps = super::apps_using_mic();
        println!("a microphone is running: {running} ({quick:?}); apps using it: {apps:?} ({:?})", t.elapsed());
        let t = std::time::Instant::now();
        let _ = super::any_mic_running();
        println!("second check (device list cached): {:?}", t.elapsed());
        println!("calendar access: {}", crate::calendar::status());
    }
}

// ---------------------------------------------------------------- attendee briefs (card 6.7)

/// Someone from the prospect on an upcoming or current call.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Person {
    pub name: String,
    pub email: Option<String>,
    /// From the prospect profile ("CTO", "security lead").
    pub role: Option<String>,
    /// Seen before: named on an earlier call, or in the prospect profile.
    pub known: bool,
    /// What they asked on the last call where they spoke (at most two questions).
    pub asked: Vec<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct AttendeeBrief {
    /// The prospect's name, or their email domain.
    pub company: String,
    pub people: Vec<Person>,
    /// How many have never been on a call before.
    pub new_count: usize,
}

/// "ana.lopez@acme.com" → "Ana Lopez".
fn name_from_email(email: &str) -> String {
    email
        .split('@')
        .next()
        .unwrap_or("")
        .split(['.', '_', '-'])
        .filter(|p| !p.is_empty())
        .map(|p| {
            let mut c = p.chars();
            c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn first_name(name: &str) -> String {
    name.split_whitespace().next().unwrap_or("").to_lowercase()
}

/// Who's on the call from the prospect's side, from the invite and what earlier
/// calls established (no web scraping): names, roles from the profile, and
/// what each person asked last time.
pub fn attendee_brief(store: &crate::store::Store, project_id: Option<&str>, event: &Event, own: &[String]) -> AttendeeBrief {
    let outside: Vec<&calendar::Attendee> = event
        .attendees
        .iter()
        .filter(|a| !a.me && a.email.as_deref().and_then(calendar::domain_of).is_some_and(|d| !own.contains(&d)))
        .collect();
    let domain = outside.first().and_then(|a| a.email.as_deref()).and_then(calendar::domain_of);
    let project = project_id.and_then(|id| store.get_project(id).ok());
    let company = project.as_ref().map(|p| p.name.clone()).or_else(|| domain.clone()).unwrap_or_default();

    // What earlier calls with this prospect know: speaker names, and the last call's questions by person.
    let stakeholders = project_id.and_then(|id| store.load_profile(id)).map(|p| p.stakeholders).unwrap_or_default();
    let mut named: Vec<String> = Vec::new();
    let mut asked: BTreeMap<String, Vec<String>> = BTreeMap::new();
    if let Some(id) = project_id {
        let mut recordings = store.list_recordings(id).unwrap_or_default();
        recordings.sort_by_key(|m| std::cmp::Reverse(m.started_at));
        for (n, m) in recordings.iter().take(10).enumerate() {
            let Ok(d) = store.get_recording(id, &m.id) else { continue };
            for info in d.speakers.values() {
                if !info.name.trim().is_empty() {
                    named.push(first_name(&info.name));
                }
            }
            if n == 0 {
                for l in d.lines.iter().filter(|l| l.text.trim_end().ends_with('?')) {
                    let Some(info) = l.voice.and_then(|v| d.speakers.get(&v)) else { continue };
                    let q = asked.entry(first_name(&info.name)).or_default();
                    if q.len() < 2 && !info.name.trim().is_empty() {
                        q.push(l.text.trim().to_string());
                    }
                }
            }
        }
    }
    let people: Vec<Person> = outside
        .iter()
        .map(|a| {
            let email = a.email.clone();
            let name = a.name.clone().filter(|n| !n.contains('@') && !n.trim().is_empty()).unwrap_or_else(|| email.as_deref().map(name_from_email).unwrap_or_default());
            let first = first_name(&name);
            // Whole words: "Al" isn't "Alice" (audit B.11).
            let profile = stakeholders.iter().find(|s| !first.is_empty() && s.to_lowercase().split(|c: char| !c.is_alphanumeric()).any(|w| w == first));
            let role = profile.and_then(|s| s.split_once(',')).map(|(_, rest)| rest.split(':').next().unwrap_or("").trim().to_string()).filter(|r| !r.is_empty());
            let known = profile.is_some() || named.contains(&first);
            Person { asked: asked.get(&first).cloned().unwrap_or_default(), name, email, role, known }
        })
        .collect();
    let new_count = people.iter().filter(|p| !p.known).count();
    AttendeeBrief { company, people, new_count }
}

#[cfg(test)]
mod brief_tests {
    use super::*;
    use crate::calendar::Attendee;

    fn event(id: &str, start: u64, end: u64) -> Event {
        Event { id: id.into(), title: "Demo".into(), start_ms: start, end_ms: end, calendar_id: "c".into(), attendees: vec![], link: None, link_kind: None }
    }

    #[test]
    fn company_names_from_domains() {
        assert_eq!(company_name("acme.com").as_deref(), Some("Acme"));
        assert_eq!(company_name("north-wind.co.uk").as_deref(), Some("North Wind"));
        assert_eq!(company_name("mail.globex.io").as_deref(), Some("Globex"));
        assert_eq!(company_name("Initech.CO.IL").as_deref(), Some("Initech"));
        assert_eq!(company_name("gmail.com"), None);
        assert_eq!(company_name("room@resource.calendar.google.com"), None);
        assert_eq!(company_name("localhost"), None);
    }

    #[test]
    fn prospects_from_meetings() {
        let person = |email: &str, me: bool| Attendee { name: None, email: Some(email.into()), me };
        let mut a = event("a", 0, 1);
        a.attendees = vec![person("dan@apartee.app", true), person("ann@acme.com", false), person("bo@eu.acme.com", false), person("cy@gmail.com", false)];
        let mut b = event("b", 2, 3);
        b.attendees = vec![person("dan@apartee.app", true), person("di@acme.com", false)];
        let mut internal = event("c", 4, 5);
        internal.attendees = vec![person("dan@apartee.app", true), person("eve@apartee.app", false)];
        let mut known = event("d", 6, 7);
        known.attendees = vec![person("dan@apartee.app", true), person("fi@globex.io", false)];
        let projects = vec![("p1".to_string(), "Globex".to_string())];
        let plan = prospects_to_create(&[a, b, internal, known], Some("dan@apartee.app"), &BTreeMap::new(), &projects);
        assert_eq!(plan, vec![("Acme".to_string(), vec!["acme.com".to_string(), "eu.acme.com".to_string()])]);
    }

    #[test]
    fn rooms_and_free_mail_never_name_a_prospect() {
        let mut e = event("e", 0, 1);
        let person = |email: &str, me: bool| Attendee { name: None, email: Some(email.into()), me };
        e.attendees = vec![person("dan@apartee.app", true), person("room-3a@resource.calendar.google.com", false), person("ana@gmail.com", false)];
        let own = own_domains(&e, None);
        assert!(external_domains(&e, &own).is_empty(), "no company domain to learn");
        assert!(has_outside_attendees(&e, &own), "someone on free mail is still from outside");
        e.attendees.pop();
        assert!(!has_outside_attendees(&e, &own), "a booked room alone isn't a customer");
    }

    #[test]
    fn a_learned_domain_counts_only_while_its_prospect_exists() {
        let learned: BTreeMap<String, String> = [("acme.com".to_string(), "gone".to_string())].into();
        assert_eq!(prospect_for(&["acme.com".into()], &learned, &[]), None);
        assert_eq!(prospect_for(&["acme.com".into()], &learned, &[("gone".into(), "Acme Corp".into())]), Some("gone".into()));
    }

    #[test]
    fn each_occurrence_of_a_recurring_call_has_its_own_key() {
        assert_ne!(occurrence_key(&event("weekly", 1_000, 2_000)), occurrence_key(&event("weekly", 605_000_000, 605_001_000)));
    }

    #[test]
    fn a_calendar_card_expires_ten_minutes_in_or_when_the_meeting_ends() {
        let e = event("e", 0, 30 * 60_000);
        assert!(!calendar_card_expired(&e, 9 * 60_000));
        assert!(calendar_card_expired(&e, 10 * 60_000));
        let short = event("s", 0, 5 * 60_000);
        assert!(calendar_card_expired(&short, 5 * 60_000));
    }


    #[test]
    fn names_from_emails() {
        assert_eq!(name_from_email("ana.lopez@acme.com"), "Ana Lopez");
        assert_eq!(name_from_email("bo_chen@acme.com"), "Bo Chen");
    }
}
