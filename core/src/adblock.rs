use std::collections::HashSet;

use ::adblock::{
    Engine,
    lists::{FilterFormat, FilterSet, ParseOptions},
    request::Request,
};
use url::Url;

/// Source text of one filter list.
pub enum FilterList<'a> {
    /// ABP / uBO style (EasyList, EasyPrivacy, custom rules).
    Standard(&'a str),
    /// `0.0.0.0 host` lines.
    Hosts(&'a str),
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Stats {
    pub blocked: u64,
    pub allowed: u64,
}

pub struct Blocker {
    engine: Engine,
    allowed_sites: HashSet<String>,
    pub stats: Stats,
}

impl Blocker {
    /// Parses lists. Slow for large lists: call off the UI thread.
    pub fn new(lists: &[FilterList]) -> Self {
        let mut set = FilterSet::new(false);
        for list in lists {
            let (text, format) = match list {
                FilterList::Standard(t) => (t, FilterFormat::Standard),
                FilterList::Hosts(t) => (t, FilterFormat::Hosts),
            };
            let options = ParseOptions { format, ..Default::default() };
            set.add_filter_list(text.to_string(), options);
        }
        Self::with_engine(Engine::new_with_filter_set(set))
    }

    /// Restores an engine saved by [`Blocker::serialize`]. `None` if the data
    /// is corrupt or from an incompatible version: rebuild from the lists then.
    pub fn deserialize(data: &[u8]) -> Option<Self> {
        let mut engine = Engine::default();
        engine.deserialize(data).ok()?;
        Some(Self::with_engine(engine))
    }

    fn with_engine(engine: Engine) -> Self {
        Self { engine, allowed_sites: HashSet::new(), stats: Stats::default() }
    }

    pub fn serialize(&self) -> Vec<u8> {
        self.engine.serialize()
    }

    /// Disables blocking on a site and its subdomains.
    pub fn allow_site(&mut self, host: &str) {
        self.allowed_sites.insert(host.to_ascii_lowercase());
    }

    pub fn disallow_site(&mut self, host: &str) {
        self.allowed_sites.remove(&host.to_ascii_lowercase());
    }

    /// `page_url` is the top-level or frame document making the request.
    /// `resource_type` uses adblock names: `script`, `image`, `xhr`, ...
    /// Unparseable requests are allowed, so a parser gap never breaks a page.
    pub fn should_block(&mut self, url: &str, page_url: &str, resource_type: &str, method: &str) -> bool {
        let block = !self.site_allowed(page_url)
            && Request::new(url, page_url, resource_type, method)
                .is_ok_and(|r| self.engine.check_network_request(&r).should_block());
        if block {
            self.stats.blocked += 1;
        } else {
            self.stats.allowed += 1;
        }
        block
    }

    fn site_allowed(&self, page_url: &str) -> bool {
        if self.allowed_sites.is_empty() {
            return false;
        }
        let Ok(url) = Url::parse(page_url) else { return false };
        let mut host = url.host_str();
        while let Some(h) = host {
            if self.allowed_sites.contains(h) {
                return true;
            }
            host = h.split_once('.').map(|(_, parent)| parent);
        }
        false
    }
}
