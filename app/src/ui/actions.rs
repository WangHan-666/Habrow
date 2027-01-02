//! Downloads, history, zoom and the per tab actions.

use std::{
    cell::RefCell,
    collections::HashMap,
    sync::OnceLock,
    time::{SystemTime, UNIX_EPOCH},
};

use browser_core::{
    browsing::{format_size, zoom_step},
    downloads::{Safety, classify, display_name, file_name, in_folder},
};
use windows::{
    Win32::{
        Storage::FileSystem::FILE_ATTRIBUTE_NORMAL,
        System::Com::CoTaskMemFree,
        UI::{Shell::*, WindowsAndMessaging::*},
    },
    core::{HSTRING, Interface, PCWSTR, w},
};

use super::*;
use crate::theme::{self, Sound};

pub struct Download {
    pub path: String,
    pub url: String,
    /// Absent for downloads from an earlier run.
    pub operation: Option<ICoreWebView2DownloadOperation>,
    pub received: i64,
    pub total: i64,
    pub state: State,
}

#[derive(Clone, Copy, PartialEq)]
pub enum State {
    Active,
    Paused,
    Done,
    Failed,
}

impl Download {
    /// As the lists and dialogs show it: nothing in it can hide the real extension.
    pub fn name(&self) -> String {
        display_name(file_name(&self.path))
    }

    /// The icon Windows shows for the file: its own for a program, otherwise that of the
    /// program that opens its kind.
    pub fn icon(&self) -> isize {
        let there = self.state == State::Done && std::path::Path::new(&self.path).exists();
        system_icon(&self.path, there)
    }

    pub(super) fn unfinished(&self) -> bool {
        matches!(self.state, State::Active | State::Paused)
    }

    fn line(&self) -> String {
        format!("{}\t{}", self.path, self.url)
    }

    pub fn percent(&self) -> Option<u8> {
        let known = self.unfinished() && self.total > 0;
        known.then(|| (self.received.saturating_mul(100) / self.total).clamp(0, 100) as u8)
    }

    pub fn describe(&self) -> String {
        let size = format_size(self.received);
        let of = if self.total > 0 { format!(" of {}", format_size(self.total)) } else { String::new() };
        match self.state {
            State::Active => format!("{size}{of}"),
            State::Paused => format!("Paused, {size}{of}"),
            // The size of the file as it is now, and where it came from.
            State::Done => match std::fs::metadata(&self.path) {
                Ok(file) => {
                    let size = format_size(i64::try_from(file.len()).unwrap_or(i64::MAX));
                    let from = browser_core::adblock::site_host(&self.url);
                    from.map_or_else(|| size.clone(), |host| format!("{size} from {host}"))
                }
                Err(_) => "No longer on disk".into(),
            },
            State::Failed => "Failed or cancelled".into(),
        }
    }

    /// Reads the current progress from WebView2.
    fn poll(&mut self) {
        let Some(op) = &self.operation else { return };
        unsafe {
            let mut state = COREWEBVIEW2_DOWNLOAD_STATE::default();
            if op.State(&mut state).is_err() {
                return;
            }
            let _ = op.BytesReceived(&mut self.received);
            let _ = op.TotalBytesToReceive(&mut self.total);
            self.state = if state == COREWEBVIEW2_DOWNLOAD_STATE_COMPLETED {
                State::Done
            } else if state == COREWEBVIEW2_DOWNLOAD_STATE_INTERRUPTED {
                let mut reason = COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON::default();
                let _ = op.InterruptReason(&mut reason);
                if reason == COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_USER_PAUSED {
                    State::Paused
                } else {
                    State::Failed
                }
            } else {
                State::Active
            };
        }
    }
}

/// Finished downloads are remembered as `path<TAB>url` lines.
pub fn load_downloads(text: &str) -> Vec<Download> {
    text.lines()
        .filter_map(|line| line.split_once('\t'))
        .map(|(path, url)| Download {
            path: path.into(),
            url: url.into(),
            operation: None,
            received: 0,
            total: 0,
            state: State::Done,
        })
        .collect()
}

thread_local! {
    /// Icons already asked for, by path or by extension.
    static ICONS: RefCell<HashMap<String, isize>> = RefCell::default();
}

