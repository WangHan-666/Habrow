//! Visited pages, newest last, stored as `time<TAB>url<TAB>title` lines.

pub const MAX_VISITS: usize = 2000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Visit {
    /// Seconds since 1970, UTC.
    pub time: u64,
    pub url: String,
    pub title: String,
}

#[derive(Debug, Default)]
pub struct History {
    pub visits: Vec<Visit>,
}

fn clean(title: &str) -> String {
    title.chars().map(|c| if c.is_control() { ' ' } else { c }).collect()
}

impl History {
    pub fn parse(text: &str) -> Self {
        let visits = text
            .lines()
            .filter_map(|line| {
                let mut parts = line.splitn(3, '\t');
                let time = parts.next()?.parse().ok()?;
                let url = parts.next()?.to_string();
                Some(Visit { time, url, title: parts.next()?.to_string() })
            })
            .collect();
        Self { visits }
    }

    pub fn serialize(&self) -> String {
        self.visits.iter().map(|v| format!("{}\t{}\t{}\n", v.time, v.url, v.title)).collect()
    }

    /// Only web pages are kept. Reloading a page updates its entry.
    pub fn record(&mut self, url: &str, title: &str, time: u64) -> bool {
        let web = url.starts_with("https://") || url.starts_with("http://");
        if !web || url.contains(char::is_control) {
            return false;
        }
        if self.visits.last().is_some_and(|v| v.url == url) {
            self.visits.pop();
        }
        self.visits.push(Visit { time, url: url.into(), title: clean(title) });
        if self.visits.len() > MAX_VISITS {
            self.visits.remove(0);
        }
        true
    }

    /// A page often names itself after it has loaded.
    pub fn retitle(&mut self, url: &str, title: &str) -> bool {
        match self.visits.iter_mut().rev().take(20).find(|v| v.url == url) {
            Some(visit) => {
                visit.title = clean(title);
                true
            }
            None => false,
        }
    }

    /// Indexes of matching visits, newest first.
    pub fn search(&self, query: &str) -> Vec<usize> {
        let query = query.trim().to_lowercase();
        (0..self.visits.len())
            .rev()
            .filter(|&i| {
                let v = &self.visits[i];
                query.is_empty()
                    || v.url.to_lowercase().contains(&query)
                    || v.title.to_lowercase().contains(&query)
            })
            .collect()
    }
}
