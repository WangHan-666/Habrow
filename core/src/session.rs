//! What a window had open, as a small text file, so that it can be put back when a
//! window starts. Only web pages are kept: a session file must never be a way to open a
//! local file, to run script or to start the browser with options of its own.

use crate::tabs::can_move;

/// The version, in the first line of the file. A file with another one is not read.
pub const VERSION: u8 = 1;
/// Tabs a session keeps at most.
pub const MAX_TABS: usize = 200;
/// Characters of a tab's title that are kept.
pub const MAX_TITLE: usize = 512;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Saved {
    /// Empty for the new tab page.
    pub url: String,
    pub title: String,
    pub pinned: bool,
}

/// Where the window was. `rect` is `left, top, right, bottom` in screen pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Window {
    pub rect: Option<(i32, i32, i32, i32)>,
    pub maximized: bool,
}

/// The tabs of one window, in the order of its tab strip, and which one was in front.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Session {
    pub tabs: Vec<Saved>,
    pub active: usize,
    pub window: Window,
}

impl Session {
    pub fn is_empty(&self) -> bool {
        self.tabs.is_empty()
    }

    /// Reads a session file, or `None` when it does not start with the header line, so
    /// that nothing else is mistaken for a session. A damaged line is left out, never
    /// fatal: a tab whose address is not a web page, a line cut short, a window that does
    /// not add up. Tabs beyond [`MAX_TABS`] are forgotten and the active tab is kept in
    /// range, so what comes back can always be shown.
    pub fn parse(text: &str) -> Option<Session> {
        let mut lines = text.lines();
        if lines.next()? != header() {
            return None;
        }
        let mut session = Session::default();
        for line in lines {
            let mut fields = line.splitn(4, '\t');
            match fields.next().unwrap_or("") {
                "tab" => {
                    let (Some(state), Some(url), Some(title)) = (fields.next(), fields.next(), fields.next())
                    else {
                        continue;
                    };
                    let pinned = match state {
                        "pinned" => true,
                        "normal" => false,
                        _ => continue,
                    };
                    if session.tabs.len() < MAX_TABS && can_move(url) {
                        session.tabs.push(Saved { url: url.into(), title: clean(title), pinned });
                    }
                }
                "active" => session.active = fields.next().and_then(|n| n.parse().ok()).unwrap_or(0),
                "window" => {
                    let Some(rect) = fields.next().and_then(rect) else { continue };
                    session.window =
                        Window { rect: Some(rect), maximized: fields.next() == Some("maximized") };
                }
                _ => {}
            }
        }
        session.active = session.active.min(session.tabs.len().saturating_sub(1));
        Some(session)
    }

    /// The text [`Session::parse`] reads back. Every tab's address must pass `can_move`,
    /// as the others are not read; a title loses control characters, which would end its
    /// line early.
    pub fn serialize(&self) -> String {
        let mut text = header();
        text.push('\n');
        if let Some((left, top, right, bottom)) = self.window.rect {
            let state = if self.window.maximized { "maximized" } else { "normal" };
            text.push_str(&format!("window\t{left},{top},{right},{bottom}\t{state}\n"));
        }
        text.push_str(&format!("active\t{}\n", self.active));
        for tab in &self.tabs {
            let state = if tab.pinned { "pinned" } else { "normal" };
            text.push_str(&format!("tab\t{state}\t{}\t{}\n", tab.url, clean(&tab.title)));
        }
        text
    }

    /// One session out of those of the windows that are no longer open: their pinned tabs
    /// first, then the rest, each group in the order given. The tab that was in front in
    /// the last session with tabs is the active one, unless it did not fit. `own`, when
    /// the window that puts them back is placed already, is where that window is; else
    /// the last session's place.
    pub fn merge(sessions: impl IntoIterator<Item = Session>, own: Option<Window>) -> Session {
        let mut tabs = Vec::new();
        let mut active = 0;
        let mut last = Window::default();
        for session in sessions {
            if session.tabs.is_empty() {
                continue;
            }
            // Where the tab that was in front starts in the merged list, before the pinned
            // tabs move ahead of the others.
            active = tabs.len() + session.active.min(session.tabs.len() - 1);
            tabs.extend(session.tabs);
            last = session.window;
        }
        tabs.truncate(MAX_TABS);
        // Indexes move, so each tab is followed through the sort by its old index. The
        // active tab is not found, and 0 is taken, when it was cut off.
        let mut order: Vec<usize> = (0..tabs.len()).collect();
        order.sort_by_key(|&i| !tabs[i].pinned);
        Session {
            tabs: order.iter().map(|&i| tabs[i].clone()).collect(),
            active: order.iter().position(|&i| i == active).unwrap_or(0),
            window: own.unwrap_or(last),
        }
    }
}

fn header() -> String {
    format!("habrow session {VERSION}")
}

/// `left,top,right,bottom`, as far as it is a rectangle with an area. The sides are kept
/// apart by a difference that cannot overflow, as the file may hold anything.
fn rect(text: &str) -> Option<(i32, i32, i32, i32)> {
    let mut numbers = text.split(',').map(|n| n.parse::<i32>());
    let (left, top, right, bottom) =
        (numbers.next()?.ok()?, numbers.next()?.ok()?, numbers.next()?.ok()?, numbers.next()?.ok()?);
    let (width, height) = (right.checked_sub(left)?, bottom.checked_sub(top)?);
    (numbers.next().is_none() && width > 0 && height > 0).then_some((left, top, right, bottom))
}

/// Control characters become spaces: they would end the line, or be invisible in a title.
fn clean(title: &str) -> String {
    title.chars().map(|c| if c.is_control() { ' ' } else { c }).take(MAX_TITLE).collect()
}
