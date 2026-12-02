//! Sharing game saves through the F1 menu (`EXPORT SAVE`, `IMPORT SAVE`).
//!
//! Exports `saves` and `storage` under `<data>\<title id>` into one zip file
//! in `Saves` beside the game's executable, excluding `SettingsProfileSettings~*`.
//! Imports are staged in `import-pending` and applied cleanly on the next start
//! before the title opens save files, backing up the active save first and preserving
//! the player's own `SettingsProfileSettings~*` containers.

use std::io;
use std::path::{Path, PathBuf};

/// The folders of `<data>\<title id>` that make a save.
pub const PARTS: [&str; 2] = ["saves", "storage"];
const NEEDED: &str = "saves";
const PENDING: &str = "import-pending";
const BACKUPS: &str = "save-backups";
const SETTINGS: &str = "SettingsProfileSettings";
const USER: &str = "0009000000000001";
const SCID: &str = "00000000-0000-0000-0000-00007952987a";

fn is_settings(name: &str) -> bool {
    name.starts_with(SETTINGS)
}

fn is_container(name: &str) -> bool {
    name.split_once('~').is_some_and(|(kind, id)| {
        !kind.is_empty() && id.len() == 16 && id.bytes().all(|b| b.is_ascii_hexdigit())
    })
}

fn inside_saves(parts: &[&str]) -> Option<PathBuf> {
    let found = |is: &dyn Fn(&str) -> bool| parts.iter().take(3).position(|p| is(p));
    let mut to = PathBuf::from(NEEDED);
    let at = if let Some(at) = found(&|p| p.eq_ignore_ascii_case(USER)) {
        at
    } else if let Some(at) = found(&|p| p.eq_ignore_ascii_case(SCID)) {
        to.push(USER);
        at
    } else {
        let at = found(&is_container)?;
        to.push(USER);
        to.push(SCID);
        at
    };
    Some(to.join(parts[at..].iter().collect::<PathBuf>()))
}

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// `<data>\<title id>`: active save data directory (`VICTORY_SAVE_DATA`).
pub fn data() -> Option<PathBuf> {
    env_path("VICTORY_SAVE_DATA")
}

/// `Saves` beside the game's executable (`VICTORY_SAVE_SHARE`).
pub fn share() -> Option<PathBuf> {
    env_path("VICTORY_SAVE_SHARE")
}

#[cfg(windows)]
fn local_ymd_hms() -> (u16, u16, u16, u16, u16, u16) {
    let mut t: windows_sys::Win32::Foundation::SYSTEMTIME = unsafe { std::mem::zeroed() };
    // SAFETY: plain POD struct filled by Win32 GetLocalTime.
    unsafe { windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut t) };
    (t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond)
}

#[cfg(not(windows))]
fn local_ymd_hms() -> (u16, u16, u16, u16, u16, u16) {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let s = (secs % 60) as u16;
    let m = ((secs / 60) % 60) as u16;
    let h = ((secs / 3600) % 24) as u16;
    (2026, 1, 1, h, m, s)
}

pub fn stamp() -> String {
    let (y, mo, d, h, mi, s) = local_ymd_hms();
    format!("{y:04}-{mo:02}-{d:02} {h:02}-{mi:02}-{s:02}")
}

fn dos_now() -> (u16, u16) {
    let (y, mo, d, h, mi, s) = local_ymd_hms();
    ((h << 11) | (mi << 5) | (s / 2), (y.saturating_sub(1980) << 9) | (mo << 5) | d)
}

fn bad(text: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, text.into())
}

struct ScratchDir {
    path: Option<PathBuf>,
}

