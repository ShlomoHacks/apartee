//! How well the Mac kept up during a call, sent as the `call_health` usage
//! event every 5 minutes and when the call ends: the app's memory and
//! processor use, the Mac's free memory, and how much call audio was skipped
//! because the Mac fell behind (`listen.rs`, `speakers.rs`).
//!
//! Every 5 minutes, not only at the end: a Mac that freezes never ends the
//! call, and the growth over the call is what shows a leak. Numbers only,
//! through `usage::track` (its privacy filter and "Share usage data" switch).
//! The app's screens run in a separate web process, not counted here.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

const SAMPLE_EVERY: Duration = Duration::from_secs(15);
const REPORT_EVERY: Duration = Duration::from_secs(300);

/// Bumped at each call start and end: a sampler from another call stops.
static CALL: AtomicU64 = AtomicU64::new(0);
static SKIPPED_MS: AtomicU64 = AtomicU64::new(0);
static SPEAKERS_SKIPPED_MS: AtomicU64 = AtomicU64::new(0);
static MAX_BEHIND_MS: AtomicU64 = AtomicU64::new(0);
/// A random number per call, so its reports group together in the log (and a call that never ended shows).
static CALL_ID: AtomicU64 = AtomicU64::new(0);
static STATE: Mutex<Option<Sampled>> = Mutex::new(None);

/// What the sampler saw since the call started.
#[derive(Debug, Clone)]
struct Sampled {
    started: Instant,
    started_cpu_s: f64,
    last: Instant,
    last_cpu_s: f64,
    memory_mb: u64,
    peak_memory_mb: u64,
    peak_cpu_pct: f64,
    min_free_memory_pct: u64,
}

/// Transcription skipped `samples` (16 kHz) of one side, `behind` late.
pub fn skipped(behind: Duration, samples: u64) {
    SKIPPED_MS.fetch_add(samples / 16, Ordering::Relaxed);
    MAX_BEHIND_MS.fetch_max(behind.as_millis() as u64, Ordering::Relaxed);
}

/// Speaker separation skipped `samples` (16 kHz), `behind` late.
pub fn speakers_skipped(behind: Duration, samples: u64) {
    SPEAKERS_SKIPPED_MS.fetch_add(samples / 16, Ordering::Relaxed);
    MAX_BEHIND_MS.fetch_max(behind.as_millis() as u64, Ordering::Relaxed);
}

/// A call started: reset, and report every 5 minutes until `call_ended`.
/// The last calls' health reports, for a support request's diagnostics (pilot audit MAC-7).
static RECENT: Mutex<Vec<Value>> = Mutex::new(Vec::new());
/// Where usage events go, for the copilot's time-to-card report.
static DATA_DIR: Mutex<Option<PathBuf>> = Mutex::new(None);

/// The copilot's time to card over a call (pilot audit MAC-7): with the call's health in the
/// support diagnostics and the log (numbers only).
pub fn card_times(median_ms: u64, p90_ms: u64, cards: usize) {
    let props = json!({ "card_ms_median": median_ms, "card_ms_p90": p90_ms, "cards": cards });
    if let Some(last) = RECENT.lock().unwrap_or_else(|p| p.into_inner()).last_mut() {
        last["card_ms_median"] = json!(median_ms);
        last["card_ms_p90"] = json!(p90_ms);
    }
    log::info!("copilot latency: {props}");
}

/// The Mac's memory in GB, and how much is still available in percent (support diagnostics, and the 8 GB gate).
pub fn ram_gb() -> u64 {
    machine().ram_gb
}

pub fn memory_free_pct() -> Option<u64> {
    free_memory_pct()
}

/// The last three calls' health, newest last.
pub fn recent_calls() -> Vec<Value> {
    RECENT.lock().unwrap_or_else(|p| p.into_inner()).clone()
}

