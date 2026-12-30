//! User settings and new tab shortcuts, stored as small text files.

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
}

impl Dns {
    pub const ALL: [Dns; 5] = [Dns::System, Dns::Cloudflare, Dns::Google, Dns::Quad9, Dns::AdGuard];

    pub fn name(self) -> &'static str {
        match self {
            Dns::System => "System default",
            Dns::Cloudflare => "Cloudflare",
            Dns::Google => "Google",
            Dns::Quad9 => "Quad9",
            Dns::AdGuard => "AdGuard",
        }
    }

    pub fn template(self) -> Option<&'static str> {
        match self {
            Dns::System => None,
            Dns::Cloudflare => Some("https://cloudflare-dns.com/dns-query"),
            Dns::Google => Some("https://dns.google/dns-query{?dns}"),
            Dns::Quad9 => Some("https://dns.quad9.net/dns-query"),
            Dns::AdGuard => Some("https://dns.adguard-dns.com/dns-query"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settings {
    pub search: Search,
    pub theme: Theme,
    pub adblock: bool,
    /// Pause background tabs to save CPU.
    pub suspend: bool,
    pub dns: Dns,
    /// Open the last tabs again after the browser closes or crashes.
    pub restore: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            search: Search::default(),
            theme: Theme::default(),
            adblock: true,
            suspend: true,
            dns: Dns::default(),
            restore: true,
        }
    }
}

impl Settings {
    /// Unknown or damaged lines keep the default, which leaves adblock on.
    pub fn parse(text: &str) -> Self {
        let mut settings = Self::default();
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
                "restore" => settings.restore = value != "off",
                "dns" => {
                    if let Some(d) = Dns::ALL.into_iter().find(|d| d.name() == value) {
                        settings.dns = d;
                    }
                }
                _ => {}
            }
        }
        settings
    }

    pub fn serialize(&self) -> String {
        let switch = |on| if on { "on" } else { "off" };
        format!(
            "search={}\ntheme={}\nadblock={}\nsuspend={}\ndns={}\nrestore={}\n",
            self.search.name(),
            self.theme.name(),
            switch(self.adblock),
            switch(self.suspend),
            self.dns.name(),
            switch(self.restore)
        )
    }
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
