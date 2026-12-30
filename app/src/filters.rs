//! Loads the filter engine on a worker thread: nothing here touches the UI thread.

use std::{
    fs, io,
    path::{Path, PathBuf},
    time::Duration,
};

use browser_core::adblock::{Blocker, FilterList, looks_like_filter_list};
use windows::{
    Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, Urlmon::URLDownloadToFileW},
    core::HSTRING,
};

struct List {
    file: &'static str,
    url: &'static str,
    /// Published by uBlock Origin, and so trusted with its stronger scriptlets.
    ublock: bool,
    max_age: Duration,
}

const fn list(file: &'static str, url: &'static str, ublock: bool, hours: u64) -> List {
    List { file, url, ublock, max_age: Duration::from_secs(hours * 60 * 60) }
}

// leancraft-debt: lists are refreshed only at startup; revisit when a window left
// open for days lets through ads that a restart removes.
const LISTS: [List; 5] = [
    list("easylist.txt", "https://easylist.to/easylist/easylist.txt", false, 96),
    list("easyprivacy.txt", "https://easylist.to/easylist/easyprivacy.txt", false, 96),
    list("ublock.txt", "https://ublockorigin.github.io/uAssetsCDN/filters/filters.min.txt", true, 24),
    // Where changes on sites such as YouTube are answered first.
    list(
        "ublock-quick-fixes.txt",
        "https://ublockorigin.github.io/uAssetsCDN/filters/quick-fixes.min.txt",
        true,
        12,
    ),
    list("ublock-unbreak.txt", "https://ublockorigin.github.io/uAssetsCDN/filters/unbreak.min.txt", true, 96),
];

/// Calls `ready` with the cached engine first, then again if the lists were refreshed.
pub fn load(dir: PathBuf, ready: impl Fn(Blocker)) {
    // Needed by URLDownloadToFileW. A failure surfaces as a failed download.
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    if fs::create_dir_all(&dir).is_err() {
        return;
    }
    let engine = dir.join("engine.bin");
    let cached = fs::read(&engine).ok().and_then(|data| Blocker::deserialize(&data));
    let has_engine = cached.is_some();
    if let Some(blocker) = cached {
        ready(blocker);
    }

    let stale: Vec<_> = LISTS.iter().filter(|l| !is_fresh(&dir.join(l.file), l.max_age)).collect();
    if has_engine && stale.is_empty() {
        return;
    }
    // A failed download keeps the previous file.
    let updated = stale.iter().filter(|l| download(l.url, &dir.join(l.file)).is_ok()).count();
    if has_engine && updated == 0 {
        return;
    }
    let texts: Vec<(bool, String)> =
        LISTS.iter().filter_map(|l| Some((l.ublock, fs::read_to_string(dir.join(l.file)).ok()?))).collect();
    if texts.is_empty() {
        return;
    }
    let lists: Vec<_> = texts
        .iter()
        .map(|(ublock, text)| if *ublock { FilterList::Ublock(text) } else { FilterList::Standard(text) })
        .collect();
    let blocker = Blocker::new(&lists);
    // Never cache a partial engine: it would look complete on the next start.
    if texts.len() == LISTS.len() {
        let _ = replace(&engine, &blocker.serialize());
    }
    ready(blocker);
}

fn is_fresh(path: &Path, max_age: Duration) -> bool {
    let age = fs::metadata(path).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
    age.is_some_and(|age| age < max_age)
}

/// Unique to this process: a private window may be refreshing the same file.
fn part_of(path: &Path) -> PathBuf {
    path.with_extension(format!("part{}", std::process::id()))
}

fn download(url: &str, path: &Path) -> io::Result<()> {
    let part = part_of(path);
    unsafe {
        URLDownloadToFileW(None, &HSTRING::from(url), &HSTRING::from(part.as_os_str()), 0, None)?;
    }
    if !looks_like_filter_list(&fs::read_to_string(&part)?) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    fs::rename(part, path)
}

fn replace(path: &Path, data: &[u8]) -> io::Result<()> {
    let part = part_of(path);
    fs::write(&part, data)?;
    fs::rename(part, path)
}
