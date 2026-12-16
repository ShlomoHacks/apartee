//! Google Calendar sign-in (build plan, card 14.1): for people whose Google
//! account isn't in the Mac's Calendar app. The Mac signs in with Google
//! itself (OAuth for installed apps: the browser, a one-time local address
//! and PKCE), with read-only calendar access. The refresh token is kept in
//! the Keychain, events are read from Google by the Mac every 5 minutes, and
//! nothing goes through anyone else's servers. Events merge with the Mac's
//! calendar in `calendar::events`, so call cards, briefs and "Prepare next
//! call" work unchanged.
//!
//! The Google client id (and the installed-app "secret", which Google says
//! isn't secret for desktop apps) come from the build environment:
//! APARTEE_GOOGLE_CLIENT_ID and APARTEE_GOOGLE_CLIENT_SECRET. Without them,
//! the option isn't shown.

use crate::calendar::{meeting_link, Attendee, Calendar, Event};
use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const CLIENT_ID: Option<&str> = option_env!("APARTEE_GOOGLE_CLIENT_ID");
const CLIENT_SECRET: Option<&str> = option_env!("APARTEE_GOOGLE_CLIENT_SECRET");
const AUTH_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
const REVOKE_URL: &str = "https://oauth2.googleapis.com/revoke";
const API: &str = "https://www.googleapis.com/calendar/v3";
/// Read-only calendar access, plus the account's email to show which account is connected.
const SCOPES: &str = "openid email https://www.googleapis.com/auth/calendar.readonly";
const KEYCHAIN_SERVICE: &str = "com.apartee.app";
const KEYCHAIN_ACCOUNT: &str = "google-calendar";
const FILE: &str = "google-calendar.json";
/// How long the browser sign-in may take.
const SIGN_IN_WAIT: Duration = Duration::from_secs(300);
/// How often events are read again from Google.
pub const REFRESH_EVERY: Duration = Duration::from_secs(300);
const DAY: u64 = 86_400_000;

/// Whether this build can sign in with Google.
pub fn available() -> bool {
    CLIENT_ID.is_some_and(|c| !c.trim().is_empty())
}

/// What's saved on disk (no secrets: the refresh token is in the Keychain).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Saved {
    pub email: Option<String>,
    pub connected_at: Option<u64>,
    /// Google refused the saved sign-in (revoked, expired, password changed): reconnect.
    #[serde(default)]
    pub needs_reconnect: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Status {
    pub available: bool,
    pub email: Option<String>,
    pub needs_reconnect: bool,
    /// When events were last read from Google (ms), and the last error, if any.
    pub synced_at: Option<u64>,
    pub error: Option<String>,
}

fn path(dir: &Path) -> PathBuf {
    dir.join(FILE)
}

pub fn load(dir: &Path) -> Saved {
    crate::vault::read_to_string(&path(dir)).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

fn save(dir: &Path, s: &Saved) -> Result<()> {
    crate::vault::write(&path(dir), serde_json::to_string_pretty(s)?)?;
    Ok(())
}

fn entry() -> Result<keyring::Entry> {
    keyring::Entry::new(KEYCHAIN_SERVICE, KEYCHAIN_ACCOUNT).map_err(|e| anyhow!("keychain: {e}"))
}

fn refresh_token() -> Option<String> {
    entry().ok().and_then(|e| e.get_password().ok()).filter(|t| !t.trim().is_empty())
}

/// Connected: an account is saved and its sign-in still works.
pub fn connected(dir: &Path) -> bool {
    let s = load(dir);
    s.email.is_some() && !s.needs_reconnect
}

// ---------------------------------------------------------------- events in memory

struct Cache {
    synced_at: u64,
    events: Vec<Event>,
    calendars: Vec<Calendar>,
}

static CACHE: Mutex<Option<Cache>> = Mutex::new(None);
static LAST_ERROR: Mutex<Option<String>> = Mutex::new(None);
static ACCESS: Mutex<Option<(String, Instant)>> = Mutex::new(None);

/// Google events from memory (read every 5 minutes in the background), for `calendar::events`.
pub fn cached_events() -> Vec<Event> {
    CACHE.lock().unwrap().as_ref().map(|c| c.events.clone()).unwrap_or_default()
}

pub fn cached_calendars() -> Vec<Calendar> {
    CACHE.lock().unwrap().as_ref().map(|c| c.calendars.clone()).unwrap_or_default()
}

fn forget() {
    *CACHE.lock().unwrap() = None;
    *ACCESS.lock().unwrap() = None;
    *LAST_ERROR.lock().unwrap() = None;
}

pub fn status(dir: &Path) -> Status {
    let s = load(dir);
    let synced_at = CACHE.lock().unwrap().as_ref().map(|c| c.synced_at);
    Status { available: available(), email: s.email, needs_reconnect: s.needs_reconnect, synced_at, error: LAST_ERROR.lock().unwrap().clone() }
}

// ---------------------------------------------------------------- sign-in

fn random_bytes(n: usize) -> Result<Vec<u8>> {
    let mut b = vec![0u8; n];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut b)?; // vault: plain (not a data file)
    Ok(b)
}

