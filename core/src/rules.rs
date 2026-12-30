//! The user's own rules and the small files that describe the filter lists: which are on,
//! when each was last updated and what a cached engine was built from.
//!
//! Rule text is typed by the user or pasted from a web page. It is only ever handed to the
//! `adblock` crate's parser and, for plain hiding selectors, written into a constructed style
//! sheet; it is never executed. Every function here is total: damaged or hostile input gives a
//! default or a rejected count, never a panic.

use adblock::{
    filters::{
        cosmetic::{CosmeticFilterMask, CosmeticFilterOperator},
        network::NetworkFilterFeaturesMask,
    },
    lists::{FilterParseError, ParseOptions, ParsedLine, parse_filter},
};

/// One filter list. `name` is fixed: the file `<name>.txt` and the key in every settings file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct List {
    pub name: &'static str,
    /// What the dashboard calls it.
    pub title: &'static str,
}

/// The lists in the order of `lists.txt`, `status.txt` and the dashboard rows.
pub const LISTS: [List; 3] = [
    List { name: "easylist", title: "EasyList" },
    List { name: "easyprivacy", title: "EasyPrivacy" },
    List { name: "custom", title: "Custom rules" },
];
/// Index of EasyPrivacy in [`LISTS`]: the list that decides what counts as a tracker.
pub const EASYPRIVACY: usize = 1;
/// Index of the user's own rules in [`LISTS`]. They are never downloaded.
pub const CUSTOM: usize = 2;

/// Why a line is not kept as a rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Problem {
    /// Empty, a `!` comment or a list header. Skipped, and not a mistake to report.
    Comment,
    /// Longer than [`MAX_RULE`] bytes.
    TooLong,
    /// This build cannot apply it, or the engine cannot parse it.
    Unsupported,
}

/// Longest rule kept. No real rule comes near; a pasted paragraph is not a rule.
pub const MAX_RULE: usize = 512;
/// Rules kept from the custom list. Further ones count as rejected.
pub const MAX_RULES: usize = 10_000;

/// Cosmetic operators that need a script in the page to evaluate. This build injects CSS
/// only, so the browser would be handed them as selectors and reject them.
const PROCEDURAL: [&str; 12] = [
    ":-abp-properties(",
    ":has-text(",
    ":matches-attr(",
    ":matches-css",
    ":matches-path(",
    ":min-text-length(",
    ":others(",
    ":upward(",
    ":xpath(",
    ":contains(",
    ":-abp-contains(",
    ":-abp-has(",
];

/// Options the engine parses but this build has no way to act on: no resources to redirect
/// to, no response headers to add a policy to, no way to rewrite a request's address.
const INERT: NetworkFilterFeaturesMask = NetworkFilterFeaturesMask::IS_REDIRECT
    .union(NetworkFilterFeaturesMask::IS_CSP)
    .union(NetworkFilterFeaturesMask::IS_REMOVEPARAM);

