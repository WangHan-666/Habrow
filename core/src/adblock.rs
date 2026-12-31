use std::collections::HashSet;

use ::adblock::{
    Engine,
    lists::{FilterFormat, FilterSet, ParseOptions, RuleTypes},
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

/// Requests the engine decided about. `stats` is what the per page and session counters are
/// made of; what the blocked ones were is kept next to it in [`Blocker::trackers`] and
/// [`Blocker::hidden`].
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Stats {
    pub blocked: u64,
    pub allowed: u64,
}

/// Run in the page to list the class names and ids it uses, for the generic hiding rules.
/// It stops at 20 000 names, the most [`names_from_report`] accepts.
pub const COLLECT_NAMES: &str = "(()=>{const c=new Set(),i=new Set(),r=()=>c.size+i.size<20000;\
for(const e of document.querySelectorAll('[class],[id]')){\
if(!r())break;if(e.id&&r())i.add(e.id);for(const n of e.classList)if(r())c.add(n)}\
return{c:[...c],i:[...i]}})()";

/// Run in the page after the first generic pass. A page adds elements long after it has
/// loaded; this reports the class and id names that appear, so rules for them can be added.
/// It only reads `id` and `class` attributes: it changes nothing and reads no text. Names
/// collect into one set of at most 5 000 and are posted, as `{ "c": [...], "i": [...] }`, at
/// most once every 250 ms. It disconnects after 60 000 ms or 20 posts, whichever is first,
/// so a page that never stops changing cannot keep it busy for long.
pub const OBSERVER_SCRIPT: &str = "(()=>{const w=window.chrome&&window.chrome.webview;if(!w||typeof w.postMessage!=\"function\")return;\
const s=new Set(),E=e=>e&&e.nodeType===1,A=e=>{if(!E(e))return;\
if(e.id&&s.size<5000)s.add(\"i:\"+e.id);if(e.classList)for(const c of e.classList)if(s.size<5000)s.add(\"c:\"+c)};\
let t=0,n=0;const o=new MutationObserver(r=>{for(const m of r){\
if(m.type==\"attributes\"){A(m.target);continue}\
for(const e of m.addedNodes){A(e);if(E(e)&&s.size<5000)for(const x of e.querySelectorAll(\"[class],[id]\"))A(x)}}\
if(!t)t=setTimeout(f,250)});\
function f(){t=0;if(!s.size)return;const c=[],i=[];\
for(const k of s)(k[0]==\"i\"?i:c).push(k.slice(2));s.clear();\
try{w.postMessage({c,i})}catch(e){}if(++n>=20)q()}\
function q(){o.disconnect();clearTimeout(t);clearTimeout(u)}\
const u=setTimeout(q,60000);\
o.observe(document,{childList:true,subtree:true,attributes:true,attributeFilter:[\"class\",\"id\"]})})()";

/// A report larger than this comes from no ordinary page and is ignored.
const MAX_REPORT: usize = 1 << 20;
/// Names accepted in one report; the page's own collector stops here.
const MAX_NAMES: usize = 20_000;

/// What every rule written for a page ends with; counted for the statistics.
const HIDDEN: &str = "{display:none!important}\n";

/// What to hide on one page.
pub struct Cosmetic {
    /// Rules for this site, ready for [`apply_script`]. May be empty.
    pub css: String,
    exceptions: HashSet<String>,
    generic: bool,
    /// Rules in `css`.
    rules: usize,
}

impl Cosmetic {
    /// Rules in [`Cosmetic::css`]: what the page was given for this site.
    pub fn rule_count(&self) -> usize {
        self.rules
    }

    /// Whether the page may be given the generic rules, which depend on the class and id
    /// names it uses; a list can switch them off for a site.
    pub fn is_generic(&self) -> bool {
        self.generic
    }
}

/// Selectors that may be written into a style sheet. One rule each, so a selector the
/// browser rejects does not take the others with it. Braces would let a list add styles of
/// its own, and `<` could end a `<style>` element, so such selectors are dropped.
fn kept<'a>(selectors: impl IntoIterator<Item = &'a String>) -> impl Iterator<Item = &'a str> {
    // Nor a comment marker: it would comment out every rule after it in the same sheet.
    selectors.into_iter().map(String::as_str).filter(|s| !s.contains(['{', '}', '<']) && !s.contains("/*"))
}

fn sheet<'a>(selectors: impl IntoIterator<Item = &'a String>) -> String {
    kept(selectors).map(|s| format!("{s}{HIDDEN}")).collect()
}