impl ScratchDir {
    fn new(parent: &Path, prefix: &str) -> io::Result<Self> {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let id = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = parent.join(format!("{prefix}{}-{id}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir)?;
        Ok(Self { path: Some(dir) })
    }

    fn path(&self) -> &Path {
        self.path.as_deref().unwrap_or(Path::new(""))
    }

    fn keep(mut self) -> PathBuf {
        self.path.take().unwrap_or_default()
    }
}

impl Drop for ScratchDir {
    fn drop(&mut self) {
        if let Some(p) = &self.path {
            let _ = std::fs::remove_dir_all(p);
        }
    }
}

mod zip {
    use super::bad;
    use std::io;

    pub const MOST: u64 = 1 << 30;
    const LOCAL: u32 = 0x0403_4b50;
    const CENTRAL: u32 = 0x0201_4b50;
    const END: u32 = 0x0605_4b50;

    pub type Entry = (String, Vec<u8>);

    fn deflate(data: &[u8]) -> Option<Vec<u8>> {
        let mut buf = vec![0u8; zlib_rs::compress_bound(data.len())];
        let config = zlib_rs::DeflateConfig { window_bits: -15, ..zlib_rs::DeflateConfig::new(6) };
        let (packed, rc) = zlib_rs::compress_slice(&mut buf, data, config);
        (rc == zlib_rs::ReturnCode::Ok && packed.len() < data.len()).then(|| packed.to_vec())
    }

    fn inflate(packed: &[u8], size: usize) -> Option<Vec<u8>> {
        if size == 0 {
            return Some(Vec::new());
        }
        let mut out = vec![0u8; size];
        let (got, rc) = zlib_rs::decompress_slice(&mut out, packed, zlib_rs::InflateConfig { window_bits: -15 });
        let n = got.len();
        (rc == zlib_rs::ReturnCode::Ok && n == size).then_some(out)
    }

    pub fn write(entries: &[Entry], (time, date): (u16, u16)) -> io::Result<Vec<u8>> {
        if entries.len() >= 0xffff {
            return Err(bad("too many files for a zip"));
        }
        let (mut out, mut central) = (Vec::new(), Vec::new());
        for (name, data) in entries {
            let packed = if name.ends_with('/') { None } else { deflate(data) };
            let (method, body): (u16, &[u8]) = match &packed {
                Some(p) => (8, p),
                None => (0, data),
            };
            let offset = u32::try_from(out.len()).map_err(|_| bad("zip over 4 GB"))?;
            let crc = zlib_rs::crc32::crc32(0, data);
            let head = |sig: u32| {
                let mut h = Vec::with_capacity(46 + name.len());
                h.extend_from_slice(&sig.to_le_bytes());
                if sig == CENTRAL {
                    h.extend_from_slice(&20u16.to_le_bytes());
                }
                for v in [20u16, 0x0800, method, time, date] {
                    h.extend_from_slice(&v.to_le_bytes());
                }
                for v in [crc, body.len() as u32, data.len() as u32] {
                    h.extend_from_slice(&v.to_le_bytes());
                }
                h.extend_from_slice(&(name.len() as u16).to_le_bytes());
                h.extend_from_slice(&0u16.to_le_bytes());
                if sig == CENTRAL {
                    let attrs: u32 = if name.ends_with('/') { 0x10 } else { 0x20 };
                    for v in [0u16, 0, 0] {
                        h.extend_from_slice(&v.to_le_bytes());
                    }
                    h.extend_from_slice(&attrs.to_le_bytes());
                    h.extend_from_slice(&offset.to_le_bytes());
                }
                h.extend_from_slice(name.as_bytes());
                h
            };
            out.extend_from_slice(&head(LOCAL));
            out.extend_from_slice(body);
            central.extend_from_slice(&head(CENTRAL));
        }
        let at = u32::try_from(out.len()).map_err(|_| bad("zip over 4 GB"))?;
        out.extend_from_slice(&central);
        out.extend_from_slice(&END.to_le_bytes());
        for v in [0u16, 0, entries.len() as u16, entries.len() as u16] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out.extend_from_slice(&(central.len() as u32).to_le_bytes());
        out.extend_from_slice(&at.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        Ok(out)
    }

    fn u16_at(b: &[u8], at: usize) -> io::Result<u16> {
        b.get(at..at + 2).map(|s| u16::from_le_bytes([s[0], s[1]])).ok_or_else(|| bad("the zip is cut short"))
    }

    fn u32_at(b: &[u8], at: usize) -> io::Result<u32> {
        b.get(at..at + 4).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]])).ok_or_else(|| bad("the zip is cut short"))
    }

    pub fn read(b: &[u8]) -> io::Result<Vec<Entry>> {
        let lowest = b.len().saturating_sub(22 + 0xffff);
        let end = (lowest..=b.len().saturating_sub(22))
            .rev()
            .find(|&i| u32_at(b, i).is_ok_and(|s| s == END))
            .ok_or_else(|| bad("not a zip file"))?;
        let count = u16_at(b, end + 10)? as usize;
        let mut at = u32_at(b, end + 16)? as usize;
        let (mut out, mut total) = (Vec::with_capacity(count), 0u64);
        for _ in 0..count {
            if u32_at(b, at)? != CENTRAL {
                return Err(bad("the zip's list of files is damaged"));
            }
            let (flags, method) = (u16_at(b, at + 8)?, u16_at(b, at + 10)?);
            let crc = u32_at(b, at + 16)?;
            let (packed, size) = (u32_at(b, at + 20)? as usize, u32_at(b, at + 24)? as usize);
            let (name_len, extra, comment) = (u16_at(b, at + 28)? as usize, u16_at(b, at + 30)? as usize, u16_at(b, at + 32)? as usize);
            let local = u32_at(b, at + 42)? as usize;
            let name = b.get(at + 46..at + 46 + name_len).ok_or_else(|| bad("the zip is cut short"))?;
            let name = String::from_utf8_lossy(name).replace('\\', "/");
            at += 46 + name_len + extra + comment;
            if flags & 1 != 0 {
                return Err(bad("the zip has a password"));
            }
            if packed == 0xffff_ffff || size == 0xffff_ffff {
                return Err(bad("zip64 files are not read"));
            }
            total += size as u64;
            if total > MOST {
                return Err(bad("the zip unpacks to more than a save can be"));
            }
            if u32_at(b, local)? != LOCAL {
                return Err(bad("the zip is damaged"));
            }
            let start = local + 30 + u16_at(b, local + 26)? as usize + u16_at(b, local + 28)? as usize;
            let body = b.get(start..start + packed).ok_or_else(|| bad("the zip is cut short"))?;
            let data = match method {
                0 if packed == size => body.to_vec(),
                8 => inflate(body, size).ok_or_else(|| bad(format!("{name}: damaged in the zip")))?,
                _ => return Err(bad(format!("{name}: unsupported zip method {method}"))),
            };
            if zlib_rs::crc32::crc32(0, &data) != crc {
                return Err(bad(format!("{name}: CRC mismatch")));
            }
            out.push((name, data));
        }
        Ok(out)
    }
}