/// Decides whether one line of a custom list can be used, returning the trimmed rule if so.
///
/// Accepted: ABP and uBO network rules (`||host^`, `/regex/$image`, `@@||host^`,
/// `$third-party`, `$domain=`, the content types, `$popup`, `$important`, ...) and cosmetic
/// rules that hide through plain CSS (`##.sel`, `example.com##.sel`, `example.com#@#.sel`,
/// `~site.example##.sel`). The `adblock` crate's own parser decides whether a rule is valid,
/// so a rule is kept exactly when the engine can load it.
///
/// [`Problem::Unsupported`] instead of a silent skip, because this build has no feature to
/// run them: scriptlets (`##+js(...)`), AdGuard syntax (`#$#`, `#%#`, `$$`), `$redirect=`,
/// `$csp=` and `$removeparam=`, cosmetic rules with a style or removal action (`:style(`,
/// `:remove()`, `##.ad { color: red }`) or a procedural operator (`:has-text(`, ...), HTML
/// filtering, rules the crate rejects, and network rules containing a brace or whitespace.
/// A brace in a network rule can never match an address and must not reach a style sheet.
pub fn check(line: &str) -> Result<&str, Problem> {
    let rule = line.trim();
    if rule.len() > MAX_RULE {
        return Err(Problem::TooLong);
    }
    // The crate treats `$$` (AdGuard's content policies) as part of the address pattern.
    if rule.contains("$$") {
        return Err(Problem::Unsupported);
    }
    // The crate knows only the ABP header; the uBO one is not a rule either.
    if rule.starts_with("[uBlock Origin") {
        return Err(Problem::Comment);
    }
    match parse_filter(rule, false, ParseOptions::default()) {
        Ok(ParsedLine::Network(filter)) => {
            if filter.features_mask.intersects(INERT)
                || rule.contains(['{', '}'])
                || rule.chars().any(char::is_whitespace)
            {
                Err(Problem::Unsupported)
            } else {
                Ok(rule)
            }
        }
        Ok(ParsedLine::Cosmetic(filter)) => {
            // `@@##.ad` is no exception (`#@#` is): the crate would load it as the hide rule `##.ad`.
            // A comment marker in a selector would comment out every rule after it in the sheet.
            let plain = !rule.starts_with("@@")
                && !rule.contains("/*")
                && !rule.contains("*/")
                && matches!(&filter.selector[..], [CosmeticFilterOperator::CssSelector(selector)]
                    if !PROCEDURAL.iter().any(|op| selector.contains(op)));
            if filter.mask.intersects(CosmeticFilterMask::SCRIPT_INJECT) || filter.action.is_some() || !plain
            {
                Err(Problem::Unsupported)
            } else {
                Ok(rule)
            }
        }
        Err(FilterParseError::Comment | FilterParseError::Empty) => Err(Problem::Comment),
        Err(_) => Err(Problem::Unsupported),
    }
}

/// A custom list after [`parse`].
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Parsed {
    /// The rules to load, trimmed, in the order written.
    pub rules: Vec<String>,
    /// Lines that meant to be rules but cannot be used.
    pub rejected: usize,
}

/// Reads a custom list. Headers (`[Adblock ...]`) and `!` comments are skipped, so are empty
/// lines; every other unusable line counts as rejected rather than stopping the rest.
pub fn parse(text: &str) -> Parsed {
    let mut parsed = Parsed::default();
    for line in text.lines() {
        match check(line) {
            Ok(rule) if parsed.rules.len() < MAX_RULES => parsed.rules.push(rule.to_owned()),
            Ok(_) => parsed.rejected += 1,
            Err(Problem::Comment) => {}
            Err(_) => parsed.rejected += 1,
        }
    }
    parsed
}

/// Longest line of the small settings files; anything longer is ignored.
const MAX_LINE: usize = 256;
/// Lines read from `lists.txt` and `status.txt`. There are three lists.
const MAX_LINES: usize = 16;

/// Which lists are on, in the order of `names`. `name=on|off` per line. A missing, unknown or
/// damaged entry means on: a damaged file must not switch blocking off.
pub fn parse_enabled(text: &str, names: &[&str]) -> Vec<bool> {
    let mut on = vec![true; names.len()];
    for (key, value) in text.lines().take(MAX_LINES).filter_map(|l| l.split_once('=')) {
        if let Some(i) = names.iter().position(|name| *name == key.trim())
            && value.trim().eq_ignore_ascii_case("off")
        {
            on[i] = false;
        }
    }
    on
}

/// [`parse_enabled`] the other way round: one `name=on|off` line per name.
pub fn serialize_enabled(names: &[&str], on: &[bool]) -> String {
    names.iter().zip(on).map(|(name, on)| format!("{name}={}\n", if *on { "on" } else { "off" })).collect()
}

/// How a list's last update went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// Downloaded and accepted.
    Ok,
    /// The download failed; an earlier copy is in use.
    Failed,
    /// Not downloaded this time: the copy on disk is recent, or the list is off.
    Unchanged,
    /// Nothing to use: never downloaded, or the download failed and there is no earlier copy.
    Missing,
}

impl State {
    fn name(self) -> &'static str {
        match self {
            State::Ok => "ok",
            State::Failed => "failed",
            State::Unchanged => "unchanged",
            State::Missing => "missing",
        }
    }

    fn parse(word: &str) -> Option<Self> {
        Some(match word.trim() {
            "ok" => State::Ok,
            "failed" => State::Failed,
            "unchanged" => State::Unchanged,
            "missing" => State::Missing,
            _ => return None,
        })
    }
}