fn b64url(bytes: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

/// The PKCE pair: a random verifier and its SHA-256 challenge (RFC 7636, S256).
pub fn pkce() -> Result<(String, String)> {
    use sha2::Digest;
    let verifier = b64url(&random_bytes(48)?);
    let challenge = b64url(&sha2::Sha256::digest(verifier.as_bytes()));
    Ok((verifier, challenge))
}

fn enc(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn dec(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < bytes.len() => {
                match u8::from_str_radix(std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or(""), 16) {
                    Ok(v) => {
                        out.push(v);
                        i += 2;
                    }
                    Err(_) => out.push(b'%'),
                }
            }
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn auth_url(client_id: &str, redirect: &str, challenge: &str, state: &str) -> String {
    format!(
        "{AUTH_URL}?client_id={}&redirect_uri={}&response_type=code&scope={}&code_challenge={}&code_challenge_method=S256&state={}&access_type=offline&prompt=consent",
        enc(client_id),
        enc(redirect),
        enc(SCOPES),
        enc(challenge),
        enc(state)
    )
}

/// The query of the browser's request to the local address: `GET /?code=…&state=… HTTP/1.1`.
pub fn parse_callback(request_line: &str) -> std::collections::HashMap<String, String> {
    let target = request_line.split_whitespace().nth(1).unwrap_or("");
    let query = target.split_once('?').map(|(_, q)| q).unwrap_or("");
    query
        .split('&')
        .filter_map(|kv| kv.split_once('='))
        .map(|(k, v)| (dec(k), dec(v)))
        .collect()
}

const DONE_PAGE: &str = "<!doctype html><meta charset=utf-8><title>Apartee</title><body style=\"font:16px -apple-system,system-ui;margin:15vh auto;max-width:28rem;padding:0 1rem;color:#1d1d1f\"><h1 style=\"font-size:20px\">MESSAGE</h1><p>You can close this tab and go back to Apartee.</p>";

/// Wait for Google to send the browser back to the local address, and answer the browser.
fn wait_for_code(listener: std::net::TcpListener, state: &str, cancel: &std::sync::atomic::AtomicBool) -> Result<String> {
    listener.set_nonblocking(true)?;
    let started = Instant::now();
    loop {
        if cancel.load(std::sync::atomic::Ordering::SeqCst) {
            bail!("cancelled");
        }
        if started.elapsed() > SIGN_IN_WAIT {
            bail!("timed_out");
        }
        let (mut stream, _) = match listener.accept() {
            Ok(s) => s,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(150));
                continue;
            }
            Err(e) => return Err(e.into()),
        };
        stream.set_nonblocking(false)?;
        stream.set_read_timeout(Some(Duration::from_secs(5)))?;
        let mut buf = [0u8; 4096];
        let n = stream.read(&mut buf).unwrap_or(0);
        let head = String::from_utf8_lossy(&buf[..n]);
        let line = head.lines().next().unwrap_or("");
        // Browsers also ask for /favicon.ico: answer and keep waiting.
        if !line.starts_with("GET /?") && !line.starts_with("GET /callback?") {
            let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            continue;
        }
        let q = parse_callback(line);
        let (ok, message) = match (q.get("state"), q.get("code"), q.get("error")) {
            (Some(s), Some(_), _) if s == state => (true, "Google Calendar is connected"),
            (_, _, Some(e)) if e == "access_denied" => (false, "Google Calendar wasn't connected"),
            _ => (false, "Something went wrong"),
        };
        let body = DONE_PAGE.replace("MESSAGE", message);
        let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        if ok {
            return Ok(q["code"].clone());
        }
        bail!(q.get("error").cloned().unwrap_or_else(|| "bad_callback".into()));
    }
}

#[derive(Deserialize)]
struct TokenAnswer {
    access_token: String,
    expires_in: Option<u64>,
    refresh_token: Option<String>,
    id_token: Option<String>,
}

/// The email in Google's ID token. Received straight from Google over TLS, so read, not verified.
pub fn email_in_id_token(id_token: &str) -> Option<String> {
    use base64::Engine;
    let payload = id_token.split('.').nth(1)?;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(payload.trim_end_matches('=')).ok()?;
    let v: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    v.get("email").and_then(|e| e.as_str()).map(|e| e.to_lowercase())
}

async fn token_request(form: &[(&str, &str)]) -> Result<TokenAnswer> {
    let body = form.iter().map(|(k, v)| format!("{}={}", enc(k), enc(v))).collect::<Vec<_>>().join("&");
    let res = crate::copilot::anthropic::http_client()
        .post(TOKEN_URL)
        .header("Content-Type", "application/x-www-form-urlencoded")
        .body(body)
        .send()
        .await
        .context("can't reach Google")?;
    let status = res.status();
    let text = res.text().await.unwrap_or_default();
    if !status.is_success() {
        let code = serde_json::from_str::<serde_json::Value>(&text).ok().and_then(|v| v.get("error").and_then(|e| e.as_str()).map(String::from));
        bail!("google_token:{}", code.unwrap_or_else(|| status.as_u16().to_string()));
    }
    serde_json::from_str(&text).context("unexpected answer from Google")
}

/// Signed in with Google in the browser: connects the account, then reads its events.
/// Returns the connected email.
pub async fn connect(app: &tauri::AppHandle, dir: &Path, cancel: std::sync::Arc<std::sync::atomic::AtomicBool>) -> Result<String> {
    let client_id = CLIENT_ID.filter(|c| !c.trim().is_empty()).ok_or_else(|| anyhow!("not_available"))?;
    let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
    let redirect = format!("http://127.0.0.1:{}/", listener.local_addr()?.port());
    let (verifier, challenge) = pkce()?;
    let state = b64url(&random_bytes(16)?);
    {
        use tauri_plugin_opener::OpenerExt;
        app.opener().open_url(auth_url(client_id, &redirect, &challenge, &state), None::<&str>).map_err(|e| anyhow!("browser: {e}"))?;
    }
    let st = state.clone();
    let code = tauri::async_runtime::spawn_blocking(move || wait_for_code(listener, &st, &cancel)).await??;
    let mut form = vec![("client_id", client_id), ("code", code.as_str()), ("code_verifier", verifier.as_str()), ("grant_type", "authorization_code"), ("redirect_uri", redirect.as_str())];
    if let Some(secret) = CLIENT_SECRET {
        form.push(("client_secret", secret));
    }
    let t = token_request(&form).await?;
    let saved_token = t.refresh_token.ok_or_else(|| anyhow!("google_no_refresh_token"))?;
    let email = t.id_token.as_deref().and_then(email_in_id_token).unwrap_or_else(|| "Google account".into());
    entry()?.set_password(&saved_token).map_err(|e| anyhow!("keychain: {e}"))?;
    *ACCESS.lock().unwrap() = Some((t.access_token, Instant::now() + Duration::from_secs(t.expires_in.unwrap_or(3600).saturating_sub(60))));
    save(dir, &Saved { email: Some(email.clone()), connected_at: Some(crate::store::now_ms()), needs_reconnect: false })?;
    log::info!("google calendar connected");
    if let Err(e) = refresh(dir).await {
        log::warn!("google calendar not read after connecting: {e:#}");
    }
    Ok(email)
}

/// Disconnect: revoke the sign-in at Google (best effort), forget it here.
pub async fn disconnect(dir: &Path) -> Result<()> {
    if let Some(token) = refresh_token() {
        let res = crate::copilot::anthropic::http_client()
            .post(REVOKE_URL)
            .header("Content-Type", "application/x-www-form-urlencoded")
            .body(format!("token={}", enc(&token)))
            .send()
            .await;
        if let Err(e) = res {
            log::warn!("google sign-in not revoked: {e}");
        }
    }
    match entry()?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => {}
        Err(e) => log::warn!("google token not removed from the keychain: {e}"),
    }
    let _ = std::fs::remove_file(path(dir));
    forget();
    log::info!("google calendar disconnected");
    Ok(())
}

