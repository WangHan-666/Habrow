//! Loads the filter engine on a worker thread: nothing here touches the UI thread.

use std::{
    fs, io,
    io::Read,
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use browser_core::{
    adblock::{Blocker, FilterList, engine, looks_like_filter_list, tracker_engine},
    logging::{Event, Level},
    rules::{self, CUSTOM, EASYPRIVACY, LISTS, ListStatus, State},
};
use windows::{
    Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, Urlmon::URLDownloadToFileW},
    core::HSTRING,
};

use crate::ui::adblock::log_filters;

/// Where each list in `rules::LISTS` is downloaded from. The custom list is the user's own.
const URLS: [Option<&str>; LISTS.len()] = [
    Some("https://easylist.to/easylist/easylist.txt"),
    Some("https://easylist.to/easylist/easyprivacy.txt"),
    None,
];
const MAX_AGE: Duration = Duration::from_secs(4 * 24 * 60 * 60);
/// Largest downloaded list that is read whole. A larger one is cut, which the parser tolerates.
const MAX_LIST: u64 = 16 << 20;
/// Largest custom rules file.
const MAX_CUSTOM: u64 = 2 << 20;
/// Largest cached engine. The real one is some tens of megabytes.
const MAX_CACHE: u64 = 256 << 20;
/// Largest `lists.txt`, `engine.stamp` or `status.txt`.
const MAX_SMALL: u64 = 64 << 10;

/// One load at a time in this process: two would write the same temporary files.
static LOADING: Mutex<()> = Mutex::new(());

/// Calls `ready` with the engine for the lists as they are on disk. That is the cached engine
/// if it is known to have been built from exactly these lists, and otherwise a rebuilt one;
/// then once more if old lists were downloaded in the meantime.
pub fn load(dir: PathBuf, ready: impl Fn(Blocker)) {
    update(dir, &ready, true);
}

/// Runs [`load`] again on a worker thread, for a list switched on or off or for edited custom
/// rules. `ready` is called only if the engine really changed.
pub fn reload(dir: PathBuf, ready: impl Fn(Blocker) + Send + 'static) {
    std::thread::spawn(move || update(dir, &ready, false));
}

fn update(dir: PathBuf, ready: &dyn Fn(Blocker), first: bool) {
    // Needed by URLDownloadToFileW. A failure surfaces as a failed download.
    // SAFETY: starts COM for this thread only; no parent window is allowed here.
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let _turn = LOADING.lock().unwrap_or_else(PoisonError::into_inner);
    if fs::create_dir_all(&dir).is_err() {
        log_filters(Level::Warn, Event::FiltersMissing);
        return;
    }
    let names: Vec<&str> = LISTS.iter().map(|l| l.name).collect();
    let enabled = rules::parse_enabled(&text(&dir.join("lists.txt"), MAX_SMALL), &names);
    let texts = read_lists(&dir);
    let mut cached = read_cache(&dir.join("engine.bin"));
    // The cached engine is trusted only if it was built from the lists as they are now.
    let fresh = cached.is_some()
        && text(&dir.join("engine.stamp"), MAX_SMALL).trim_end() == rules::stamp(&enabled, &texts);
    let stale: Vec<usize> = (0..LISTS.len())
        .filter(|&i| URLS[i].is_some() && enabled[i] && !is_fresh(&dir.join(file(i))))
        .collect();

    if fresh {
        if let Some(blocker) = cached.take().filter(|_| first) {
            ready(blocker);
        }
        if stale.is_empty() {
            let custom = rules::parse(&texts[CUSTOM]);
            write_status(&dir, &texts, &[None; LISTS.len()], &custom);
            return;
        }
    }

    // A failed download keeps the previous file.
    let mut downloaded = [None; LISTS.len()];
    let mut ok = 0;
    for &i in &stale {
        let saved = URLS[i].is_some_and(|url| download(url, &dir.join(file(i))).is_ok());
        downloaded[i] = Some(saved);
        ok += usize::from(saved);
    }
    if !stale.is_empty() {
        let level = if ok == stale.len() { Level::Info } else { Level::Warn };
        log_filters(level, Event::FiltersUpdated { ok, total: stale.len() });
    }
    if fresh && ok == 0 {
        // Nothing arrived, so the cached engine still matches the lists and stays in use.
        let custom = rules::parse(&texts[CUSTOM]);
        write_status(&dir, &texts, &downloaded, &custom);
        return;
    }

    let texts = read_lists(&dir);
    let custom = rules::parse(&texts[CUSTOM]);
    if texts.iter().all(String::is_empty) {
        log_filters(Level::Warn, Event::FiltersMissing);
    }
    let blocker = build(&texts, &enabled, &custom);
    if texts.iter().any(|t| !t.is_empty()) {
        // The engine first and then the note of what it was built from. A crash in between
        // leaves a note that does not match, which means a rebuild, never an engine that is
        // trusted although the lists have moved on.
        let _ = replace(&dir.join("engine.bin"), &blocker.serialize());
        let _ = replace(&dir.join("engine.stamp"), rules::stamp(&enabled, &texts).as_bytes());
    }
    log_filters(Level::Info, Event::FiltersBuilt);
    write_status(&dir, &texts, &downloaded, &custom);
    ready(blocker);
}