pub fn call_started(data_dir: PathBuf) {
    *DATA_DIR.lock().unwrap_or_else(|p| p.into_inner()) = Some(data_dir.clone());
    let call = CALL.fetch_add(1, Ordering::AcqRel) + 1;
    SKIPPED_MS.store(0, Ordering::Relaxed);
    SPEAKERS_SKIPPED_MS.store(0, Ordering::Relaxed);
    MAX_BEHIND_MS.store(0, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos() as u64 ^ d.as_secs()).unwrap_or(0);
    CALL_ID.store((nanos ^ (std::process::id() as u64) << 16) & 0xFFFF_FFFF, Ordering::Relaxed);
    let now = Instant::now();
    let cpu = process().map(|p| p.cpu_s).unwrap_or(0.0);
    *STATE.lock().unwrap_or_else(|p| p.into_inner()) = Some(Sampled {
        started: now,
        started_cpu_s: cpu,
        last: now,
        last_cpu_s: cpu,
        memory_mb: 0,
        peak_memory_mb: 0,
        peak_cpu_pct: 0.0,
        min_free_memory_pct: 100,
    });
    sample();
    let spawned = std::thread::Builder::new().name("call-health".into()).spawn(move || {
        crate::nemotron::yield_to_call();
        let mut last_report = Instant::now();
        loop {
            std::thread::sleep(SAMPLE_EVERY);
            if CALL.load(Ordering::Acquire) != call {
                return;
            }
            sample();
            if last_report.elapsed() >= REPORT_EVERY {
                last_report = Instant::now();
                if let Some(props) = report(false) {
                    log::info!("call health: {props}");
                }
            }
        }
    });
    if let Err(e) = spawned {
        log::warn!("call health sampler not started: {e}");
    }
}

/// The call ended: its last report, and the sampler stops.
/// How long pressing Stop took, in ms: in all, waiting for the call's workers (the last words,
/// speaker separation), and saving the recording. Sent with the last report of the call.
pub struct StopTimes {
    pub total_ms: u64,
    pub workers_ms: u64,
    pub save_ms: u64,
}

/// The call is over: the last report, with how long Stop took when it's known. Returns what was sent.
pub fn call_ended(_data_dir: &std::path::Path, stop: Option<StopTimes>) -> Option<Value> {
    CALL.fetch_add(1, Ordering::AcqRel);
    sample();
    let mut props = report(true);
    if let (Some(p), Some(t)) = (props.as_mut(), stop) {
        p["stop_ms"] = json!(t.total_ms);
        p["stop_workers_ms"] = json!(t.workers_ms);
        p["stop_save_ms"] = json!(t.save_ms);
    }
    *STATE.lock().unwrap_or_else(|p| p.into_inner()) = None;
    if let Some(props) = &props {
        log::info!("call health: {props}");
        let mut recent = RECENT.lock().unwrap_or_else(|p| p.into_inner());
        recent.push(props.clone());
        let n = recent.len();
        if n > 3 {
            recent.drain(..n - 3);
        }
    }
    props
}

fn sample() {
    let Some(p) = process() else { return };
    let free = free_memory_pct();
    let mut guard = STATE.lock().unwrap_or_else(|p| p.into_inner());
    let Some(s) = guard.as_mut() else { return };
    let now = Instant::now();
    let wall = now.duration_since(s.last).as_secs_f64();
    if wall >= 1.0 {
        s.peak_cpu_pct = s.peak_cpu_pct.max((p.cpu_s - s.last_cpu_s) / wall * 100.0);
    }
    s.last = now;
    s.last_cpu_s = p.cpu_s;
    s.memory_mb = p.footprint_mb;
    s.peak_memory_mb = s.peak_memory_mb.max(p.footprint_mb);
    if let Some(f) = free {
        s.min_free_memory_pct = s.min_free_memory_pct.min(f);
    }
}

/// Seconds, rounded up: any skipped audio shows.
fn secs(ms: u64) -> u64 {
    ms.div_ceil(1000)
}

