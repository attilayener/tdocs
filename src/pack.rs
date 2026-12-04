#![cfg_attr(not(feature = "net"), allow(dead_code))]
//! Doc packs: zips of man-style text downloaded on demand into the data dir.
//!
//! A pack lives in `<data>/packs/<id>/` and counts as installed only when its `.version` marker
//! matches the registry. Install = download to `<id>.zip.part` (resumable), verify sha256, unzip
//! into `<id>.tmp`, rename; a failure at any step leaves the pack "not installed".

use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// Default registry; override with `TDOCS_REGISTRY` (a URL or a local file path).
pub const DEFAULT_REGISTRY: &str = "https://github.com/tung1883/tdocs/releases/latest/download/registry.json";
const STALE_PART: Duration = Duration::from_secs(7 * 24 * 60 * 60);

#[derive(Deserialize, Clone)]
pub struct PackInfo {
    pub version: u32,
    pub url: String,
    pub sha256: String,
    pub size: u64,
    #[serde(default)]
    pub topics: Vec<String>,
    #[serde(default)]
    pub desc: String,
    #[serde(default)]
    pub group: Option<String>,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub upstream_version: Option<String>,
    #[serde(default)]
    pub fetched: Option<String>,
    #[serde(default)]
    pub license: Option<String>,
    #[serde(default)]
    pub license_url: Option<String>,
}

#[derive(Deserialize, Clone)]
pub struct GroupInfo {
    /// part of the registry format; not shown anywhere yet
    #[allow(dead_code)]
    #[serde(default)]
    pub desc: String,
    pub packs: Vec<String>,
}

#[derive(Deserialize)]
pub struct Registry {
    pub packs: BTreeMap<String, PackInfo>,
    #[serde(default)]
    pub groups: BTreeMap<String, GroupInfo>,
}

/// `TDOCS_<name>`, else `PMAN_<name>`: what the tool read before it was renamed. Hosts that embed it
/// may still set the old names.
pub fn env_var(name: &str) -> Option<String> {
    ["TDOCS_", "PMAN_"].iter().find_map(|prefix| std::env::var(format!("{prefix}{name}")).ok())
}

/// `tdocs` in `base`, unless only the folder from before the rename is there: installed packs stay put.
fn data_dir_in(base: &std::path::Path) -> PathBuf {
    let new = base.join("tdocs");
    let old = base.join("pman");
    if !new.exists() && old.exists() {
        old
    } else {
        new
    }
}

pub fn data_dir() -> PathBuf {
    if let Some(p) = env_var("HOME") {
        return PathBuf::from(p);
    }
    data_dir_in(&dirs::data_dir().unwrap_or_else(|| PathBuf::from(".")))
}

pub fn packs_dir() -> PathBuf {
    data_dir().join("packs")
}

pub fn pack_dir(id: &str) -> PathBuf {
    packs_dir().join(id)
}

pub fn installed_version(id: &str) -> Option<u32> {
    fs::read_to_string(pack_dir(id).join(".version")).ok()?.trim().parse().ok()
}

/// Installed packs, `(id, version)`.
pub fn installed() -> Vec<(String, u32)> {
    let mut out = Vec::new();
    if let Ok(rd) = fs::read_dir(packs_dir()) {
        for e in rd.flatten() {
            let id = e.file_name().to_string_lossy().to_string();
            if let Some(v) = installed_version(&id) {
                out.push((id, v));
            }
        }
    }
    out.sort();
    out
}

/// A local pack (made by `tdocs add`) records where it came from in `.source`.
pub fn local_source(id: &str) -> Option<PathBuf> {
    let s = fs::read_to_string(pack_dir(id).join(".source")).ok()?;
    Some(PathBuf::from(s.trim()))
}

fn newest_mtime(path: &Path) -> Option<SystemTime> {
    let meta = fs::metadata(path).ok()?;
    if meta.is_file() {
        return meta.modified().ok();
    }
    let mut best = meta.modified().ok();
    for e in fs::read_dir(path).ok()?.flatten() {
        if let Some(t) = newest_mtime(&e.path()) {
            best = Some(best.map_or(t, |b| b.max(t)));
        }
    }
    best
}