/// `there` says that the file can be read; without it the extension alone decides.
fn system_icon(path: &str, there: bool) -> isize {
    let extension = path.rsplit('.').next().unwrap_or_default().to_ascii_lowercase();
    let key = if there { path.to_string() } else { format!("*.{extension}") };
    if let Some(icon) = ICONS.with_borrow(|kept| kept.get(&key).copied()) {
        return icon;
    }
    let mut info = SHFILEINFOW::default();
    let mut flags = SHGFI_ICON | SHGFI_LARGEICON;
    if !there {
        flags |= SHGFI_USEFILEATTRIBUTES;
    }
    // SAFETY: the name is null terminated and `info` is as large as the call is told.
    unsafe {
        SHGetFileInfoW(
            &HSTRING::from(key.as_str()),
            FILE_ATTRIBUTE_NORMAL,
            Some(&mut info),
            size_of::<SHFILEINFOW>() as u32,
            flags,
        );
    }
    // Kept, and never destroyed: one per file in the list at most.
    let icon = info.hIcon.0 as isize;
    ICONS.with_borrow_mut(|kept| kept.insert(key, icon));
    icon
}

/// Moves a file to the Recycle Bin. Where there is none, Windows asks before it deletes.
fn recycle(window: HWND, path: &str) -> bool {
    // Only a full path: anything else would be found from the current folder.
    if !std::path::Path::new(path).is_absolute() {
        return false;
    }
    // A list of names, each null terminated, with one more null at its end.
    let from: Vec<u16> = path.encode_utf16().chain([0, 0]).collect();
    let mut operation = SHFILEOPSTRUCTW {
        hwnd: window,
        wFunc: FO_DELETE,
        pFrom: PCWSTR(from.as_ptr()),
        fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_WANTNUKEWARNING).0 as u16,
        ..Default::default()
    };
    // SAFETY: the structure and the names outlive the call.
    let failed = unsafe { SHFileOperationW(&mut operation) };
    failed == 0 && !operation.fAnyOperationsAborted.as_bool()
}

/// Deletes the picked download, and takes it off the list. Runs while the state is not
/// borrowed, as Windows may show a dialog of its own.
pub(super) fn delete_file(window: HWND) {
    let Some(path) = with(|app| {
        let d = app.files.get(app.picked_file).filter(|d| !d.unfinished())?;
        Some(d.path.clone())
    })
    .flatten() else {
        return;
    };
    if std::path::Path::new(&path).exists() && !recycle(window, &path) {
        return;
    }
    with(|app| {
        if let Some(index) = app.files.iter().position(|d| d.path == path && !d.unfinished()) {
            app.forget_download(index);
        }
    });
}

fn shell(verb: PCWSTR, file: PCWSTR, arguments: PCWSTR) {
    unsafe {
        ShellExecuteW(None, verb, file, arguments, None, SW_SHOWNORMAL);
    }
}

/// Opens the file with whatever Windows opens it with. Only for files that cannot run code.
fn open_file(path: &str) {
    shell(w!("open"), PCWSTR(HSTRING::from(path).as_ptr()), PCWSTR::null());
}

/// Opens Explorer with the file picked out. Without the file, Explorer would open
/// Documents instead, so then nothing happens.
fn show_in_folder(d: &Download) {
    if std::fs::metadata(&d.path).is_err() {
        return;
    }
    // Windows paths cannot contain quotes, so the argument cannot be broken out of.
    let argument = HSTRING::from(format!("/select,\"{}\"", d.path));
    shell(w!("open"), w!("explorer.exe"), PCWSTR(argument.as_ptr()));
}

pub fn open_downloads_folder() {
    shell(w!("open"), w!("shell:Downloads"), PCWSTR::null());
}

/// The user's Downloads folder, asked for once. `None` when Windows would not tell:
/// then no path counts as inside it, and WebView2 looks after every download.
fn downloads_folder() -> Option<&'static str> {
    static FOLDER: OnceLock<Option<String>> = OnceLock::new();
    FOLDER
        .get_or_init(|| {
            // SAFETY: the call only reads its arguments and hands back a string that
            // Windows allocates for the caller.
            let read = unsafe { SHGetKnownFolderPath(&FOLDERID_Downloads, KF_FLAG_DEFAULT, None) };
            read.ok().map(|path| {
                // SAFETY: on success Windows has put a null-terminated string there.
                let text = String::from_utf16_lossy(unsafe { path.as_wide() });
                // SAFETY: the documentation of the call says to free the string this way.
                unsafe { CoTaskMemFree(Some(path.as_ptr().cast())) };
                text
            })
        })
        .as_deref()
}

