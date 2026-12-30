//! Which sites may use the camera, the location and so on. Nothing sensitive is allowed
//! without the user's answer, and an answer is remembered for one site only.

use url::Url;

use crate::logging::Time;

/// A permission WebView2 can ask about. The names are fixed: the saved file and the
/// log hold them, so a name must never be reused for another kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Camera,
    Microphone,
    Geolocation,
    Notifications,
    ClipboardRead,
    AutomaticDownloads,
    OtherSensors,
    LocalFonts,
    MidiSystemExclusive,
    FileSystem,
    WindowManagement,
    Autoplay,
    /// A kind this version does not know. It is asked about, never assumed harmless.
    Unknown,
}

impl Kind {
    pub const ALL: [Kind; 13] = [
        Kind::Camera,
        Kind::Microphone,
        Kind::Geolocation,
        Kind::Notifications,
        Kind::ClipboardRead,
        Kind::AutomaticDownloads,
        Kind::OtherSensors,
        Kind::LocalFonts,
        Kind::MidiSystemExclusive,
        Kind::FileSystem,
        Kind::WindowManagement,
        Kind::Autoplay,
        Kind::Unknown,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Kind::Camera => "camera",
            Kind::Microphone => "microphone",
            Kind::Geolocation => "location",
            Kind::Notifications => "notifications",
            Kind::ClipboardRead => "clipboard",
            Kind::AutomaticDownloads => "downloads",
            Kind::OtherSensors => "sensors",
            Kind::LocalFonts => "fonts",
            Kind::MidiSystemExclusive => "midi",
            Kind::FileSystem => "files",
            Kind::WindowManagement => "window",
            Kind::Autoplay => "autoplay",
            Kind::Unknown => "unknown",
        }
    }

    /// The kind a WebView2 kind is called. Anything else is [`Kind::Unknown`].
    pub fn from_webview(name: &str) -> Kind {
        Kind::ALL.into_iter().find(|kind| kind.name() == name).unwrap_or(Kind::Unknown)
    }

    /// False only for autoplay and automatic downloads, which are asked about once and
    /// risk little. Everything else can watch, listen to or follow the user.
    pub fn is_sensitive(self) -> bool {
        !matches!(self, Kind::Autoplay | Kind::AutomaticDownloads)
    }
}

/// What happens when a site asks. `Ask` is the default and is never saved.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    #[default]
    Ask,
    Allow,
    Deny,
}

impl Decision {
    pub fn name(self) -> &'static str {
        match self {
            Decision::Ask => "ask",
            Decision::Allow => "allow",
            Decision::Deny => "deny",
        }
    }

    /// `None` for any text but the three fixed names.
    pub fn parse_name(name: &str) -> Option<Decision> {
        [Decision::Ask, Decision::Allow, Decision::Deny].into_iter().find(|d| d.name() == name)
    }
}

/// Longer addresses are refused before they are parsed.
const MAX_URL: usize = 32 * 1024;

/// The site an address belongs to: `https://Example.COM:443/x?y#z` is `https://example.com`.
/// Only web pages have one; the host keeps its ASCII spelling, so a look-alike domain
/// is shown as it was typed in the address. A `file:` page, `about:blank` and everything
/// that is not an address give `None`. A `blob:` page belongs to the site that made it.
pub fn origin(url: &str) -> Option<String> {
    if url.len() > MAX_URL {
        return None;
    }
    let url = Url::parse(url).ok()?;
    let url = match url.scheme() {
        "blob" => Url::parse(url.path()).ok()?,
        _ => url,
    };
    let scheme = url.scheme();
    if !matches!(scheme, "http" | "https") {
        return None;
    }
    // For IPv6 the host already carries its brackets.
    let host = url.host_str()?;
    Some(match url.port() {
        Some(port) => format!("{scheme}://{host}:{port}"),
        None => format!("{scheme}://{host}"),
    })
}

/// More answers than this are not kept; the oldest are forgotten.
pub const MAX_ENTRIES: usize = 500;

const HEADER: &str = "permissions v1";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub origin: String,
    pub kind: Kind,
    pub decision: Decision,
    /// Seconds since 1970.
    pub time: Time,
}