/// Whether `src` has changed since `id` was last imported from it: `tdocs pack update` reconverts a
/// local pack's markdown on every run otherwise, which is pure waste (and slow for large sources)
/// when nothing changed. Unable to tell either mtime -> stale, so the caller re-imports to be safe.
pub fn local_source_stale(id: &str, src: &Path) -> bool {
    let imported = fs::metadata(pack_dir(id).join("bundle.json")).and_then(|m| m.modified());
    match (imported, newest_mtime(src)) {
        (Ok(imported), Some(changed)) => changed > imported,
        _ => true,
    }
}

/// Imports a .md/.html/.pdf file or folder of them as the local pack `name`, replacing an
/// earlier import.
pub fn add_local(name: &str, src: &Path) -> Result<usize, String> {
    add_local_as(name, src, None)
}

/// Like `add_local`, but records `source_override` (e.g. the original URL) in `.source` instead
/// of canonicalizing `src` -- used when `src` is a downloaded temp file standing in for `src`'s
/// real, non-filesystem origin.
pub(crate) fn add_local_as(name: &str, src: &Path, source_override: Option<&str>) -> Result<usize, String> {
    let root = packs_dir();
    let tmp = root.join(format!("{name}.tmp"));
    let _ = fs::remove_dir_all(&tmp);
    let is_zip = src.is_file() && src.extension().map_or(false, |e| e.eq_ignore_ascii_case("zip"));
    let count = if is_zip {
        // a ready-made pack zip (man/ inside), e.g. built by tools/import_w3s.py: installed as it is
        fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
        if let Err(e) = unzip(src, &tmp) {
            let _ = fs::remove_dir_all(&tmp);
            return Err(e);
        }
        let count = count_pages(&tmp.join("man"));
        if count == 0 {
            let _ = fs::remove_dir_all(&tmp);
            return Err(format!("no pages (man/**/*.txt) in {}", src.display()));
        }
        count
    } else {
        let notes = match crate::import::convert_source(src, name) {
            Ok(notes) => notes,
            Err(e) => return Err(e),
        };
        let man = tmp.join("man");
        fs::create_dir_all(&man).map_err(|e| e.to_string())?;
        for n in &notes {
            let path = if n.slug.is_empty() { man.join(format!("{name}.txt")) } else { man.join(name).join(format!("{}.txt", n.slug)) };
            if let Some(d) = path.parent() {
                fs::create_dir_all(d).map_err(|e| e.to_string())?;
            }
            fs::write(&path, &n.text).map_err(|e| e.to_string())?;
            for (from, stored) in &n.pictures {
                fs::create_dir_all(tmp.join("images")).map_err(|e| e.to_string())?;
                fs::copy(from, tmp.join(stored)).map_err(|e| e.to_string())?;
            }
        }
        notes.len()
    };
    crate::index::build_bundle_and_remove_sources(&tmp).map_err(|e| e.to_string())?;
    let abs = source_override.map(str::to_string).unwrap_or_else(|| {
        let abs = fs::canonicalize(src).unwrap_or_else(|_| src.to_path_buf());
        let abs = abs.to_string_lossy().to_string();
        abs.strip_prefix("\\\\?\\").unwrap_or(&abs).to_string()
    });
    fs::write(tmp.join(".source"), abs).map_err(|e| e.to_string())?;
    fs::write(tmp.join(".version"), "0").map_err(|e| e.to_string())?;
    let dest = pack_dir(name);
    let _ = fs::remove_dir_all(&dest);
    fs::rename(&tmp, &dest).map_err(|e| e.to_string())?;
    Ok(count)
}

fn count_pages(dir: &Path) -> usize {
    let Ok(rd) = fs::read_dir(dir) else { return 0 };
    rd.flatten()
        .map(|e| {
            let p = e.path();
            if p.is_dir() {
                count_pages(&p)
            } else if p.extension().map_or(false, |x| x == "txt") {
                1
            } else {
                0
            }
        })
        .sum()
}

