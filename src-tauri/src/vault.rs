//! Encryption at rest for the data folder (`~/Library/Application Support/com.apartee.app`).
//!
//! ## The key
//! One random 256-bit data key per Mac user, made on first need and kept in the Keychain
//! (service `com.apartee.app`, account `data-key`, base64). It is read once per process and
//! kept in memory. `apartee --mcp` (the same binary, for Claude Desktop) reads it too but
//! never makes one. "Delete everything" deletes it.
//!
//! ## The formats
//! - A whole file: `APTENC1\n` | key id (8) | nonce (12) | AES-256-GCM ciphertext and tag.
//! - An append-only JSONL file (transcripts, suggestions): each line on its own,
//!   `APTENC1:` + base64(key id | nonce | ciphertext and tag), so an append stays one
//!   small write and a crash loses at most the line being written.
//!
//! A fresh random nonce per write or line. The additional data is the file's path relative
//! to the data folder, so a file copied over another one doesn't decrypt. The key id is
//! the first 8 bytes of SHA-256 of the key: it tells "another key" from "damaged".
//!
//! Readers take both formats (and plaintext, line by line, in JSONL files); writers always
//! encrypt. Everything below goes through `read`, `read_to_string`, `write`, `seal_line`,
//! `open_line`, `read_lines` and `append_lines` (a test checks the modules for direct reads
//! and writes).
//!
//! ## What is encrypted (`should_encrypt`)
//! - `projects/**`: per prospect `project.json`, `prospect.md/.json`, `profile.json`,
//!   `checklist.json`; per recording `meta.json` (titles), `transcript.jsonl`,
//!   `suggestions.jsonl`, `recap.json`, `closer.json`, `checklist.json`, `speakers.json`,
//!   `bookmarks.json`, `voiceprints.json`.
//! - `knowledge/**`: `files/*.md`, `files/*.json`, `files/*.original.*`,
//!   `learned.json`, `sources.json`, `dismissed.json`, `embeddings.bin`.
//! - At the top: `voiceprints.json` (the team's voice gallery), `glossary.json`,
//!   `followups.json`, `mastery.json`, `call-start.json` (its email domains map prospects),
//!   `google-calendar.json` (the Google account's email).
//!
//! ## What stays plain
//! Settings with no call or customer content: `prefs.json`, `copilot.json`, `ai.json`
//! (the AI's address and model, never a key), `answer_style.json`, `nudges.json`,
//! `calls.json` (consent reminder settings), the window position file, the `models/`
//! folder, and the markers (`encrypted-v1`,
//! `prospect-voiceprints-deleted`, `old-fields-removed-v1`).
//!
//! ## Migration (`migrate`)
//! At launch, in the background: every plaintext file in the list is encrypted in place
//! (temp file, then rename). Already-encrypted files are skipped, so it can run again after
//! a crash; `encrypted-v1` marks it done once nothing failed.
//!
//! ## A missing or unreadable key
//! Nothing encrypted is ever overwritten or deleted because of it:
//! - The Keychain can't be read (denied, locked): encrypted files read as missing (the app
//!   goes on without them), a write over one is refused, and other writes are saved plain
//!   (and the migration runs again at the next launch).
//! - The key in the Keychain isn't the one a file was written with (the item was deleted
//!   and a new key made): the file reads as missing; a write over it first moves it to
//!   `unreadable/<key id>/<its path>`, so it is kept as it was.
//! Either way the screens are told once (`on_problem`, the `vault-problem` event).

use std::fs::{self, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};

