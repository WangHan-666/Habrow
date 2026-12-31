use browser_core::{
    navigation::{self, Verdict},
    permissions::{self, Decision, Kind, MAX_ENTRIES, Store},
    recovery::{Action, Recovery},
};

const SITE: &str = "https://example.com";

#[test]
fn origin_keeps_scheme_host_and_unusual_port() {
    let cases = [
        ("https://Example.COM:443/x?y#z", "https://example.com"),
        ("http://example.com:80/", "http://example.com"),
        ("http://example.com:8080/", "http://example.com:8080"),
        ("https://example.com:444", "https://example.com:444"),
        ("http://[::1]:8080/", "http://[::1]:8080"),
        ("http://[::1]:80/", "http://[::1]"),
        ("http://127.0.0.1/", "http://127.0.0.1"),
        ("https://user:password@example.com/", "https://example.com"),
        ("https://example.com", "https://example.com"),
        ("https://example.com/path", "https://example.com"),
        ("blob:https://Example.com/7a1b", "https://example.com"),
        // The same site spelled the other way is another site.
        ("http://example.com/", "http://example.com"),
        // Read as browsers read it, with the first slash as the start of the path.
        ("http:///x", "http://x"),
    ];
    for (url, expected) in cases {
        assert_eq!(permissions::origin(url).as_deref(), Some(expected), "{url}");
    }
}

#[test]
fn origin_refuses_what_is_not_a_web_site() {
    let cases = [
        "file:///c:/x",
        "file://server/share/x",
        "not a url",
        "",
        "https://",
        "about:blank",
        "about:srcdoc",
        "javascript:alert(1)",
        "data:text/html,hi",
        "blob:null/7a1b",
        "blob:data:text/html,hi",
        "filesystem:https://example.com/temporary/x",
        "ws://example.com",
        "wss://example.com",
        "ms-excel:https://example.com",
    ];
    for url in cases {
        assert_eq!(permissions::origin(url), None, "{url}");
    }
    let long = format!("https://example.com/{}", "a".repeat(40 * 1024));
    assert_eq!(permissions::origin(&long), None);
}

#[test]
fn origin_shows_international_names_in_ascii() {
    // Shown as it is looked up, so a look-alike domain cannot pass for another one.
    assert_eq!(
        permissions::origin("https://bücher.example/").as_deref(),
        Some("https://xn--bcher-kva.example")
    );
}

#[test]
fn kinds_have_fixed_names_and_only_two_are_not_sensitive() {
    let mut names: Vec<_> = Kind::ALL.iter().map(|k| k.name()).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), Kind::ALL.len());
    for kind in Kind::ALL {
        assert_eq!(Kind::from_webview(kind.name()), kind);
        assert_eq!(kind.is_sensitive(), !matches!(kind, Kind::Autoplay | Kind::AutomaticDownloads));
    }
    for name in ["", "Camera", "camera ", "camera\n", "unknown", "notifications-x"] {
        assert_eq!(Kind::from_webview(name), Kind::Unknown, "{name:?}");
    }
}

#[test]
fn decision_names_round_trip() {
    for decision in [Decision::Ask, Decision::Allow, Decision::Deny] {
        assert_eq!(Decision::parse_name(decision.name()), Some(decision));
    }
    for name in ["", "Allow", "allow ", "block", "unknown"] {
        assert_eq!(Decision::parse_name(name), None, "{name:?}");
    }
}

fn saved(store: &Store) -> Store {
    Store::parse(&store.serialize())
}

#[test]
fn store_round_trips() {
    let mut store = Store::default();
    store.set(SITE, Kind::Camera, Decision::Allow, 1_700_000_000);
    store.set(SITE, Kind::Geolocation, Decision::Deny, 1_700_000_001);
    store.set("http://[::1]:8080", Kind::Notifications, Decision::Deny, 1_700_000_002);
    let text = store.serialize();
    assert_eq!(
        text,
        "permissions v1\n\
         https://example.com\tcamera\tallow\t1700000000\n\
         https://example.com\tlocation\tdeny\t1700000001\n\
         http://[::1]:8080\tnotifications\tdeny\t1700000002\n"
    );
    let back = Store::parse(&text);
    assert_eq!(back, store);
    assert_eq!(back.len(), 3);
    assert!(!back.is_empty());
    assert_eq!(back.get(SITE, Kind::Camera), Decision::Allow);
    assert_eq!(back.get(SITE, Kind::Geolocation), Decision::Deny);
    assert_eq!(back.get(SITE, Kind::Microphone), Decision::Ask);
    assert_eq!(back.get("https://other.example", Kind::Camera), Decision::Ask);
    assert_eq!(back.origins(), vec!["http://[::1]:8080", SITE]);
    assert_eq!(
        back.entries_for(SITE),
        vec![(Kind::Camera, Decision::Allow), (Kind::Geolocation, Decision::Deny)]
    );
    assert_eq!(back.entries_for("https://nothing.example"), Vec::<(Kind, Decision)>::new());
}