/// One line of `status.txt`: `name<TAB>state<TAB>unix time[<TAB>rejected<TAB>rules]`. The two
/// counts are written for the custom list only: rules that could not be used and rules kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListStatus {
    pub name: String,
    pub state: State,
    /// Seconds since 1970: when the copy in use arrived, or when updating last failed.
    pub time: u64,
    pub rejected: usize,
    pub rules: usize,
}

pub fn parse_status(text: &str) -> Vec<ListStatus> {
    fn count(fields: &mut std::str::Split<'_, char>) -> usize {
        fields.next().and_then(|f| f.trim().parse().ok()).unwrap_or(0)
    }
    text.lines()
        .take(MAX_LINES)
        .filter(|line| line.len() <= MAX_LINE)
        .filter_map(|line| {
            let mut fields = line.split('\t');
            let name = fields.next()?.trim();
            let state = State::parse(fields.next()?)?;
            // The dashboard shows this name, and every window shares the file.
            let plain = !name.is_empty()
                && name.len() <= 32
                && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
            if !plain {
                return None;
            }
            Some(ListStatus {
                name: name.to_owned(),
                state,
                time: fields.next()?.trim().parse().ok()?,
                rejected: count(&mut fields),
                rules: count(&mut fields),
            })
        })
        .collect()
}

/// [`parse_status`] the other way round, one line per list.
pub fn serialize_status(lists: &[ListStatus]) -> String {
    lists
        .iter()
        .map(|s| {
            let mut line = format!("{}\t{}\t{}", s.name, s.state.name(), s.time);
            if s.rejected > 0 || s.rules > 0 {
                line.push_str(&format!("\t{}\t{}", s.rejected, s.rules));
            }
            line.push('\n');
            line
        })
        .collect()
}

/// "just now", "5 min ago", "3 h ago" or "2 days ago". A time ahead of `now` is a clock
/// that moved and reads as just now.
pub fn ago(now: u64, time: u64) -> String {
    let seconds = now.saturating_sub(time);
    match seconds {
        0..=59 => "just now".to_string(),
        60..=3599 => format!("{} min ago", seconds / 60),
        3600..=172_799 => format!("{} h ago", seconds / 3600),
        _ => format!("{} days ago", seconds / 86_400),
    }
}

/// The second column of a list's dashboard row: whether it is on, and then how old the copy
/// in use is, when updating last failed, or how many custom rules there are.
pub fn describe(status: Option<&ListStatus>, list: List, enabled: bool, now: u64) -> String {
    if !enabled {
        return "off".to_string();
    }
    let Some(status) = status.filter(|s| s.name == list.name) else {
        return "on, not loaded yet".to_string();
    };
    if list.name == LISTS[CUSTOM].name {
        return match (status.rules, status.rejected) {
            (0, _) => "on, no rules yet".to_string(),
            (rules, 0) => format!("on, {rules} rules"),
            (rules, rejected) => format!("on, {rules} rules, {rejected} rejected"),
        };
    }
    match status.state {
        State::Ok | State::Unchanged => format!("on, updated {}", ago(now, status.time)),
        State::Failed => format!("on, update failed {}", ago(now, status.time)),
        State::Missing => "on, not downloaded yet".to_string(),
    }
}

/// FNV-1a. Only has to tell a file it has seen before from one it has not; not a safeguard.
pub fn fingerprint(bytes: &[u8]) -> u64 {
    bytes
        .iter()
        .fold(0xcbf2_9ce4_8422_2325, |hash, byte| (hash ^ u64::from(*byte)).wrapping_mul(0x100_0000_01b3))
}

/// Describes exactly what an engine was built from: which lists were on and, for each, the
/// length and content of its text, in the order of [`LISTS`]. A cached engine is reused only
/// while this still equals `engine.stamp`, so a list that changed after the engine was
/// written, or a list switched on or off, always means a rebuild.
pub fn stamp(enabled: &[bool], texts: &[String]) -> String {
    let mut stamp = String::from("habrow-engine-1\n");
    for (list, (on, text)) in LISTS.iter().zip(enabled.iter().zip(texts)) {
        let hash = fingerprint(text.as_bytes());
        stamp.push_str(&format!("{}\t{}\t{}\t{hash:016x}\n", list.name, on, text.len()));
    }
    stamp
}