fn gather(dir: &Path, prefix: &str, out: &mut Vec<zip::Entry>) -> io::Result<()> {
    out.push((format!("{prefix}/"), Vec::new()));
    let mut entries: Vec<_> = std::fs::read_dir(dir)?.collect::<io::Result<_>>()?;
    entries.sort_by_key(std::fs::DirEntry::file_name);
    for entry in entries {
        let name = format!("{prefix}/{}", entry.file_name().to_string_lossy());
        if entry.file_type()?.is_dir() && is_settings(&entry.file_name().to_string_lossy()) {
            continue;
        }
        if entry.file_type()?.is_dir() {
            gather(&entry.path(), &name, out)?;
        } else {
            out.push((name, std::fs::read(entry.path())?));
        }
    }
    Ok(())
}

fn place(name: &str) -> io::Result<Option<PathBuf>> {
    let parts: Vec<&str> = name.split('/').filter(|p| !p.is_empty() && *p != ".").collect();
    for p in &parts {
        if *p == ".." || p.chars().any(|c| c.is_control() || r#"<>:"|?*"#.contains(c)) || p.ends_with([' ', '.']) {
            return Err(bad(format!("{name}: not a name a save has")));
        }
    }
    if parts.iter().any(|p| is_settings(p)) {
        return Ok(None);
    }
    let part = parts
        .iter()
        .take(2)
        .enumerate()
        .find_map(|(at, p)| PARTS.iter().find(|k| p.eq_ignore_ascii_case(k)).map(|k| (at, *k)));
    match part {
        Some((at, part)) => Ok(Some(std::iter::once(part).chain(parts[at + 1..].iter().copied()).collect::<PathBuf>())),
        None => Ok(inside_saves(&parts)),
    }
}

