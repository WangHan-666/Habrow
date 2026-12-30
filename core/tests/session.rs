use browser_core::{
    session::{MAX_TABS, MAX_TITLE, Saved, Session, Window},
    settings::{self, MAX_STARTUP_PAGES, MAX_STARTUP_URL, Settings, Startup},
    tabs::MAX_MOVED_URL,
};

const HEADER: &str = "habrow session 1";

fn tab(url: &str, title: &str, pinned: bool) -> Saved {
    Saved { url: url.into(), title: title.into(), pinned }
}

#[test]
fn session_round_trips() {
    let full = Session {
        tabs: vec![
            tab("", "", false),
            tab("https://a.test/", "Alpha", true),
            tab("http://b.test/?q=1", "Beta", false),
        ],
        active: 2,
        window: Window { rect: Some((-8, -8, 1912, 1048)), maximized: true },
    };
    let text = full.serialize();
    assert_eq!(
        text,
        "habrow session 1\nwindow\t-8,-8,1912,1048\tmaximized\nactive\t2\n\
         tab\tnormal\t\t\ntab\tpinned\thttps://a.test/\tAlpha\ntab\tnormal\thttp://b.test/?q=1\tBeta\n"
    );
    assert_eq!(Session::parse(&text), Some(full.clone()));

    let empty = Session::default();
    assert!(empty.is_empty());
    assert_eq!(Session::parse(&empty.serialize()), Some(empty.clone()));
    assert!(!full.is_empty());

    // A title cannot break the format: tabs and newlines in it become spaces, and it is
    // cut to a length that keeps the file small.
    let long = "t".repeat(MAX_TITLE + 10);
    let messy = Session {
        tabs: vec![tab("https://c.test/", "A\tB\nC\u{7F}", false), tab("https://d.test/", &long, false)],
        ..empty
    };
    let back = Session::parse(&messy.serialize()).unwrap();
    assert_eq!(back.tabs[0].title, "A B C ");
    assert_eq!(back.tabs[1].title, "t".repeat(MAX_TITLE));
    assert_eq!(back.tabs[1].title.chars().count(), MAX_TITLE);
}

#[test]
fn only_a_session_file_is_a_session() {
    let not = [
        "",
        "\n",
        "habrow session 2\n",
        "habrow session\n",
        "Habrow session 1\n",
        "habrow bookmarks 1\ntab\tnormal\thttps://a.test/\tA\n",
        "habrow session 1 extra\n",
        "http://a.test/\nhabrow session 1\n",
        " window\t0,0,10,10\tnormal\nhabrow session 1\n",
    ];
    for text in not {
        assert_eq!(Session::parse(text), None, "{text:?}");
    }
    // The line endings of Windows and a missing last newline change nothing.
    let text = "habrow session 1\r\ntab\tnormal\thttps://a.test/\tA";
    assert_eq!(
        Session::parse(text),
        Some(Session { tabs: vec![tab("https://a.test/", "A", false)], ..Default::default() })
    );
    // A session with no tabs is one: it puts nothing back, but it is not damage.
    assert!(Session::parse("habrow session 1\n").unwrap().is_empty());
}

#[test]
fn damaged_lines_are_left_out() {
    let text = [
        HEADER,
        "window\t0,0,100\tnormal",
        "window\t0,0,100,50,60\tmaximized",
        "window\t100,0,0,50\tmaximized",
        "window\tleft,0,100,50\tmaximized",
        "window\t-2147483648,0,2147483647,50\tmaximized",
        "window\t0,0,100,50\tmaximized",
        "active\tseven",
        "tab\tnormal",
        "tab\tnormal\thttps://a.test/",
        "tab\tmaybe\thttps://b.test/\tB",
        "tab\tpinned\thttps://c.test/\tC",
        "tab\tnormal\thttps://d.test/\tD\tmore",
        "other\t1",
        "",
    ]
    .join("\n");
    let parsed = Session::parse(&text).unwrap();
    assert_eq!(
        parsed.tabs,
        [tab("https://c.test/", "C", true), tab("https://d.test/", "D more", false)],
        "cut short or unknown lines are dropped; a title keeps what follows it, minus control characters"
    );
    assert_eq!(parsed.active, 0);
    assert_eq!(parsed.window, Window { rect: Some((0, 0, 100, 50)), maximized: true });
    // A last line cut off in the middle of a tab, as after a crash while writing.
    let cut = format!("{HEADER}\ntab\tnormal\thttps://a.test/\tA\ntab\tnor");
    assert_eq!(Session::parse(&cut).unwrap().tabs, [tab("https://a.test/", "A", false)]);
}

