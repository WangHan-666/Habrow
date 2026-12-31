//! The settings page, which also holds the downloads and history lists.

use browser_core::{
    browsing::format_size,
    settings::{Dns, Search, Theme},
};
use windows::Win32::{
    Foundation::{FILETIME, SYSTEMTIME},
    System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime},
    UI::WindowsAndMessaging::*,
};
use windows::core::w;

use super::history::{CLEAR_DAY, CLEAR_HOUR};
use super::*;

// The sidebar buttons are numbered from `SECTION`, one per section: they must stay clear of
// every other command id (the tab menu starts at 160, the feature pages at 300).
const _: () = assert!(SECTION >= 220 && SECTION + (SECTIONS.len() as u16) < 300);

pub const SECTIONS: [&str; 12] = [
    "Ad blocker",
    "Appearance",
    "Search engine",
    "Performance",
    "Site permissions",
    "Downloads",
    "History",
    "Bookmarks",
    "Secure DNS",
    "Keyboard shortcuts",
    "About",
    "Startup",
];
/// In the order of `SECTIONS`.
const SECTION_ICONS: [&str; SECTIONS.len()] = [
    glyph::SHIELD,
    glyph::APPEARANCE,
    glyph::SEARCH,
    glyph::SPEED,
    glyph::LOCK,
    glyph::DOWNLOAD,
    glyph::HISTORY,
    glyph::STAR,
    glyph::GLOBE,
    glyph::KEYBOARD,
    glyph::INFO,
    glyph::HOME,
];
pub const PERMISSIONS_SECTION: usize = 4;
pub const DOWNLOADS_SECTION: usize = 5;
pub const HISTORY_SECTION: usize = 6;
pub const BOOKMARKS_SECTION: usize = 7;
const DNS_SECTION: usize = 8;
pub const SHORTCUTS_SECTION: usize = 9;
/// Last, so that the sections before it keep their numbers.
pub const STARTUP_SECTION: usize = 11;

/// The address shown for a section, which can also be typed.
pub fn url(section: usize) -> &'static str {
    match section {
        DOWNLOADS_SECTION => "habrow://downloads",
        HISTORY_SECTION => "habrow://history",
        BOOKMARKS_SECTION => "habrow://bookmarks",
        _ => "habrow://settings",
    }
}

pub fn section_of(input: &str) -> Option<usize> {
    [0, DOWNLOADS_SECTION, HISTORY_SECTION, BOOKMARKS_SECTION].into_iter().find(|&s| url(s) == input)
}

/// One visited page as a row: `title<TAB>time`.
fn visit_row(v: &browser_core::history::Visit) -> (u16, String, Row, usize) {
    let title = if v.title.is_empty() { &v.url } else { &v.title };
    let title: String = title.chars().take(70).collect();
    (HISTORY_ROW, format!("{}\t{}", title.replace('\t', " "), local_time(v.time)), Row::Link, 0)
}