/// Rules in a style sheet made by this module: what a page was given.
pub fn rules_in(css: &str) -> usize {
    css.matches(HIDDEN).count()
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

/// Class and id names from a report the page sent: the return value of [`COLLECT_NAMES`] or a
/// message from [`OBSERVER_SCRIPT`]. The page writes that text, so it must be an object whose
/// `c` and `i` are arrays of strings and nothing else, with at most [`MAX_NAMES`] names in
/// all; anything else is `None`. The same object sent as text, which is how WebView2 hands
/// over a string message, is accepted too, so either way of posting works. The names are only
/// looked up: a rule is returned for a name only if a list has one that starts with it, so the
/// page can never put its own text into the style sheet.
pub fn names_from_report(json: &str) -> Option<(Vec<String>, Vec<String>)> {
    if json.len() > MAX_REPORT {
        return None;
    }
    let mut report = serde_json::from_str::<serde_json::Value>(json).ok()?;
    if let serde_json::Value::String(inner) = &report {
        report = serde_json::from_str::<serde_json::Value>(inner).ok()?;
    }
    let serde_json::Value::Object(ref mut fields) = report else { return None };
    // Moved out of the parsed text, not copied: a page can send thousands of names.
    let mut names = |key: &str| -> Option<Vec<String>> {
        let serde_json::Value::Array(array) = fields.remove(key)? else { return None };
        array
            .into_iter()
            .map(|name| match name {
                serde_json::Value::String(name) => Some(name),
                _ => None,
            })
            .collect()
    };
    let (classes, ids) = (names("c")?, names("i")?);
    (classes.len() + ids.len() <= MAX_NAMES).then_some((classes, ids))
}

/// Parses lists into an engine. Slow for large lists: call off the UI thread.
pub fn engine(lists: &[FilterList]) -> Engine {
    let mut set = FilterSet::new(false);
    for list in lists {
        let (text, format) = match list {
            FilterList::Standard(t) => (t, FilterFormat::Standard),
            FilterList::Hosts(t) => (t, FilterFormat::Hosts),
        };
        let options = ParseOptions { format, ..Default::default() };
        set.add_filter_list(text.to_string(), options);
    }
    Engine::new_with_filter_set(set)
}

/// An engine from the privacy list alone, which [`Blocker`] asks about requests it already
/// blocks to tell trackers from ads. It only ever answers network requests, so the list's
/// cosmetic rules are not parsed for it.
pub fn tracker_engine(text: &str) -> Engine {
    let options = ParseOptions { rule_types: RuleTypes::NetworkOnly, ..Default::default() };
    let mut set = FilterSet::new(false);
    set.add_filter_list(text.to_owned(), options);
    Engine::new_with_filter_set(set)
}

/// Start of a saved [`Blocker`]: `HAB1`, then the size of the main engine as a little-endian
/// `u64`, the main engine, and the tracker engine if the blocker has one.
const CACHE_MAGIC: &[u8; 4] = b"HAB1";

pub struct Blocker {
    engine: Engine,
    /// EasyPrivacy alone, when that list is on. Consulted only for blocked requests.
    tracker_engine: Option<Engine>,
    allowed_sites: HashSet<String>,
    /// Off only until the engine is next loaded; see [`Blocker::pause_site`].
    paused_sites: HashSet<String>,
    pub stats: Stats,
    /// Blocked requests that the privacy list matches too. Part of `stats.blocked`, so the
    /// ones only the other lists matched, the ads, are `stats.blocked - trackers`.
    pub trackers: u64,
    /// Cosmetic rules given to pages.
    pub hidden: u64,
}

impl Blocker {
    /// Parses lists. Slow for large lists: call off the UI thread.
    pub fn new(lists: &[FilterList]) -> Self {
        Self::with_engines(engine(lists), None)
    }

    /// `main` decides what is blocked. `trackers`, if given, is asked about each blocked
    /// request to count the ones it matches in [`Blocker::trackers`]; it never blocks anything.
    pub fn with_engines(main: Engine, trackers: Option<Engine>) -> Self {
        Self {
            engine: main,
            tracker_engine: trackers,
            allowed_sites: HashSet::new(),
            paused_sites: HashSet::new(),
            stats: Stats::default(),
            trackers: 0,
            hidden: 0,
        }
    }

    /// Restores a blocker saved by [`Blocker::serialize`]. `None` if the data is corrupt or
    /// from an incompatible version of the engine: rebuild from the lists then.
    pub fn deserialize(data: &[u8]) -> Option<Self> {
        let rest = data.strip_prefix(CACHE_MAGIC)?;
        let size = usize::try_from(u64::from_le_bytes(rest.get(..8)?.try_into().ok()?)).ok()?;
        let start = 8usize.checked_add(size)?;
        let (main, rest) = (rest.get(8..start)?, rest.get(start..)?);
        let mut engine = Engine::default();
        engine.deserialize(main).ok()?;
        // The tracker engine is optional, so an empty remainder means there is none.
        let trackers = if rest.is_empty() {
            None
        } else {
            let mut trackers = Engine::default();
            trackers.deserialize(rest).ok()?;
            Some(trackers)
        };
        Some(Self::with_engines(engine, trackers))
    }

    pub fn serialize(&self) -> Vec<u8> {
        let mut data = Vec::new();
        let main = self.engine.serialize();
        data.extend_from_slice(CACHE_MAGIC);
        data.extend_from_slice(&(main.len() as u64).to_le_bytes());
        data.extend_from_slice(&main);
        if let Some(trackers) = &self.tracker_engine {
            data.extend_from_slice(&trackers.serialize());
        }
        data
    }

    /// Disables blocking on a site and its subdomains until the user turns it back on.
    pub fn allow_site(&mut self, host: &str) {
        self.allowed_sites.insert(host.to_ascii_lowercase());
    }

    pub fn disallow_site(&mut self, host: &str) {
        self.allowed_sites.remove(&host.to_ascii_lowercase());
    }

    /// Disables blocking on a site the way [`Blocker::allow_site`] does, but only until the
    /// engine is next loaded. Nothing is written to disk, so a restart or a rebuilt engine
    /// clears it.
    pub fn pause_site(&mut self, host: &str) {
        self.paused_sites.insert(host.to_ascii_lowercase());
    }

    /// Ends a pause started by [`Blocker::pause_site`].
    pub fn resume_site(&mut self, host: &str) {
        self.paused_sites.remove(&host.to_ascii_lowercase());
    }

    /// Adds to the count of page elements that hiding rules were given for.
    pub fn note_hidden(&mut self, count: usize) {
        self.hidden += count as u64;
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
        let request = Request::new(url, source_url, resource_type, method).ok();
        let block = !self.site_allowed(top_url)
            && request.as_ref().is_some_and(|r| {
                if !self.engine.check_network_request(r).should_block() {
                    return false;
                }
                // One extra lookup per blocked request and none for an allowed one.
                if self.tracker_engine.as_ref().is_some_and(|t| t.check_network_request(r).should_block()) {
                    self.trackers += 1;
                }
                true
            });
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
        let css = sheet(&found.hide_selectors);
        Some(Cosmetic {
            rules: rules_in(&css),
            css,
            exceptions: found.exceptions,
            generic: !found.generichide,
        })
    }

    /// Generic rules matching the names in `report`, which the page controls; see
    /// [`names_from_report`].
    fn generic_rules(&self, cosmetic: &Cosmetic, report: &str) -> Vec<String> {
        if !cosmetic.generic {
            return Vec::new();
        }
        let Some((classes, ids)) = names_from_report(report) else {
            return Vec::new();
        };
        // In the order the names came. Both page scripts collect names in a set, so a rule
        // repeats only if a page forges a message that repeats a name; sorting thousands of
        // rules to catch that costs far more than it is worth.
        self.engine.hidden_class_id_selectors(classes, ids, &cosmetic.exceptions)
    }

    /// Generic rules matching the names [`COLLECT_NAMES`] returned. The page
    /// controls that text, so anything unexpected gives no rules.
    pub fn generic_css(&self, cosmetic: &Cosmetic, report: &str) -> String {
        sheet(&self.generic_rules(cosmetic, report))
    }

    /// How many rules [`Blocker::generic_css`] would give the page for this report.
    pub fn generic_count(&self, cosmetic: &Cosmetic, report: &str) -> usize {
        kept(&self.generic_rules(cosmetic, report)).count()
    }

    /// Blocking is off for the site of `top_url`, for good or for now.
    pub fn site_allowed(&self, top_url: &str) -> bool {
        listed(&self.allowed_sites, top_url) || listed(&self.paused_sites, top_url)
    }

    /// Blocking is off for the site of `top_url` only until the engine is next loaded.
    pub fn site_paused(&self, top_url: &str) -> bool {
        listed(&self.paused_sites, top_url)
    }
}

/// Whether `top_url`'s host or one of its parent domains is in `set`.
fn listed(set: &HashSet<String>, top_url: &str) -> bool {
    if set.is_empty() {
        return false;
    }
    let Ok(url) = Url::parse(top_url) else { return false };
    let mut host = url.host_str();
    while let Some(h) = host {
        if set.contains(h) {
            return true;
        }
        host = h.split_once('.').map(|(_, parent)| parent);
    }
    false
}

/// The host that a site's allowlist entry is named by, or `None` for anything but an http or
/// https page with a host. Lower case and punycode, which is also how [`Blocker::site_allowed`]
/// reads the host of a page, so the two always agree. An IPv6 address keeps its brackets.
/// Owned, because the normalised host exists only inside the parsed address.
pub fn site_host(url: &str) -> Option<String> {
    let parsed = Url::parse(url).ok()?;
    matches!(parsed.scheme(), "http" | "https").then(|| parsed.host_str().map(str::to_owned)).flatten()
}