#[test]
fn only_web_pages_are_kept() {
    let long = format!("https://a.test/{}", "a".repeat(MAX_MOVED_URL));
    let urls = [
        "file:///C:/Users/me/secret.txt",
        "javascript:alert(1)",
        "--private",
        "--new-window",
        "about:blank",
        "data:text/html,x",
        "https://a.test/\u{1}",
        "https://a.test/\u{7f}x",
        " https://a.test/",
        "HTTPS://A.TEST/",
        long.as_str(),
        "https://ok.test/",
    ];
    let text: String = urls.iter().map(|url| format!("tab\tnormal\t{url}\tT\n")).collect();
    let parsed = Session::parse(&format!("{HEADER}\n{text}")).unwrap();
    assert_eq!(parsed.tabs, [tab("https://ok.test/", "T", false)]);
    // The same address twice is two tabs, as on a tab strip.
    let twice = format!("{HEADER}\ntab\tnormal\thttps://a.test/\tA\ntab\tnormal\thttps://a.test/\tA\n");
    assert_eq!(Session::parse(&twice).unwrap().tabs.len(), 2);
    // An empty address is the new tab page, which is put back as one.
    let blank = format!("{HEADER}\ntab\tpinned\t\t\n");
    assert_eq!(Session::parse(&blank).unwrap().tabs, [tab("", "", true)]);
}

#[test]
fn at_most_max_tabs() {
    let mut text = String::from(HEADER);
    text.push('\n');
    for i in 0..MAX_TABS + 5 {
        text.push_str(&format!("tab\tnormal\thttps://{i}.test/\tT{i}\n"));
    }
    text.push_str("active\t250\n");
    let parsed = Session::parse(&text).unwrap();
    assert_eq!(parsed.tabs.len(), MAX_TABS);
    // The first ones, in their order.
    assert_eq!(parsed.tabs[0].url, "https://0.test/");
    assert_eq!(parsed.tabs[MAX_TABS - 1].url, format!("https://{}.test/", MAX_TABS - 1));
    assert_eq!(parsed.active, MAX_TABS - 1);
}

#[test]
fn the_active_tab_is_kept_in_range() {
    let two = format!("{HEADER}\ntab\tnormal\thttps://a/\tA\ntab\tnormal\thttps://b/\tB\n");
    assert_eq!(Session::parse(&two).unwrap().active, 0);
    assert_eq!(Session::parse(&format!("{two}active\t1")).unwrap().active, 1);
    // Beyond the last tab: the last one. Not a number: the first one.
    assert_eq!(Session::parse(&format!("{two}active\t7")).unwrap().active, 1);
    assert_eq!(Session::parse(&format!("{two}active\t-1")).unwrap().active, 0);
    assert_eq!(Session::parse(&format!("{two}active\t99999999999999999999")).unwrap().active, 0);
    assert_eq!(Session::parse(&format!("{HEADER}\nactive\t3\n")).unwrap().active, 0);
}

