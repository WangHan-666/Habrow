//! The history page: what to call a day above its visits, and clearing a stretch of time.

use super::{actions::now, *};

const SECONDS_PER_DAY: u64 = 24 * 60 * 60;

/// The row that forgets the last hour of visits.
pub(super) const CLEAR_HOUR: u16 = 320;
/// The row that forgets the last 24 hours of visits.
pub(super) const CLEAR_DAY: u16 = 321;

impl App {
    /// Forgets the visits of the last `hours`. Like every change to the list this is made
    /// to the saved history, so visits other windows have added since are covered as well.
    pub(super) fn history_clear_since(&mut self, hours: u64) {
        let since = now().saturating_sub(hours.saturating_mul(3600));
        self.edit_history(|history| {
            history.clear_since(since);
        });
    }

    /// "Today", "Yesterday" or "2026-12-28", for the heading over one day's visits.
    pub(super) fn history_day(&self, seconds: u64) -> String {
        // The first ten characters of the local time are the date.
        let date = |at: u64| pages::local_time(at).chars().take(10).collect::<String>();
        let day = date(seconds);
        let now = now();
        if day.is_empty() {
            day
        } else if day == date(now) {
            "Today".into()
        } else if day == date(now.saturating_sub(SECONDS_PER_DAY)) {
            "Yesterday".into()
        } else {
            day
        }
    }
}