pub fn remove(id: &str) -> io::Result<()> {
    let d = pack_dir(id);
    if d.exists() {
        fs::remove_dir_all(d)?;
    }
    Ok(())
}

pub(crate) fn is_url(s: &str) -> bool {
    s.starts_with("http://") || s.starts_with("https://")
}

pub fn registry_source() -> String {
    env_var("REGISTRY").unwrap_or_else(|| DEFAULT_REGISTRY.to_string())
}

fn registry_text() -> Result<String, String> {
    let src = registry_source();
    if is_url(&src) {
        http_text(&src)
    } else {
        fs::read_to_string(&src).map_err(|e| format!("cannot read registry {src}: {e}"))
    }
}

pub fn fetch_registry() -> Result<Registry, String> {
    serde_json::from_str(&registry_text()?).map_err(|e| format!("bad registry: {e}"))
}

/// The registry, reused for a day: a lookup that misses locally asks it whether a pack has the name, and
/// that should not cost a network round trip every time.
pub fn fetch_registry_cached() -> Result<Registry, String> {
    let cache = data_dir().join("registry.cache.json");
    let fresh = fs::metadata(&cache)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .map_or(false, |age| age < Duration::from_secs(24 * 3600));
    if fresh {
        if let Some(reg) = fs::read_to_string(&cache).ok().and_then(|t| serde_json::from_str(&t).ok()) {
            return Ok(reg);
        }
    }
    let text = registry_text()?;
    let reg = serde_json::from_str(&text).map_err(|e| format!("bad registry: {e}"))?;
    let _ = fs::write(&cache, text);
    Ok(reg)
}

/// A pack's download URL; relative URLs and plain paths resolve against the registry location.
fn resolve(info: &PackInfo) -> String {
    if is_url(&info.url) || Path::new(&info.url).is_absolute() {
        return info.url.clone();
    }
    let src = registry_source();
    match src.rfind(|c| c == '/' || c == '\\') {
        Some(i) => format!("{}{}", &src[..=i], info.url),
        None => info.url.clone(),
    }
}

/// Removes interrupted installs: leftover unzip folders and download files older than a week.
pub fn clean_stale() {
    let Ok(rd) = fs::read_dir(packs_dir()) else { return };
    for e in rd.flatten() {
        let n = e.file_name().to_string_lossy().to_string();
        if n.ends_with(".tmp") {
            let _ = fs::remove_dir_all(e.path());
        } else if n.ends_with(".zip.part") {
            let old = e
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| SystemTime::now().duration_since(t).ok())
                .map_or(false, |a| a > STALE_PART);
            if old {
                let _ = fs::remove_file(e.path());
            }
        }
    }
}

/// Installs a pack: downloaded here, or (builds without network) by the host app.
pub fn install(id: &str, info: &PackInfo, quiet: bool) -> Result<(), String> {
    #[cfg(feature = "net")]
    {
        install_net(id, info, quiet)
    }
    #[cfg(not(feature = "net"))]
    {
        let _ = (info, quiet);
        crate::host::request(&format!("install {id}"))
    }
}

