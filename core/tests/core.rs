use browser_core::adblock::{Blocker, FilterList, Stats, apply_script};
use browser_core::omnibox::resolve;

const RULES: &str = "||ads.example^\n||tracker.example^$third-party\n/banner.$image\n@@||ads.example/ok.js\n";
const PAGE: &str = "https://news.test/";

fn blocker() -> Blocker {
    Blocker::new(&[FilterList::Standard(RULES), FilterList::Hosts("0.0.0.0 hosts.example\n")])
}

#[test]
fn blocks_and_allows() {
    let mut b = blocker();
    let cases = [
        ("https://ads.example/a.js", PAGE, "script", true),
        ("https://ads.example/ok.js", PAGE, "script", false),
        ("https://tracker.example/t.gif", PAGE, "image", true),
        ("https://tracker.example/t.gif", "https://tracker.example/", "image", false),
        ("https://cdn.test/banner.png", PAGE, "image", true),
        ("https://cdn.test/banner.js", PAGE, "script", false),
        ("https://hosts.example/x", PAGE, "xhr", true),
        ("https://news.test/app.js", PAGE, "script", false),
        ("not a url", PAGE, "script", false),
    ];
    for (url, page, kind, expected) in cases {
        assert_eq!(b.should_block(url, page, page, kind, "GET"), expected, "{url} from {page} as {kind}");
    }
    assert_eq!(b.stats, Stats { blocked: 4, allowed: 5 });
}

#[test]
fn site_allowlist_covers_subdomains_only() {
    let mut b = blocker();
    let ad = "https://ads.example/a.js";
    b.allow_site("News.test");
    assert!(!b.should_block(ad, PAGE, PAGE, "script", "GET"));
    assert!(!b.should_block(ad, "https://m.news.test/", "https://m.news.test/", "script", "GET"));
    assert!(b.should_block(ad, "https://fakenews.test/", "https://fakenews.test/", "script", "GET"));
    // A frame from another site inside an allowed page stays allowed.
    assert!(!b.should_block(ad, "https://frame.example/", PAGE, "script", "GET"));
    b.disallow_site("news.test");
    assert!(b.should_block(ad, PAGE, PAGE, "script", "GET"));
}

#[test]
fn engine_round_trip_and_corrupt_data() {
    let data = blocker().serialize();
    let mut restored = Blocker::deserialize(&data).expect("round trip");
    assert!(restored.should_block("https://ads.example/a.js", PAGE, PAGE, "script", "GET"));
    assert!(Blocker::deserialize(&data[..data.len() / 2]).is_none());
    assert!(Blocker::deserialize(b"junk").is_none());
}

#[test]
fn engine_can_be_built_on_a_worker_thread() {
    let b = std::thread::spawn(blocker).join().unwrap();
    assert_eq!(b.stats, Stats::default());
}

#[test]
fn omnibox() {
    let search = "https://s.test/?q=%s";
    let cases = [
        ("https://a.com/x", "https://a.com/x"),
        ("a.com", "https://a.com/"),
        ("a.com:8080/p", "https://a.com:8080/p"),
        ("localhost:3000", "http://localhost:3000/"),
        ("127.0.0.1", "http://127.0.0.1/"),
        ("rust", "https://s.test/?q=rust"),
        ("42", "https://s.test/?q=42"),
        ("rust lang", "https://s.test/?q=rust+lang"),
        ("javascript:alert(1.5)", "https://s.test/?q=javascript%3Aalert%281.5%29"),
        ("data:text/html,x.y", "https://s.test/?q=data%3Atext%2Fhtml%2Cx.y"),
        ("bank.com@evil.test", "https://s.test/?q=bank.com%40evil.test"),
    ];
    for (input, expected) in cases {
        assert_eq!(resolve(input, search).as_deref(), Some(expected), "{input}");
    }
    assert_eq!(resolve("  ", search), None);
}

#[test]
fn rejects_bad_downloads() {
    use browser_core::adblock::looks_like_filter_list;
    assert!(looks_like_filter_list(&format!("[Adblock Plus 2.0]\n{}", "||a.example^\n".repeat(1000))));
    assert!(!looks_like_filter_list("[Adblock Plus 2.0]\n"));
    assert!(!looks_like_filter_list(&"<html>error</html>".repeat(1000)));
}

#[test]
fn settings_round_trip_and_damage() {
    use browser_core::settings::{Dns, Search, Settings, Theme};
    let s = Settings {
        search: Search::Bing,
        theme: Theme::Dark,
        adblock: false,
        suspend: false,
        dns: Dns::Quad9,
    };
    assert_eq!(Settings::parse(&s.serialize()), s);
    assert_eq!(Settings::parse("junk\nsearch=Nope\nadblock=???"), Settings::default());
}