/// A valid access token, refreshed with the Keychain's refresh token when needed.
async fn access_token(dir: &Path) -> Result<String> {
    if let Some((t, until)) = ACCESS.lock().unwrap().as_ref() {
        if Instant::now() < *until {
            return Ok(t.clone());
        }
    }
    let client_id = CLIENT_ID.ok_or_else(|| anyhow!("not_available"))?;
    let refresh = refresh_token().ok_or_else(|| anyhow!("google_signed_out"))?;
    let mut form = vec![("client_id", client_id), ("refresh_token", refresh.as_str()), ("grant_type", "refresh_token")];
    if let Some(secret) = CLIENT_SECRET {
        form.push(("client_secret", secret));
    }
    match token_request(&form).await {
        Ok(t) => {
            *ACCESS.lock().unwrap() = Some((t.access_token.clone(), Instant::now() + Duration::from_secs(t.expires_in.unwrap_or(3600).saturating_sub(60))));
            Ok(t.access_token)
        }
        Err(e) => {
            // Revoked, expired or the password changed: ask to reconnect, and stop trying.
            if e.to_string().contains("invalid_grant") {
                let mut s = load(dir);
                s.needs_reconnect = true;
                let _ = save(dir, &s);
                *CACHE.lock().unwrap() = None;
            }
            Err(e)
        }
    }
}