#[test]
fn empty_store_serializes_to_its_first_line_only() {
    assert_eq!(Store::default().serialize(), "permissions v1\n");
    assert_eq!(Store::default(), Store::parse(""));
}

#[test]
fn get_defaults_to_ask() {
    let store = Store::default();
    for kind in Kind::ALL {
        assert_eq!(store.get(SITE, kind), Decision::Ask);
    }
    assert!(store.origins().is_empty());
    assert_eq!(store.len(), 0);
    assert!(store.is_empty());
}

#[test]
fn store_survives_damaged_lines() {
    let good = "https://example.com\tcamera\tallow\t1700000000";
    let lines = [
        good,
        // Too few and too many fields.
        "https://a.example\tcamera\tallow",
        "https://b.example\tcamera\tallow\t1700000000\textra",
        // No time, a time that is not one, or a negative one.
        "https://c.example\tcamera\tallow\t",
        "https://d.example\tcamera\tallow\tnext week",
        "https://e.example\tcamera\tallow\t-1",
        // A kind this version does not know, and the name of the unknown kind.
        "https://f.example\ttelepathy\tallow\t1700000000",
        "https://g.example\tunknown\tallow\t1700000000",
        "https://h.example\tCamera\tallow\t1700000000",
        // A decision that is not one, and "ask", which is never saved.
        "https://i.example\tcamera\tmaybe\t1700000000",
        "https://j.example\tcamera\task\t1700000000",
        // Origins that are not in the form `origin` gives.
        "example.com\tcamera\tallow\t1700000000",
        "https://Example.com\tcamera\tallow\t1700000000",
        "file:///c:/x\tcamera\tallow\t1700000000",
        "https://k.example:443\tcamera\tallow\t1700000000",
        "\tcamera\tallow\t1700000000",
        "",
    ];
    let text = format!("permissions v1\n{}\n", lines.join("\n"));
    let store = Store::parse(&text);
    assert_eq!(store.origins(), vec![SITE]);
    assert_eq!(store.get(SITE, Kind::Camera), Decision::Allow);
}

#[test]
fn store_without_its_first_line_is_empty() {
    let good = format!("{SITE}\tcamera\tallow\t1700000000");
    for text in
        ["", "\npermissions v1\n", "permissions v2\n", "permissions  v1", good.as_str(), "Permissions v1\n"]
    {
        assert_eq!(Store::parse(text), Store::default(), "{text:?}");
    }
    assert_eq!(Store::parse(&format!("permissions v1\r\n{good}")).len(), 1);
}

#[test]
fn store_ends_at_the_first_damaged_bit_of_a_truncated_file() {
    let mut store = Store::default();
    store.set(SITE, Kind::Camera, Decision::Allow, 10);
    store.set("https://b.example", Kind::Microphone, Decision::Deny, 11);
    let text = store.serialize();
    // A last line without its newline is whole; one cut short is left out, and so is
    // everything after the cut.
    let whole = [text.len() - 1, text.len()];
    for cut in whole {
        assert_eq!(Store::parse(&text[..cut]).len(), 2, "cut at {cut}");
    }
    let cut = text.len() - 5;
    assert_eq!(Store::parse(&text[..cut]).origins(), vec![SITE], "cut at {cut}");
    let cut = "permissions v1\n".len() + 3;
    assert_eq!(Store::parse(&text[..cut]), Store::default(), "cut at {cut}");
    assert_eq!(Store::parse(&text[.."permissions v1".len()]), Store::default());
}