use aes_gcm::aead::{Aead, AeadCore, KeyInit, OsRng, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::Engine;
use serde::Serialize;
use sha2::{Digest, Sha256};

/// The start of an encrypted file.
pub const MAGIC: &[u8; 8] = b"APTENC1\n";
/// The start of an encrypted line in a JSONL file.
pub const LINE_MAGIC: &[u8; 8] = b"APTENC1:";
const KID: usize = 8;
const NONCE: usize = 12;
const TAG: usize = 16;
/// Written in the data folder once every file in the list is encrypted.
pub const MIGRATED_MARKER: &str = "encrypted-v1";
/// Where a file encrypted with another key is moved before being replaced.
pub const UNREADABLE_DIR: &str = "unreadable";
const KEYCHAIN_SERVICE: &str = "com.apartee.app";
const KEYCHAIN_ACCOUNT: &str = "data-key";
/// Temp files of `write` end with this (skipped by the migration).
const TMP_SUFFIX: &str = ".vtmp";

/// Every file under these folders of the data folder.
pub const ENCRYPTED_DIRS: &[&str] = &["projects", "knowledge"];
/// These files at the top of the data folder.
pub const ENCRYPTED_FILES: &[&str] = &[
    "voiceprints.json",
    "glossary.json",
    "followups.json",
    "mastery.json",
    "call-start.json",
    "google-calendar.json",
];

/// Whether a file (its path relative to the data folder) is kept encrypted.
pub fn should_encrypt(rel: &Path) -> bool {
    let mut parts = rel.components();
    let Some(first) = parts.next() else { return false };
    let first = first.as_os_str().to_string_lossy();
    if parts.next().is_some() {
        return ENCRYPTED_DIRS.contains(&first.as_ref());
    }
    ENCRYPTED_FILES.contains(&first.as_ref())
}

// ---------------------------------------------------------------- the data folder

static ROOT: RwLock<Option<PathBuf>> = RwLock::new(None);

/// The data folder: paths are bound to the encryption relative to it.
pub fn set_root(root: &Path) {
    *ROOT.write().unwrap() = Some(root.to_path_buf());
}

fn root() -> Option<PathBuf> {
    ROOT.read().unwrap().clone()
}

/// The additional data of a file: its path relative to the data folder (the whole path
/// when it's outside, as in tests).
fn aad_for(root: Option<&Path>, path: &Path) -> Vec<u8> {
    let rel = root.and_then(|r| path.strip_prefix(r).ok()).unwrap_or(path);
    let parts: Vec<String> = rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
    [b"apartee:".as_slice(), parts.join("/").as_bytes()].concat()
}

fn aad(path: &Path) -> Vec<u8> {
    aad_for(root().as_deref(), path)
}

// ---------------------------------------------------------------- the key

pub(crate) struct DataKey {
    cipher: Aes256Gcm,
    id: [u8; KID],
}

impl DataKey {
    fn new(raw: &[u8]) -> Self {
        let digest = Sha256::digest([b"apartee data key id\0".as_slice(), raw].concat());
        let mut id = [0u8; KID];
        id.copy_from_slice(&digest[..KID]);
        Self { cipher: Aes256Gcm::new_from_slice(raw).expect("a 32-byte key"), id }
    }

    fn seal(&self, path: &Path, plain: &[u8]) -> io::Result<Vec<u8>> {
        let nonce = Aes256Gcm::generate_nonce(&mut OsRng);
        let sealed = self.cipher.encrypt(&nonce, Payload { msg: plain, aad: &aad(path) }).map_err(|_| io::Error::other("couldn't encrypt"))?;
        Ok([self.id.as_slice(), nonce.as_slice(), &sealed].concat())
    }

    fn open(&self, path: &Path, sealed: &[u8]) -> Result<Vec<u8>, Unreadable> {
        if sealed.len() < KID + NONCE + TAG {
            return Err(Unreadable::Damaged);
        }
        if sealed[..KID] != self.id {
            return Err(Unreadable::OtherKey);
        }
        let nonce = Nonce::from_slice(&sealed[KID..KID + NONCE]);
        self.cipher.decrypt(nonce, Payload { msg: &sealed[KID + NONCE..], aad: &aad(path) }).map_err(|_| Unreadable::Damaged)
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Unreadable {
    NoKey,
    OtherKey,
    Damaged,
}

/// Off in `apartee --mcp`: it reads, and never makes a key.
static MAY_CREATE: AtomicBool = AtomicBool::new(true);

pub fn read_only() {
    MAY_CREATE.store(false, Ordering::SeqCst);
}

#[cfg(not(test))]
static KEY: Mutex<Option<Result<Arc<DataKey>, String>>> = Mutex::new(None);

fn keychain() -> Result<keyring::Entry, String> {
    keyring::Entry::new(KEYCHAIN_SERVICE, KEYCHAIN_ACCOUNT).map_err(|e| format!("keychain: {e}"))
}

fn decode_key(s: &str) -> Result<Arc<DataKey>, String> {
    let raw = base64::engine::general_purpose::STANDARD.decode(s.trim()).map_err(|_| "the data key in the Keychain is damaged".to_string())?;
    if raw.len() != 32 {
        return Err("the data key in the Keychain is damaged".into());
    }
    Ok(Arc::new(DataKey::new(&raw)))
}

#[cfg_attr(test, allow(dead_code))]
fn load_key() -> Result<Arc<DataKey>, String> {
    let entry = keychain()?;
    match entry.get_password() {
        Ok(s) => decode_key(&s),
        Err(keyring::Error::NoEntry) if MAY_CREATE.load(Ordering::SeqCst) => {
            // One maker at a time (two copies of the app starting together): the second
            // finds the first one's key once it has the lock.
            let lock = root().and_then(|r| fs::File::create(r.join(".data-key.lock")).ok()); // vault: plain (an empty lock file)
            if let Some(l) = &lock {
                let _ = l.lock();
            }
            if let Ok(s) = entry.get_password() {
                return decode_key(&s);
            }
            let raw = Aes256Gcm::generate_key(&mut OsRng);
            entry.set_password(&base64::engine::general_purpose::STANDARD.encode(raw)).map_err(|e| format!("keychain: {e}"))?;
            // What the Keychain holds now is the key (read back, not assumed).
            let key = decode_key(&entry.get_password().map_err(|e| format!("keychain: {e}"))?)?;
            log::info!("data key created in the Keychain");
            Ok(key)
        }
        Err(keyring::Error::NoEntry) => Err("no data key in the Keychain".into()),
        Err(e) => Err(format!("keychain: {e}")),
    }
}

#[cfg(not(test))]
fn key() -> Result<Arc<DataKey>, String> {
    let result = {
        let mut cached = KEY.lock().unwrap();
        if let Some(r) = cached.as_ref() {
            return r.clone();
        }
        let r = load_key();
        *cached = Some(r.clone());
        r
    };
    if let Err(e) = &result {
        log::error!("data key unavailable: {e}");
        *KEY_ERROR.lock().unwrap() = Some(e.clone());
        notify();
    }
    result
}

#[cfg(test)]
thread_local! {
    /// Tests never touch the Keychain: a fixed key per thread, or none.
    static TEST_KEY: std::cell::RefCell<Option<Arc<DataKey>>> = std::cell::RefCell::new(Some(Arc::new(DataKey::new(&[7u8; 32]))));
}

/// Tests: use this key on this thread (None: the Keychain can't be read).
#[cfg(test)]
pub fn set_test_key(k: Option<[u8; 32]>) {
    TEST_KEY.with(|t| *t.borrow_mut() = k.map(|raw| Arc::new(DataKey::new(&raw))));
}

/// Tests that read the real data folder (the eval export, run by hand): the Keychain's key,
/// read only, on this thread.
#[cfg(test)]
pub fn use_keychain_key(root: &Path) {
    set_root(root);
    MAY_CREATE.store(false, Ordering::SeqCst);
    let k = load_key().map_err(|e| eprintln!("no data key: {e}")).ok();
    TEST_KEY.with(|t| *t.borrow_mut() = k);
}

#[cfg(test)]
fn key() -> Result<Arc<DataKey>, String> {
    TEST_KEY.with(|t| t.borrow().clone().ok_or_else(|| "no key (test)".to_string()))
}

/// "Delete everything": the key goes too.
pub fn forget_key() -> Result<(), String> {
    #[cfg(not(test))]
    {
        *KEY.lock().unwrap() = None;
        match keychain()?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => {}
            Err(e) => return Err(format!("keychain: {e}")),
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- problems, told once

static KEY_ERROR: Mutex<Option<String>> = Mutex::new(None);
static UNREADABLE: AtomicUsize = AtomicUsize::new(0);
static PLAIN_WRITES: AtomicBool = AtomicBool::new(false);
static LISTENER: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();

/// Called when a problem first shows (the app tells its windows).
pub fn on_problem(f: impl Fn() + Send + Sync + 'static) {
    let _ = LISTENER.set(Box::new(f));
}

fn notify() {
    if let Some(f) = LISTENER.get() {
        f();
    }
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Status {
    /// The Keychain couldn't give the key.
    pub key_error: Option<String>,
    /// Files (or lines) that couldn't be decrypted since launch.
    pub unreadable: usize,
}

pub fn status() -> Status {
    Status { key_error: KEY_ERROR.lock().unwrap().clone(), unreadable: UNREADABLE.load(Ordering::SeqCst) }
}

fn note_unreadable(path: &Path, why: &Unreadable) {
    let n = UNREADABLE.fetch_add(1, Ordering::SeqCst);
    if n < 20 {
        log::warn!("can't decrypt {} ({why:?}): left as it is", path.display());
    }
    if n == 0 {
        notify();
    }
}

/// Saved plain because the key is unavailable: encrypted at the next launch.
fn wrote_plain(path: &Path) {
    if !PLAIN_WRITES.swap(true, Ordering::SeqCst) {
        log::warn!("data key unavailable: {} and later writes saved unencrypted until the next launch", path.display());
    }
    if let Some(r) = root() {
        let _ = fs::remove_file(r.join(MIGRATED_MARKER));
    }
}

// ---------------------------------------------------------------- bytes

pub fn is_encrypted(bytes: &[u8]) -> bool {
    bytes.starts_with(MAGIC)
}

fn unreadable_error(path: &Path, why: Unreadable) -> io::Error {
    note_unreadable(path, &why);
    let what = match why {
        Unreadable::NoKey => "the data key is unavailable",
        Unreadable::OtherKey => "encrypted with another data key",
        Unreadable::Damaged => "damaged or moved",
    };
    io::Error::new(io::ErrorKind::InvalidData, format!("{}: {what}", path.display()))
}

/// The plaintext of a file's bytes (plaintext passes through).
pub fn decrypt(path: &Path, bytes: Vec<u8>) -> io::Result<Vec<u8>> {
    if !is_encrypted(&bytes) {
        return Ok(bytes);
    }
    let key = key().map_err(|_| unreadable_error(path, Unreadable::NoKey))?;
    key.open(path, &bytes[MAGIC.len()..]).map_err(|why| unreadable_error(path, why))
}

// ---------------------------------------------------------------- files

/// One writer at a time (writes, appends and the migration of a file).
static LOCK: Mutex<()> = Mutex::new(());

/// Read a file, encrypted or not.
pub fn read(path: &Path) -> io::Result<Vec<u8>> {
    decrypt(path, fs::read(path)?)
}

pub fn read_to_string(path: &Path) -> io::Result<String> {
    String::from_utf8(read(path)?).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

/// Write a file encrypted, through a temp file and a rename (a crash never leaves half a
/// file). The parent folder must exist, as with `fs::write`.
pub fn write(path: &Path, contents: impl AsRef<[u8]>) -> io::Result<()> {
    let contents = contents.as_ref();
    let key = key();
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let bytes = match &key {
        Ok(k) => {
            set_aside_if_other_key(path, k)?;
            [MAGIC.as_slice(), &k.seal(path, contents)?].concat()
        }
        Err(_) => {
            if head_is_encrypted(path) {
                return Err(io::Error::new(io::ErrorKind::PermissionDenied, format!("{}: encrypted, and the data key is unavailable; left as it is", path.display())));
            }
            wrote_plain(path);
            contents.to_vec()
        }
    };
    replace(path, &bytes)
}

fn head(path: &Path) -> Vec<u8> {
    let mut h = Vec::with_capacity(MAGIC.len() + KID);
    if let Ok(f) = fs::File::open(path) {
        let _ = f.take((MAGIC.len() + KID) as u64).read_to_end(&mut h);
    }
    h
}

fn head_is_encrypted(path: &Path) -> bool {
    is_encrypted(&head(path))
}

/// A file encrypted with another key is never overwritten: it moves to
/// `unreadable/<key id>/<its path>` first.
fn set_aside_if_other_key(path: &Path, k: &DataKey) -> io::Result<()> {
    let h = head(path);
    if !is_encrypted(&h) || h.len() < MAGIC.len() + KID || h[MAGIC.len()..] == k.id {
        return Ok(());
    }
    let kid: String = h[MAGIC.len()..].iter().map(|b| format!("{b:02x}")).collect();
    let mut to = match root() {
        Some(r) if path.starts_with(&r) => r.join(UNREADABLE_DIR).join(&kid).join(path.strip_prefix(&r).unwrap_or(path)),
        _ => path.with_file_name(format!(".{UNREADABLE_DIR}-{kid}")).join(path.file_name().unwrap_or_default()),
    };
    // Never over an earlier one.
    let first = to.clone();
    let mut n = 1;
    while to.exists() {
        to = first.with_file_name(format!("{}.{n}", first.file_name().unwrap_or_default().to_string_lossy()));
        n += 1;
    }
    if let Some(dir) = to.parent() {
        fs::create_dir_all(dir)?;
    }
    fs::rename(path, &to)?;
    log::warn!("{} was encrypted with another data key: kept in {}", path.display(), to.display());
    Ok(())
}

fn tmp_path(path: &Path) -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    path.with_file_name(format!(".{name}.{}-{}{TMP_SUFFIX}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)))
}

fn replace(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let tmp = tmp_path(path);
    let r = fs::write(&tmp, bytes).and_then(|_| fs::rename(&tmp, path));
    if r.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    r
}

// ---------------------------------------------------------------- JSONL, line by line

/// One line for an append-only JSONL file (with its newline), encrypted on its own.
pub fn seal_line(path: &Path, json: &[u8]) -> io::Result<Vec<u8>> {
    match key() {
        Ok(k) => {
            let sealed = k.seal(path, json)?;
            let mut line = LINE_MAGIC.to_vec();
            line.extend(base64::engine::general_purpose::STANDARD.encode(sealed).as_bytes());
            line.push(b'\n');
            Ok(line)
        }
        Err(_) => {
            wrote_plain(path);
            Ok([json, b"\n"].concat())
        }
    }
}

/// A line's JSON (without its newline), or None when it can't be decrypted.
pub fn open_line(path: &Path, raw: &[u8]) -> Option<Vec<u8>> {
    let raw = raw.strip_suffix(b"\r").unwrap_or(raw);
    let Some(b64) = raw.strip_prefix(LINE_MAGIC.as_slice()) else { return Some(raw.to_vec()) };
    let Ok(sealed) = base64::engine::general_purpose::STANDARD.decode(b64) else {
        note_unreadable(path, &Unreadable::Damaged);
        return None;
    };
    let opened = match key() {
        Ok(k) => k.open(path, &sealed),
        Err(_) => Err(Unreadable::NoKey),
    };
    opened.map_err(|why| note_unreadable(path, &why)).ok()
}

/// Every readable line of a JSONL file (none when it's missing).
pub fn read_lines(path: &Path) -> Vec<Vec<u8>> {
    let Ok(bytes) = fs::read(path) else { return Vec::new() };
    bytes.split(|b| *b == b'\n').filter(|l| !l.is_empty()).filter_map(|l| open_line(path, l)).collect()
}

/// Append lines (JSON each) to an existing JSONL file.
pub fn append_lines(path: &Path, lines: &[Vec<u8>]) -> io::Result<()> {
    let mut out = Vec::new();
    for l in lines {
        out.extend(seal_line(path, l)?);
    }
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut f = OpenOptions::new().read(true).append(true).open(path)?;
    // A line cut short by a crash stays alone on its line.
    let len = f.metadata()?.len();
    if len > 0 {
        let mut last = [0u8; 1];
        f.seek(SeekFrom::Start(len - 1))?;
        f.read_exact(&mut last)?;
        if last[0] != b'\n' {
            out.insert(0, b'\n');
        }
    }
    f.write_all(&out)
}

// ---------------------------------------------------------------- migration

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Migration {
    /// Files encrypted by this pass.
    pub encrypted: usize,
    /// Files that couldn't be (tried again at the next launch).
    pub failed: usize,
    /// Already done (the marker was there).
    pub done_before: bool,
    /// The key is unavailable: nothing was touched.
    pub no_key: bool,
}

/// Encrypt every plaintext file in the list, in place. Idempotent: encrypted files are
/// skipped; the marker is written only when nothing failed.
pub fn migrate(root: &Path) -> Migration {
    let mut m = Migration::default();
    let marker = root.join(MIGRATED_MARKER);
    if marker.exists() {
        m.done_before = true;
        return m;
    }
    let Ok(key) = key() else {
        m.no_key = true;
        return m;
    };
    for e in fs::read_dir(root).into_iter().flatten().flatten() {
        let Ok(ft) = e.file_type() else { continue };
        let name = PathBuf::from(e.file_name());
        if ft.is_dir() && should_encrypt(&name.join("x")) {
            migrate_dir(&e.path(), &key, &mut m);
        } else if ft.is_file() && should_encrypt(&name) {
            migrate_one(&e.path(), &key, &mut m);
        }
    }
    if m.failed == 0 {
        if let Err(e) = fs::write(&marker, b"") {
            log::warn!("encryption marker not written: {e}");
        }
    }
    m
}

fn migrate_dir(dir: &Path, key: &DataKey, m: &mut Migration) {
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let Ok(ft) = e.file_type() else { continue };
        let path = e.path();
        if ft.is_dir() {
            migrate_dir(&path, key, m);
        } else if ft.is_file() {
            if path.to_string_lossy().ends_with(TMP_SUFFIX) {
                remove_stale_tmp(&path);
                continue;
            }
            migrate_one(&path, key, m);
        }
    }
}

/// A temp file left by a crash (an hour old: never one being written now).
fn remove_stale_tmp(path: &Path) {
    let old = fs::metadata(path).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age.as_secs() > 3600);
    if old {
        let _ = fs::remove_file(path);
    }
}

fn migrate_one(path: &Path, key: &DataKey, m: &mut Migration) {
    match migrate_file(path, key) {
        Ok(true) => m.encrypted += 1,
        Ok(false) => {}
        Err(e) => {
            m.failed += 1;
            log::warn!("not encrypted yet: {}: {e}", path.display());
        }
    }
}

/// Encrypt one file if it holds plaintext. True when it was rewritten.
fn migrate_file(path: &Path, key: &DataKey) -> io::Result<bool> {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let bytes = fs::read(path)?;
    let out = if path.extension().is_some_and(|x| x == "jsonl") {
        // Only plaintext JSON lines are encrypted; everything else is kept byte for byte.
        if !bytes.split(|b| *b == b'\n').any(|l| l.first() == Some(&b'{')) {
            return Ok(false);
        }
        let mut out = Vec::with_capacity(bytes.len() * 2);
        for seg in bytes.split_inclusive(|b| *b == b'\n') {
            let line = seg.strip_suffix(b"\n").unwrap_or(seg);
            if line.first() == Some(&b'{') {
                let sealed = key.seal(path, line)?;
                out.extend(LINE_MAGIC);
                out.extend(base64::engine::general_purpose::STANDARD.encode(sealed).as_bytes());
                out.push(b'\n');
            } else {
                out.extend(seg);
            }
        }
        out
    } else {
        if is_encrypted(&bytes) {
            return Ok(false);
        }
        [MAGIC.as_slice(), &key.seal(path, &bytes)?].concat()
    };
    // Changed while being read (an append from elsewhere): next launch.
    if fs::metadata(path)?.len() != bytes.len() as u64 {
        return Err(io::Error::other("changed while being encrypted"));
    }
    replace(path, &out)?;
    Ok(true)
}

// ---------------------------------------------------------------- copies opened in other apps

/// The private folder for decrypted copies opened in Preview or Safari.
fn open_copies_dir() -> PathBuf {
    std::env::temp_dir().join("com.apartee.app.open")
}

fn private_dir(dir: &Path) -> io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    let meta = fs::symlink_metadata(dir)?;
    if !meta.is_dir() {
        return Err(io::Error::other("not a folder"));
    }
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
}

/// How long a decrypted copy stays.
pub const OPEN_COPY_SECS: u64 = 600;

/// A decrypted copy of `path` named `name`, in a private temporary folder (0700), deleted
/// after 10 minutes and at the next launch.
pub fn open_copy(path: &Path, name: &str) -> io::Result<PathBuf> {
    use std::os::unix::fs::OpenOptionsExt;
    let bytes = read(path)?;
    let dir = open_copies_dir().join(crate::store::new_id());
    private_dir(&open_copies_dir())?;
    private_dir(&dir)?;
    let clean: String = name.chars().map(|c| if c == '/' || c == ':' || c.is_control() { '-' } else { c }).collect();
    let clean = clean.trim_start_matches('.').trim();
    let file = dir.join(if clean.is_empty() { "source" } else { clean });
    OpenOptions::new().write(true).create_new(true).mode(0o600).open(&file)?.write_all(&bytes)?;
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(OPEN_COPY_SECS));
        let _ = fs::remove_dir_all(&dir);
    });
    Ok(file)
}

/// At launch: the copies left by the last run.
pub fn clean_open_copies() {
    let _ = fs::remove_dir_all(open_copies_dir());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("apartee-vault-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn a_file_round_trips_and_is_not_plaintext_on_disk() {
        let d = temp("roundtrip");
        let p = d.join("recap.json");
        write(&p, br#"{"summary":"Acme wants SSO"}"#).unwrap();
        let raw = fs::read(&p).unwrap();
        assert!(raw.starts_with(MAGIC));
        assert!(!String::from_utf8_lossy(&raw).contains("Acme"));
        assert_eq!(read_to_string(&p).unwrap(), r#"{"summary":"Acme wants SSO"}"#);
        // Two writes of the same text differ (a fresh nonce each time).
        write(&p, b"same").unwrap();
        let a = fs::read(&p).unwrap();
        write(&p, b"same").unwrap();
        assert_ne!(a, fs::read(&p).unwrap());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn plaintext_files_are_still_read() {
        let d = temp("plain");
        let p = d.join("meta.json");
        fs::write(&p, b"{\"title\":\"old\"}").unwrap();
        assert_eq!(read(&p).unwrap(), b"{\"title\":\"old\"}");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn tampered_data_is_rejected() {
        let d = temp("tamper");
        let p = d.join("recap.json");
        write(&p, b"the deal is 40k").unwrap();
        let mut raw = fs::read(&p).unwrap();
        let last = raw.len() - 1;
        raw[last] ^= 1;
        fs::write(&p, &raw).unwrap();
        assert_eq!(read(&p).unwrap_err().kind(), io::ErrorKind::InvalidData);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_file_moved_to_another_path_is_rejected() {
        let d = temp("aad");
        let (a, b) = (d.join("a.json"), d.join("b.json"));
        write(&a, b"secret").unwrap();
        fs::copy(&a, &b).unwrap();
        assert!(read(&b).is_err(), "the path is part of the encryption");
        assert_eq!(read(&a).unwrap(), b"secret");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn the_path_is_taken_relative_to_the_data_folder() {
        let root = Path::new("/Users/x/Library/Application Support/com.apartee.app");
        assert_eq!(aad_for(Some(root), &root.join("projects/p/recap.json")), b"apartee:projects/p/recap.json");
        // The same data folder elsewhere (a renamed home) gives the same additional data.
        let moved = Path::new("/Users/y/Library/Application Support/com.apartee.app");
        assert_eq!(aad_for(Some(root), &root.join("followups.json")), aad_for(Some(moved), &moved.join("followups.json")));
        assert_ne!(aad_for(Some(root), &root.join("a.json")), aad_for(Some(root), &root.join("b.json")));
    }

    #[test]
    fn another_key_cant_read_and_its_file_is_kept_aside_not_overwritten() {
        let d = temp("other-key");
        let p = d.join("glossary.json");
        set_test_key(Some([1u8; 32]));
        write(&p, b"old key's glossary").unwrap();
        let before = fs::read(&p).unwrap();
        set_test_key(Some([2u8; 32]));
        assert!(read(&p).is_err());
        write(&p, b"new").unwrap();
        assert_eq!(read(&p).unwrap(), b"new");
        let kept = fs::read_dir(&d).unwrap().flatten().find(|e| e.file_name().to_string_lossy().starts_with(".unreadable-")).expect("kept aside");
        assert_eq!(fs::read(kept.path().join("glossary.json")).unwrap(), before, "byte for byte");
        set_test_key(Some([1u8; 32]));
        assert_eq!(read(&kept.path().join("glossary.json")).is_err(), true, "bound to its original path");
        set_test_key(Some([7u8; 32]));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn without_a_key_encrypted_files_are_never_overwritten() {
        let d = temp("no-key");
        let p = d.join("mastery.json");
        write(&p, b"account").unwrap();
        let before = fs::read(&p).unwrap();
        set_test_key(None);
        assert!(read(&p).is_err());
        assert!(write(&p, b"{}").is_err(), "refused");
        assert_eq!(fs::read(&p).unwrap(), before);
        // A new file is still saved (plain), so nothing said on a call is lost.
        let q = d.join("followups.json");
        write(&q, b"{}").unwrap();
        assert_eq!(fs::read(&q).unwrap(), b"{}");
        set_test_key(Some([7u8; 32]));
        assert_eq!(read(&p).unwrap(), b"account");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn jsonl_lines_are_encrypted_one_by_one() {
        let d = temp("lines");
        let p = d.join("transcript.jsonl");
        fs::write(&p, b"{\"id\":1}\n").unwrap(); // an old plaintext line
        append_lines(&p, &[b"{\"id\":2}".to_vec(), b"{\"id\":3}".to_vec()]).unwrap();
        let raw = fs::read(&p).unwrap();
        let raw_lines: Vec<&[u8]> = raw.split(|b| *b == b'\n').filter(|l| !l.is_empty()).collect();
        assert_eq!(raw_lines.len(), 3);
        assert!(raw_lines[1].starts_with(LINE_MAGIC) && raw_lines[2].starts_with(LINE_MAGIC));
        assert_eq!(read_lines(&p), vec![b"{\"id\":1}".to_vec(), b"{\"id\":2}".to_vec(), b"{\"id\":3}".to_vec()]);
        // A line cut short by a crash costs only itself.
        let mut f = OpenOptions::new().append(true).open(&p).unwrap();
        f.write_all(&raw_lines[2][..20]).unwrap();
        append_lines(&p, &[b"{\"id\":4}".to_vec()]).unwrap();
        assert_eq!(read_lines(&p).last().unwrap(), b"{\"id\":4}");
        assert_eq!(read_lines(&p).len(), 4);
        // A tampered line is dropped, the others stay.
        let mut raw = fs::read(&p).unwrap();
        let at = raw.iter().position(|b| *b == b'\n').unwrap() + 30;
        raw[at] = if raw[at] == b'A' { b'B' } else { b'A' };
        fs::write(&p, &raw).unwrap();
        assert_eq!(read_lines(&p).len(), 3);
        let _ = fs::remove_dir_all(&d);
    }

    fn tree(name: &str) -> PathBuf {
        let root = temp(name);
        let rec = root.join("projects/p1/recordings/r1");
        fs::create_dir_all(&rec).unwrap();
        fs::write(rec.join("meta.json"), br#"{"title":"Acme discovery"}"#).unwrap();
        fs::write(rec.join("transcript.jsonl"), b"{\"id\":1,\"text\":\"budget\"}\n{\"id\":2}\n").unwrap();
        fs::create_dir_all(root.join("knowledge/files")).unwrap();
        fs::write(root.join("knowledge/files/a.original.pdf"), b"%PDF-1.7 secret").unwrap();
        fs::write(root.join("followups.json"), br#"{"email":"rep@acme.com"}"#).unwrap();
        fs::write(root.join("prefs.json"), br#"{"shortcut":"x"}"#).unwrap();
        fs::create_dir_all(root.join("models")).unwrap();
        fs::write(root.join("models/m.bin"), b"weights").unwrap();
        root
    }

    #[test]
    fn migration_encrypts_the_list_in_place_and_leaves_settings_plain() {
        let root = tree("migrate");
        let m = migrate(&root);
        assert_eq!((m.encrypted, m.failed), (4, 0));
        assert!(root.join(MIGRATED_MARKER).exists());
        for f in ["projects/p1/recordings/r1/meta.json", "knowledge/files/a.original.pdf", "followups.json"] {
            assert!(fs::read(root.join(f)).unwrap().starts_with(MAGIC), "{f}");
        }
        let t = fs::read(root.join("projects/p1/recordings/r1/transcript.jsonl")).unwrap();
        assert!(!String::from_utf8_lossy(&t).contains("budget"));
        assert_eq!(read_lines(&root.join("projects/p1/recordings/r1/transcript.jsonl")).len(), 2);
        assert_eq!(read(&root.join("knowledge/files/a.original.pdf")).unwrap(), b"%PDF-1.7 secret");
        assert_eq!(fs::read(root.join("prefs.json")).unwrap(), br#"{"shortcut":"x"}"#);
        assert_eq!(fs::read(root.join("models/m.bin")).unwrap(), b"weights");
        // Idempotent: done once; and run again without the marker, nothing changes.
        assert!(migrate(&root).done_before);
        let before = fs::read(root.join("followups.json")).unwrap();
        fs::remove_file(root.join(MIGRATED_MARKER)).unwrap();
        assert_eq!(migrate(&root).encrypted, 0);
        assert_eq!(fs::read(root.join("followups.json")).unwrap(), before);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn an_interrupted_migration_finishes_on_the_next_run() {
        use std::os::unix::fs::PermissionsExt;
        let root = tree("interrupted");
        // Half done: one file already encrypted, a crash's temp file left behind,
        // and one file that can't be read this time.
        let meta = root.join("projects/p1/recordings/r1/meta.json");
        migrate_file(&meta, &key().unwrap()).unwrap();
        let blocked = root.join("followups.json");
        fs::set_permissions(&blocked, fs::Permissions::from_mode(0o000)).unwrap();
        let m = migrate(&root);
        assert_eq!((m.encrypted, m.failed), (2, 1));
        assert!(!root.join(MIGRATED_MARKER).exists(), "not marked done");
        fs::set_permissions(&blocked, fs::Permissions::from_mode(0o600)).unwrap();
        let m = migrate(&root);
        assert_eq!((m.encrypted, m.failed), (1, 0));
        assert!(root.join(MIGRATED_MARKER).exists());
        assert_eq!(read(&blocked).unwrap(), br#"{"email":"rep@acme.com"}"#);
        assert_eq!(read(&meta).unwrap(), br#"{"title":"Acme discovery"}"#);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn migration_without_a_key_touches_nothing() {
        let root = tree("migrate-no-key");
        set_test_key(None);
        let m = migrate(&root);
        set_test_key(Some([7u8; 32]));
        assert!(m.no_key);
        assert!(!root.join(MIGRATED_MARKER).exists());
        assert_eq!(fs::read(root.join("followups.json")).unwrap(), br#"{"email":"rep@acme.com"}"#);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn migration_keeps_lines_it_cant_read() {
        let d = temp("migrate-foreign-lines");
        let p = d.join("projects").join("suggestions.jsonl");
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        set_test_key(Some([3u8; 32]));
        fs::write(&p, seal_line(&p, b"{\"id\":1}").unwrap()).unwrap();
        let foreign = fs::read(&p).unwrap();
        set_test_key(Some([7u8; 32]));
        let mut f = OpenOptions::new().append(true).open(&p).unwrap();
        f.write_all(b"{\"id\":2}\n").unwrap();
        let m = migrate(&d);
        assert_eq!(m.encrypted, 1);
        let raw = fs::read(&p).unwrap();
        assert!(raw.starts_with(&foreign), "the other key's line is kept byte for byte");
        assert_eq!(read_lines(&p), vec![b"{\"id\":2}".to_vec()]);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn the_list_of_encrypted_files() {
        for yes in ["projects/p/recordings/r/transcript.jsonl", "knowledge/files/a.md", "followups.json", "voiceprints.json", "call-start.json"] {
            assert!(should_encrypt(Path::new(yes)), "{yes}");
        }
        for no in ["prefs.json", "copilot.json", "ai.json", "glossary-org1.json", "models/x.bin", "share-outbox.json", MIGRATED_MARKER, "unreadable/ab/followups.json"] {
            assert!(!should_encrypt(Path::new(no)), "{no}");
        }
    }

    #[test]
    fn an_opened_copy_is_decrypted_and_private() {
        use std::os::unix::fs::PermissionsExt;
        let d = temp("open-copy");
        let p = d.join("x.original.pdf");
        write(&p, b"%PDF").unwrap();
        let copy = open_copy(&p, "Security: 2026.pdf").unwrap();
        assert_eq!(fs::read(&copy).unwrap(), b"%PDF");
        assert_eq!(copy.file_name().unwrap(), "Security- 2026.pdf");
        assert_eq!(fs::metadata(copy.parent().unwrap()).unwrap().permissions().mode() & 0o777, 0o700);
        assert_eq!(fs::metadata(&copy).unwrap().permissions().mode() & 0o777, 0o600);
        let _ = fs::remove_dir_all(copy.parent().unwrap());
        let _ = fs::remove_dir_all(&d);
    }

    /// The modules that keep encrypted files never read or write them directly: a new
    /// `fs::write` there must go through this module (or say why it's plain).
    #[test]
    fn no_direct_reads_or_writes_in_the_encrypted_modules() {
        let sources: &[(&str, &str)] = &[
            ("store.rs", include_str!("store.rs")),
            ("settings.rs", include_str!("settings.rs")),
            ("knowledge.rs", include_str!("knowledge.rs")),
            ("voiceprint.rs", include_str!("voiceprint.rs")),
            ("semantic.rs", include_str!("semantic.rs")),
            ("checklist.rs", include_str!("checklist.rs")),
            ("closer.rs", include_str!("closer.rs")),
            ("profile.rs", include_str!("profile.rs")),
            ("recap.rs", include_str!("recap.rs")),
            ("glossary.rs", include_str!("glossary.rs")),
            ("followups.rs", include_str!("followups.rs")),
            ("mastery.rs", include_str!("mastery.rs")),
            ("calls.rs", include_str!("calls.rs")),
            ("gcal.rs", include_str!("gcal.rs")),
            ("insights.rs", include_str!("insights.rs")),
            ("gitbook.rs", include_str!("gitbook.rs")),
            ("mcp.rs", include_str!("mcp.rs")),
        ];
        let banned = ["fs::write(", "fs::read(", "fs::read_to_string(", "File::create(", "File::open(", "OpenOptions::new()", "fs::rename(", "fs::copy("];
        let mut found = Vec::new();
        for (name, src) in sources {
            let code = src.split("#[cfg(test)]\nmod tests").next().unwrap_or(src);
            for (i, line) in code.lines().enumerate() {
                if line.trim_start().starts_with("//") || line.contains("// vault: plain") {
                    continue;
                }
                if banned.iter().any(|b| line.contains(b)) {
                    found.push(format!("{name}:{}: {}", i + 1, line.trim()));
                }
            }
        }
        assert!(found.is_empty(), "read and write through crate::vault (or mark `// vault: plain` with the reason):\n{}", found.join("\n"));
    }
}