pub fn export(data: &Path, share: &Path, name: &str) -> io::Result<PathBuf> {
    if !data.join(NEEDED).is_dir() {
        return Err(io::Error::new(io::ErrorKind::NotFound, "no save yet"));
    }
    let to = share.join(format!("{name}.zip"));
    if to.exists() {
        return Err(io::Error::new(io::ErrorKind::AlreadyExists, format!("{} exists", to.display())));
    }
    let mut entries = Vec::new();
    for part in PARTS {
        let from = data.join(part);
        if from.is_dir() {
            gather(&from, part, &mut entries)?;
        }
    }
    let bytes = zip::write(&entries, dos_now())?;
    std::fs::create_dir_all(share)?;
    let part = share.join(format!("{name}.zip.part"));
    std::fs::write(&part, bytes)?;
    std::fs::rename(&part, &to).inspect_err(|_| drop(std::fs::remove_file(&part)))?;
    Ok(to)
}

pub fn exports(share: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(share) else { return Vec::new() };
    let mut found: Vec<(std::time::SystemTime, String)> = entries
        .flatten()
        .filter(|e| {
            let path = e.path();
            if path.is_dir() {
                path.join(NEEDED).is_dir()
            } else {
                path.extension().is_some_and(|x| x.eq_ignore_ascii_case("zip"))
            }
        })
        .filter_map(|e| {
            let when = e.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH);
            Some((when, e.file_name().into_string().ok()?))
        })
        .collect();
    found.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    found.into_iter().map(|(_, name)| name).collect()
}

