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
    assert!(looks_like_filter_list(&format!("! Title: uBlock filters\n{}", "||a.example^\n".repeat(1000))));
}

const YOUTUBE_RULES: &str = "www.youtube.com##+js(set, ytInitialPlayerResponse.adPlacements, undefined)
www.youtube.com##+js(trusted-rpfr, '\"adSlots\"', '\"no_ads\"', player?)
";

#[test]
fn scriptlets_run_on_youtube_only_and_trust_only_ublock() {
    let ublock = Blocker::new(&[FilterList::Ublock(YOUTUBE_RULES)]);
    let script = ublock.document_script();
    assert!(script.contains("location.hostname==='www.youtube.com'"));
    assert!(!script.contains("location.hostname==='m.youtube.com'"));
    assert!(script.contains("function setConstant("), "scriptlet code is included");
    assert!(script.contains("function trustedReplaceFetchResponse("));

    // The same rules from any other list get no trusted scriptlet.
    let other = Blocker::new(&[FilterList::Standard(YOUTUBE_RULES)]).document_script();
    assert!(other.contains("function setConstant("));
    assert!(!other.contains("function trustedReplaceFetchResponse("));

    // Nothing for other sites, and nothing once YouTube is allowed.
    let elsewhere = Blocker::new(&[FilterList::Ublock("news.test##+js(set, ads, false)\n")]);
    assert_eq!(elsewhere.document_script(), "");
    let mut allowed = Blocker::deserialize(&ublock.serialize()).unwrap();
    assert!(allowed.document_script().contains("function trustedReplaceFetchResponse("), "after a restart");
    allowed.allow_site("youtube.com");
    assert_eq!(allowed.document_script(), "");
}