fn install_net(id: &str, info: &PackInfo, quiet: bool) -> Result<(), String> {
    let root = packs_dir();
    fs::create_dir_all(&root).map_err(|e| format!("cannot create {}: {e}", root.display()))?;
    clean_stale();
    let part = root.join(format!("{id}.zip.part"));
    let tmp = root.join(format!("{id}.tmp"));
    let url = resolve(info);

    let have = fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
    let have = if have > info.size {
        let _ = fs::remove_file(&part);
        0
    } else {
        have
    };
    if have < info.size {
        download(&url, &part, have, info.size, quiet)?;
    }

    let sum = sha256_file(&part).map_err(|e| e.to_string())?;
    if fs::metadata(&part).map(|m| m.len()).unwrap_or(0) != info.size || !sum.eq_ignore_ascii_case(&info.sha256) {
        let _ = fs::remove_file(&part); // resuming a corrupt file would fail the same way
        return Err("download was corrupted, try again".into());
    }

    let _ = fs::remove_dir_all(&tmp);
    if let Err(e) = unzip(&part, &tmp) {
        let _ = fs::remove_dir_all(&tmp);
        return Err(e);
    }
    if let Err(e) = crate::index::build_bundle_and_remove_sources(&tmp) {
        let _ = fs::remove_dir_all(&tmp);
        return Err(format!("cannot index pack: {e}"));
    }
    fs::write(tmp.join(".version"), info.version.to_string()).map_err(|e| e.to_string())?;
    let dest = pack_dir(id);
    let _ = fs::remove_dir_all(&dest);
    fs::rename(&tmp, &dest).map_err(|e| format!("cannot install into {}: {e}", dest.display()))?;
    let _ = fs::remove_file(&part);
    Ok(())
}

#[cfg(feature = "net")]
fn http_text(url: &str) -> Result<String, String> {
    ureq::get(url)
        .timeout(Duration::from_secs(15))
        .call()
        .map_err(|e| format!("cannot reach the pack registry ({e})"))?
        .into_string()
        .map_err(|e| e.to_string())
}

/// Opens `url` (resuming at byte `have`); returns the body and whether the server resumed.
#[cfg(feature = "net")]
fn http_open(url: &str, have: u64) -> Result<(Box<dyn Read>, bool), String> {
    let mut req = ureq::get(url).timeout(Duration::from_secs(600));
    if have > 0 {
        req = req.set("Range", &format!("bytes={have}-"));
    }
    let resp = req.call().map_err(|e| match e {
        ureq::Error::Status(404, _) => "download not available yet (HTTP 404)".to_string(),
        ureq::Error::Status(c, _) => format!("server error (HTTP {c})"),
        _ => "no connection, nothing was installed".to_string(),
    })?;
    let resumed = resp.status() == 206;
    Ok((Box::new(resp.into_reader()), resumed))
}

#[cfg(not(feature = "net"))]
fn http_text(_url: &str) -> Result<String, String> {
    Err("this build has no network support; the host app downloads packs".into())
}

#[cfg(not(feature = "net"))]
fn http_open(_url: &str, _have: u64) -> Result<(Box<dyn Read>, bool), String> {
    Err("this build has no network support; the host app downloads packs".into())
}

/// Fetches `url` in full, returning its `Content-Type` (empty if absent) and body. One-shot:
/// unlike `http_open`, no resume/Range support, since `tdocs add <url>` fetches a single page.
#[cfg(feature = "net")]
fn http_fetch(url: &str) -> Result<(String, Vec<u8>), String> {
    let resp = ureq::get(url).timeout(Duration::from_secs(60)).call().map_err(|e| match e {
        ureq::Error::Status(404, _) => "not found (HTTP 404)".to_string(),
        ureq::Error::Status(c, _) => format!("server error (HTTP {c})"),
        _ => format!("cannot reach {url} ({e})"),
    })?;
    let content_type = resp.header("Content-Type").unwrap_or("").to_string();
    let mut body = Vec::new();
    resp.into_reader().read_to_end(&mut body).map_err(|e| e.to_string())?;
    Ok((content_type, body))
}

#[cfg(not(feature = "net"))]
fn http_fetch(_url: &str) -> Result<(String, Vec<u8>), String> {
    Err("this build has no network support; the host app downloads packs".into())
}

/// Picks `html`/`htm`/`pdf` from the URL's own path suffix first (cheap, deterministic), else
/// sniffs the `Content-Type` header; defaults to `html` (most extensionless URLs serve pages).
fn guess_ext(url: &str, content_type: &str) -> &'static str {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    if let Some(dot) = path.rfind('.') {
        match path[dot + 1..].to_ascii_lowercase().as_str() {
            "htm" => return "htm",
            "html" => return "html",
            "pdf" => return "pdf",
            _ => {}
        }
    }
    if content_type.to_ascii_lowercase().contains("pdf") {
        "pdf"
    } else {
        "html"
    }
}

