//! The Ad blocker page of the settings, the custom rules and the per-site controls.

use std::{
    path::Path,
    sync::mpsc,
    time::{SystemTime, UNIX_EPOCH},
};

use browser_core::{
    adblock::{Stats, rules_in, site_host},
    logging::{Event, Level},
    rules::{self, EASYPRIVACY, LISTS, ListStatus},
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::core::HSTRING;

use super::*;

/// A switch for one list, in the order of `rules::LISTS`: this id plus the list's index.
pub(super) const ADBLOCK_LIST: u16 = 310;
pub(super) const ADBLOCK_EDIT_RULES: u16 = 313;
pub(super) const ADBLOCK_CLEAR_RULES: u16 = 314;
pub(super) const ADBLOCK_PAUSE_SITE: u16 = 315;
pub(super) const ADBLOCK_FORGET_SITE: u16 = 316;

/// What a new `custom.txt` starts with: comments only, so it holds no rule until edited.
const CUSTOM_HEADER: &str = "! Habrow custom rules: one rule per line. For example:\n\
                             ! ||ads.example^    blocks every address at this host\n\
                             ! ##.ad-banner      hides elements with this class\n\
                             ! @@||example.com^  exempts this host from every rule\n";

thread_local! {
    /// How a rebuilt engine reaches the window: the channel `run` made and the window to wake.
    static HANDOVER: RefCell<Option<(mpsc::Sender<Delivery>, isize)>> = const { RefCell::new(None) };
    /// Counts rebuilds, so that an engine built from an older state of the lists than one
    /// already in use is dropped when it arrives late.
    static GENERATION: Cell<u64> = const { Cell::new(0) };
    /// `custom.txt` and `lists.txt` as last seen, so that only a real change causes a reload.
    static SEEN: Cell<Option<[(u64, u64); 2]>> = const { Cell::new(None) };
}

/// An engine on its way to the window, with the number of the rebuild that made it.
pub type Delivery = (u64, Blocker);

/// The number of the rebuild under way: each is one higher than the last.
pub fn generation() -> u64 {
    GENERATION.set(GENERATION.get() + 1);
    GENERATION.get()
}

/// Whether a delivery is at least as new as the one in use; the newest becomes the one in use.
pub fn takes(delivered: u64) -> bool {
    let fresh = delivered >= GENERATION.get();
    GENERATION.set(delivered.max(GENERATION.get()));
    fresh
}

/// Remembers how to hand a rebuilt engine to this window. Called once by `run`.
pub fn handover(sender: mpsc::Sender<Delivery>, window: isize) {
    HANDOVER.with_borrow_mut(|h| *h = Some((sender, window)));
}

/// Writes an event of the filter loader, which runs on a thread of its own.
pub fn log_filters(level: Level, event: Event) {
    super::log::write(level, event);
}

/// [`generic_css`] for names the page reported after loading.
/// The rules count as hidden only when `count` is set: the page is asked twice while it
/// loads, and the second pass mostly repeats the first.
pub fn hidden_css(cosmetic: &Cosmetic, report: &str, count: bool) -> String {
    let css = generic_css(cosmetic, report);
    if count && !css.is_empty() {
        note_hidden(rules_in(&css));
    }
    css
}

/// The same for a message the page posted with `OBSERVER_SCRIPT`, which names no page: the
/// rules are looked up for `url` first. The message is checked before anything is done with it.
pub fn live_css(url: &str, report: &str) -> String {
    cosmetic(url).map_or_else(String::new, |cosmetic| hidden_css(&cosmetic, report, true))
}

/// Counts the cosmetic rules a page was given, for the statistics.
pub fn note_hidden(count: usize) {
    BLOCKER.with_borrow_mut(|b| {
        if let Some(b) = b.as_mut() {
            b.note_hidden(count);
        }
    });
}

/// Asks before the custom rules are removed; `App::clear_custom_rules` runs after "Yes". Runs
/// while the window's state is not borrowed, because the message box has a loop of its own.
pub fn confirm_clear_rules(window: HWND) {
    // SAFETY: a standard message box on a window that lives as long as this process.
    let answer = unsafe {
        MessageBoxW(
            Some(window),
            w!("Remove all your custom rules?\n\n\
                Sites you turned blocking off for stay off."),
            w!("Remove custom rules"),
            MB_YESNO | MB_DEFBUTTON2 | MB_ICONWARNING,
        )
    };
    if answer == IDYES {
        with(|app| app.clear_custom_rules());
    }
}

/// Size and modification time of a file, to tell a changed one from an unchanged one cheaply.
/// Both zero when it does not exist.
fn signature(path: &Path) -> (u64, u64) {
    let Ok(meta) = std::fs::metadata(path) else { return (0, 0) };
    let time = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos() as u64);
    (meta.len(), time)
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

impl App {
    /// The rows of the "Ad blocker" page, for `pages::rows`.
    pub(super) fn adblock_rows(&self) -> Vec<(u16, String, Row, usize)> {
        let info = |text: String| (0, text, Row::Info, 0);
        let enabled = self.lists_enabled();
        let status = self.list_status();
        let now = now();
        let stats = BLOCKER.with_borrow(|b| b.as_ref().map(|b| (b.stats, b.trackers, b.hidden)));
        let count = |value: fn((Stats, u64, u64)) -> u64| match stats {
            Some(s) => value(s).to_string(),
            None => "...".to_string(),
        };
        let mut rows = vec![
            (TOGGLE_ADBLOCK, "Block ads and trackers".to_string(), Row::Switch(self.settings.adblock), 0),
            // A request that both lists match is a tracker, so the ads are the other blocked ones.
            info(format!("Ads blocked\t{}", count(|s| s.0.blocked.saturating_sub(s.1)))),
            info(if enabled[EASYPRIVACY] {
                format!("Trackers blocked\t{}", count(|s| s.1))
            } else {
                "Trackers blocked\tEasyPrivacy is off".to_string()
            }),
            info(format!("Hidden page elements\t{}", count(|s| s.2))),
        ];
        for (index, list) in LISTS.iter().enumerate() {
            let mine = status.iter().find(|s| s.name == list.name);
            let text = rules::describe(mine, *list, enabled[index], now);
            rows.push((
                ADBLOCK_LIST + index as u16,
                format!("{}\t{text}", list.title),
                Row::Switch(enabled[index]),
                index,
            ));
        }
        rows.push((ADBLOCK_EDIT_RULES, "Edit custom rules".into(), Row::Link, 0));
        rows.push((ADBLOCK_CLEAR_RULES, "Remove custom rules".into(), Row::Link, 0));
        rows.extend(self.site_rows());
        rows
    }

    /// The active tab's site, if it is a web page: whether it is protected, and what can be done.
    fn site_rows(&self) -> Vec<(u16, String, Row, usize)> {
        let Some(tab) = self.tabs.get(self.active).filter(|t| !t.settings) else { return Vec::new() };
        let url = tab.page.borrow().url.clone();
        let Some(host) = site_host(&url) else { return Vec::new() };
        let state = BLOCKER.with_borrow(|b| b.as_ref().map(|b| (b.site_allowed(&url), b.site_paused(&url))));
        let Some((off, paused)) = state else { return Vec::new() };
        let link = |id, text: &str| (id, text.to_string(), Row::Link, 0);
        let mut rows = vec![(0, format!("This site\t{host}: {}", protection(off, paused)), Row::Info, 0)];
        if paused {
            rows.push(link(ADBLOCK_PAUSE_SITE, "Resume blocking on this site"));
        } else if !off {
            rows.push(link(ADBLOCK_PAUSE_SITE, "Pause on this site"));
        }
        rows.push(link(
            ADBLOCK_FORGET_SITE,
            if off { "Turn on for this site" } else { "Turn off for this site" },
        ));
        rows
    }

    /// The commands of the Ad blocker page. `index` is the list of a switch, else unused.
    pub(super) fn adblock_action(&mut self, command: u16, index: usize) {
        match command {
            ADBLOCK_LIST => self.toggle_list(index),
            ADBLOCK_EDIT_RULES => self.edit_custom_rules(),
            ADBLOCK_PAUSE_SITE => self.toggle_pause(),
            // The same action as the shield button and Ctrl+Shift+A, so the site is turned
            // off for good exactly the way it always was. Called directly: a command posted
            // from inside the state would be dropped.
            ADBLOCK_FORGET_SITE => {
                self.toggle_site();
                return;
            }
            // Asked for outside the window's state, in `confirm_clear_rules`.
            ADBLOCK_CLEAR_RULES => {}
            _ => {}
        }
        self.sync_settings();
        self.refresh();
    }

    /// The last state of each list, written by the loader after every load.
    fn list_status(&self) -> Vec<ListStatus> {
        store::read(&self.data_dir.join("filters").join("status.txt"))
            .map(|t| rules::parse_status(&t))
            .unwrap_or_default()
    }

    /// The lists that are switched on, in the order of `rules::LISTS`; all of them if the
    /// setting cannot be read just now. For showing the page.
    fn lists_enabled(&self) -> Vec<bool> {
        let names: Vec<&str> = LISTS.iter().map(|l| l.name).collect();
        store::read(&self.lists_file())
            .map_or_else(|| vec![true; LISTS.len()], |t| rules::parse_enabled(&t, &names))
    }

    fn lists_file(&self) -> PathBuf {
        self.data_dir.join("filters").join("lists.txt")
    }

    /// Switches a list on or off and makes the engine follow.
    fn toggle_list(&mut self, index: usize) {
        if index >= LISTS.len() {
            return;
        }
        let names: Vec<&str> = LISTS.iter().map(|l| l.name).collect();
        let path = self.lists_file();
        // Read strictly: a guess could overwrite another list's saved setting.
        let Some(text) = store::read(&path) else {
            error_box("Could not read the filter list settings. Try again.");
            return;
        };
        let mut enabled = rules::parse_enabled(&text, &names);
        enabled[index] = !enabled[index];
        if let Err(error) = store::write(&path, &rules::serialize_enabled(&names, &enabled)) {
            error_box(&format!("Could not save the filter list setting: {error}"));
            return;
        }
        self.rebuild();
    }

    /// Pauses blocking on the active tab's site until the engine is next loaded, or resumes it.
    fn toggle_pause(&mut self) {
        let Some(tab) = self.tabs.get(self.active).filter(|t| !t.settings) else { return };
        let url = tab.page.borrow().url.clone();
        let Some(host) = site_host(&url) else { return };
        BLOCKER.with_borrow_mut(|b| {
            if let Some(b) = b.as_mut() {
                if b.site_paused(&url) {
                    b.resume_site(&host);
                } else {
                    b.pause_site(&host);
                }
            }
        });
        // The page has to show its elements, or hide them, according to the new state.
        if let Some(tab) = self.tabs.get(self.active).filter(|t| t.view.is_some()) {
            crate::web::ours(&tab.page);
            // SAFETY: a call on the view this tab owns, which outlives the call.
            let _ = unsafe { tab.view.as_ref().map(|view| view.Reload()) };
        }
    }

    /// Empties the custom rules. The user agreed in `confirm_clear_rules`.
    fn clear_custom_rules(&mut self) {
        let path = self.data_dir.join("filters").join("custom.txt");
        if let Err(error) = store::write(&path, CUSTOM_HEADER) {
            error_box(&format!("Could not save the custom rules: {error}"));
            return;
        }
        self.rebuild();
        self.sync_settings();
        self.refresh();
    }

    /// Opens `custom.txt` in the program the user has for text files, creating it first.
    fn edit_custom_rules(&self) {
        let path = self.data_dir.join("filters").join("custom.txt");
        if store::read(&path).is_some_and(|t| t.is_empty()) {
            let _ = store::write(&path, CUSTOM_HEADER);
        }
        let file = HSTRING::from(path.as_os_str());
        // SAFETY: the shell is asked to open a file of this user with its usual program. The
        // arguments are copied by the call and nothing of ours outlives it.
        let opened = unsafe { ShellExecuteW(None, w!("open"), &file, None, None, SW_SHOWNORMAL) };
        if opened.0 as isize <= 32 {
            error_box(&format!("Could not open the custom rules. The file is here:\n\n{}", path.display()));
        }
    }

    /// Picks up custom rules edited in another program and lists switched in another window.
    /// Meant for when this window becomes active again: a file that did not change does nothing.
    pub(super) fn reload_lists(&mut self) {
        let dir = self.data_dir.join("filters");
        let files = [signature(&dir.join("custom.txt")), signature(&dir.join("lists.txt"))];
        if SEEN.replace(Some(files)).is_some_and(|old| old != files) {
            self.rebuild();
        }
    }

    /// Builds the engine again in the background, from the lists as they are now. It arrives
    /// like the first one, through `ENGINE_READY`, which also forgets sites paused for now.
    fn rebuild(&self) {
        let Some((send, target)) = HANDOVER.with_borrow(|h| h.as_ref().map(|(s, t)| (s.clone(), *t))) else {
            return;
        };
        let dir = self.data_dir.join("filters");
        let files = [signature(&dir.join("custom.txt")), signature(&dir.join("lists.txt"))];
        let built = generation();
        std::thread::spawn(move || {
            crate::filters::reload(dir, move |blocker| {
                if send.send((built, blocker)).is_ok() {
                    // SAFETY: `target` was this process's main window when `run` stored it. If
                    // it has been closed since, the post fails and nothing else happens.
                    let _ = unsafe {
                        PostMessageW(Some(HWND(target as *mut _)), ENGINE_READY, WPARAM(0), LPARAM(0))
                    };
                }
            });
        });
        SEEN.set(Some(files));
    }
}

/// "protected", "off" for good, or "off until restart": for good wins when both are true.
fn protection(off: bool, paused: bool) -> &'static str {
    if off {
        "off"
    } else if paused {
        "off until restart"
    } else {
        "protected"
    }
}