#[test]
fn merge_puts_pinned_first_and_takes_the_last_active() {
    let place = |left| Window { rect: Some((left, left, left + 100, left + 100)), maximized: left == 20 };
    let a = Session {
        tabs: vec![tab("https://a1/", "A1", false), tab("https://a2/", "A2", true)],
        active: 0,
        window: place(0),
    };
    let b = Session {
        tabs: vec![
            tab("https://b1/", "B1", true),
            tab("https://b2/", "B2", false),
            tab("https://b3/", "B3", false),
        ],
        active: 2,
        window: place(20),
    };
    let none = Session { tabs: Vec::new(), active: 3, window: place(99) };
    let merged = Session::merge([a.clone(), none.clone(), b.clone(), none.clone()], None);
    // Pinned first, each group in the order given.
    assert_eq!(
        merged.tabs,
        [
            tab("https://a2/", "A2", true),
            tab("https://b1/", "B1", true),
            tab("https://a1/", "A1", false),
            tab("https://b2/", "B2", false),
            tab("https://b3/", "B3", false)
        ]
    );
    // The tab in front of the last session that had any, wherever it moved to.
    assert_eq!(merged.active, 4);
    assert_eq!(merged.window, place(20));
    // The window that puts them back keeps its own place when it has one.
    let own = Window { rect: None, maximized: false };
    assert_eq!(Session::merge([b.clone()], Some(own)).window, own);
    assert_eq!(Session::merge([none.clone()], Some(own)).window, own);
    // Sessions without tabs give nothing, not even a place.
    let merged = Session::merge([none.clone(), none.clone()], None);
    assert_eq!(merged, Session::default());
    assert_eq!(Session::merge([], None), Session::default());
    // A tab in front that was cut off is not looked for in another session.
    let many = |from: usize| Session {
        tabs: (from..from + 150).map(|i| tab(&format!("https://{i}/"), "", false)).collect(),
        active: 149,
        window: Window::default(),
    };
    let merged = Session::merge([many(0), many(1000)], None);
    assert_eq!(merged.tabs.len(), MAX_TABS);
    assert_eq!(merged.tabs[149].url, "https://149/");
    assert_eq!(merged.tabs[199].url, "https://1049/");
    assert_eq!(merged.active, 0);
}

#[test]
fn settings_keep_their_lines_and_gain_startup() {
    assert_eq!(
        Settings::default().serialize(),
        "search=DuckDuckGo\ntheme=System\nadblock=on\nsuspend=on\ndns=System default\nstartup=new\n"
    );
    let mut s = Settings { search: settings::Search::Bing, ..Settings::default() };
    s.startup = Startup::Continue;
    assert_eq!(
        s.serialize(),
        "search=Bing\ntheme=System\nadblock=on\nsuspend=on\ndns=System default\nstartup=continue\n"
    );
    assert_eq!(Settings::parse(&s.serialize()), s);
    assert_eq!(Settings::parse("startup=continue").startup, Startup::Continue);
    // Unknown names keep the default, which is also what "new" says.
    for text in ["", "startup=bogus", "startup=Pages", "startup="] {
        assert_eq!(Settings::parse(text), Settings::default(), "{text:?}");
    }
    // Other settings on the same file are read as before.
    assert!(!Settings::parse("startup=continue\nadblock=off").adblock);
}

#[test]
fn startup_pages_round_trip() {
    let pages = || vec!["https://a.test/".to_string(), "http://b.test/x;jsessionid=1".to_string()];
    let s = Settings { startup: Startup::Pages(pages()), ..Settings::default() };
    assert!(
        s.serialize()
            .ends_with("startup=pages\nstartup_pages=https://a.test/;http://b.test/x;jsessionid=1\n")
    );
    assert_eq!(Settings::parse(&s.serialize()), s);
    // An empty list is written as "pages" with an empty line, and read back as one.
    let s = Settings { startup: Startup::Pages(Vec::new()), ..Settings::default() };
    assert!(s.serialize().ends_with("startup=pages\nstartup_pages=\n"));
    assert_eq!(Settings::parse(&s.serialize()), s);
    assert_eq!(Settings::parse("startup=pages"), s);
    // Pages belong to "pages" only, whichever line comes first.
    assert_eq!(
        Settings::parse("startup_pages=https://a.test/\nstartup=pages").startup,
        Startup::Pages(vec!["https://a.test/".into()])
    );
    assert_eq!(Settings::parse("startup=new\nstartup_pages=https://a.test/"), Settings::default());
    assert_eq!(Settings::parse("startup=continue\nstartup_pages=https://a.test/").startup, Startup::Continue);
}

