//! What a window had open, put back when a window starts. Each window keeps its own file,
//! named after its process: once that process is gone, the file is what a window that
//! closed, crashed or was replaced left behind. A private window keeps none of this.

use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};

use browser_core::{
    logging::{Event, Level},
    session::{Saved, Session, Window},
    settings::{self, MAX_STARTUP_PAGES, Startup},
};
use windows::Win32::{
    Foundation::{CloseHandle, STILL_ACTIVE},
    System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
};

use super::*;

const PREFIX: &str = "session-";
/// What the log calls a session file: the log holds no process number and no path.
const LOG_NAME: &str = "session.txt";
/// How often at most the session is written while tabs change.
const SAVE_INTERVAL: Duration = Duration::from_secs(2);
/// The smallest window put back at its saved place, at 96 DPI. Smaller is damage.
const MIN_WIDTH: i32 = 480;
const MIN_HEIGHT: i32 = 320;

/// The rows of the "Startup" page: one per choice, in the order of the choices.
pub(super) const STARTUP_CHOICE: u16 = 330;
/// Adds a startup page. Asks a question, so it is answered outside the window's state.
pub(super) const STARTUP_ADD: u16 = 333;
/// Removes the startup page of its row; the row's key tells which.
pub(super) const STARTUP_REMOVE: u16 = 334;

thread_local! {
    /// The session as last written, so that the log tells once of what was kept and not
    /// once per write of the same thing.
    static WRITTEN: RefCell<Option<String>> = const { RefCell::new(None) };
    /// Set once the session was written for the process that replaces this one after the
    /// web engine failed. That process deletes the file once it has read it, so a later
    /// write, such as the one when this window closes, would bring it back for good.
    static HANDED_OVER: Cell<bool> = const { Cell::new(false) };
}

/// The file in which the process `pid` keeps what its window has open.
pub fn session_file(data_dir: &Path, pid: u32) -> PathBuf {
    data_dir.join(format!("{PREFIX}{pid}.txt"))
}

/// The process a file in the data directory is named after, if it is a session file.
fn pid_of(entry: &std::fs::DirEntry) -> Option<u32> {
    let name = entry.file_name();
    let rest = name.to_str()?.strip_prefix(PREFIX)?;
    rest.strip_suffix(".txt")?.parse().ok()
}

/// Whether a process with this number runs. Numbers are used again once their process is
/// gone, so a session file whose number is in use again waits until that process ends.
///
/// A process that has ended can still be opened for as long as any program holds a handle
/// to it, such as the one that started it, so its exit code is asked for as well.
fn alive(pid: u32) -> bool {
    // SAFETY: a handle to a process given by number, for a query only, closed at once. The
    // exit code is written to a local that outlives the call.
    unsafe {
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return false };
        let mut code = 0;
        let asked = GetExitCodeProcess(process, &mut code);
        let _ = CloseHandle(process);
        // Without an answer it is taken to run, so that its file is left alone.
        asked.is_err() || code == STILL_ACTIVE.0 as u32
    }
}

/// Asks for a page to open at start and saves it. The dialog runs a message loop of its
/// own, so it must be shown while the window's state is not borrowed: from `run_command`.
pub fn add_startup_page(window: HWND) {
    let full = |app: &mut App| matches!(&app.settings.startup, Startup::Pages(pages) if pages.len() >= MAX_STARTUP_PAGES);
    if with(full) == Some(true) {
        error_box(&format!("At most {MAX_STARTUP_PAGES} pages can open at start."));
        return;
    }
    let typed = dialog::prompt(window, "Add a startup page", &[("Address", "")], "Add");
    let Some(typed) = typed.and_then(|texts| texts.into_iter().next()) else { return };
    let Some(url) = settings::page_address(&typed) else {
        error_box("Enter a web address, such as https://example.com.");
        return;
    };
    with(|app| app.startup_page_added(url));
}

impl App {
    /// Something about the open tabs changed. The session is written at the next chance.
    pub(super) fn mark_dirty(&mut self) {
        self.session_dirty = true;
    }

