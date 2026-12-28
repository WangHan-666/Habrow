use browser_core::adblock::{Blocker, FilterList, Stats};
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
    use browser_core::settings::{Search, Settings, Theme};
    let s = Settings { search: Search::Bing, theme: Theme::Dark, adblock: false, suspend: false };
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