#[test]
fn startup_pages_are_checked() {
    let long = format!("https://long.test/{}", "a".repeat(MAX_STARTUP_URL));
    let exact = format!("https://exact.test/{}", "a".repeat(MAX_STARTUP_URL - "https://exact.test/".len()));
    let mut list = vec![
        "file:///C:/x".to_string(),
        "javascript:alert(1)".to_string(),
        "https://ctrl.test/\u{1}".to_string(),
        long.clone(),
        "not a url".to_string(),
        "https://".to_string(),
        "http://a b/".to_string(),
        exact.clone(),
    ];
    for i in 0..25 {
        list.push(format!("https://{i}.test/"));
    }
    let text = format!("startup=pages\nstartup_pages={}\n", list.join(";"));
    // Only web addresses, at most twenty, in their order.
    let mut expected = vec![exact];
    expected.extend((0..19).map(|i| format!("https://{i}.test/")));
    assert_eq!(Settings::parse(&text).startup, Startup::Pages(expected));
    // A line break is a control character in an address: it ends the line, and what
    // follows is not a setting.
    assert_eq!(
        Settings::parse("startup=pages\nstartup_pages=https://a.test/\nx=https://b.test/").startup,
        Startup::Pages(vec!["https://a.test/".into()])
    );

    // A `;` inside an address keeps it whole where no address follows it.
    let text = "startup=pages\nstartup_pages=https://a.test/1;2;https://b.test/;https://c.test/x;y\n";
    assert_eq!(
        Settings::parse(text).startup,
        Startup::Pages(vec![
            "https://a.test/1;2".into(),
            "https://b.test/".into(),
            "https://c.test/x;y".into()
        ])
    );
    assert_eq!(Settings::parse("startup=pages\nstartup_pages=").startup, Startup::Pages(Vec::new()));
    assert!(settings::is_page_url("https://a.test/") && settings::is_page_url("http://localhost:3000/"));
    assert!(!settings::is_page_url("https://a.test/\u{7f}") && !settings::is_page_url(&long));
    assert_eq!(MAX_STARTUP_PAGES, 20);
}

#[test]
fn custom_dns_server_is_kept_only_when_it_is_an_https_address() {
    use browser_core::settings::{Dns, Settings, is_dns_template};
    for good in ["https://dns.example/dns-query", "https://127.0.0.1:8443/dns-query{?dns}", "https://[::1]/q"]
    {
        assert!(is_dns_template(good), "{good}");
    }
    for bad in ["http://dns.example/dns-query", "dns.example", "https://", "https://a b/", "https://a/\n", ""]
    {
        assert!(!is_dns_template(bad), "{bad:?}");
    }
    let s = Settings {
        dns: Dns::Custom,
        dns_template: "https://dns.example/dns-query".into(),
        ..Default::default()
    };
    let again = Settings::parse(&s.serialize());
    assert_eq!(again, s);
    assert_eq!(again.dns_server(), Some("https://dns.example/dns-query"));
    // A damaged server address is not kept, and then the system's resolver is used.
    let parsed = Settings::parse("dns=Custom\ndns_template=javascript:alert(1)\n");
    assert_eq!((parsed.dns, parsed.dns_template.clone()), (Dns::Custom, String::new()));
    assert_eq!(parsed.dns_server(), None);
}

#[test]
fn a_startup_page_address_as_typed() {
    // A web address is kept as typed, with its scheme in lower case.
    assert_eq!(settings::page_address(" HTTPS://Example.com/News "), Some("https://Example.com/News".into()));
    assert_eq!(settings::page_address("http://[::1]:8080/x"), Some("http://[::1]:8080/x".into()));
    // A name alone is opened with https://, with its port and path.
    assert_eq!(settings::page_address("example.com/news"), Some("https://example.com/news".into()));
    assert_eq!(settings::page_address("localhost:3000"), Some("https://localhost:3000".into()));
    assert_eq!(
        settings::page_address("example.com:8080/path?q=1"),
        Some("https://example.com:8080/path?q=1".into())
    );
    // Anything with another scheme, or nothing that names a host, is refused.
    for typed in
        ["file:///C:/", "javascript:alert(1)", "data:,x", "user:pass@example.com", "", ":", "https://"]
    {
        assert_eq!(settings::page_address(typed), None, "{typed:?}");
    }
}