/// Fetches `url` to a temp file under `packs_dir()`, named with the guessed extension so the
/// usual extension-based dispatch (`import::find_files`/`convert_source`) picks it up unmodified.
/// The returned guard removes the file when dropped, on success or error alike.
pub(crate) struct TempDownload(PathBuf);

impl Drop for TempDownload {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

impl std::ops::Deref for TempDownload {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.0
    }
}

pub(crate) fn fetch_to_temp(url: &str) -> Result<TempDownload, String> {
    let (content_type, body) = http_fetch(url)?;
    let ext = guess_ext(url, &content_type);
    let path = packs_dir().join(format!("add-download-{}.{ext}", std::process::id()));
    fs::create_dir_all(packs_dir()).map_err(|e| e.to_string())?;
    fs::write(&path, &body).map_err(|e| e.to_string())?;
    Ok(TempDownload(path))
}

fn download(url: &str, part: &Path, have: u64, total: u64, quiet: bool) -> Result<(), String> {
    let mut out_file;
    let mut reader: Box<dyn Read>;
    let mut done: u64;
    if is_url(url) {
        let (resp, resumed) = http_open(url, have)?;
        done = if resumed { have } else { 0 }; // a plain 200 ignored Range: restart from zero
        out_file = fs::OpenOptions::new()
            .create(true)
            .write(true)
            .append(resumed)
            .truncate(!resumed)
            .open(part)
            .map_err(|e| e.to_string())?;
        reader = resp;
    } else {
        let path = url.strip_prefix("file://").unwrap_or(url);
        reader = Box::new(File::open(path).map_err(|e| format!("cannot read {path}: {e}"))?);
        out_file = File::create(part).map_err(|e| e.to_string())?;
        done = 0;
    }
    let mut buf = [0u8; 32 * 1024];
    let mut last = 0u64;
    loop {
        let n = reader.read(&mut buf).map_err(|_| "connection lost; run the command again to resume".to_string())?;
        if n == 0 {
            break;
        }
        out_file.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        done += n as u64;
        if !quiet && done - last >= 64 * 1024 {
            last = done;
            progress(done, total);
        }
    }
    if !quiet {
        progress(done, total);
        eprintln!();
    }
    Ok(())
}

fn progress(done: u64, total: u64) {
    let pct = if total > 0 { done * 100 / total } else { 0 };
    eprint!("\r  downloading {:.1} / {:.1} MB  {pct}%   ", done as f64 / 1048576.0, total as f64 / 1048576.0);
}

fn unzip(zip: &Path, dest: &Path) -> Result<(), String> {
    let mut archive = zip::ZipArchive::new(File::open(zip).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    for i in 0..archive.len() {
        let mut f = archive.by_index(i).map_err(|e| e.to_string())?;
        let Some(rel) = f.enclosed_name() else { return Err(format!("bad entry {}", f.name())) };
        let out = dest.join(rel);
        if f.is_dir() {
            fs::create_dir_all(&out).map_err(|e| e.to_string())?;
            continue;
        }
        if let Some(parent) = out.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let mut o = File::create(&out).map_err(|e| e.to_string())?;
        io::copy(&mut f, &mut o).map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub fn sha256_file(path: &Path) -> io::Result<String> {
    let mut f = File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

#[cfg(test)]
mod rename_tests {
    use super::*;

    #[test]
    fn packs_installed_under_the_old_name_are_still_found() {
        let base = std::env::temp_dir().join(format!("tdocs-rename-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        assert_eq!(data_dir_in(&base), base.join("tdocs"), "a fresh install");
        std::fs::create_dir_all(base.join("pman")).unwrap();
        assert_eq!(data_dir_in(&base), base.join("pman"), "only old data");
        std::fs::create_dir_all(base.join("tdocs")).unwrap();
        assert_eq!(data_dir_in(&base), base.join("tdocs"), "both");
        std::fs::remove_dir_all(&base).unwrap();
    }
}
