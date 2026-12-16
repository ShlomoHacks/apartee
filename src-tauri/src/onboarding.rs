//! First-run helpers (build plan, list 7).
//!
//! - The company website step (7.5): read the homepage and a few product
//!   pages, and have the AI draft the company profile from them (what you
//!   sell, to whom, main competitors). The person edits it before it's saved.
//! - Open at login (7.7): macOS's own login item for the app, only when the
//!   person says yes.

use anyhow::{bail, Result};

const MAX_HOME_CHARS: usize = 7_000;
const MAX_PAGE_CHARS: usize = 3_500;
const MAX_PAGES: usize = 4;
const MAX_BYTES: usize = 2_000_000;
/// Words in a link that point to the pages worth reading.
const USEFUL: &[&str] = &["product", "platform", "solution", "feature", "pricing", "integration", "security", "customer", "about", "use-case", "how-it-works", "why"];

/// "acme.com" → "https://acme.com"; only http(s) addresses.
pub fn normalize(url: &str) -> Result<String> {
    let u = url.trim().trim_end_matches('/');
    if u.is_empty() || u.contains(' ') {
        bail!("enter your company's website, like acme.com");
    }
    let u = if u.starts_with("http://") || u.starts_with("https://") { u.to_string() } else { format!("https://{u}") };
    let host = host_of(&u).ok_or_else(|| anyhow::anyhow!("enter your company's website, like acme.com"))?;
    if !host.contains('.') {
        bail!("enter your company's website, like acme.com");
    }
    Ok(u)
}

fn host_of(url: &str) -> Option<&str> {
    let rest = url.split_once("://")?.1;
    let host = rest.split(['/', '?', '#']).next()?;
    (!host.is_empty()).then_some(host)
}

fn origin_of(url: &str) -> Option<String> {
    let (scheme, _) = url.split_once("://")?;
    Some(format!("{scheme}://{}", host_of(url)?))
}

/// Same-site links whose address mentions products, pricing, security…
pub fn useful_links(html: &str, page_url: &str) -> Vec<String> {
    let Some(origin) = origin_of(page_url) else { return vec![] };
    let host = host_of(page_url).unwrap_or("").trim_start_matches("www.");
    let mut out: Vec<String> = Vec::new();
    for part in html.split("href=").skip(1) {
        let quote = part.chars().next().unwrap_or('"');
        if quote != '"' && quote != '\'' {
            continue;
        }
        let Some(href) = part[1..].split(quote).next() else { continue };
        let href = href.split('#').next().unwrap_or("").trim();
        let abs = if href.starts_with('/') && !href.starts_with("//") {
            format!("{origin}{href}")
        } else if href.starts_with("http") && host_of(href).map(|h| h.trim_start_matches("www.")) == Some(host) {
            href.to_string()
        } else {
            continue;
        };
        let path = abs.to_lowercase();
        if USEFUL.iter().any(|w| path.contains(w)) && !out.contains(&abs) && abs.trim_end_matches('/') != page_url.trim_end_matches('/') {
            out.push(abs);
        }
    }
    out.truncate(MAX_PAGES);
    out
}

