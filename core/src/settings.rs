//! User settings and new tab shortcuts, stored as small text files.

use url::Url;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Search {
    #[default]
    DuckDuckGo,
    Google,
    Bing,
}

impl Search {
    pub const ALL: [Search; 3] = [Search::DuckDuckGo, Search::Google, Search::Bing];

    pub fn name(self) -> &'static str {
        match self {
            Search::DuckDuckGo => "DuckDuckGo",
            Search::Google => "Google",
            Search::Bing => "Bing",
        }
    }

    pub fn template(self) -> &'static str {
        match self {
            Search::DuckDuckGo => "https://duckduckgo.com/?q=%s",
            Search::Google => "https://www.google.com/search?q=%s",
            Search::Bing => "https://www.bing.com/search?q=%s",
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

impl Theme {
    pub const ALL: [Theme; 3] = [Theme::System, Theme::Light, Theme::Dark];

    pub fn name(self) -> &'static str {
        match self {
            Theme::System => "System",
            Theme::Light => "Light",
            Theme::Dark => "Dark",
        }
    }
}

/// Who resolves host names. Anything but `System` uses DNS over HTTPS.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Dns {
    #[default]
    System,
    Cloudflare,
    Google,
    Quad9,
    AdGuard,
    /// A server of the user's choice, whose address is kept in [`Settings::dns_template`].
    Custom,
}

/// Longest server address that is kept.
pub const MAX_DNS_TEMPLATE: usize = 512;

/// Whether `text` can be the address of a DNS over HTTPS server: an `https` address with a
/// host, short enough to keep and free of control characters. Anything else is not saved.
pub fn is_dns_template(text: &str) -> bool {
    text.len() <= MAX_DNS_TEMPLATE
        && !text.chars().any(char::is_control)
        && Url::parse(text).is_ok_and(|u| u.scheme() == "https" && u.host_str().is_some())
}

impl Dns {
    pub const ALL: [Dns; 6] =
        [Dns::System, Dns::Cloudflare, Dns::Google, Dns::Quad9, Dns::AdGuard, Dns::Custom];

    pub fn name(self) -> &'static str {
        match self {
            Dns::System => "System default",
            Dns::Cloudflare => "Cloudflare",
            Dns::Google => "Google",
            Dns::Quad9 => "Quad9",
            Dns::AdGuard => "AdGuard",
            Dns::Custom => "Custom",
        }
    }

    pub fn template(self) -> Option<&'static str> {
        match self {
            Dns::System => None,
            Dns::Cloudflare => Some("https://cloudflare-dns.com/dns-query"),
            Dns::Google => Some("https://dns.google/dns-query{?dns}"),
            Dns::Quad9 => Some("https://dns.quad9.net/dns-query"),
            Dns::AdGuard => Some("https://dns.adguard-dns.com/dns-query"),
            Dns::Custom => None,
        }
    }
}

/// What a window opens at start. Tabs are put back only when the user asks for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Startup {
    /// The new tab page.
    NewTab,
    /// The tabs of the windows that were open before.
    Continue,
    /// These pages, each in its own tab.
    Pages(Vec<String>),
}

/// Startup pages at most, and bytes in each of their addresses at most.
pub const MAX_STARTUP_PAGES: usize = 20;
pub const MAX_STARTUP_URL: usize = 2048;

impl Startup {
    /// The name in the settings file. It is fixed: the pages are a line of their own.
    pub fn name(&self) -> &'static str {
        match self {
            Startup::NewTab => "new",
            Startup::Continue => "continue",
            Startup::Pages(_) => "pages",
        }
    }
}

/// Whether `url` may open at start: a web address only, so that a startup page can never
/// open a local file or run script, whole (it names a host) and short enough to keep the
/// settings file small.
pub fn is_page_url(url: &str) -> bool {
    is_web(url)
        && url.len() <= MAX_STARTUP_URL
        && Url::parse(url).is_ok_and(|u| u.host_str().is_some_and(|host| !host.is_empty()))
}

/// The address a startup page is saved as. Either a web address as it was typed, with its
/// scheme in lower case because that is how an address spells it, or a name such as
/// `example.com/news` or `localhost:3000/x`, which is opened with `https://`. Anything else is
/// refused, so that a startup page never depends on the search engine and never opens
/// anything but a page.
pub fn page_address(typed: &str) -> Option<String> {
    let typed = typed.trim();
    let lower = typed.to_ascii_lowercase();
    let scheme = if lower.starts_with("https://") {
        Some(8)
    } else if lower.starts_with("http://") {
        Some(7)
    } else {
        None
    };
    // A colon anywhere else names a scheme, except a port after a name such as localhost:3000.
    let port = typed.split_once(':').is_some_and(|(before, after)| {
        let digits = after.bytes().take_while(u8::is_ascii_digit).count();
        digits > 0
            && !before.contains('/')
            && matches!(after.as_bytes().get(digits), None | Some(b'/' | b'?' | b'#'))
    });
    if scheme.is_none() && typed.contains(':') && !port {
        return None;
    }
    let url = match scheme {
        // The scheme as addresses spell it, the rest as it was typed.
        Some(len) => format!("{}{}", &lower[..len], &typed[len..]),
        None => format!("https://{typed}"),
    };
    is_page_url(&url).then_some(url)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub search: Search,
    pub theme: Theme,
    pub adblock: bool,
    /// Pause background tabs to save CPU.
    pub suspend: bool,
    pub dns: Dns,
    /// The server of [`Dns::Custom`], empty when there is none and the system's resolver is used.
    pub dns_template: String,
    pub startup: Startup,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            search: Search::default(),
            theme: Theme::default(),
            adblock: true,
            suspend: true,
            dns: Dns::default(),
            dns_template: String::new(),
            startup: Startup::NewTab,
        }
    }
}