fn copy_dir(from: &Path, to: &Path, settings: bool) -> io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            if !settings && is_settings(&entry.file_name().to_string_lossy()) {
                continue;
            }
            copy_dir(&entry.path(), &target, settings)?;
        } else {
            std::fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

fn unzip(bytes: &[u8], to: &Path) -> io::Result<()> {
    let mut placed = Vec::new();
    for (name, data) in zip::read(bytes)? {
        if let Some(at) = place(&name)? {
            let folder = name.ends_with('/');
            if !folder && at.components().count() == 1 {
                return Err(bad(format!("{name}: expected a save directory")));
            }
            placed.push((folder, at, data));
        }
    }
    if !placed.iter().any(|(_, at, _)| at.starts_with(NEEDED)) {
        return Err(io::Error::new(io::ErrorKind::NotFound, "no save in that zip (no saves folder)"));
    }
    for (folder, at, data) in placed {
        let path = to.join(at);
        if folder {
            std::fs::create_dir_all(&path)?;
        } else {
            if let Some(up) = path.parent() {
                std::fs::create_dir_all(up)?;
            }
            std::fs::write(&path, data)?;
        }
    }
    Ok(())
}

pub fn stage(data: &Path, share: &Path, name: &str) -> io::Result<()> {
    let from = share.join(name);
    let is_zip = from.is_file();
    if !is_zip && !from.join(NEEDED).is_dir() {
        return Err(io::Error::new(io::ErrorKind::NotFound, format!("{} has no save", from.display())));
    }
    std::fs::create_dir_all(data)?;
    let scratch = ScratchDir::new(data, "import-staging-")?;
    let replacement = scratch.path().join("replacement");
    if is_zip {
        unzip(&std::fs::read(&from)?, &replacement)?;
    } else {
        for part in PARTS {
            let source = from.join(part);
            if part == NEEDED || source.is_dir() {
                copy_dir(&source, &replacement.join(part), false)?;
            }
        }
    }
    let pending = data.join(PENDING);
    let previous = scratch.path().join("previous");
    let had_previous = match std::fs::rename(&pending, &previous) {
        Ok(()) => true,
        Err(error) if error.kind() == io::ErrorKind::NotFound => false,
        Err(error) => return Err(error),
    };
    if let Err(error) = std::fs::rename(&replacement, &pending) {
        if had_previous && let Err(restore_error) = std::fs::rename(&previous, &pending) {
            let preserved = scratch.keep().join("previous");
            return Err(io::Error::new(
                error.kind(),
                format!("could not stage ({error}); restore failed ({restore_error}) at {}", preserved.display()),
            ));
        }
        return Err(error);
    }
    Ok(())
}

fn keep_settings(old: &Path, new: &Path) -> io::Result<()> {
    for entry in std::fs::read_dir(old)? {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let target = new.join(entry.file_name());
        if is_settings(&entry.file_name().to_string_lossy()) {
            if !target.exists() {
                copy_dir(&entry.path(), &target, true)?;
            }
        } else {
            keep_settings(&entry.path(), &target)?;
        }
    }
    Ok(())
}

pub fn staged(data: &Path) -> bool {
    data.join(PENDING).join(NEEDED).is_dir()
}

pub fn apply(data: &Path, share: &Path, stamp: &str) -> io::Result<Option<PathBuf>> {
    let pending = data.join(PENDING);
    if !staged(data) {
        return Ok(None);
    }
    let parts: Vec<_> = PARTS
        .into_iter()
        .filter(|&part| part == NEEDED || pending.join(part).is_dir())
        .collect();
    let work = ScratchDir::new(data, "import-apply-")?;
    let prepared = work.path().join("prepared");
    let previous = work.path().join("previous");
    std::fs::create_dir(&previous)?;
    let mut originals = Vec::with_capacity(parts.len());
    for &part in &parts {
        let old = data.join(part);
        let next = prepared.join(part);
        copy_dir(&pending.join(part), &next, false)?;
        match std::fs::metadata(&old) {
            Ok(metadata) if metadata.is_dir() => {
                keep_settings(&old, &next)?;
                originals.push(part);
            }
            Ok(_) => return Err(bad(format!("{}: expected a save directory", old.display()))),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    let name = format!("backup before import {stamp}");
    let backup = if data.join(NEEDED).is_dir() {
        match export(data, share, &name) {
            Ok(to) => Some(to),
            Err(_) => Some(export(data, &data.join(BACKUPS), &name)?),
        }
    } else {
        None
    };
    let mut moves = Vec::with_capacity(2 * parts.len() + 1);
    let mut move_path = |from: PathBuf, to: PathBuf| -> io::Result<()> {
        std::fs::rename(&from, &to)?;
        moves.push((from, to));
        Ok(())
    };
    let applied = (|| {
        for part in originals {
            move_path(data.join(part), previous.join(part))?;
        }
        for part in parts {
            move_path(prepared.join(part), data.join(part))?;
        }
        move_path(pending, work.path().join("queued"))
    })();
    if let Err(error) = applied {
        let mut restore_error = None;
        for (from, to) in moves.into_iter().rev() {
            if let Err(e) = std::fs::rename(to, from) {
                let _ = restore_error.get_or_insert(e);
            }
        }
        if let Some(restore_error) = restore_error {
            let recovery = work.keep();
            return Err(io::Error::new(
                error.kind(),
                format!("import failed ({error}); restore failed ({restore_error}) at {}", recovery.display()),
            ));
        }
        return Err(error);
    }
    Ok(Some(backup.unwrap_or_else(|| data.join(PARTS[0]))))
}

/// Initializes save sharing (`VICTORY_SAVE_DATA`, `VICTORY_SAVE_SHARE`) and applies any staged import.
pub fn start(data: &Path, game: &Path) -> Option<String> {
    let share = game.join("Saves");
    // SAFETY: called once at startup before title threads spawn.
    unsafe {
        std::env::set_var("VICTORY_SAVE_DATA", data);
        std::env::set_var("VICTORY_SAVE_SHARE", &share);
    }
    match apply(data, &share, &stamp()) {
        Ok(None) => None,
        Ok(Some(backup)) => {
            tracing::info!(backup = %backup.display(), "save import applied; backup created");
            Some(format!("save imported (backup zipped to {})", backup.display()))
        }
        Err(e) => {
            tracing::warn!(error = %e, "save import could not be applied");
            Some(format!("the save import failed ({e})"))
        }
    }
}

/// Exports the active save right now into `<Saves>\save <stamp>.zip`.
pub fn export_now() -> Result<PathBuf, String> {
    let d = data().ok_or_else(|| "VICTORY_SAVE_DATA not set".to_owned())?;
    let s = share().ok_or_else(|| "VICTORY_SAVE_SHARE not set".to_owned())?;
    let name = format!("save {}", stamp());
    export(&d, &s, &name).map_err(|e| e.to_string())
}

/// Stages the newest save archive/folder found in `Saves` (excluding automatic backups) for next start.
pub fn stage_latest_import() -> Result<String, String> {
    let d = data().ok_or_else(|| "VICTORY_SAVE_DATA not set".to_owned())?;
    let s = share().ok_or_else(|| "VICTORY_SAVE_SHARE not set".to_owned())?;
    let pick = exports(&s)
        .into_iter()
        .find(|n| !n.starts_with("backup before import "))
        .ok_or_else(|| format!("no save zip or save folder in {}", s.display()))?;
    stage(&d, &s, &pick).map_err(|e| e.to_string())?;
    Ok(pick)
}