async fn get(client: &reqwest::Client, url: &str) -> Result<String> {
    // One more try when the connection drops (unsteady Wi-Fi).
    let res = match client.get(url).send().await {
        Ok(r) => r,
        Err(e) if e.is_connect() || e.is_timeout() => {
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            client.get(url).send().await.map_err(|_| anyhow::anyhow!("couldn't open {url}: the connection dropped. Check your internet connection and try again"))?
        }
        Err(e) => return Err(e.into()),
    };
    if !res.status().is_success() {
        bail!("{url} answered {}", res.status());
    }
    // Capped while downloading, not after (audit B.11): a huge page is never held in memory.
    if res.content_length().is_some_and(|n| n as usize > MAX_BYTES) {
        bail!("{url} is too large to read");
    }
    let mut res = res;
    let mut bytes: Vec<u8> = Vec::new();
    while let Some(chunk) = res.chunk().await? {
        if bytes.len() + chunk.len() > MAX_BYTES {
            bail!("{url} is too large to read");
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

fn cut(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// The website's pages as text, for the AI: the homepage and a few useful pages.
pub async fn read_site(url: &str) -> Result<String> {
    let url = normalize(url)?;
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .user_agent(format!("Apartee/{} (company profile)", env!("CARGO_PKG_VERSION")))
        .build()?;
    let home = get(&client, &url).await?;
    let mut out = format!("<page url=\"{url}\">\n{}\n</page>\n", cut(&crate::convert::html_to_markdown(&home).unwrap_or_default(), MAX_HOME_CHARS));
    for link in useful_links(&home, &url) {
        if let Ok(html) = get(&client, &link).await {
            let md = crate::convert::html_to_markdown(&html).unwrap_or_default();
            if !md.trim().is_empty() {
                out.push_str(&format!("<page url=\"{link}\">\n{}\n</page>\n", cut(&md, MAX_PAGE_CHARS)));
            }
        }
    }
    Ok(out)
}

/// Draft the company profile from the website (one AI request, about a cent).
pub async fn draft_profile(provider: &crate::copilot::Provider, url: &str, language: &str) -> Result<String> {
    let pages = read_site(url).await?;
    let user = format!("{pages}\nWrite the profile in: {}", crate::copilot::prompt::language_name(language));
    let text = provider.complete_patient(crate::prompts::Task::Company, &user, 900).await?;
    if text.trim().is_empty() {
        bail!("the AI wrote nothing; try again");
    }
    Ok(text.trim().to_string())
}

// ---------------------------------------------------------------- voice check

static MIC_TEST: std::sync::Mutex<Option<std::sync::mpsc::Sender<()>>> = std::sync::Mutex::new(None);
/// Each test's number, on its level events: a finishing test can't end the next (audit B.11).
static TEST_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

#[derive(serde::Serialize, Clone, Copy)]
struct Level {
    test: u64,
    level: f32,
}

#[derive(serde::Serialize)]
pub struct MicTest {
    pub device: String,
    pub test: u64,
}

/// Loudness of one chunk, 0 to 1 (speech at a normal distance reads about 0.3 to 0.8).
pub fn loudness(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let rms = (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt();
    (rms * 12.0).min(1.0)
}

/// "Say something": listen to the microphone for up to 30 s and send its
/// loudness about 10 times a second as "mic-level" ({test, level}; level -1 when it stops).
/// Nothing is kept or transcribed.
pub fn start_mic_test(app: tauri::AppHandle, device: Option<String>) -> Result<MicTest> {
    use tauri::Emitter;
    stop_mic_test();
    let (tx, rx) = std::sync::mpsc::channel::<crate::audio::AudioChunk>();
    let current = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let capture = crate::audio::mic::MicCapture::start(device, tx, current.clone())?;
    let name = current.lock().unwrap().clone();
    let test = TEST_ID.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
    let (stop_tx, stop_rx) = std::sync::mpsc::channel::<()>();
    *MIC_TEST.lock().unwrap() = Some(stop_tx);
    std::thread::Builder::new().name("mic-test".into()).spawn(move || {
        let started = std::time::Instant::now();
        let mut window: Vec<f32> = Vec::new();
        let mut last = std::time::Instant::now();
        while started.elapsed() < std::time::Duration::from_secs(30) && stop_rx.try_recv().is_err() {
            match rx.recv_timeout(std::time::Duration::from_millis(100)) {
                Ok(chunk) => window.extend_from_slice(&chunk.samples),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(_) => break,
            }
            if last.elapsed() >= std::time::Duration::from_millis(100) {
                let _ = app.emit("mic-level", Level { test, level: loudness(&window) });
                window.clear();
                last = std::time::Instant::now();
            }
        }
        capture.stop();
        let _ = app.emit("mic-level", Level { test, level: -1.0 });
    })?;
    Ok(MicTest { device: name, test })
}

pub fn stop_mic_test() {
    if let Some(tx) = MIC_TEST.lock().unwrap().take() {
        let _ = tx.send(());
    }
}

// ---------------------------------------------------------------- open at login (7.7)

/// "on", "off", "needs_approval" (System Settings → Login Items), or "unavailable".
pub fn login_item_status() -> &'static str {
    login::status()
}

pub fn set_login_item(on: bool) -> Result<&'static str> {
    login::set(on)?;
    Ok(login::status())
}

#[cfg(target_os = "macos")]
mod login {
    use anyhow::{bail, Result};
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject, Bool};
    use objc2::msg_send;

    #[link(name = "ServiceManagement", kind = "framework")]
    extern "C" {}

    fn service() -> Option<Retained<AnyObject>> {
        let cls = AnyClass::get(c"SMAppService")?;
        // SAFETY: +[SMAppService mainAppService] returns the app's own service.
        unsafe { msg_send![cls, mainAppService] }
    }

    pub fn status() -> &'static str {
        let Some(s) = service() else { return "unavailable" };
        // SAFETY: SMAppServiceStatus (NSInteger).
        let st: isize = unsafe { msg_send![&*s, status] };
        match st {
            1 => "on",
            2 => "needs_approval",
            3 => "unavailable",
            _ => "off",
        }
    }

    pub fn set(on: bool) -> Result<()> {
        let Some(s) = service() else { bail!("open at login isn't available on this Mac") };
        let mut error: *mut AnyObject = std::ptr::null_mut();
        // SAFETY: register/unregister with an NSError out-parameter.
        let ok: Bool = unsafe {
            if on {
                msg_send![&*s, registerAndReturnError: &mut error]
            } else {
                msg_send![&*s, unregisterAndReturnError: &mut error]
            }
        };
        if !ok.as_bool() {
            // macOS's own reason, with its code (audit B.11).
            let reason = (!error.is_null()).then(|| {
                // SAFETY: a live NSError from the call above (autoreleased); read-only getters.
                unsafe {
                    let e = &*error;
                    let text: Option<Retained<objc2_foundation::NSString>> = msg_send![e, localizedDescription];
                    let code: isize = msg_send![e, code];
                    format!("{} (code {code})", text.map(|s| s.to_string()).unwrap_or_default())
                }
            });
            log::warn!("login item not changed: {}", reason.as_deref().unwrap_or("no reason given"));
            match reason {
                Some(r) => bail!("macOS refused to change the login item: {r}"),
                None => bail!("macOS refused to change the login item (an installed, signed Apartee is needed)"),
            }
        }
        Ok(())
    }
}

#[cfg(not(target_os = "macos"))]
mod login {
    pub fn status() -> &'static str {
        "unavailable"
    }
    pub fn set(_on: bool) -> anyhow::Result<()> {
        anyhow::bail!("not available")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loudness_of_silence_and_speech() {
        assert_eq!(loudness(&[]), 0.0);
        assert_eq!(loudness(&[0.0; 160]), 0.0);
        let speech: Vec<f32> = (0..1600).map(|i| (i as f32 * 0.05).sin() * 0.05).collect();
        assert!(loudness(&speech) > 0.3);
    }

    #[test]
    fn website_addresses() {
        assert_eq!(normalize("acme.com").unwrap(), "https://acme.com");
        assert_eq!(normalize("https://www.acme.com/").unwrap(), "https://www.acme.com");
        assert!(normalize("acme").is_err());
        assert!(normalize("").is_err());
    }

    #[test]
    fn useful_links_on_the_same_site_only() {
        let html = r#"<a href="/product/overview">P</a><a href="/blog/x">B</a><a href="https://www.acme.com/pricing">Pr</a>
            <a href="https://other.com/security">S</a><a href='/security#soc2'>Sec</a><a href="/product/overview">dup</a>"#;
        assert_eq!(
            useful_links(html, "https://www.acme.com"),
            vec!["https://www.acme.com/product/overview", "https://www.acme.com/pricing", "https://www.acme.com/security"]
        );
    }
}
