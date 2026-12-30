//! The tabs a window had open, kept so that they can be opened again.

use crate::tabs::can_move;

/// Stops a damaged file from creating thousands of tabs.
pub const MAX_TABS: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Saved {
    pub url: String,
    pub title: String,
    pub pinned: bool,
    /// The tab that was being looked at.
    pub active: bool,
}

/// Only web pages are kept, not the new tab page or the browser's own pages.
pub fn keeps(url: &str) -> bool {
    !url.is_empty() && can_move(url)
}

pub fn serialize(tabs: &[Saved]) -> String {
    let mark = |on, letter| if on { letter } else { '-' };
    let mut text = String::new();
    for tab in tabs.iter().filter(|t| keeps(&t.url)).take(MAX_TABS) {
        let title = tab.title.replace(char::is_control, " ");
        let (pinned, active) = (mark(tab.pinned, 'p'), mark(tab.active, 'a'));
        text.push_str(&format!("{pinned}{active}\t{}\t{title}\n", tab.url));
    }
    text
}

/// Lines that are damaged or name anything but a web page are left out.
pub fn parse(text: &str) -> Vec<Saved> {
    let line = |line: &str| {
        let mut fields = line.splitn(3, '\t');
        let (marks, url, title) = (fields.next()?, fields.next()?, fields.next()?);
        keeps(url).then(|| Saved {
            url: url.to_string(),
            title: title.to_string(),
            pinned: marks.starts_with('p'),
            active: marks.ends_with('a'),
        })
    };
    text.lines().filter_map(line).take(MAX_TABS).collect()
}

/// Puts the tabs of several windows into one: pinned tabs first, one of them active.
pub fn merge(windows: impl IntoIterator<Item = Vec<Saved>>) -> Vec<Saved> {
    let mut tabs: Vec<Saved> = windows.into_iter().flatten().take(MAX_TABS).collect();
    tabs.sort_by_key(|t| !t.pinned);
    let mut active = false;
    for tab in &mut tabs {
        tab.active &= !active;
        active |= tab.active;
    }
    tabs
}
