use std::collections::HashSet;

use ::adblock::{
    Engine,
    lists::{FilterFormat, FilterSet, ParseOptions},
    request::Request,
    resources::{PermissionMask, Resource},
};
use url::Url;

/// Source text of one filter list.
pub enum FilterList<'a> {
    /// ABP / uBO style (EasyList, EasyPrivacy, custom rules).
    Standard(&'a str),
    /// `0.0.0.0 host` lines.
    Hosts(&'a str),
    /// One of uBlock Origin's own lists. Only these may use the scriptlets
    /// that can rewrite what a page receives.
    Ublock(&'a str),
}

/// uBlock Origin's scriptlets, see `core/resources/README.md`.
const SCRIPTLETS: &str = include_str!("../resources/ubo-scriptlets.json");
/// The permission the scriptlets that need a trusted list carry.
const TRUSTED: u8 = 1;
/// Where scriptlets run. Elsewhere only requests and elements are filtered.
const SCRIPTLET_HOSTS: [&str; 4] =
    ["www.youtube.com", "m.youtube.com", "music.youtube.com", "www.youtube-nocookie.com"];
/// What uBlock's `!#if` conditions may find true here.
const PLATFORM: [&str; 3] = ["env_chromium", "env_edge", "cap_user_stylesheet"];

/// `a && !b || c`, over [`PLATFORM`].
fn applies(condition: &str) -> bool {
    condition.split("||").any(|all| {
        all.split("&&").all(|term| {
            let term = term.trim();
            let (wanted, name) = term.strip_prefix('!').map_or((true, term), |name| (false, name.trim()));
            PLATFORM.contains(&name) == wanted
        })
    })
}

/// Drops the parts of a uBlock list meant for other browsers.
fn preprocess(list: &str) -> String {
    let mut branches = Vec::new();
    let mut kept = String::new();
    for line in list.lines() {
        if let Some(condition) = line.strip_prefix("!#if ") {
            branches.push(applies(condition));
        } else if line.starts_with("!#else") {
            if let Some(active) = branches.last_mut() {
                *active = !*active;
            }
        } else if line.starts_with("!#endif") {
            branches.pop();
        } else if branches.iter().all(|&active| active) {
            kept.push_str(line);
            kept.push('\n');
        }
    }
    kept
}

/// Rejects error pages and truncated downloads before they replace a good list.
pub fn looks_like_filter_list(text: &str) -> bool {
    (text.starts_with("[Adblock") || text.starts_with("! Title: uBlock")) && text.len() > 10_000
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

/// Parameters for DevTools' `Runtime.evaluate`, which runs `script` without
/// counting as a click. WebView2's `ExecuteScript` does count as one, and a
/// page could then open popups nobody asked for.
pub fn evaluation(script: &str) -> String {
    serde_json::json!({ "expression": script, "returnByValue": true, "userGesture": false }).to_string()
}

/// The value in the answer to [`evaluation`], as JSON; empty if there is none.
pub fn evaluated(answer: &str) -> String {
    let answer = serde_json::from_str::<serde_json::Value>(answer).unwrap_or_default();
    let value = &answer["result"]["value"];
    if value.is_null() { String::new() } else { value.to_string() }
}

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
            let mut options = ParseOptions::default();
            let text = match list {
                FilterList::Standard(text) => text.to_string(),
                FilterList::Hosts(text) => {
                    options.format = FilterFormat::Hosts;
                    text.to_string()
                }
                FilterList::Ublock(text) => {
                    options.permissions = PermissionMask::from_bits(TRUSTED);
                    preprocess(text)
                }
            };
            set.add_filter_list(text, options);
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

    fn with_engine(mut engine: Engine) -> Self {
        // Not part of the saved engine. A test checks that the file parses.
        engine.use_resources(serde_json::from_str::<Vec<Resource>>(SCRIPTLETS).unwrap_or_default());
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
        // Procedural filters are not run; scriptlets come from `document_script`.
        Some(Cosmetic {
            css: hide(found.hide_selectors),
            exceptions: found.exceptions,
            generic: !found.generichide,
        })
    }

    /// JavaScript that must run before a page's own, or empty. It does
    /// something only on [`SCRIPTLET_HOSTS`] that are not allowed.
    pub fn document_script(&self) -> String {
        let mut script = String::new();
        for host in SCRIPTLET_HOSTS {
            let url = format!("https://{host}/");
            if self.site_allowed(&url) {
                continue;
            }
            let injected = self.engine.url_cosmetic_resources(&url).injected_script;
            if !injected.is_empty() {
                script.push_str(&format!(
                    "if(location.hostname==='{host}'){{\nconst scriptletGlobals={{}};\n{injected}}}\n"
                ));
            }
        }
        if script.is_empty() { script } else { format!("(()=>{{\n{script}}})()") }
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