/// `seconds` since 1970 as local "2026-12-28 17:03".
pub(super) fn local_time(seconds: u64) -> String {
    // FILETIME counts 100 ns steps since 1601.
    let ticks = (seconds + 11_644_473_600) * 10_000_000;
    let file = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
    let (mut utc, mut local) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    unsafe {
        if FileTimeToSystemTime(&file, &mut utc).is_err()
            || SystemTimeToTzSpecificLocalTime(None, &utc, &mut local).is_err()
        {
            return String::new();
        }
    }
    let t = local;
    format!("{}-{:02}-{:02} {:02}:{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute)
}

impl App {
    pub(super) fn open_settings(&mut self, section: usize) {
        if section != self.section {
            self.section = section;
            self.scroll = 0;
            let _ = unsafe { SetWindowTextW(self.search, w!("")) };
        }
        match self.tabs.iter().position(|t| t.settings) {
            Some(index) if index != self.active => self.activate(index),
            Some(_) => {}
            None => {
                self.new_tab(String::new(), None);
                if let Some(tab) = self.tabs.get_mut(self.active) {
                    tab.settings = true;
                }
            }
        }
        if let Some(tab) = self.tabs.get_mut(self.active) {
            tab.title = if matches!(section, DOWNLOADS_SECTION | HISTORY_SECTION | BOOKMARKS_SECTION) {
                SECTIONS[section].into()
            } else {
                "Settings".into()
            };
        }
        self.sync_settings();
        self.shown_address.clear();
        self.refresh();
        self.layout();
    }

    pub(super) fn on_page(&self, section: usize) -> bool {
        self.section == section && self.tabs.get(self.active).is_some_and(|t| t.settings)
    }

    /// The rows of the current section and, for lists, which entry each one is.
    fn rows(&self) -> Vec<(u16, String, Row, usize)> {
        let s = &self.settings;
        let row = |id, text: String, kind| (id, text, kind, 0);
        let info = |text: &str| row(0, text.to_string(), Row::Info);
        match self.section {
            0 => self.adblock_rows(),
            1 => Theme::ALL
                .into_iter()
                .zip(THEME..)
                .map(|(t, id)| row(id, t.name().into(), Row::Choice(t == s.theme)))
                .collect(),
            2 => Search::ALL
                .into_iter()
                .zip(SEARCH_WITH..)
                .map(|(e, id)| row(id, e.name().into(), Row::Choice(e == s.search)))
                .collect(),
            3 => vec![
                row(TOGGLE_SUSPEND, "Pause tabs not used for 5 minutes".into(), Row::Switch(s.suspend)),
                info("Tabs that are loading or playing sound stay active"),
            ],
            DOWNLOADS_SECTION => {
                let mut rows = vec![row(OPEN_FOLDER, "Open downloads folder".into(), Row::Link)];
                for (i, d) in self.files.iter().enumerate().rev() {
                    let kind = match d.percent() {
                        Some(percent) => Row::Progress(percent),
                        None => Row::Link,
                    };
                    rows.push((DOWNLOAD_ROW, format!("{}\t{}", d.name(), d.describe()), kind, i));
                }
                if self.files.is_empty() {
                    rows.push(info("Files you download appear here"));
                }
                rows
            }
            HISTORY_SECTION => {
                let mut rows = vec![
                    row(CLEAR_HISTORY, "Clear all history".into(), Row::Link),
                    row(CLEAR_HOUR, "Clear last hour".into(), Row::Link),
                    row(CLEAR_DAY, "Clear last 24 hours".into(), Row::Link),
                ];
                let query = self.window_text(self.search);
                if query.trim().is_empty() {
                    // A heading per day, newest first, with that day's visits under it.
                    let day = |t: u64| {
                        local_time(t)
                            .bytes()
                            .take(10)
                            .filter(u8::is_ascii_digit)
                            .fold(0, |k, d| k * 10 + u64::from(d - b'0'))
                    };
                    for (_, first, count) in self.history.day_ranges(day) {
                        let time = self.history.visits[first].time;
                        rows.push((0, self.history_day(time), Row::Info, 0));
                        rows.extend((first..first + count).rev().map(|i| visit_row(&self.history.visits[i])));
                    }
                } else {
                    rows.extend(
                        self.history.search(&query).into_iter().map(|i| visit_row(&self.history.visits[i])),
                    );
                }
                // Only the "clear" rows: say whether there is nothing, or nothing found.
                if rows.len() == 3 {
                    let none = self.history.visits.is_empty();
                    rows.push(info(if none { "Pages you visit appear here" } else { "No matches" }));
                }
                rows
            }
            DNS_SECTION => {
                let mut rows: Vec<_> = Dns::ALL
                    .into_iter()
                    .zip(DNS_WITH..)
                    .map(|(d, id)| row(id, d.name().into(), Row::Choice(d == s.dns)))
                    .collect();
                if s.dns == Dns::Custom {
                    let server = if s.dns_template.is_empty() {
                        "no server given, the system resolver is used".to_string()
                    } else {
                        s.dns_template.clone()
                    };
                    rows.push(info(&format!("Custom server\t{server}")));
                }
                rows.push(info("Takes effect after you restart Habrow"));
                rows.push(info("If the secure DNS service cannot be reached, sites do not load"));
                rows.push(info("AdGuard DNS also blocks many ad domains"));
                rows
            }
            PERMISSIONS_SECTION => self.permission_rows(),
            BOOKMARKS_SECTION => self.bookmark_rows(),
            STARTUP_SECTION => self.startup_rows(),
            SHORTCUTS_SECTION => KEYS.lines().map(info).collect(),
            _ => vec![
                info(concat!("Habrow\t", env!("CARGO_PKG_VERSION"))),
                info("Web engine\tMicrosoft Edge WebView2"),
            ],
        }
    }

    pub(super) fn row_height(&self) -> i32 {
        self.scale(match self.section {
            SHORTCUTS_SECTION => 32,
            DOWNLOADS_SECTION => 56,
            HISTORY_SECTION | BOOKMARKS_SECTION => 40,
            _ => 52,
        })
    }

    /// Only the rows that fit are created; the mouse wheel moves through the rest.
    fn visible_rows(&self) -> usize {
        let mut area = RECT::default();
        let _ = unsafe { GetClientRect(self.window, &mut area) };
        let room = area.bottom - self.scale(STRIP + BAR + 72);
        (room / self.row_height()).max(1) as usize
    }

    pub(super) fn scroll_page(&mut self, rows: i32) {
        let max = self.rows().len().saturating_sub(self.visible_rows());
        let next = self.scroll.saturating_add_signed(rows as isize).min(max);
        if next != self.scroll {
            self.scroll = next;
            self.sync_settings();
            self.layout();
        }
    }

    /// Creates the page controls, or only repaints them if they are the same
    /// ones, so that a keyboard user keeps the focus after a change.
    pub(super) fn sync_settings(&mut self) {
        if !self.tabs.iter().any(|t| t.settings) {
            return;
        }
        let all = self.rows();
        let count = self.visible_rows();
        self.scroll = self.scroll.min(all.len().saturating_sub(count));
        let total = all.len();
        let rows: Vec<_> = all.into_iter().skip(self.scroll).take(count).collect();
        self.row_keys = rows.iter().map(|r| r.3).collect();
        let nav = (0..SECTIONS.len()).map(|i| SECTION + i as u16);
        let ids: Vec<u16> = nav.chain(rows.iter().map(|r| r.0)).collect();
        let rebuilt = !self.page_controls.iter().map(|c| c.1).eq(ids.iter().copied());
        if rebuilt {
            for (control, _) in self.page_controls.drain(..) {
                PAINT.with_borrow_mut(|p| p.looks.remove(&(control.0 as isize)));
                let _ = unsafe { DestroyWindow(control) };
            }
            let style = WS_TABSTOP.0 | BS_PUSHBUTTON as u32;
            for id in ids {
                if let Ok(control) = self.child(w!("BUTTON"), w!(""), style, id) {
                    self.page_controls.push((control, id));
                }
            }
        }
        for (i, ((control, _), name)) in self.page_controls.iter().zip(SECTIONS).enumerate() {
            let role = Role::Nav { selected: i == self.section, icon: SECTION_ICONS[i] };
            self.look(*control, role, name, name);
        }
        for (i, ((control, _), (_, label, kind, _))) in
            self.page_controls.iter().skip(SECTIONS.len()).zip(&rows).enumerate()
        {
            let index = self.scroll + i;
            let role = Role::Row { kind: *kind, first: index == 0, last: index + 1 == total };
            let state = match kind {
                Row::Switch(true) => ", on",
                Row::Switch(false) => ", off",
                Row::Choice(true) => ", selected",
                _ => "",
            };
            self.look(*control, role, label, &format!("{}{state}", label.replace('\t', ": ")));
        }
        if rebuilt {
            self.layout();
        }
    }

    /// The list entry behind a row control.
    pub(super) fn row_key(&self, control: HWND) -> Option<usize> {
        let position = self.page_controls.iter().position(|c| c.0 == control)?;
        self.row_keys.get(position.checked_sub(SECTIONS.len())?).copied()
    }

    pub(super) fn download_summary(&self, index: usize) -> String {
        let d = &self.files[index];
        let size = if d.total > 0 { format_size(d.total) } else { String::new() };
        format!("{}  {size}", d.name())
    }
}
