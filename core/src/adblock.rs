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

/// Rejects error pages and truncated downloads before they replace a good list.
pub fn looks_like_filter_list(text: &str) -> bool {
    text.starts_with("[Adblock") && text.len() > 10_000
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Stats {
    pub blocked: u64,
    pub allowed: u64,
}

/// Run in the page to list the class names and ids it uses, for the generic hiding rules.
pub const COLLECT_NAMES: &str = "(()=>{const c=new Set(),i=new Set();\
for(const e of document.querySelectorAll('[class],[id]')){\
if(e.id)i.add(e.id);for(const n of e.classList)c.add(n);\
if(c.size+i.size>20000)break}return{c:[...c],i:[...i]}})()";

/// A report larger than this comes from no ordinary page and is ignored.
const MAX_REPORT: usize = 1 << 20;

/// What to hide on one page.
pub struct Cosmetic {
    /// Rules for this site, ready for [`apply_script`]. May be empty.
    pub css: String,
    exceptions: HashSet<String>,
    generic: bool,
}

/// One rule each, so a selector the browser rejects does not take the others with it.
/// Braces would let a list add styles of its own, so such selectors are dropped.
fn hide(selectors: impl IntoIterator<Item = String>) -> String {
    selectors
        .into_iter()
        .filter(|s| !s.contains(['{', '}', '<']))
        .map(|s| s + "{display:none!important}\n")
        .collect()
}

/// Script that adds the rules to the page. A constructed style sheet, unlike a
/// `<style>` element, is not stopped by the page's content security policy.
pub fn apply_script(css: &str) -> String {
    let css = serde_json::Value::from(css);
    format!(
        "(()=>{{const s=new CSSStyleSheet();s.replaceSync({css});\
         document.adoptedStyleSheets=[...document.adoptedStyleSheets,s]}})()"
    )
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

    /// `source_url` is the document making the request (decides third-party),
    /// `top_url` the tab's page (decides the allowlist). `resource_type` uses
    /// adblock names: `script`, `image`, `xhr`, ...
    /// Unparseable requests are allowed, so a parser gap never breaks a page.
    pub fn should_block(
        &mut self,
        url: &str,
        source_url: &str,
        top_url: &str,
        resource_type: &str,
        method: &str,
    ) -> bool {
        let block = !self.site_allowed(top_url)
            && Request::new(url, source_url, resource_type, method)
                .is_ok_and(|r| self.engine.check_network_request(&r).should_block());
        if block {
            self.stats.blocked += 1;
        } else {
            self.stats.allowed += 1;
        }
        block
    }

    /// Element hiding for a page. `None` if nothing may be changed there.
    pub fn cosmetic(&self, page_url: &str) -> Option<Cosmetic> {
        let web = page_url.starts_with("https://") || page_url.starts_with("http://");
        if !web || self.site_allowed(page_url) {
            return None;
        }
        let found = self.engine.url_cosmetic_resources(page_url);
        // Scriptlets and procedural filters are not run.
        Some(Cosmetic {
            css: hide(found.hide_selectors),
            exceptions: found.exceptions,
            generic: !found.generichide,
        })
    }

    /// Generic rules matching the names [`COLLECT_NAMES`] returned. The page
    /// controls that text, so anything unexpected gives no rules.
    pub fn generic_css(&self, cosmetic: &Cosmetic, report: &str) -> String {
        if !cosmetic.generic || report.len() > MAX_REPORT {
            return String::new();
        }
        let Ok(report) = serde_json::from_str::<serde_json::Value>(report) else {
            return String::new();
        };
        let names = |key: &str| {
            report[key].as_array().into_iter().flatten().filter_map(|v| v.as_str()).collect::<Vec<_>>()
        };
        hide(self.engine.hidden_class_id_selectors(names("c"), names("i"), &cosmetic.exceptions))
    }

    pub fn site_allowed(&self, top_url: &str) -> bool {
        if self.allowed_sites.is_empty() {
            return false;
        }
        let Ok(url) = Url::parse(top_url) else { return false };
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