/// Whether Habrow, rather than WebView2's own panel, looks after a download to `path`:
/// only a file that cannot run code, and only directly inside the Downloads folder,
/// where WebView2 puts downloads unless something else chose the place.
pub fn takes_over(path: &str) -> bool {
    downloads_folder().is_some_and(|folder| classify(path) != Safety::Dangerous && in_folder(path, folder))
}

/// Seconds since 1970. The history page uses it as well.
pub(super) fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

impl App {
    pub(super) fn tab_index(&self, button: HWND) -> Option<usize> {
        self.tabs.iter().position(|t| t.button == button)
    }

    /// Moves the active tab one place, without crossing the pinned boundary.
    pub(super) fn step_tab(&mut self, right: bool) {
        let from = self.active;
        let to = if right { from + 1 } else { from.wrapping_sub(1) };
        if self.tabs.get(to).is_some_and(|t| t.pinned == self.tabs[from].pinned) {
            self.move_tab(from, to);
        }
    }

    /// Pinned tabs stay in front; the active tab stays active.
    pub(super) fn move_tab(&mut self, from: usize, to: usize) {
        let active = self.tabs[self.active].id;
        let tab = self.tabs.remove(from);
        self.tabs.insert(to.min(self.tabs.len()), tab);
        self.active = self.tabs.iter().position(|t| t.id == active).unwrap_or(0);
        self.mark_dirty();
        self.layout();
        self.refresh();
    }

    pub(super) fn toggle_pin(&mut self, index: usize) {
        self.tabs[index].pinned = !self.tabs[index].pinned;
        let pinned = self.tabs.iter().enumerate().filter(|(i, t)| *i != index && t.pinned).count();
        self.mark_dirty();
        self.move_tab(index, pinned);
    }

    pub(super) fn duplicate(&mut self, index: usize) {
        let url = self.tabs[index].page.borrow().url.clone();
        if self.tabs[index].settings {
            return;
        }
        self.new_tab(url, None);
        self.move_tab(self.active, index + 1);
    }

    pub(super) fn close_others(&mut self, keep: usize) {
        let keep = self.tabs[keep].id;
        self.activate(self.tabs.iter().position(|t| t.id == keep).unwrap_or(0));
        for index in (0..self.tabs.len()).rev() {
            if self.tabs[index].id != keep && !self.tabs[index].pinned {
                self.close_tab(index);
            }
        }
    }

    pub(super) fn toggle_mute(&mut self, index: usize) {
        let tab = &mut self.tabs[index];
        tab.muted = !tab.muted;
        if let Some(view) = &tab.view {
            web::set_muted(view, tab.muted);
        }
        self.refresh();
    }

    pub(super) fn sound(tab: &Tab) -> Sound {
        match (tab.muted, tab.audible) {
            (true, _) => Sound::Muted,
            (false, true) => Sound::Playing,
            _ => Sound::Silent,
        }
    }

    pub(super) fn zoom(&self) -> f64 {
        self.tabs.get(self.active).map_or(1.0, |t| if t.zoom > 0.0 { t.zoom } else { 1.0 })
    }

    /// `None` resets to 100%.
    pub(super) fn set_zoom(&mut self, up: Option<bool>) {
        let next = up.map_or(1.0, |up| zoom_step(self.zoom(), up));
        let Some(tab) = self.tabs.get_mut(self.active) else { return };
        let Some(controller) = &tab.controller else { return };
        if unsafe { controller.SetZoomFactor(next) }.is_ok() {
            tab.zoom = next;
            self.layout();
            self.refresh();
        }
    }

    pub(super) fn record_visit(&mut self, tab: u64) {
        // A page was reached: the address the tab shows is what the session keeps.
        self.mark_dirty();
        if self.private {
            return;
        }
        let Some(tab) = self.tabs.iter().find(|t| t.id == tab) else { return };
        let url = tab.page.borrow().url.clone();
        let time = now();
        if self.history.record(&url, &tab.title, time) {
            self.history_pending.push((url, tab.title.clone(), Some(time)));
        }
    }

