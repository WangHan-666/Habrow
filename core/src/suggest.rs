//! Address bar suggestions from pages already visited. Nothing typed leaves the computer.

use std::collections::HashMap;

use crate::{history::History, settings::Shortcut};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Suggestion {
    pub url: String,
    pub title: String,
}

/// A shortcut counts like this many visits.
const SHORTCUT_WEIGHT: u32 = 3;

struct Found<'a> {
    title: &'a str,
    visits: u32,
    last: u64,
}

/// The address as people type it.
fn bare(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    rest.strip_prefix("www.").unwrap_or(rest)
}

/// Web pages containing every typed word, best first: addresses that start with
/// what was typed, then titles with a word that does, then the rest. Within a
/// group the most visited and then the most recent come first.
pub fn suggest(history: &History, shortcuts: &[Shortcut], typed: &str, limit: usize) -> Vec<Suggestion> {
    let typed = typed.trim().to_lowercase();
    let words: Vec<&str> = typed.split_whitespace().collect();
    let Some(&first) = words.first() else { return Vec::new() };

    let mut pages: HashMap<&str, Found> = HashMap::new();
    for s in shortcuts {
        pages.insert(&s.url, Found { title: &s.title, visits: SHORTCUT_WEIGHT, last: 0 });
    }
    // Oldest first, so the latest title wins.
    for v in &history.visits {
        let page = pages.entry(&v.url).or_insert(Found { title: "", visits: 0, last: 0 });
        page.visits += 1;
        page.last = page.last.max(v.time);
        if !v.title.is_empty() {
            page.title = &v.title;
        }
    }

    let mut ranked: Vec<_> = pages
        .into_iter()
        .filter_map(|(url, page)| {
            let (lower_url, title) = (url.to_lowercase(), page.title.to_lowercase());
            if !words.iter().all(|w| lower_url.contains(w) || title.contains(w)) {
                return None;
            }
            let group = if bare(&lower_url).starts_with(bare(&typed)) || lower_url.starts_with(&typed) {
                0
            } else if title.split_whitespace().any(|w| w.starts_with(first)) {
                1
            } else {
                2
            };
            Some(((group, u32::MAX - page.visits, u64::MAX - page.last), url, page.title))
        })
        .collect();
    ranked.sort_unstable();
    ranked
        .into_iter()
        .take(limit)
        .map(|(_, url, title)| Suggestion { url: url.into(), title: title.into() })
        .collect()
}
