//! The files that all Habrow windows share. Each window is its own process.

use std::{io::ErrorKind, path::Path};

use windows::{
    Win32::{
        Foundation::{CloseHandle, HANDLE},
        System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject},
    },
    core::w,
};

struct Lock(HANDLE);

impl Drop for Lock {
    fn drop(&mut self) {
        unsafe {
            let _ = ReleaseMutex(self.0);
            let _ = CloseHandle(self.0);
        }
    }
}

/// Waits its turn, so that no window reads a half written file or undoes
/// another's change.
fn lock() -> Option<Lock> {
    let mutex = unsafe { CreateMutexW(None, false, w!("Local\\HabrowData")) }.ok()?;
    // A hung window must not hang the others for good.
    let wait = unsafe { WaitForSingleObject(mutex, 2000) };
    // 0 is success, 0x80 is success after another process died holding it.
    if wait.0 == 0 || wait.0 == 0x80 {
        Some(Lock(mutex))
    } else {
        let _ = unsafe { CloseHandle(mutex) };
        None
    }
}

/// Empty if there is no such file. `None` if it exists but cannot be read now,
/// in which case it must not be overwritten.
fn read_unlocked(path: &Path) -> Option<String> {
    match std::fs::read_to_string(path) {
        Ok(text) => Some(text),
        Err(error) if error.kind() == ErrorKind::NotFound => Some(String::new()),
        Err(_) => None,
    }
}

/// Replaces the file in one step, so a crash cannot leave half of it.
fn write_unlocked(path: &Path, text: &str) -> std::io::Result<()> {
    let part = path.with_extension(format!("part{}", std::process::id()));
    std::fs::create_dir_all(path.parent().unwrap_or(Path::new(".")))?;
    std::fs::write(&part, text)?;
    std::fs::rename(&part, path)
}

/// Runs `f` while no other window touches the shared files. Reading and writing
/// them from `f` is allowed: the same thread may take the lock again.
pub fn locked<R>(f: impl FnOnce() -> R) -> Option<R> {
    let _lock = lock()?;
    Some(f())
}

pub fn read(path: &Path) -> Option<String> {
    let _lock = lock()?;
    read_unlocked(path)
}

pub fn write(path: &Path, text: &str) -> std::io::Result<()> {
    let _lock = lock().ok_or(ErrorKind::TimedOut)?;
    write_unlocked(path, text)
}

/// Reads, changes and writes back without another window coming in between.
pub fn update(path: &Path, change: impl FnOnce(String) -> String) -> std::io::Result<()> {
    let _lock = lock().ok_or(ErrorKind::TimedOut)?;
    let text = read_unlocked(path).ok_or(ErrorKind::Other)?;
    let changed = change(text.clone());
    if changed == text {
        return Ok(());
    }
    write_unlocked(path, &changed)
}