fn report(last: bool) -> Option<Value> {
    let s = STATE.lock().unwrap_or_else(|p| p.into_inner()).clone()?;
    let wall = s.last.duration_since(s.started).as_secs_f64();
    let avg_cpu = if wall >= 1.0 { (s.last_cpu_s - s.started_cpu_s) / wall * 100.0 } else { 0.0 };
    let m = machine();
    Some(json!({
        "call_id": CALL_ID.load(Ordering::Relaxed),
        "minute": s.started.elapsed().as_secs() / 60,
        "final": last,
        "skipped_s": secs(SKIPPED_MS.load(Ordering::Relaxed)),
        "speakers_skipped_s": secs(SPEAKERS_SKIPPED_MS.load(Ordering::Relaxed)),
        "max_behind_s": secs(MAX_BEHIND_MS.load(Ordering::Relaxed)),
        "memory_mb": s.memory_mb,
        "peak_memory_mb": s.peak_memory_mb,
        "avg_cpu_pct": avg_cpu.round() as u64,
        "peak_cpu_pct": s.peak_cpu_pct.round() as u64,
        "min_free_memory_pct": s.min_free_memory_pct,
        "ram_gb": m.ram_gb,
        "cpu_cores": m.cores,
        "p_cores": m.p_cores,
    }))
}

struct Process {
    /// Memory the app is charged for (Activity Monitor's "Memory").
    footprint_mb: u64,
    /// Processor time used since launch, all threads.
    cpu_s: f64,
}

struct Machine {
    ram_gb: u64,
    cores: u64,
    p_cores: u64,
}

#[cfg(target_os = "macos")]
mod sys {
    use std::ffi::{c_char, c_int, c_void, CStr};

    /// `struct rusage_info_v2` from <sys/resource.h>.
    #[repr(C)]
    #[derive(Default)]
    pub struct RusageInfoV2 {
        pub uuid: [u8; 16],
        pub user_time: u64,
        pub system_time: u64,
        pub pkg_idle_wkups: u64,
        pub interrupt_wkups: u64,
        pub pageins: u64,
        pub wired_size: u64,
        pub resident_size: u64,
        pub phys_footprint: u64,
        pub proc_start_abstime: u64,
        pub proc_exit_abstime: u64,
        pub child_user_time: u64,
        pub child_system_time: u64,
        pub child_pkg_idle_wkups: u64,
        pub child_interrupt_wkups: u64,
        pub child_pageins: u64,
        pub child_elapsed_abstime: u64,
        pub diskio_bytesread: u64,
        pub diskio_byteswritten: u64,
    }

    #[repr(C)]
    #[derive(Default)]
    pub struct TimebaseInfo {
        pub numer: u32,
        pub denom: u32,
    }

    pub const RUSAGE_INFO_V2: c_int = 2;

    extern "C" {
        pub fn proc_pid_rusage(pid: c_int, flavor: c_int, buffer: *mut c_void) -> c_int;
        pub fn mach_timebase_info(info: *mut TimebaseInfo) -> c_int;
        fn sysctlbyname(name: *const c_char, oldp: *mut c_void, oldlenp: *mut usize, newp: *mut c_void, newlen: usize) -> c_int;
    }

    /// An integer sysctl (32 or 64 bits).
    pub fn sysctl_int(name: &CStr) -> Option<u64> {
        let mut buf = [0u8; 8];
        let mut len = buf.len();
        // SAFETY: `buf` is valid for `len` bytes; the kernel writes at most `len`.
        let r = unsafe { sysctlbyname(name.as_ptr(), buf.as_mut_ptr().cast(), &mut len, std::ptr::null_mut(), 0) };
        match (r, len) {
            (0, 4) => Some(u32::from_ne_bytes(buf[..4].try_into().ok()?) as u64),
            (0, 8) => Some(u64::from_ne_bytes(buf)),
            _ => None,
        }
    }
}