#[test]
fn shortcuts() {
    use browser_core::settings::*;
    let mut list = Vec::new();
    assert!(add_shortcut(&mut list, "https://a.example/", "A\tb\nc"));
    assert!(!add_shortcut(&mut list, "https://a.example/", "again"));
    assert!(!add_shortcut(&mut list, "file:///c:/x.exe", "no"));
    assert!(!add_shortcut(&mut list, "javascript:alert(1)", "no"));
    assert_eq!(parse_shortcuts(&serialize_shortcuts(&list)), list);
    for i in 0..20 {
        add_shortcut(&mut list, &format!("https://{i}.example/"), "x");
    }
    assert_eq!(list.len(), MAX_SHORTCUTS);
    assert!(parse_shortcuts("file:///x\ty\nbroken").is_empty());
}

#[test]
fn history_records_searches_and_survives_damage() {
    use browser_core::history::{History, MAX_VISITS};
    let mut h = History::default();
    assert!(!h.record("file:///c:/x", "no", 1));
    assert!(h.record("https://a.example/", "Alpha\tpage", 1));
    assert!(h.record("https://a.example/", "Alpha", 2));
    assert!(h.record("https://b.example/", "Beta", 3));
    assert_eq!(h.visits.len(), 2);
    assert!(h.retitle("https://b.example/", "Bravo"));
    assert_eq!(h.search("alpha"), [0]);
    assert_eq!(h.search(""), [1, 0]);
    let again = History::parse(&format!("junk\n{}x\ty\n", h.serialize()));
    assert_eq!(again.visits, h.visits);
    for i in 0..MAX_VISITS + 5 {
        h.record(&format!("https://{i}.example/"), "", i as u64);
    }
    assert_eq!(h.visits.len(), MAX_VISITS);
}

#[test]
fn risky_files_sizes_and_zoom() {
    use browser_core::browsing::*;
    for name in ["a.exe", "a.EXE", "a.pdf.scr", "a.exe. ", r"C:\d\a.msi"] {
        assert!(is_risky(name), "{name}");
    }
    for name in ["a.pdf", "a.zip", "exe", r"C:\a.exe\photo.jpg"] {
        assert!(!is_risky(name), "{name}");
    }
    assert_eq!(format_size(500), "500 B");
    assert_eq!(format_size(1_572_864), "1.5 MB");
    assert_eq!(zoom_step(1.0, true), 1.1);
    assert_eq!(zoom_step(1.0, false), 0.9);
    assert_eq!(zoom_step(5.0, true), 5.0);
}

#[test]
fn dns_preference_keeps_other_settings() {
    use browser_core::browsing::dns_preference;
    let set = dns_preference(Some(r#"{"other":1}"#), Some("https://d.example/q")).unwrap();
    assert!(set.contains(r#""other":1"#) && set.contains(r#""mode":"secure""#));
    assert_eq!(dns_preference(Some(&set), Some("https://d.example/q")), None);
    assert_eq!(dns_preference(Some(&set), None).unwrap(), r#"{"other":1}"#);
    assert_eq!(dns_preference(None, None), None);
    assert_eq!(dns_preference(Some("not json"), Some("https://d.example/q")), None);
}

#[test]
fn hides_ad_elements() {
    let rules = "##.ad-box\n###ad-slot\n##.kept\nnews.test#@#.kept\n127.0.0.1##.promo\n\
                 ##.bad{color:red}\n@@||quiet.test^$generichide\n";
    let mut b = Blocker::new(&[FilterList::Standard(rules)]);
    let report = r#"{"c":["ad-box","kept","other","bad"],"i":["ad-slot"]}"#;

    let news = b.cosmetic(PAGE).expect("web page");
    let css = b.generic_css(&news, report);
    assert!(css.contains(".ad-box{display:none!important}"), "{css}");
    assert!(css.contains("#ad-slot{display:none!important}"), "{css}");
    assert!(!css.contains(".kept"), "site exception: {css}");
    assert!(!css.contains("color:red"), "{css}");

    let local = b.cosmetic("http://127.0.0.1:8765/x.html").expect("web page");
    assert!(local.css.contains(".promo{display:none!important}"), "{}", local.css);
    assert!(!news.css.contains(".promo"));

    let quiet = b.cosmetic("https://quiet.test/").expect("web page");
    assert_eq!(b.generic_css(&quiet, report), "");

    // The page writes the report.
    for junk in ["", "null", "[1]", r#"{"c":"ad-box"}"#, r#"{"c":[1,{}]}"#] {
        assert_eq!(b.generic_css(&news, junk), "", "{junk}");
    }
    assert_eq!(b.generic_css(&news, &" ".repeat(2 << 20)), "");

    assert!(b.cosmetic("about:blank").is_none());
    b.allow_site("news.test");
    assert!(b.cosmetic(PAGE).is_none());
}

#[test]
fn apply_script_quotes_the_rules() {
    let script = apply_script("a[title=\"x\"]\n");
    assert!(script.contains(r#"replaceSync("a[title=\"x\"]\n")"#), "{script}");
}