fn file(index: usize) -> String {
    format!("{}.txt", LISTS[index].name)
}

/// The engine for the lists that are on. The privacy list is in it and, on its own, in the
/// tracker engine that tells trackers from ads.
fn build(texts: &[String], enabled: &[bool], custom: &rules::Parsed) -> Blocker {
    let custom_text = custom.rules.join("\n");
    let mut lists: Vec<FilterList> = Vec::new();
    for (i, (on, text)) in enabled.iter().zip(texts).enumerate() {
        if *on && i != CUSTOM {
            lists.push(FilterList::Standard(text));
        }
    }
    if enabled[CUSTOM] {
        lists.push(FilterList::Standard(&custom_text));
    }
    let trackers = enabled[EASYPRIVACY].then(|| tracker_engine(&texts[EASYPRIVACY]));
    Blocker::with_engines(engine(&lists), trackers)
}

/// The lists as they are on disk, in the order of `rules::LISTS`. A missing list is empty.
fn read_lists(dir: &Path) -> Vec<String> {
    (0..LISTS.len())
        .map(|i| text(&dir.join(file(i)), if i == CUSTOM { MAX_CUSTOM } else { MAX_LIST }))
        .collect()
}

/// A file's text, cut to `max` bytes and empty if it cannot be read. Lossy, because one odd
/// byte must not cost a whole list.
fn text(path: &Path, max: u64) -> String {
    let read = fs::File::open(path).and_then(|file| {
        let mut bytes = Vec::new();
        file.take(max).read_to_end(&mut bytes)?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    });
    read.unwrap_or_default()
}

fn read_cache(path: &Path) -> Option<Blocker> {
    let file = fs::File::open(path).ok()?;
    file.metadata().ok().filter(|m| m.len() <= MAX_CACHE)?;
    let mut bytes = Vec::new();
    file.take(MAX_CACHE).read_to_end(&mut bytes).ok()?;
    Blocker::deserialize(&bytes)
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// When a file was last written, as seconds since 1970.
fn modified(path: &Path) -> Option<u64> {
    let time = fs::metadata(path).and_then(|m| m.modified()).ok()?;
    Some(time.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()))
}

/// `status.txt`: one line per list with how its last update went and when, for the dashboard.
fn write_status(dir: &Path, texts: &[String], downloaded: &[Option<bool>], custom: &rules::Parsed) {
    let now = now();
    let lists: Vec<ListStatus> = (0..LISTS.len())
        .map(|i| {
            let (state, time) = match downloaded[i] {
                Some(true) => (State::Ok, now),
                Some(false) if !texts[i].is_empty() => (State::Failed, now),
                _ if texts[i].is_empty() => (State::Missing, now),
                _ => (State::Unchanged, modified(&dir.join(file(i))).unwrap_or(now)),
            };
            let mine = i == CUSTOM;
            ListStatus {
                name: LISTS[i].name.to_owned(),
                state,
                time,
                rejected: if mine { custom.rejected } else { 0 },
                rules: if mine { custom.rules.len() } else { 0 },
            }
        })
        .collect();
    let _ = replace(&dir.join("status.txt"), rules::serialize_status(&lists).as_bytes());
}

fn is_fresh(path: &Path) -> bool {
    let age = fs::metadata(path).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
    age.is_some_and(|age| age < MAX_AGE)
}

/// Unique to this process: a private window may be refreshing the same file.
fn part_of(path: &Path) -> PathBuf {
    path.with_extension(format!("part{}", std::process::id()))
}

fn download(url: &str, path: &Path) -> io::Result<()> {
    let part = part_of(path);
    let saved = || {
        // SAFETY: a fixed address and a path of this process's own, both null-terminated;
        // the call has no other preconditions.
        unsafe {
            URLDownloadToFileW(None, &HSTRING::from(url), &HSTRING::from(part.as_os_str()), 0, None)?;
        }
        if !looks_like_filter_list(&text(&part, MAX_LIST)) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        fs::rename(&part, path)
    };
    let result = saved();
    // A rejected download must not leave its file behind for the next start.
    if result.is_err() {
        let _ = fs::remove_file(&part);
    }
    result
}

fn replace(path: &Path, data: &[u8]) -> io::Result<()> {
    let part = part_of(path);
    fs::write(&part, data)?;
    fs::rename(part, path)
}