/// Saved answers. Empty means every site is asked every time.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Store {
    entries: Vec<Entry>,
}

impl Store {
    /// Reads what [`Store::serialize`] wrote. Whatever is damaged is left out rather than
    /// guessed at: another first line, a line without exactly `origin`, kind, decision and
    /// time, a kind or decision this version does not know, or an origin that is not in
    /// the form [`origin`] gives. Only the newest [`MAX_ENTRIES`] answers are kept.
    pub fn parse(text: &str) -> Store {
        let mut lines = text.lines();
        if lines.next() != Some(HEADER) {
            return Store::default();
        }
        let mut store = Store::default();
        for line in lines {
            let mut fields = line.split('\t');
            let (Some(site), Some(kind), Some(decision), Some(time), None) =
                (fields.next(), fields.next(), fields.next(), fields.next(), fields.next())
            else {
                continue;
            };
            let (kind, time) = (Kind::from_webview(kind), time.parse::<Time>());
            let (Some(decision), Ok(time)) = (Decision::parse_name(decision), time) else {
                continue;
            };
            // Unknown kinds and "ask" are never saved, so neither is a line that has them.
            let kept = kind != Kind::Unknown
                && decision != Decision::Ask
                && origin(site).is_some_and(|same| same == site);
            if kept {
                store.set(site, kind, decision, time);
            }
        }
        store
    }

    pub fn serialize(&self) -> String {
        let mut text = String::from(HEADER);
        text.push('\n');
        for entry in &self.entries {
            text.push_str(&format!(
                "{}\t{}\t{}\t{}\n",
                entry.origin,
                entry.kind.name(),
                entry.decision.name(),
                entry.time
            ));
        }
        text
    }

    /// The saved answer for a site, or [`Decision::Ask`] when there is none.
    pub fn get(&self, origin: &str, kind: Kind) -> Decision {
        self.entries
            .iter()
            .find(|e| e.origin == origin && e.kind == kind)
            .map_or(Decision::Ask, |e| e.decision)
    }

    /// Remembers `decision` for `kind` on `origin`, which must come from [`origin`] or it
    /// is not read back. `Ask` and unknown kinds are not saved: they only remove what was
    /// there. Once [`MAX_ENTRIES`] answers are kept, the oldest is forgotten.
    pub fn set(&mut self, origin: &str, kind: Kind, decision: Decision, time: Time) {
        self.entries.retain(|e| !(e.origin == origin && e.kind == kind));
        if decision == Decision::Ask || kind == Kind::Unknown {
            return;
        }
        self.entries.push(Entry { origin: origin.into(), kind, decision, time });
        if self.entries.len() > MAX_ENTRIES {
            // The lowest time is the oldest; of two with the same time, the one saved first.
            let oldest =
                self.entries.iter().enumerate().min_by_key(|(index, e)| (e.time, *index)).map(|(i, _)| i);
            if let Some(oldest) = oldest {
                self.entries.remove(oldest);
            }
        }
    }

    /// Forgets the answer for one kind on a site. Returns false if there was none.
    pub fn remove(&mut self, origin: &str, kind: Kind) -> bool {
        let before = self.entries.len();
        self.entries.retain(|e| !(e.origin == origin && e.kind == kind));
        before != self.entries.len()
    }

    /// Forgets every answer for a site. Returns how many there were.
    pub fn remove_origin(&mut self, origin: &str) -> usize {
        let before = self.entries.len();
        self.entries.retain(|e| e.origin != origin);
        before - self.entries.len()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// The sites with saved answers, in alphabetical order.
    pub fn origins(&self) -> Vec<&str> {
        let mut origins: Vec<&str> = self.entries.iter().map(|e| e.origin.as_str()).collect();
        origins.sort_unstable();
        origins.dedup();
        origins
    }

    /// The saved answers of a site, in the order of [`Kind::ALL`].
    pub fn entries_for(&self, origin: &str) -> Vec<(Kind, Decision)> {
        Kind::ALL
            .into_iter()
            .filter_map(|kind| {
                self.entries.iter().find(|e| e.origin == origin && e.kind == kind).map(|e| (kind, e.decision))
            })
            .collect()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}