    pub(super) fn flush_history(&mut self) {
        if !self.history_pending.is_empty() {
            self.edit_history(|_| ());
        }
    }

    /// Applies what is pending and `change` to the saved history, which other
    /// windows also write, and shows the result.
    pub(super) fn edit_history(&mut self, change: impl FnOnce(&mut History)) {
        // A private window neither shows nor adds to what was kept before.
        if self.private {
            return;
        }
        let path = self.data_dir.join("history.txt");
        let pending = &self.history_pending;
        let mut merged = None;
        let saved = store::update(&path, |text| {
            let mut history = History::parse(&text);
            for (url, title, time) in pending {
                match time {
                    Some(time) => history.record(url, title, *time),
                    None => history.retitle(url, title),
                };
            }
            change(&mut history);
            let text = history.serialize();
            merged = Some(history);
            text
        });
        match (saved, merged) {
            (Ok(()), Some(history)) => {
                self.history_pending.clear();
                let changed = history.visits != self.history.visits;
                self.history = history;
                if changed && self.on_page(pages::HISTORY_SECTION) {
                    self.sync_settings();
                }
            }
            // Kept pending, to be tried again.
            (Err(error), _) => error_box(&format!("Could not save history.txt: {error}")),
            _ => {}
        }
    }

    pub(super) fn add_download(
        &mut self,
        operation: ICoreWebView2DownloadOperation,
        url: String,
        path: String,
    ) {
        // WebView2 keeps this one, with its own warnings.
        if classify(&path) == Safety::Dangerous {
            log::write(Level::Warn, Event::DownloadDangerous);
        }
        let mut download =
            Download { path, url, operation: Some(operation), received: 0, total: 0, state: State::Active };
        download.poll();
        self.files.push(download);
        self.sync_settings();
        self.refresh();
    }

    /// Called twice a second. Costs nothing when nothing is downloading.
    pub(super) fn update_downloads(&mut self) {
        let mut finished = Vec::new();
        let mut changed = false;
        for download in self.files.iter_mut().filter(|d| d.unfinished()) {
            download.poll();
            changed = true;
            if download.state == State::Done {
                finished.push(download.line());
            }
        }
        if !finished.is_empty() {
            self.save_downloads(&finished, None);
        }
        if changed {
            if self.on_page(pages::DOWNLOADS_SECTION) {
                self.sync_settings();
            }
            self.refresh_download_button();
        }
    }

    pub(super) fn refresh_download_button(&self) {
        let active = self.files.iter().filter(|d| d.state == State::Active);
        let progress = active.map(|d| d.percent().unwrap_or(0)).min();
        self.look(self.downloads, Role::Download(progress), glyph::DOWNLOAD, "Downloads");
    }

    /// Adds and removes lines of the saved list, which other windows share.
    fn save_downloads(&self, add: &[String], remove: Option<&str>) {
        if self.private {
            return;
        }
        let saved = store::update(&self.data_dir.join("downloads.txt"), |text| {
            let mut lines: Vec<&str> = text.lines().filter(|l| Some(*l) != remove).collect();
            lines.extend(add.iter().map(String::as_str));
            lines.into_iter().map(|l| format!("{l}\n")).collect()
        });
        if let Err(error) = saved {
            error_box(&format!("Could not save downloads.txt: {error}"));
        }
    }

    pub(super) fn download_click(&mut self, hit: theme::FileHit, index: usize) {
        let command = match hit {
            theme::FileHit::Open => FILE_OPEN,
            theme::FileHit::Show => FILE_SHOW,
            theme::FileHit::Delete => FILE_DELETE,
        };
        self.download_action(command, index);
    }