impl Settings {
    /// The DNS over HTTPS server to use, or `None` for the system's resolver. A custom
    /// choice without a server means the system's resolver, as if none was chosen.
    pub fn dns_server(&self) -> Option<&str> {
        match self.dns {
            Dns::Custom => (!self.dns_template.is_empty()).then_some(self.dns_template.as_str()),
            other => other.template(),
        }
    }

    /// Unknown or damaged lines keep the default, which leaves adblock on.
    pub fn parse(text: &str) -> Self {
        let mut settings = Self::default();
        let mut pages = None;
        for (key, value) in text.lines().filter_map(|l| l.split_once('=')) {
            match key {
                "search" => {
                    if let Some(s) = Search::ALL.into_iter().find(|s| s.name() == value) {
                        settings.search = s;
                    }
                }
                "theme" => {
                    if let Some(t) = Theme::ALL.into_iter().find(|t| t.name() == value) {
                        settings.theme = t;
                    }
                }
                "adblock" => settings.adblock = value != "off",
                "suspend" => settings.suspend = value != "off",
                "dns" => {
                    if let Some(d) = Dns::ALL.into_iter().find(|d| d.name() == value) {
                        settings.dns = d;
                    }
                }
                "dns_template" => {
                    if is_dns_template(value) {
                        settings.dns_template = value.to_string();
                    }
                }
                "startup" => {
                    settings.startup = match value {
                        "continue" => Startup::Continue,
                        "pages" => Startup::Pages(Vec::new()),
                        // "new", and anything else.
                        _ => Startup::NewTab,
                    }
                }
                "startup_pages" => {
                    pages = Some(startup_pages(value));
                }
                _ => {}
            }
        }
        // The pages are a line of their own, which may come before the one naming the mode.
        if let Startup::Pages(list) = &mut settings.startup
            && let Some(pages) = pages
        {
            *list = pages;
        }
        settings
    }

    pub fn serialize(&self) -> String {
        let switch = |on| if on { "on" } else { "off" };
        let mut text = format!(
            "search={}\ntheme={}\nadblock={}\nsuspend={}\ndns={}\nstartup={}\n",
            self.search.name(),
            self.theme.name(),
            switch(self.adblock),
            switch(self.suspend),
            self.dns.name(),
            self.startup.name()
        );
        // Only for a server of the user's own, so that an empty line is never read as one.
        if !self.dns_template.is_empty() {
            text.push_str(&format!("dns_template={}\n", self.dns_template));
        }
        // Only for pages, so that a list is not written while it is not in use.
        if let Startup::Pages(pages) = &self.startup {
            text.push_str(&format!("startup_pages={}\n", pages.join(";")));
        }
        text
    }
}

/// The addresses on a `startup_pages=` line, separated by `;`. An address may hold a `;`
/// of its own: it stays whole where no address follows it there.
fn startup_pages(text: &str) -> Vec<String> {
    let mut parts = text.split(";http");
    let mut pages = Vec::new();
    if let Some(first) = parts.next() {
        pages.push(first.to_string());
    }
    pages.extend(parts.map(|rest| format!("http{rest}")));
    pages.into_iter().filter(|url| is_page_url(url)).take(MAX_STARTUP_PAGES).collect()
}

pub const MAX_SHORTCUTS: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shortcut {
    pub url: String,
    pub title: String,
}

fn is_web(url: &str) -> bool {
    (url.starts_with("https://") || url.starts_with("http://")) && !url.contains(char::is_control)
}

pub fn parse_shortcuts(text: &str) -> Vec<Shortcut> {
    text.lines()
        .filter_map(|line| line.split_once('\t'))
        .filter(|(url, _)| is_web(url))
        .take(MAX_SHORTCUTS)
        .map(|(url, title)| Shortcut { url: url.into(), title: title.into() })
        .collect()
}

pub fn serialize_shortcuts(list: &[Shortcut]) -> String {
    list.iter().map(|s| format!("{}\t{}\n", s.url, s.title)).collect()
}

/// Returns false if the page is not a web page, is already there or the list is full.
pub fn add_shortcut(list: &mut Vec<Shortcut>, url: &str, title: &str) -> bool {
    if !is_web(url) || list.len() >= MAX_SHORTCUTS || list.iter().any(|s| s.url == url) {
        return false;
    }
    let title: String = title.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    list.push(Shortcut { url: url.into(), title });
    true
}
