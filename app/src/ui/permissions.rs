//! Answers to permission prompts. A page never gets the camera, the location or anything
//! else without the user's answer, and an answer is kept for one site only.
//!
//! The prompt has three buttons. **Allow once** answers this one request and saves nothing.
//! **Always allow on this site** saves the answer for the site and is the only button that
//! changes what is saved. **Block** answers this one request with no, as do Escape and the
//! close button. Enter presses the button that has the focus: "Allow once" when the user
//! had just clicked or pressed in the page, "Block" when the page asked on its own, so
//! that a stray key press never allows anything.

use std::{
    cell::RefCell,
    time::{SystemTime, UNIX_EPOCH},
};

use browser_core::{
    logging::{Event, Level},
    permissions::{self, Decision, Kind, Store},
};

use super::*;
use crate::web::{flag, permission_kind, text};

/// The ids of the two rows of the permissions page.
pub(super) const PERMISSION_FORGET_ALL: u16 = 300;
pub(super) const PERMISSION_FORGET_SITE: u16 = 301;

const FILE: &str = "permissions.txt";
/// The buttons of the prompt, as `dialog::ask` numbers them.
const ALLOW_ONCE: usize = 0;
const ALWAYS_ALLOW: usize = 1;
const BLOCK: usize = 2;

thread_local! {
    /// This window's answers, read the first time they are needed. A private window keeps
    /// them in memory only.
    static ANSWERS: RefCell<Option<Store>> = const { RefCell::new(None) };
}

/// Called when the page in tab `tab` asks for a permission. The answer is set and the
/// deferral completed exactly once, whatever happens on the way.
pub fn requested(tab: u64, args: ICoreWebView2PermissionRequestedEventArgs, deferral: ICoreWebView2Deferral) {
    // A kind that cannot be read is unknown, and so is asked about and never remembered.
    let mut value = COREWEBVIEW2_PERMISSION_KIND::default();
    let (uri, initiated) = unsafe { (text(|v| args.Uri(v)), flag(|v| args.IsUserInitiated(v))) };
    let read = unsafe { args.PermissionKind(&mut value) };
    let kind = read.map_or(Kind::Unknown, |()| Kind::from_webview(permission_kind(value)));
    let allowed = allowed(tab, &uri, kind, initiated);
    unsafe {
        let state =
            if allowed { COREWEBVIEW2_PERMISSION_STATE_ALLOW } else { COREWEBVIEW2_PERMISSION_STATE_DENY };
        let _ = args.SetState(state);
        let _ = deferral.Complete();
    }
    log::write(Level::Info, Event::PermissionAnswered { kind: kind.name(), allowed });
}

/// Whether the request is allowed. Anything that is not known to be right is a no.
fn allowed(tab: u64, uri: &str, kind: Kind, initiated: bool) -> bool {
    // Only a web site can be shown as the one asking, and only a web site is remembered.
    let Some(site) = permissions::origin(uri) else { return false };
    // While the saved answers cannot be read, nothing is assumed about them.
    if !load() {
        return false;
    }
    let saved = ANSWERS.with_borrow(|answers| answers.as_ref().map(|a| a.get(&site, kind)));
    if let Some(saved @ (Decision::Allow | Decision::Deny)) = saved {
        return saved == Decision::Allow;
    }
    // A prompt in a tab that is out of sight, or on a window that is minimized, cannot
    // be answered knowingly, so it grants nothing.
    let shown = |app: &mut App| {
        let active = app.tabs.get(app.active).is_some_and(|t| t.id == tab);
        (active && !unsafe { IsIconic(app.window) }.as_bool(), app.window)
    };
    let Some((true, window)) = with(shown) else { return false };
    let (title, what) = words(kind);
    let keys = if initiated { "Enter allows once. Esc blocks." } else { "Enter or Esc blocks." };
    let risk = if kind.is_sensitive() { "" } else { "\nThis permission is low risk." };
    let message = format!(
        "{site} wants to use {what}.\n\n\
         Allow once answers this request only. Always allow on this site keeps the answer for {site}.\n\
         {keys}{risk}"
    );
    log::write(Level::Info, Event::PermissionShown);
    // Without a click or key of the user, Enter must not be the way to allow it. Nor with
    // a key or mouse button that is still down from the press that caused the request:
    // its repeats would reach the prompt.
    let held = key_down(VK_RETURN) || key_down(VK_SPACE) || key_down(VK_LBUTTON);
    let default = if initiated && !held { ALLOW_ONCE } else { BLOCK };
    let buttons = ["Allow once", "Always allow on this site", "Block"];
    let answer = dialog::ask(window, title, &message, &buttons, default);
    // The page may have been closed while the prompt was open.
    if with(|app| app.tabs.iter().any(|t| t.id == tab)) != Some(true) {
        return false;
    }
    match answer {
        Some(ALLOW_ONCE) => true,
        Some(ALWAYS_ALLOW) => {
            let time = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
            edit(|store| store.set(&site, kind, Decision::Allow, time));
            true
        }
        // Block, Escape and the close button.
        _ => false,
    }
}

