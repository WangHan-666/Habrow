//! Keeps each window's tabs on disk, so that they come back after the browser
//! is closed or crashes. Private windows are never written.
//!
//! Every window has a list of its own and holds a lock beside it for as long as
//! it runs. A list whose lock is free was left behind, and is opened again by
//! the next window that starts while no other one is running.

use std::{
    fs::{self, File, OpenOptions},
    io::ErrorKind,
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use browser_core::session::{self, Saved};

use super::store;

pub struct Session {
    list: PathBuf,
    lock: File,
    written: String,
}

/// Fails while the window that made the lock is running.
fn claim(lock: &Path) -> std::io::Result<File> {
    OpenOptions::new().write(true).create(true).truncate(false).share_mode(0).open(lock)
}

fn files(dir: &Path, extension: &str) -> Vec<PathBuf> {
    let entries = fs::read_dir(dir).into_iter().flatten().flatten();
    entries.map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == extension)).collect()
}

/// Whether a window other than the one holding `own` is running. Also removes
/// the locks that closed windows left.
fn others_open(dir: &Path, own: &Path) -> bool {
    let mut open = false;
    for lock in files(dir, "lock").iter().filter(|p| p.as_path() != own) {
        match claim(lock) {
            Ok(free) => {
                drop(free);
                let _ = fs::remove_file(lock);
            }
            Err(error) => open |= error.kind() != ErrorKind::NotFound,
        }
    }
    open
}

impl Session {
    /// Registers this window and returns the tabs it should open again.
    pub fn start(data_dir: &Path, restore: bool) -> (Option<Self>, Vec<Saved>) {
        let dir = data_dir.join("sessions");
        // Held throughout, so that two windows starting together cannot both
        // take the same tabs.
        store::locked(|| {
            fs::create_dir_all(&dir).ok()?;
            let time = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
            let list = dir.join(format!("{}-{time}.txt", std::process::id()));
            let own = list.with_extension("lock");
            let mut session = Self { lock: claim(&own).ok()?, list, written: String::new() };
            if others_open(&dir, &own) {
                return Some((session, Vec::new()));
            }
            let left = files(&dir, "txt");
            let tabs = if restore {
                let read = |path: &PathBuf| fs::read_to_string(path).ok();
                session::merge(left.iter().filter_map(read).map(|text| session::parse(&text)))
            } else {
                Vec::new()
            };
            // The old lists go only once their tabs are safely in the new one.
            if tabs.is_empty() || session.write(session::serialize(&tabs)) {
                for path in left {
                    let _ = fs::remove_file(path);
                }
            }
            Some((session, tabs))
        })
        .flatten()
        .map_or((None, Vec::new()), |(session, tabs)| (Some(session), tabs))
    }

    /// Writes only what has changed. A failed write is tried again next time.
    pub fn write(&mut self, text: String) -> bool {
        if text != self.written {
            if store::write(&self.list, &text).is_err() {
                return false;
            }
            self.written = text;
        }
        true
    }

    /// Called when the window closes. Its tabs are kept for next time only if it
    /// was the last window; one closed while others stay open was not wanted.
    pub fn end(self) {
        let Self { list, lock, .. } = self;
        let own = list.with_extension("lock");
        store::locked(|| {
            if let Some(dir) = list.parent()
                && others_open(dir, &own)
            {
                let _ = fs::remove_file(&list);
            }
            drop(lock);
            let _ = fs::remove_file(&own);
        });
    }
}