#[test]
fn ublock_lists_skip_what_is_for_other_browsers() {
    let list = "!#if env_firefox
||firefox.example^
!#else
||other.example^
!#endif
!#if env_chromium && !env_mobile
||chromium.example^
!#if ext_ubol
||lite.example^
!#endif
!#endif
!#if ext_ubol || cap_html_filtering
||neither.example^
!#endif
||always.example^
";
    let mut b = Blocker::new(&[FilterList::Ublock(list)]);
    for (host, blocked) in [
        ("firefox", false),
        ("other", true),
        ("chromium", true),
        ("lite", false),
        ("neither", false),
        ("always", true),
    ] {
        let url = format!("https://{host}.example/a.js");
        assert_eq!(b.should_block(&url, PAGE, PAGE, "script", "GET"), blocked, "{host}");
    }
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
        restore: false,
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

#[test]
fn suggests_pages_already_visited() {
    use browser_core::{history::History, settings::Shortcut, suggest::suggest};
    let mut h = History::default();
    let visits = [
        ("https://www.github.com/", "GitHub"),
        ("https://news.test/git-tips", "Tips"),
        ("https://docs.test/a", "Git handbook"),
        ("https://gitlab.test/", "GitLab"),
        ("https://gitlab.test/", "GitLab"),
        ("https://other.test/", "Other"),
        ("https://gitlab.test/", "GitLab"),
    ];
    for (time, (url, title)) in visits.iter().enumerate() {
        h.record(url, title, time as u64);
    }
    let urls =
        |typed: &str, limit| suggest(&h, &[], typed, limit).into_iter().map(|s| s.url).collect::<Vec<_>>();
    // Address prefix first (most visited, ignoring "www."), then title word, then the rest.
    assert_eq!(
        urls("git", 6),
        [
            "https://gitlab.test/",
            "https://www.github.com/",
            "https://docs.test/a",
            "https://news.test/git-tips"
        ]
    );
    assert_eq!(urls("  GIT  ", 1), ["https://gitlab.test/"]);
    assert_eq!(urls("https://www.github", 6), ["https://www.github.com/"]);
    assert_eq!(urls("git handbook", 6), ["https://docs.test/a"]);
    assert!(urls("", 6).is_empty() && urls("   ", 6).is_empty() && urls("zzz", 6).is_empty());

    // Shortcuts are suggested even without a visit, such as in a private window.
    let shortcuts = [Shortcut { url: "https://mail.test/".into(), title: "Mail".into() }];
    let found = suggest(&History::default(), &shortcuts, "mai", 6);
    assert_eq!(found.len(), 1);
    assert_eq!((found[0].url.as_str(), found[0].title.as_str()), ("https://mail.test/", "Mail"));
}

#[test]
fn dragged_tabs_land_between_the_others() {
    use browser_core::tabs::drop_index;
    let others = [100, 300, 500];
    for (x, expected) in [(0, 0), (101, 1), (299, 1), (301, 2), (900, 3)] {
        assert_eq!(drop_index(x, &others, 0, false), expected, "at {x}");
    }
    // Pinned tabs stay in front: neither kind crosses the boundary.
    assert_eq!(drop_index(0, &others, 2, false), 2);
    assert_eq!(drop_index(900, &others, 2, true), 2);
    assert_eq!(drop_index(0, &others, 2, true), 0);
    assert_eq!(drop_index(50, &[], 0, false), 0);
}

#[test]
fn another_window_hands_over_only_what_is_safe() {
    use browser_core::tabs::{MAX_MOVED_URL, pack_tab, unpack_tab};
    let url = "https://example.com/?q=1";
    assert_eq!(unpack_tab(&pack_tab(false, url), false), Some(url));
    assert_eq!(unpack_tab(&pack_tab(true, ""), true), Some(""));
    // Private and normal windows never exchange tabs.
    assert_eq!(unpack_tab(&pack_tab(true, url), false), None);
    assert_eq!(unpack_tab(&pack_tab(false, url), true), None);
    for bad in ["file:///c:/secret", "javascript:alert(1)", "--private", "https://a.test/\n--x"] {
        assert_eq!(unpack_tab(&pack_tab(false, bad), false), None, "{bad}");
    }
    let long = format!("https://a.test/{}", "a".repeat(MAX_MOVED_URL));
    assert_eq!(unpack_tab(&pack_tab(false, &long), false), None);
    assert_eq!(unpack_tab(&[], false), None);
    assert_eq!(unpack_tab(&[b'N', 0xFF], false), None);
}

#[test]
fn session_round_trip_and_damage() {
    use browser_core::session::*;
    let tab = |url: &str, title: &str, pinned, active| Saved {
        url: url.into(),
        title: title.into(),
        pinned,
        active,
    };
    let kept = [tab("https://a.example/", "A", true, false), tab("http://b.example/", "B", false, true)];
    assert_eq!(parse(&serialize(&kept)), kept);
    // The new tab page and anything that is not a web page is left out.
    let other = [tab("", "New tab", false, true), tab("file:///c:/x.exe", "x", false, false)];
    assert_eq!(serialize(&other), "");
    assert_eq!(parse("junk\n--\tjavascript:alert(1)\tx\n--\thttps://a.example/\n"), []);
    let odd = serialize(&[tab("https://a.example/", "a\tb\nc", false, false)]);
    assert_eq!(parse(&odd), [tab("https://a.example/", "a b c", false, false)]);
    assert_eq!(parse(&"--\thttps://a.example/\tA\n".repeat(MAX_TABS + 5)).len(), MAX_TABS);
}

#[test]
fn sessions_of_several_windows_merge() {
    use browser_core::session::*;
    let tab = |url: &str, pinned, active| Saved { url: url.into(), title: String::new(), pinned, active };
    let first = vec![tab("https://a.example/", false, true)];
    let second = vec![tab("https://b.example/", true, false), tab("https://c.example/", false, true)];
    let merged = merge([first, second]);
    let urls: Vec<_> = merged.iter().map(|t| (t.url.as_str(), t.active)).collect();
    assert_eq!(
        urls,
        [("https://b.example/", false), ("https://a.example/", true), ("https://c.example/", false)]
    );
}

#[test]
fn scripts_run_without_counting_as_a_click() {
    use browser_core::adblock::{evaluated, evaluation};
    let params: serde_json::Value = serde_json::from_str(&evaluation("a(\"b\")\n")).unwrap();
    assert_eq!(params["expression"], "a(\"b\")\n");
    assert_eq!(params["userGesture"], false);
    assert_eq!(evaluated(r#"{"result":{"type":"object","value":{"c":["x"]}}}"#), r#"{"c":["x"]}"#);
    assert_eq!(evaluated(r#"{"result":{"type":"undefined"}}"#), "");
    assert_eq!(evaluated("junk"), "");
}