#[cfg(target_os = "macos")]
fn process() -> Option<Process> {
    let mut info = sys::RusageInfoV2::default();
    // SAFETY: `info` is a correctly sized rusage_info_v2 for this flavor.
    let r = unsafe { sys::proc_pid_rusage(std::process::id() as i32, sys::RUSAGE_INFO_V2, (&mut info as *mut sys::RusageInfoV2).cast()) };
    if r != 0 {
        return None;
    }
    // CPU times are in Mach time units (nanoseconds on Intel, not on Apple silicon).
    let mut tb = sys::TimebaseInfo::default();
    // SAFETY: fills a plain struct.
    unsafe { sys::mach_timebase_info(&mut tb) };
    let ns = (info.user_time + info.system_time) as f64 * tb.numer.max(1) as f64 / tb.denom.max(1) as f64;
    Some(Process { footprint_mb: info.phys_footprint / 1_048_576, cpu_s: ns / 1e9 })
}

/// The Mac's memory still available, in percent (what macOS's memory pressure is based on).
#[cfg(target_os = "macos")]
fn free_memory_pct() -> Option<u64> {
    sys::sysctl_int(c"kern.memorystatus_level")
}

#[cfg(target_os = "macos")]
fn machine() -> Machine {
    Machine {
        ram_gb: sys::sysctl_int(c"hw.memsize").map(|b| b.div_ceil(1 << 30)).unwrap_or(0),
        cores: sys::sysctl_int(c"hw.ncpu").unwrap_or(0),
        p_cores: sys::sysctl_int(c"hw.perflevel0.physicalcpu").unwrap_or(0),
    }
}

#[cfg(not(target_os = "macos"))]
fn process() -> Option<Process> {
    None
}

#[cfg(not(target_os = "macos"))]
fn free_memory_pct() -> Option<u64> {
    None
}

#[cfg(not(target_os = "macos"))]
fn machine() -> Machine {
    Machine { ram_gb: 0, cores: 0, p_cores: 0 }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    fn reads_this_process_and_this_mac() {
        let a = process().unwrap();
        // Half a second of work shows as about half a second of processor time.
        let t = Instant::now();
        let mut x = 0u64;
        while t.elapsed() < Duration::from_millis(500) {
            x = std::hint::black_box(x.wrapping_mul(6364136223846793005).wrapping_add(1));
        }
        let b = process().unwrap();
        let used = b.cpu_s - a.cpu_s;
        // The whole process is counted: other tests running beside this one add their own
        // processor time, so the upper bound leaves room for them.
        assert!((0.35..6.0).contains(&used), "cpu {used} s");
        assert!(b.footprint_mb > 0);
        let m = machine();
        assert!(m.ram_gb >= 8 && m.cores >= 4 && m.p_cores >= 2, "{} GB {} {}", m.ram_gb, m.cores, m.p_cores);
        assert!(free_memory_pct().is_some_and(|f| f <= 100));
    }

    #[test]
    fn a_call_reports_what_it_skipped() {
        let dir = std::env::temp_dir();
        call_started(dir.clone());
        skipped(Duration::from_millis(16_400), 16_000 * 3);
        speakers_skipped(Duration::from_secs(31), 800);
        let r = report(false).unwrap();
        assert_eq!(r["skipped_s"], 3);
        assert_eq!(r["speakers_skipped_s"], 1);
        assert_eq!(r["max_behind_s"], 31);
        assert!(r["peak_memory_mb"].as_u64().unwrap() > 0);
        let last = call_ended(&dir, Some(StopTimes { total_ms: 900, workers_ms: 700, save_ms: 50 })).unwrap();
        assert_eq!(last["final"], true);
        assert_eq!((last["stop_ms"].clone(), last["stop_workers_ms"].clone(), last["stop_save_ms"].clone()), (900.into(), 700.into(), 50.into()));
        assert!(report(true).is_none());
    }
}