#[test]
fn store_keeps_the_newest_answers_of_an_oversized_file() {
    let mut lines = String::from("permissions v1\n");
    // The newest answers come first, as in a file from a clock that was put right.
    for i in 300..800 {
        lines.push_str(&format!("https://site{i}.example\tcamera\tallow\t{i}\n"));
    }
    for i in 0..300 {
        lines.push_str(&format!("https://site{i}.example\tcamera\tallow\t{i}\n"));
    }
    let store = Store::parse(&lines);
    assert_eq!(store.len(), MAX_ENTRIES);
    assert_eq!(store.get("https://site0.example", Kind::Camera), Decision::Ask);
    assert_eq!(store.get("https://site299.example", Kind::Camera), Decision::Ask);
    assert_eq!(store.get("https://site300.example", Kind::Camera), Decision::Allow);
    assert_eq!(store.get("https://site799.example", Kind::Camera), Decision::Allow);
    assert_eq!(saved(&store), store);
}

#[test]
fn store_forgets_the_oldest_answer_first() {
    let mut store = Store::default();
    for i in 0..MAX_ENTRIES {
        store.set(&format!("https://site{i}.example"), Kind::Camera, Decision::Allow, 1000 + i as u64);
    }
    // An answer saved with an old time is the oldest, wherever it sits in the list.
    store.set("https://late.example", Kind::Camera, Decision::Allow, 5);
    assert_eq!(store.len(), MAX_ENTRIES);
    assert_eq!(store.get("https://late.example", Kind::Camera), Decision::Ask);
    assert_eq!(store.get("https://site0.example", Kind::Camera), Decision::Allow);
    store.set("https://new.example", Kind::Camera, Decision::Allow, 5000);
    assert_eq!(store.len(), MAX_ENTRIES);
    assert_eq!(store.get("https://site0.example", Kind::Camera), Decision::Ask);
    assert_eq!(store.get("https://site1.example", Kind::Camera), Decision::Allow);
    assert_eq!(store.get("https://new.example", Kind::Camera), Decision::Allow);
}

#[test]
fn setting_again_replaces_and_ask_removes() {
    let mut store = Store::default();
    store.set(SITE, Kind::Camera, Decision::Allow, 10);
    store.set(SITE, Kind::Camera, Decision::Deny, 20);
    assert_eq!(store.len(), 1);
    assert_eq!(store.get(SITE, Kind::Camera), Decision::Deny);
    assert_eq!(saved(&store), store);
    store.set(SITE, Kind::Camera, Decision::Ask, 30);
    assert_eq!(store.get(SITE, Kind::Camera), Decision::Ask);
    assert!(store.is_empty());
    // Nothing is remembered for a kind this version does not know.
    store.set(SITE, Kind::Unknown, Decision::Allow, 40);
    assert!(store.is_empty());
}

#[test]
fn store_forgets_sites() {
    let mut store = Store::default();
    store.set(SITE, Kind::Camera, Decision::Allow, 10);
    store.set(SITE, Kind::Microphone, Decision::Deny, 11);
    store.set("https://b.example", Kind::Camera, Decision::Allow, 12);
    assert!(!store.remove("https://nothing.example", Kind::Camera));
    assert!(store.remove(SITE, Kind::Camera));
    assert_eq!(store.get(SITE, Kind::Microphone), Decision::Deny);
    assert_eq!(store.remove_origin(SITE), 1);
    assert_eq!(store.remove_origin(SITE), 0);
    assert_eq!(store.origins(), vec!["https://b.example"]);
    store.clear();
    assert!(store.is_empty());
    assert_eq!(store.serialize(), "permissions v1\n");
}

#[test]
fn web_pages_and_their_own_documents_are_allowed() {
    let cases = [
        "https://example.com/",
        "http://example.com/a?b=c#d",
        "blob:https://example.com/7a1b",
        "blob:null/7a1b",
        "filesystem:https://example.com/temporary/x.html",
        "about:blank",
        "about:srcdoc",
        "about:blank#top",
        "about:blank?",
        "about:BLANK",
        "About:SrcDoc",
    ];
    for uri in cases {
        assert_eq!(navigation::check(uri, false), Verdict::Allow, "{uri}");
        assert_eq!(navigation::check(uri, true), Verdict::Allow, "{uri}");
        assert!(!navigation::is_local_file(uri), "{uri}");
    }
}