    /// Writes the session to disk if it is due. Without `force` at most every
    /// [`SAVE_INTERVAL`] and only after a change; with it, now, as when the window closes
    /// and nothing may be lost. A private window never writes one.
    pub(super) fn flush_session(&mut self, force: bool) {
        // An app window is not a browser window to put back.
        if self.private || site::app_url().is_some() || HANDED_OVER.get() {
            return;
        }
        if !force && (!self.session_dirty || self.session_saved.elapsed() < SAVE_INTERVAL) {
            return;
        }
        let text = self.session().serialize();
        // Whether the last write put just this on disk. A forced write goes ahead anyway:
        // the file may be gone since, taken by a window that started as a replacement of
        // this one. The log, though, tells once of what was kept, not once per write.
        let same = WRITTEN.with_borrow(|last| last.as_deref() == Some(text.as_str()));
        // Also after a failure, so that a full disk is not tried twice a second.
        self.session_saved = Instant::now();
        match store::write(&self.session_file(), &text) {
            Ok(()) => {
                self.session_dirty = false;
                WRITTEN.with_borrow_mut(|last| *last = Some(text));
                if force && !same {
                    log::write(Level::Info, Event::SessionSaved);
                }
            }
            Err(_) => log::write(Level::Warn, Event::SaveFailed { file: LOG_NAME }),
        }
    }

    /// Writes the session now for the process that replaces this one after the web engine
    /// failed, and gives this process's number if there is a file for it to read, which a
    /// private window never has. Nothing is written after this.
    pub fn flush_for_restart(&mut self) -> Option<u32> {
        if self.private {
            return None;
        }
        HANDED_OVER.with(|kept| kept.set(false));
        self.flush_session(true);
        HANDED_OVER.with(|kept| kept.set(true));
        Some(std::process::id())
    }

    fn session_file(&self) -> PathBuf {
        session_file(&self.data_dir, std::process::id())
    }

    /// The session as it is now. The settings page is not kept, nor a tab that only holds
    /// a popup, nor a blank tab unless it is the only one: an empty window comes back as
    /// an empty window, and a blank tab among pages is not one the user meant to keep.
    fn session(&self) -> Session {
        let only = self.tabs.len() == 1;
        let mut tabs = Vec::new();
        // The tab in front, or the one that takes its place when it is not kept.
        let mut active = 0;
        for (index, tab) in self.tabs.iter().enumerate() {
            let Some(url) = self.movable(index).filter(|url| !url.is_empty() || only) else { continue };
            if index <= self.active {
                active = tabs.len();
            }
            let title = if url.is_empty() { String::new() } else { tab.title.clone() };
            tabs.push(Saved { url, title, pinned: tab.pinned });
        }
        Session { active: active.min(tabs.len().saturating_sub(1)), tabs, window: self.window() }
    }

    /// Where the window is. One that fills its monitor, or is minimised, is measured as it
    /// is after coming back: where Windows keeps it meanwhile is no place to put it.
    fn window(&self) -> Window {
        // SAFETY: two queries on our own window.
        let (zoomed, minimised) =
            unsafe { (IsZoomed(self.window).as_bool(), IsIconic(self.window).as_bool()) };
        let rect = if zoomed || minimised {
            self.restored_rect()
        } else {
            let mut area = RECT::default();
            // SAFETY: asks for the rectangle of our own window.
            let found = unsafe { GetWindowRect(self.window, &mut area) }.is_ok();
            found.then_some((area.left, area.top, area.right, area.bottom))
        };
        Window { rect, maximized: zoomed }
    }