    /// The menu entries for one download.
    pub(super) fn download_menu(&self, index: usize) -> Vec<menu::Entry> {
        let d = &self.files[index];
        let mut entries = Vec::new();
        match d.state {
            State::Done => {
                entries.push(menu::item(FILE_OPEN, glyph::LAUNCH, "Open file", ""));
            }
            State::Active => {
                entries.push(menu::item(FILE_PAUSE, glyph::PAUSE, "Pause", ""));
                entries.push(menu::item(FILE_CANCEL, glyph::STOP, "Cancel", ""));
            }
            State::Paused => {
                entries.push(menu::item(FILE_RESUME, glyph::DOWNLOAD, "Resume", ""));
                entries.push(menu::item(FILE_CANCEL, glyph::STOP, "Cancel", ""));
            }
            _ => {}
        }
        entries.push(menu::item(FILE_SHOW, glyph::FOLDER, "Show in folder", ""));
        if !d.unfinished() {
            entries.push(menu::item(FILE_DELETE, glyph::DELETE, "Delete file", ""));
            entries.push(menu::item(FILE_FORGET, glyph::CLOSE, "Remove from list", ""));
        }
        entries
    }

    pub(super) fn download_action(&mut self, command: u16, index: usize) {
        match command {
            FILE_OPEN => return self.open_download(index),
            FILE_DELETE => {
                self.picked_file = index;
                return self.later(super::commands::DELETE_DOWNLOAD);
            }
            _ => {}
        }
        let Some(d) = self.files.get(index) else { return };
        match command {
            FILE_SHOW => show_in_folder(d),
            FILE_PAUSE | FILE_RESUME | FILE_CANCEL => {
                if let Some(op) = &d.operation {
                    let _ = unsafe {
                        match command {
                            FILE_PAUSE => op.Pause(),
                            FILE_RESUME => op.Resume(),
                            _ => op.Cancel(),
                        }
                    };
                }
            }
            FILE_FORGET => self.forget_download(index),
            _ => {}
        }
        self.update_downloads();
    }

    /// WebView2 shows its own panel for files that can run code, with its
    /// safety prompts. It does not follow the window, so close it on any move.
    pub(super) fn close_download_popups(&self) {
        for view in self.tabs.iter().filter_map(|t| t.view.as_ref()) {
            if let Ok(view) = view.cast::<ICoreWebView2_9>() {
                let _ = unsafe { view.CloseDefaultDownloadDialog() };
            }
        }
    }

    fn forget_download(&mut self, index: usize) {
        let line = self.files.remove(index).line();
        self.save_downloads(&[], Some(&line));
        self.sync_settings();
        self.refresh_download_button();
    }

    /// Opens `index`, a finished download. Only a program is asked about first.
    pub(super) fn open_download(&mut self, index: usize) {
        let Some(d) = self.files.get(index).filter(|d| !d.unfinished()) else { return };
        match classify(&d.path) {
            Safety::Dangerous => {
                self.picked_file = index;
                // The question is asked outside the state, see `confirm_open_file`.
                self.later(super::commands::OPEN_PROGRAM_FILE);
            }
            Safety::Safe | Safety::Caution => open_file(&d.path),
        }
    }

    /// Runs `command` once the state is free again: a dialog must not open while it is
    /// borrowed.
    fn later(&self, command: u16) {
        // Posted straight to the window: `post` would need the state, which is borrowed here,
        // and a command that needs it is dropped.
        // SAFETY: a message to our own window, which lives as long as the state.
        unsafe {
            let _ = PostMessageW(Some(self.window), WM_COMMAND, WPARAM(command as usize), LPARAM(0));
        }
    }
}

/// Asks whether a program may be opened, and opens it on "Yes".
/// Runs while the state is not borrowed, so the window keeps answering messages meanwhile.
pub(super) fn confirm_open_file(window: HWND, index: usize) {
    // The list may have changed, and a file that was replaced meanwhile is not opened.
    let Some((path, name)) = with(|app| {
        let d = app.files.get(index).filter(|d| classify(&d.path) == Safety::Dangerous)?;
        Some((d.path.clone(), d.name()))
    })
    .flatten() else {
        return;
    };
    let text = format!("\"{name}\" is a program. Open it only if you trust where it came from.");
    // SAFETY: plain arguments that are valid for the whole call.
    let answer = unsafe {
        MessageBoxW(
            Some(window),
            &HSTRING::from(text),
            w!("Open file"),
            MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
        )
    };
    if answer == IDYES {
        log::write(Level::Info, Event::DownloadOpenedAfterWarning);
        open_file(&path);
    }
}
