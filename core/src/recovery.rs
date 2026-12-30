//! What to do when a page's renderer dies. Reloading brings most pages back, but a page
//! that dies again and again would keep the browser busy for good, so it stops.

use crate::logging::Time;

/// Reloads allowed inside one window, and the window's length in seconds.
const MAX_RELOADS: usize = 2;
const WINDOW: Time = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// The page is reloaded; it failed too rarely to worry about.
    Reload,
    /// The page keeps failing. The user decides what happens now.
    TellUser,
}

#[derive(Debug, Default)]
pub struct Recovery {
    /// When the renderer failed, in seconds.
    failures: Vec<Time>,
}

impl Recovery {
    /// Counts a failure at `now` (seconds since 1970) and says what to do. A failure is
    /// forgotten once it is [`WINDOW`] seconds old; [`MAX_RELOADS`] reloads are allowed
    /// while the others are younger than that.
    pub fn failed(&mut self, now: Time) -> Action {
        self.failures.retain(|&time| now.saturating_sub(time) < WINDOW);
        if self.failures.len() >= MAX_RELOADS {
            return Action::TellUser;
        }
        self.failures.push(now);
        Action::Reload
    }

    /// A navigation of the page ended well, so earlier failures no longer count.
    pub fn reset(&mut self) {
        self.failures.clear();
    }
}
