//! Writes `log.txt` in the data directory, one line per event. A private window writes
//! nothing: a log of when pages opened would be a record of the private session.
//!
//! The log is for finding out what went wrong after the fact, so failing to write it is
//! reported on the error stream and nowhere else: never a dialog.

use std::{
    path::PathBuf,
    sync::OnceLock,
    time::{SystemTime, UNIX_EPOCH},
};

use browser_core::logging::{self, Event, Level};

use super::store;

/// Largest the file gets before its oldest lines are dropped.
const MAX_BYTES: usize = 256 * 1024;

/// Set once by `start`. Process-wide, not per thread: the filter loader logs from its own.
static DATA_DIR: OnceLock<Option<PathBuf>> = OnceLock::new();

/// Called once at start. `None` for a private window, which keeps no log.
pub fn start(data_dir: Option<PathBuf>) {
    let _ = DATA_DIR.set(data_dir);
}

pub fn write(level: Level, event: Event) {
    let Some(dir) = DATA_DIR.get().cloned().flatten() else { return };
    let time = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    // The update takes the data lock: do not call this from inside another `store::update`.
    let saved = store::update(&dir.join("log.txt"), |text| {
        let mut text = logging::rotated(&text, MAX_BYTES);
        text.push_str(&logging::line(time, level, event));
        text
    });
    if let Err(error) = saved {
        eprintln!("habrow: could not write log.txt ({})", logging::kind(&error));
    }
}