/// The question in the title bar and what the page wants to use.
fn words(kind: Kind) -> (&'static str, &'static str) {
    match kind {
        Kind::Camera => ("Allow the camera?", "your camera"),
        Kind::Microphone => ("Allow the microphone?", "your microphone"),
        Kind::Geolocation => ("Allow the location?", "your location"),
        Kind::Notifications => ("Allow notifications?", "notifications"),
        Kind::ClipboardRead => ("Allow reading the clipboard?", "your clipboard"),
        Kind::AutomaticDownloads => ("Allow downloads?", "automatic downloads"),
        Kind::OtherSensors => ("Allow sensors?", "the sensors of this device"),
        Kind::LocalFonts => ("Allow reading fonts?", "the fonts installed on this device"),
        Kind::MidiSystemExclusive => ("Allow MIDI devices?", "MIDI devices"),
        Kind::FileSystem => ("Allow file access?", "files that you choose"),
        Kind::WindowManagement => ("Allow window control?", "control of browser windows"),
        Kind::Autoplay => ("Allow autoplay?", "autoplay with sound"),
        Kind::Unknown => ("Allow an unknown access?", "a feature Habrow does not know"),
    }
}

/// Reads the saved answers the first time they are needed. Returns false while the file
/// cannot be read; nothing is then assumed about what it says.
fn load() -> bool {
    let Some((private, path)) = with(|app| (app.private, app.data_dir.join(FILE))) else { return false };
    // A private window keeps its answers in memory. A normal one reads the file every time:
    // another window may have forgotten a site since, and a file that cannot be read right
    // now means nothing is assumed about what it says.
    let text = if private {
        // Kept in memory only, and empty until this window's user answers a prompt.
        Some(ANSWERS.with_borrow_mut(|answers| answers.get_or_insert_with(Store::default).serialize()))
    } else {
        store::read(&path)
    };
    let Some(text) = text else { return false };
    ANSWERS.with_borrow_mut(|answers| *answers = Some(Store::parse(&text)));
    true
}

/// Changes the saved answers and reports whether that could be saved. In a normal window
/// the change is made to what is on disk, so that windows do not undo each other's answers.
fn edit(change: impl FnOnce(&mut Store)) -> bool {
    let found = with(|app| (app.private, app.data_dir.join(FILE)));
    found.is_some_and(|(private, path)| save(private, &path, change))
}

/// The same, for code that already holds the window's state and so cannot call `with`.
fn save(private: bool, path: &std::path::Path, change: impl FnOnce(&mut Store)) -> bool {
    if private {
        ANSWERS.with_borrow_mut(|answers| change(answers.get_or_insert_with(Store::default)));
        return true;
    }
    let mut merged = None;
    let saved = store::update(path, |text| {
        let mut disk = Store::parse(&text);
        change(&mut disk);
        let text = disk.serialize();
        merged = Some(disk);
        text
    });
    // Even when saving failed, this window keeps the answer it was given.
    if let Some(merged) = merged {
        ANSWERS.with_borrow_mut(|answers| *answers = Some(merged));
    }
    if saved.is_err() {
        log::write(Level::Warn, Event::SaveFailed { file: FILE });
    }
    saved.is_ok()
}

impl App {
    /// This window's answers, read from the file when no request has needed them yet.
    fn answers(&self) -> Store {
        ANSWERS.with_borrow(|answers| answers.clone()).unwrap_or_else(|| {
            let text = if self.private {
                String::new()
            } else {
                store::read(&self.data_dir.join(FILE)).unwrap_or_default()
            };
            Store::parse(&text)
        })
    }

    /// The rows of the permissions page: the policy, then one row for each site with
    /// saved answers, which forgets them when clicked.
    pub(super) fn permission_rows(&self) -> Vec<(u16, String, Row, usize)> {
        let row = |id, text: String, kind| (id, text, kind, 0);
        let info = |text: &str| row(0, text.to_string(), Row::Info);
        let mut rows = vec![info("Websites ask each time until you answer")];
        if self.private {
            rows.push(info("A private window keeps answers only until it closes"));
        }
        let answers = self.answers();
        let sites = answers.origins();
        if sites.is_empty() {
            rows.push(info("No saved answers"));
            return rows;
        }
        rows.push(row(PERMISSION_FORGET_ALL, "Forget all permissions".into(), Row::Link));
        for (index, site) in sites.iter().enumerate() {
            let saved: Vec<String> = answers
                .entries_for(site)
                .iter()
                .map(|(k, d)| format!("{}: {}", k.name(), d.name()))
                .collect();
            let summary =
                if saved.len() <= 2 { saved.join(", ") } else { format!("{} saved answers", saved.len()) };
            rows.push((PERMISSION_FORGET_SITE, format!("{site}\t{summary}"), Row::Link, index));
        }
        rows
    }

    /// Forgets all saved answers, or those of the site the row `control` shows. The site is
    /// read from the row itself: another window may have changed the list since the row was
    /// drawn, and a place in the list could then name a different site.
    pub(super) fn permission_action(&mut self, command: u16, control: HWND) {
        // The row's name is `site: camera: allow, ...`; the site ends at the first ": ".
        let shown = self.window_text(control);
        let site = shown.split(": ").next().filter(|s| !s.is_empty()).map(str::to_string);
        let path = self.data_dir.join(FILE);
        let private = self.private;
        match command {
            PERMISSION_FORGET_ALL => save(private, &path, Store::clear),
            PERMISSION_FORGET_SITE if let Some(site) = site => save(private, &path, |store| {
                store.remove_origin(&site);
            }),
            _ => return,
        };
        self.sync_settings();
    }
}