    /// The rectangle the window comes back to. Windows keeps it in workspace coordinates,
    /// which leave out the taskbar where that touches the top or the left of the primary
    /// monitor; screen coordinates, as the file holds, start at the monitor's corner.
    fn restored_rect(&self) -> Option<(i32, i32, i32, i32)> {
        let mut placement =
            WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
        let mut primary = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        // SAFETY: structures of the size they name, filled for our own window and for the
        // primary monitor, which always exists.
        let found = unsafe {
            GetWindowPlacement(self.window, &mut placement).is_ok()
                && GetMonitorInfoW(MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY), &mut primary)
                    .as_bool()
        };
        if !found {
            return None;
        }
        let (work, rect) = (primary.rcWork, placement.rcNormalPosition);
        Some((
            rect.left.saturating_add(work.left),
            rect.top.saturating_add(work.top),
            rect.right.saturating_add(work.left),
            rect.bottom.saturating_add(work.top),
        ))
    }

    /// Puts back what was open before, if this window is one to do so, and otherwise opens
    /// what the settings say a new window opens. Meant for before the first tab is opened.
    pub fn restore(&mut self) {
        if !self.private {
            let (sessions, files) = self.previous();
            let session = Session::merge(sessions, None);
            // The files are never needed again: what they held is either put back now or not wanted.
            for file in &files {
                let _ = std::fs::remove_file(file);
            }
            if !session.is_empty() {
                for saved in &session.tabs {
                    // The page of each is loaded when it is first shown, so putting back
                    // many costs nothing yet.
                    self.new_tab(saved.url.clone(), None);
                    if let Some(tab) = self.tabs.last_mut() {
                        tab.pinned = saved.pinned;
                        tab.title =
                            if saved.title.is_empty() { saved.url.clone() } else { saved.title.clone() };
                    }
                }
                // A tab with no address and no title is the new tab page, and is called that,
                // whichever of them is in front.
                for tab in self.tabs.iter_mut() {
                    let blank = tab.page.borrow().url.is_empty() && tab.title.is_empty();
                    if blank {
                        tab.title = "New tab".into();
                    }
                }
                self.activate(session.active);
                self.place(&session.window);
                // On disk under this process's name before the files it came from go.
                self.flush_session(true);
                log::write(Level::Info, Event::SessionRestored { tabs: session.tabs.len() });
                return;
            }
        }
        self.open_startup_pages();
    }

    /// The sessions this window puts back, oldest first, and the files they came from. Files
    /// that hold nothing are taken away too, so that closing window after window does not
    /// leave one empty file per close behind:
    /// those of the processes that are no longer running. With `--restart-of=<pid>` only
    /// that process's, which is still running as it is the one being replaced; the others
    /// wait for a start that is not a restart. A file that cannot be understood is deleted.
    fn previous(&self) -> (Vec<Session>, Vec<PathBuf>) {
        let replaced = std::env::args().skip(1).find_map(|a| a.strip_prefix("--restart-of=")?.parse().ok());
        let asked = matches!(self.settings.startup, Startup::Continue);
        let mut found = Vec::new();
        let Ok(entries) = std::fs::read_dir(&self.data_dir) else { return (Vec::new(), Vec::new()) };
        for entry in entries.flatten() {
            let Some(pid) = pid_of(&entry) else { continue };
            let path = entry.path();
            // A file with this process's own number was left by a window that is gone:
            // nothing has been written under the number yet, and numbers are used again.
            let own = pid == std::process::id();
            if Some(pid) != replaced {
                // Another live window's is not for this one.
                if replaced.is_some() || (!own && alive(pid)) {
                    continue;
                }
                if !asked {
                    // The user asked not to continue: what was left behind is not kept.
                    let _ = std::fs::remove_file(&path);
                    continue;
                }
            }
            // Empty once it is gone, which a window starting at the same moment may have
            // made it: a session file is never written empty. Unreadable for now: left.
            let Some(text) = store::read(&path).filter(|text| !text.is_empty()) else { continue };
            match Session::parse(&text) {
                Some(session) => {
                    let time = entry.metadata().and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH);
                    found.push((time, session, path));
                }
                None => {
                    let _ = std::fs::remove_file(&path);
                    log::write(Level::Warn, Event::SessionDiscarded);
                }
            }
        }
        found.sort_by_key(|(time, _, _)| *time);
        found.into_iter().map(|(_, session, path)| (session, path)).unzip()
    }

    /// Opens what the settings say a window opens: the new tab page, or a tab per page.
    fn open_startup_pages(&mut self) {
        let pages = match &self.settings.startup {
            Startup::Pages(pages) => pages.clone(),
            _ => Vec::new(),
        };
        if pages.is_empty() {
            self.new_tab(String::new(), None);
        }
        for url in pages {
            self.new_tab(url, None);
        }
    }

    /// Moves the window to where it was, when that is on a screen and large enough to be
    /// used, and makes it fill its monitor if it did.
    fn place(&self, window: &Window) {
        if let Some((left, top, right, bottom)) = window.rect {
            let area = RECT { left, top, right, bottom };
            let small = right - left < self.scale(MIN_WIDTH) || bottom - top < self.scale(MIN_HEIGHT);
            // SAFETY: a plain rectangle, and a flag that asks for no other monitor in its place.
            let on_screen = !small && !unsafe { MonitorFromRect(&area, MONITOR_DEFAULTTONULL) }.is_invalid();
            if on_screen {
                // SAFETY: our own window, only moved and sized, by numbers that make a rectangle.
                unsafe {
                    let flags = SWP_NOZORDER | SWP_NOACTIVATE;
                    let _ = SetWindowPos(self.window, None, left, top, right - left, bottom - top, flags);
                }
                // It may have moved to a monitor that scales differently.
                apply_fonts(self.window);
                self.set_edit_fonts();
            }
        }
        if window.maximized {
            // SAFETY: a show command for our own window.
            let _ = unsafe { ShowWindow(self.window, SW_MAXIMIZE) };
        }
    }

    /// The rows of the "Startup" page: the three choices, then the pages when they are
    /// what a window opens, each with its "Remove", and "Add a page".
    pub(super) fn startup_rows(&self) -> Vec<(u16, String, Row, usize)> {
        let picked = match self.settings.startup {
            Startup::NewTab => 0,
            Startup::Continue => 1,
            Startup::Pages(_) => 2,
        };
        let names = ["Open the New Tab page", "Continue where you left off", "Open specific pages"];
        let mut rows: Vec<(u16, String, Row, usize)> = names
            .iter()
            .enumerate()
            .map(|(n, name)| (STARTUP_CHOICE + n as u16, (*name).to_string(), Row::Choice(n == picked), 0))
            .collect();
        rows.push((
            0,
            "Tabs are saved while Habrow runs, and deleted at start unless you continue".to_string(),
            Row::Info,
            0,
        ));
        if let Startup::Pages(pages) = &self.settings.startup {
            for (index, url) in pages.iter().enumerate() {
                rows.push((STARTUP_REMOVE, format!("{}\tRemove", self.page_name(url)), Row::Link, index));
            }
            rows.push((STARTUP_ADD, "Add a page".to_string(), Row::Link, 0));
        }
        rows
    }

    /// What a startup page is called on the page: its title from the history, else its address.
    fn page_name(&self, url: &str) -> String {
        let title = self.history.visits.iter().rev().find(|v| v.url == url).map(|v| v.title.as_str());
        match title {
            Some(title) if !title.is_empty() => title.to_string(),
            _ => url.to_string(),
        }
    }

    /// The commands of the "Startup" page, for `App::command`. "Add a page" is not one
    /// here: its dialog must not open while the state is borrowed, so `run_command` takes it.
    pub(super) fn startup_command(&mut self, command: u16, control: HWND) {
        if command != STARTUP_ADD {
            self.startup_action(command, self.row_key(control).unwrap_or(0));
        }
    }

    /// Chooses what a window opens, or removes the page number `index`. Adding a page is
    /// asked for by `add_startup_page`, which calls `startup_page_added` for the answer.
    pub(super) fn startup_action(&mut self, command: u16, index: usize) {
        match command.checked_sub(STARTUP_CHOICE) {
            // The choices, in the order of the rows.
            Some(0) => self.settings.startup = Startup::NewTab,
            Some(1) => self.settings.startup = Startup::Continue,
            // Chosen again while pages are open: they stay, and nothing needs saving.
            Some(2) if !matches!(self.settings.startup, Startup::Pages(_)) => {
                self.settings.startup = Startup::Pages(Vec::new());
            }
            Some(2) => return,
            // The page of the row, which is the one number `index` in the list.
            _ if command == STARTUP_REMOVE => {
                if let Startup::Pages(pages) = &mut self.settings.startup
                    && index < pages.len()
                {
                    pages.remove(index);
                }
            }
            _ => return,
        }
        self.save_settings();
        self.sync_settings();
        self.refresh();
    }

    /// Puts `url` at the end of the pages, which become what a window opens if they were not.
    fn startup_page_added(&mut self, url: String) {
        let mut pages = match std::mem::replace(&mut self.settings.startup, Startup::NewTab) {
            Startup::Pages(pages) => pages,
            _ => Vec::new(),
        };
        if pages.len() < MAX_STARTUP_PAGES {
            pages.push(url);
        }
        self.settings.startup = Startup::Pages(pages);
        self.save_settings();
        self.sync_settings();
        self.refresh();
    }
}
