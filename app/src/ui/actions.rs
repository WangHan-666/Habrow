//! Downloads, history, zoom and the per tab actions.

use std::time::{SystemTime, UNIX_EPOCH};

use browser_core::browsing::{format_size, is_risky, zoom_step};
use windows::{
    Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::*},
    core::{HSTRING, Interface, PCWSTR, w},
};

use super::*;
use crate::theme::Sound;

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
    pub fn name(&self) -> String {
        self.path.rsplit(['\\', '/']).next().unwrap_or(&self.path).replace('\t', " ")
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
            State::Done => "Done".into(),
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

fn shell(verb: PCWSTR, file: PCWSTR, arguments: PCWSTR) {
    unsafe {
        ShellExecuteW(None, verb, file, arguments, None, SW_SHOWNORMAL);
    }
}

pub fn open_downloads_folder() {
    shell(w!("open"), w!("shell:Downloads"), PCWSTR::null());
}

fn now() -> u64 {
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
        self.layout();
        self.refresh();
    }

    pub(super) fn toggle_pin(&mut self, index: usize) {
        self.tabs[index].pinned = !self.tabs[index].pinned;
        let pinned = self.tabs.iter().enumerate().filter(|(i, t)| *i != index && t.pinned).count();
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
                self.discard_tab(index);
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

    /// The menu entries for one download.
    pub(super) fn download_menu(&self, index: usize) -> Vec<menu::Entry> {
        let d = &self.files[index];
        let mut entries = Vec::new();
        match d.state {
            State::Done if !is_risky(&d.path) => {
                entries.push(menu::item(FILE_OPEN, glyph::OPEN, "Open file", ""));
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
            entries.push(menu::item(FILE_FORGET, glyph::CLOSE, "Remove from list", ""));
        }
        entries
    }

    pub(super) fn download_action(&mut self, command: u16, index: usize) {
        let Some(d) = self.files.get(index) else { return };
        match command {
            FILE_OPEN if !is_risky(&d.path) => {
                shell(w!("open"), PCWSTR(HSTRING::from(&d.path).as_ptr()), PCWSTR::null());
            }
            // Windows paths cannot contain quotes, so the argument cannot be broken out of.
            FILE_OPEN | FILE_SHOW => {
                let argument = HSTRING::from(format!("/select,\"{}\"", d.path));
                shell(w!("open"), w!("explorer.exe"), PCWSTR(argument.as_ptr()));
            }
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
            FILE_FORGET => {
                let line = self.files.remove(index).line();
                self.save_downloads(&[], Some(&line));
                self.sync_settings();
            }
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
}