#[test]
fn other_schemes_are_cancelled_whatever_typed_says() {
    let cases = [
        "javascript:alert(1)",
        "JavaScript:alert(1)",
        "data:text/html,<script>alert(1)</script>",
        "vbscript:msgbox(1)",
        "ms-word:https://example.com",
        "shell:Downloads",
        "search:query",
        "view-source:https://example.com",
        "about:config",
        "about",
        "about:",
        "",
        "example.com",
        "/path",
        "#fragment",
        "javascript:",
        "blob",
    ];
    for uri in cases {
        assert_eq!(navigation::check(uri, false), Verdict::Cancel, "{uri}");
        assert_eq!(navigation::check(uri, true), Verdict::Cancel, "{uri}");
    }
}

#[test]
fn local_files_open_only_when_typed() {
    let cases = [
        "file:///c:/x.html",
        "FILE:///C:/x.html",
        "File:///c:/x",
        "file:///c:/x.html#y",
        "file:///C:/x",
        "file://server/share/x",
    ];
    for uri in cases {
        assert_eq!(navigation::check(uri, false), Verdict::Cancel, "{uri}");
        assert_eq!(navigation::check(uri, true), Verdict::Allow, "{uri}");
        assert!(navigation::is_local_file(uri), "{uri}");
    }
}

#[test]
fn leading_whitespace_is_ignored_and_control_characters_do_not_hide_a_scheme() {
    assert_eq!(navigation::check(" \t\nhttps://example.com", false), Verdict::Allow);
    assert_eq!(navigation::check("\u{1}https://example.com", false), Verdict::Allow);
    assert_eq!(navigation::check("  javascript:alert(1)", true), Verdict::Cancel);
    assert_eq!(navigation::check(" \u{0}file:///c:/x", false), Verdict::Cancel);
    assert!(navigation::is_local_file(" \u{0}file:///c:/x"));
    // Browsers would strip the line break and run the script; here it is only cancelled.
    for uri in
        ["java\nscript:alert(1)", "java\tscript:alert(1)", "jav\x00ascript:alert(1)", "ht\ntps://example.com"]
    {
        assert_eq!(navigation::check(uri, true), Verdict::Cancel, "{uri:?}");
    }
    assert!(!navigation::is_local_file("fi\nle:///c:/x"));
}

#[test]
fn recovery_reloads_twice_then_tells_the_user() {
    let mut recovery = Recovery::default();
    assert_eq!(recovery.failed(1_000), Action::Reload);
    assert_eq!(recovery.failed(1_020), Action::Reload);
    assert_eq!(recovery.failed(1_040), Action::TellUser);
    assert_eq!(recovery.failed(1_050), Action::TellUser);
}

#[test]
fn recovery_counts_failures_inside_sixty_seconds_only() {
    let mut recovery = Recovery::default();
    // Two failures, then the window passes one failure at a time.
    assert_eq!(recovery.failed(1_000), Action::Reload);
    assert_eq!(recovery.failed(1_030), Action::Reload);
    // Exactly sixty seconds later the first one is forgotten.
    assert_eq!(recovery.failed(1_060), Action::Reload);
    assert_eq!(recovery.failed(1_061), Action::TellUser);
    assert_eq!(recovery.failed(1_089), Action::TellUser);
    assert_eq!(recovery.failed(1_090), Action::Reload);
    assert_eq!(recovery.failed(1_119), Action::TellUser);
    assert_eq!(recovery.failed(1_120), Action::Reload);
}

#[test]
fn recovery_starts_over_after_a_good_page_and_when_time_goes_backwards() {
    let mut recovery = Recovery::default();
    assert_eq!(recovery.failed(1_000), Action::Reload);
    assert_eq!(recovery.failed(1_001), Action::Reload);
    recovery.reset();
    assert_eq!(recovery.failed(1_002), Action::Reload);
    assert_eq!(recovery.failed(1_003), Action::Reload);
    // A clock set back does not make old failures young again: they still count.
    assert_eq!(recovery.failed(900), Action::TellUser);
}

#[test]
fn page_scripts_run_without_counting_as_a_click() {
    use browser_core::adblock::{evaluated, evaluation};
    let params: serde_json::Value = serde_json::from_str(&evaluation("a(\"b\")")).unwrap();
    assert_eq!(params["expression"], "a(\"b\")");
    assert_eq!(params["userGesture"], false);
    assert_eq!(evaluated(r#"{"result":{"value":{"c":["x"]}}}"#), r#"{"c":["x"]}"#);
    assert_eq!(evaluated(r#"{"result":{"type":"undefined"}}"#), "");
    assert_eq!(evaluated("junk"), "");
}