// ---------------------------------------------------------------- reading Google

#[derive(Deserialize)]
struct CalendarList {
    #[serde(default)]
    items: Vec<CalendarItem>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CalendarItem {
    id: String,
    summary: Option<String>,
    summary_override: Option<String>,
    #[serde(default)]
    selected: bool,
    #[serde(default)]
    primary: bool,
    #[serde(default)]
    hidden: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct EventList {
    #[serde(default)]
    items: Vec<serde_json::Value>,
}

/// Our calendar id for a Google calendar.
pub fn calendar_id(google_id: &str) -> String {
    format!("google:{google_id}")
}

fn rfc3339_ms(s: &str) -> Option<u64> {
    // "2026-11-12T14:30:00+02:00", "2026-11-12T12:30:00Z", with optional fractions.
    let (date, rest) = s.split_once('T')?;
    let mut d = date.split('-').map(|x| x.parse::<i64>().ok());
    let (y, mo, da) = (d.next()??, d.next()??, d.next()??);
    let (clock, offset_min) = if let Some(c) = rest.strip_suffix('Z') {
        (c, 0i64)
    } else {
        let i = rest.rfind(['+', '-'])?;
        let (c, off) = rest.split_at(i);
        let sign = if off.starts_with('-') { -1 } else { 1 };
        let mut o = off[1..].split(':').map(|x| x.parse::<i64>().ok());
        (c, sign * (o.next()?? * 60 + o.next().flatten().unwrap_or(0)))
    };
    let clock = clock.split('.').next()?;
    let mut t = clock.split(':').map(|x| x.parse::<i64>().ok());
    let (h, mi, se) = (t.next()??, t.next()??, t.next().flatten().unwrap_or(0));
    // Days from 1970-01-01 (civil calendar).
    let (yy, mm) = if mo <= 2 { (y - 1, mo + 9) } else { (y, mo - 3) };
    let era = yy.div_euclid(400);
    let yoe = yy - era * 400;
    let doy = (153 * mm + 2) / 5 + da - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let secs = days * 86_400 + h * 3600 + mi * 60 + se - offset_min * 60;
    u64::try_from(secs).ok().map(|s| s * 1000)
}

fn ms_to_rfc3339(ms: u64) -> String {
    let secs = (ms / 1000) as i64;
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", rem / 3600, rem % 3600 / 60, rem % 60)
}

/// One Google event as an Apartee event; None for all-day, cancelled or declined events.
pub fn to_event(v: &serde_json::Value, calendar: &str) -> Option<Event> {
    let s = |p: &str| v.pointer(p).and_then(|x| x.as_str());
    if s("/status") == Some("cancelled") {
        return None;
    }
    // All-day events have a date, no time.
    let start_ms = rfc3339_ms(s("/start/dateTime")?)?;
    let end_ms = rfc3339_ms(s("/end/dateTime")?)?;
    let mut attendees = Vec::new();
    for a in v.get("attendees").and_then(|a| a.as_array()).into_iter().flatten() {
        // Rooms and resources aren't people (as with the Mac's calendar).
        if a.get("resource").and_then(|r| r.as_bool()) == Some(true) {
            continue;
        }
        let me = a.get("self").and_then(|x| x.as_bool()) == Some(true);
        if me && a.get("responseStatus").and_then(|x| x.as_str()) == Some("declined") {
            return None;
        }
        let email = a.get("email").and_then(|x| x.as_str()).map(|e| e.to_lowercase()).filter(|e| e.contains('@'));
        let name = a.get("displayName").and_then(|x| x.as_str()).map(String::from);
        attendees.push(Attendee { name, email, me });
    }
    let video = v
        .pointer("/conferenceData/entryPoints")
        .and_then(|e| e.as_array())
        .and_then(|list| list.iter().find(|p| p.get("entryPointType").and_then(|t| t.as_str()) == Some("video")))
        .and_then(|p| p.get("uri"))
        .and_then(|u| u.as_str());
    let place = [video, s("/hangoutLink"), s("/location"), s("/description")].into_iter().flatten().collect::<Vec<_>>().join("\n");
    let link = meeting_link(&place);
    Some(Event {
        id: format!("google:{}", s("/id").unwrap_or_default()),
        title: s("/summary").unwrap_or_default().to_string(),
        start_ms,
        end_ms,
        calendar_id: calendar_id(calendar),
        attendees,
        link_kind: link.as_ref().map(|(_, k)| k.to_string()),
        link: link.map(|(l, _)| l),
    })
}

async fn get(token: &str, url: &str) -> Result<String> {
    let res = crate::copilot::anthropic::http_client().get(url).bearer_auth(token).send().await.context("can't reach Google")?;
    let status = res.status();
    if !status.is_success() {
        bail!("google_api:{}", status.as_u16());
    }
    Ok(res.text().await?)
}

/// Read the connected account's calendars and events (yesterday to the end of the day after
/// tomorrow, the same window as the Mac's calendar) into memory.
pub async fn refresh(dir: &Path) -> Result<()> {
    if !connected(dir) {
        return Ok(());
    }
    let result = async {
        let token = access_token(dir).await?;
        let email = load(dir).email.unwrap_or_default();
        let list: CalendarList = serde_json::from_str(&get(&token, &format!("{API}/users/me/calendarList?maxResults=250")).await?)?;
        let day = crate::calendar::local_day_start(crate::store::now_ms());
        let (from, to) = (ms_to_rfc3339(day.saturating_sub(DAY)), ms_to_rfc3339(day + 3 * DAY));
        let mut calendars = Vec::new();
        let mut events = Vec::new();
        // The calendars shown in Google Calendar, as there.
        for c in list.items.iter().filter(|c| (c.selected || c.primary) && !c.hidden) {
            calendars.push(Calendar { id: calendar_id(&c.id), title: c.summary_override.clone().or_else(|| c.summary.clone()).unwrap_or_else(|| c.id.clone()), account: email.clone() });
            let url = format!("{API}/calendars/{}/events?singleEvents=true&orderBy=startTime&maxResults=250&timeMin={}&timeMax={}", enc(&c.id), enc(&from), enc(&to));
            match get(&token, &url).await.and_then(|t| Ok(serde_json::from_str::<EventList>(&t)?)) {
                Ok(l) => events.extend(l.items.iter().filter_map(|v| to_event(v, &c.id))),
                // One calendar that can't be read (a shared one taken away) doesn't stop the others.
                Err(e) => log::warn!("google calendar not read: {e:#}"),
            }
        }
        // Counts only (never titles or people), to tell from the log whether Google was read.
        log::info!("google calendar read: {} events in {} calendars", events.len(), calendars.len());
        *CACHE.lock().unwrap() = Some(Cache { synced_at: crate::store::now_ms(), events, calendars });
        anyhow::Ok(())
    }
    .await;
    *LAST_ERROR.lock().unwrap() = result.as_ref().err().map(|e| format!("{e:#}"));
    result
}

/// Every 5 minutes while connected (and the day changes): read Google again.
pub fn start(app: tauri::AppHandle, dir: PathBuf) {
    tauri::async_runtime::spawn(async move {
        loop {
            if connected(&dir) && available() {
                if let Err(e) = refresh(&dir).await {
                    log::warn!("google calendar not refreshed: {e:#}");
                }
                crate::app_menu::refresh_lists(&app);
            }
            tokio::time::sleep(REFRESH_EVERY).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkce_challenge_is_the_verifiers_sha256() {
        use sha2::Digest;
        let (v, c) = pkce().unwrap();
        assert!(v.len() >= 43 && v.len() <= 128);
        assert_eq!(c, b64url(&sha2::Sha256::digest(v.as_bytes())));
        assert_ne!(pkce().unwrap().0, v);
    }

    #[test]
    fn sign_in_link_and_callback() {
        let url = auth_url("id.apps.googleusercontent.com", "http://127.0.0.1:5000/", "abc", "st8");
        assert!(url.contains("redirect_uri=http%3A%2F%2F127.0.0.1%3A5000%2F"));
        assert!(url.contains("code_challenge_method=S256"));
        assert!(url.contains("calendar.readonly"));
        let q = parse_callback("GET /?state=st8&code=4%2F0Ab_x&scope=email HTTP/1.1");
        assert_eq!(q["code"], "4/0Ab_x");
        assert_eq!(q["state"], "st8");
        assert_eq!(parse_callback("GET /?error=access_denied HTTP/1.1")["error"], "access_denied");
    }

    #[test]
    fn times_from_google() {
        assert_eq!(rfc3339_ms("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(rfc3339_ms("2026-11-12T14:30:00+02:00"), rfc3339_ms("2026-11-12T12:30:00Z"));
        assert_eq!(rfc3339_ms("2026-11-12T07:30:00.000-05:00"), rfc3339_ms("2026-11-12T12:30:00Z"));
        let ms = rfc3339_ms("2026-11-12T12:30:00Z").unwrap();
        assert_eq!(ms_to_rfc3339(ms), "2026-11-12T12:30:00Z");
        assert_eq!(ms_to_rfc3339(rfc3339_ms("2024-02-29T23:59:59Z").unwrap()), "2024-02-29T23:59:59Z");
    }

    #[test]
    fn google_events() {
        let v = serde_json::json!({
            "id": "e1", "status": "confirmed", "summary": "Acme demo",
            "start": { "dateTime": "2026-11-12T14:00:00+02:00" }, "end": { "dateTime": "2026-11-12T15:00:00+02:00" },
            "hangoutLink": "https://meet.google.com/abc-defg-hij",
            "attendees": [
                { "email": "Dan@Apartee.app", "self": true, "responseStatus": "accepted" },
                { "email": "ann@acme.com", "displayName": "Ann" },
                { "email": "room@resource.calendar.google.com", "resource": true }
            ]
        });
        let e = to_event(&v, "primary").unwrap();
        assert_eq!(e.id, "google:e1");
        assert_eq!(e.calendar_id, "google:primary");
        assert_eq!(e.link_kind.as_deref(), Some("meet"));
        assert_eq!(e.attendees.len(), 2);
        assert!(e.attendees[0].me);
        assert_eq!(e.attendees[0].email.as_deref(), Some("dan@apartee.app"));
        assert_eq!(e.end_ms - e.start_ms, 3_600_000);
        // All-day, cancelled and declined events are left out.
        assert!(to_event(&serde_json::json!({ "start": { "date": "2026-11-12" }, "end": { "date": "2026-11-13" } }), "p").is_none());
        let mut c = v.clone();
        c["status"] = "cancelled".into();
        assert!(to_event(&c, "p").is_none());
        let mut d = v.clone();
        d["attendees"][0]["responseStatus"] = "declined".into();
        assert!(to_event(&d, "p").is_none());
    }

    #[test]
    fn email_from_the_id_token() {
        let payload = b64url(br#"{"email":"Dan@Example.com","sub":"1"}"#);
        assert_eq!(email_in_id_token(&format!("h.{payload}.s")).as_deref(), Some("dan@example.com"));
        assert_eq!(email_in_id_token("nonsense"), None);
    }
}
