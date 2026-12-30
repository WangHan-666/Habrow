//! Custom rules, list files, statistics and the page scripts of the ad blocker.

use browser_core::{
    adblock::{
        Blocker, COLLECT_NAMES, FilterList, OBSERVER_SCRIPT, engine, names_from_report, rules_in, site_host,
        tracker_engine,
    },
    rules::{self, CUSTOM, LISTS, ListStatus, Problem, State},
};

const PAGE: &str = "https://news.test/";

#[test]
fn custom_rules_that_work() {
    let accepted = [
        "||ads.example^",
        "||ads.example^$third-party",
        "||example.com^$~third-party",
        "@@||ads.example/ok.js",
        "@@||ads.example^$document",
        "@@||ads.example^$generichide",
        "/banner.$image",
        "/^https?:\\/\\/track\\./$xhr",
        "||tracker.example^$domain=news.test|blog.test",
        "||tracker.example^$script,domain=~news.test",
        "||example.com^$popup",
        "||example.com^$important",
        "||example.com^$method=get|post",
        "||example.com^$to=cdn.example",
        "advert",
        "https://ads.example^",
        "-ad-banner.",
        "##.ad-box",
        "###ad-slot",
        "example.com##.ad",
        "example.com,~sub.example.com##.ad",
        "~example.com##.ad",
        "example.com#@#.ad",
        "example.com#@#.ad",
        "##div[data-ad]",
        "example.com#?#.ad:has(.label)",
        "  ##.padded  ",
    ];
    for rule in accepted {
        assert_eq!(rules::check(rule).ok(), Some(rule.trim()), "{rule}");
    }
    // The limit is inclusive, and measured after trimming.
    let longest = format!("||{}^", "a".repeat(508));
    assert_eq!(rules::check(&longest).ok(), Some(longest.as_str()));
}

#[test]
fn custom_rules_this_build_cannot_run() {
    let unsupported = [
        // Scriptlets.
        "example.com##+js(set-constant, adblock, false)",
        "##+js(set-constant, adblock, false)",
        // AdGuard syntax.
        "#$#.ad { display: none; }",
        "example.com#$#.ad { display: none; }",
        "#%#//scriptlet('set-constant', 'adblock', 'false')",
        "||ads.example^$$script",
        // Redirects, policies and address rewriting.
        "||ads.example^$redirect=noopjs",
        "||ads.example^$redirect-rule=noopjs",
        "||ads.example^$csp=script-src 'none'",
        "||ads.example^$removeparam=utm_source",
        // Styles and removals need more than a style sheet.
        "example.com##.ad:style(display: none)",
        "example.com##.ad { display: none }",
        "example.com##.ad:remove()",
        "example.com##.ad:remove-attr(id)",
        "example.com##.ad:remove-class(ad)",
        // Procedural operators.
        "example.com##.ad:has-text(Sponsored)",
        "example.com##.ad:matches-css(display: block)",
        "example.com##.ad:upward(2)",
        "example.com##.ad:xpath(../..)",
        "example.com##.ad:contains(Ad)",
        // HTML filtering.
        "example.com##^script[data-ad]",
        // Braces and spaces in network rules.
        "||ads.example^{",
        "/banner.{/",
        "0.0.0.0 ads.example",
        // Options the engine does not know, and rules it refuses.
        "||ads.example^$webrtc",
        "||ads.example^$elemhide",
        "@@##.ad",
        "##",
        "~example.com#@#.ad",
    ];
    for rule in unsupported {
        assert_eq!(rules::check(rule), Err(Problem::Unsupported), "{rule}");
    }
    let long = format!("||{}^", "a".repeat(510));
    assert_eq!(rules::check(&long), Err(Problem::TooLong));
    assert_eq!(rules::check(&" ".repeat(600)), Err(Problem::Comment));
}

#[test]
fn custom_rule_comments_and_headers() {
    for line in [
        "",
        "   ",
        "! comment",
        "! Title: My rules",
        "[Adblock Plus 2.0]",
        " [Adblock Plus 3.18.1] ",
        "[uBlock Origin 1.60.0]",
        "# a comment",
        "#",
    ] {
        assert_eq!(rules::check(line), Err(Problem::Comment), "{line:?}");
    }
}

#[test]
fn custom_list_is_parsed_leniently() {
    let text = "[Adblock Plus 2.0]\r\n! my rules\r\n\r\n||ads.example^\r\n  ##.ad  \r\n\
                example.com##+js(x)\r\n/a very long line that is not a rule at all really not\r\n\
                ||ok.example^\r\n";
    let parsed = rules::parse(text);
    assert_eq!(parsed.rules, ["||ads.example^", "##.ad", "||ok.example^"]);
    assert_eq!(parsed.rejected, 2, "the scriptlet and the long line");
    assert_eq!(rules::parse(""), rules::Parsed::default());
    assert_eq!(rules::parse("! only a comment\n").rejected, 0);

    // A file that is far too long stops loading rules but keeps counting.
    let many = "||a.example^\n".repeat(rules::MAX_RULES + 3);
    let parsed = rules::parse(&many);
    assert_eq!((parsed.rules.len(), parsed.rejected), (rules::MAX_RULES, 3));
}

#[test]
fn enabled_flags_round_trip_and_survive_damage() {
    let names: Vec<&str> = LISTS.iter().map(|l| l.name).collect();
    for bits in 0..8 {
        let on: Vec<bool> = (0..3).map(|i| bits & (1 << i) != 0).collect();
        assert_eq!(rules::parse_enabled(&rules::serialize_enabled(&names, &on), &names), on);
    }
    let on = |text: &str| rules::parse_enabled(text, &names);
    assert_eq!(on(""), [true, true, true]);
    assert_eq!(on("easylist=off\n"), [false, true, true]);
    assert_eq!(on("easyprivacy = OFF\ncustom=off\n"), [true, false, false]);
    assert_eq!(on("easylist=0\neasylist=no\njunk=off\n"), [true, true, true]);
    assert_eq!(on(&format!("easylist=on\n{}", "x=off\n".repeat(1000))), [true, true, true]);
    assert_eq!(on(&format!("{}=off", "x".repeat(100_000))), [true, true, true]);
    // A list the file does not know keeps its default.
    assert_eq!(rules::parse_enabled("a=off\n", &["a", "b"]), [false, true]);
}

fn status(state: State, time: u64) -> ListStatus {
    ListStatus { name: "easylist".into(), state, time, rejected: 0, rules: 0 }
}

#[test]
fn status_file_round_trip_and_skips_damage() {
    let lists = vec![
        status(State::Ok, 1_800_000_000),
        ListStatus {
            name: "custom".into(),
            state: State::Unchanged,
            time: 1_800_000_001,
            rejected: 2,
            rules: 12,
        },
    ];
    assert_eq!(rules::parse_status(&rules::serialize_status(&lists)), lists);
    let text = "easylist\tok\t1800000000\n\nbroken\n\
                 easyprivacy\tlater\t1800000000\n\
                 custom\tmissing\tnot-a-time\t2\t5\n\
                 unknown list\tok\t1800000000\t1\t1\n\
                 <script>\tok\t1800000000\n\
                 custom\tfailed\t1800000002\tx\t5\n\
                 easylist\tunchanged\t1800000003\textra\n";
    let parsed = rules::parse_status(text);
    assert_eq!(
        parsed,
        [
            status(State::Ok, 1_800_000_000),
            ListStatus {
                name: "custom".into(),
                state: State::Failed,
                time: 1_800_000_002,
                rejected: 0,
                rules: 5
            },
            status(State::Unchanged, 1_800_000_003)
        ]
    );
    assert!(rules::parse_status("").is_empty());
    // No more than a handful of lines, none longer than a line of text.
    let many = "easylist\tok\t1\n".repeat(100);
    assert_eq!(rules::parse_status(&many).len(), 16);
    let long = format!("easylist\tok\t1\t{}\t0", "9".repeat(300));
    assert!(rules::parse_status(&long).is_empty());
}

#[test]
fn dashboard_text_for_a_list() {
    let now = 1_800_000_000;
    let (ok, failed, missing, unchanged) = (
        status(State::Ok, now - 30),
        status(State::Failed, now - 3 * 3600),
        status(State::Missing, now),
        status(State::Unchanged, now - 2 * 3600),
    );
    let easylist = LISTS[0];
    let describe = |s: Option<&ListStatus>, on| rules::describe(s, easylist, on, now);
    assert_eq!(describe(Some(&ok), true), "on, updated just now");
    assert_eq!(describe(Some(&unchanged), true), "on, updated 2 h ago");
    assert_eq!(describe(Some(&failed), true), "on, update failed 3 h ago");
    assert_eq!(describe(Some(&missing), true), "on, not downloaded yet");
    assert_eq!(describe(Some(&failed), false), "off");
    assert_eq!(describe(None, true), "on, not loaded yet");
    // A status of another list does not describe this one.
    assert_eq!(rules::describe(Some(&status(State::Ok, now)), LISTS[1], true, now), "on, not loaded yet");

    let custom = |rules, rejected| {
        let s = ListStatus { name: "custom".into(), state: State::Ok, time: now, rejected, rules };
        rules::describe(Some(&s), LISTS[CUSTOM], true, now)
    };
    assert_eq!(custom(0, 0), "on, no rules yet");
    assert_eq!(custom(12, 0), "on, 12 rules");
    assert_eq!(custom(12, 2), "on, 12 rules, 2 rejected");

    assert_eq!(rules::ago(now, now), "just now");
    assert_eq!(rules::ago(now, now + 5), "just now");
    assert_eq!(rules::ago(now, now - 5 * 60), "5 min ago");
    assert_eq!(rules::ago(now, now - 26 * 3600), "26 h ago");
    assert_eq!(rules::ago(now, now - 3 * 86_400), "3 days ago");
}

#[test]
fn engine_stamp_changes_with_everything_the_engine_depends_on() {
    assert_eq!(rules::fingerprint(b""), 0xcbf2_9ce4_8422_2325);
    assert_eq!(rules::fingerprint(b"a"), 0xaf63_dc4c_8601_ec8c);
    assert_eq!(rules::fingerprint(b"foobar"), 0x8594_4171_f739_67e8);

    let texts = |a: &str, b: &str| vec![a.to_string(), b.to_string(), String::new()];
    let (on, half) = ([true, true, true], [true, false, true]);
    let base = rules::stamp(&on, &texts("a", "b"));
    assert_eq!(base, rules::stamp(&on, &texts("a", "b")));
    assert_ne!(base, rules::stamp(&half, &texts("a", "b")), "a list switched off");
    assert_ne!(base, rules::stamp(&on, &texts("A", "b")), "same length, other content");
    assert_ne!(base, rules::stamp(&on, &texts("a", "bb")), "other length");
    assert_ne!(base, rules::stamp(&on, &texts("b", "a")), "lists swapped");
}

fn blocker_with_trackers() -> Blocker {
    let ads = "||ads.example^\n##.ad-box\n";
    let privacy = "||tracker.example^\n@@||tracker.example/ok.gif\n##.tracker-pixel\n";
    let main = engine(&[FilterList::Standard(ads), FilterList::Standard(privacy)]);
    Blocker::with_engines(main, Some(tracker_engine(privacy)))
}

#[test]
fn trackers_are_counted_inside_the_blocked_requests() {
    let mut b = blocker_with_trackers();
    let cases = [
        ("https://ads.example/a.js", "script", true, false),
        ("https://tracker.example/t.gif", "image", true, true),
        // The privacy list's own exception: allowed, and so not a tracker.
        ("https://tracker.example/ok.gif", "image", false, false),
        ("https://cdn.test/app.js", "script", false, false),
    ];
    let mut trackers = 0;
    for (url, kind, blocked, tracker) in cases {
        assert_eq!(b.should_block(url, PAGE, PAGE, kind, "GET"), blocked, "{url}");
        trackers += usize::from(tracker);
        assert_eq!(b.trackers, trackers as u64, "{url}");
    }
    assert_eq!(b.stats, browser_core::adblock::Stats { blocked: 2, allowed: 2 });
    assert_eq!(b.trackers, 1);
    assert_eq!(b.hidden, 0);

    // The tracker engine is asked only about what the main engine blocks: a request that
    // only the privacy list of a different engine would match is not counted.
    let mut plain = Blocker::new(&[FilterList::Standard("||ads.example^\n")]);
    assert!(plain.should_block("https://ads.example/a.js", PAGE, PAGE, "script", "GET"));
    assert_eq!(plain.trackers, 0);
}

#[test]
fn both_engines_are_saved_with_the_blocker() {
    let data = blocker_with_trackers().serialize();
    let mut restored = Blocker::deserialize(&data).expect("round trip");
    assert!(restored.should_block("https://tracker.example/t.gif", PAGE, PAGE, "image", "GET"));
    assert_eq!(restored.trackers, 1, "the tracker engine came back too");
    let mut plain =
        Blocker::deserialize(&Blocker::new(&[FilterList::Standard("||tracker.example^\n")]).serialize())
            .expect("round trip");
    assert!(plain.should_block("https://tracker.example/t.gif", PAGE, PAGE, "image", "GET"));
    assert_eq!(plain.trackers, 0, "there was no tracker engine to save");

    for junk in [
        b"junk".to_vec(),
        data[..data.len() / 2].to_vec(),
        vec![b'H', b'A', b'B', b'2', 0, 0, 0, 0, 0, 0, 0, 1, b'x'],
        [b"HAB1".as_slice(), &u64::MAX.to_le_bytes()].concat(),
        b"HAB1".to_vec(),
    ] {
        assert!(Blocker::deserialize(&junk).is_none(), "{junk:?}");
    }
}

#[test]
fn tracker_engine_ignores_cosmetic_rules() {
    let e = tracker_engine("##.tracker-pixel\n||tracker.example^\n");
    assert!(e.url_cosmetic_resources(PAGE).hide_selectors.is_empty());
    let mut b = Blocker::with_engines(engine(&[]), Some(e));
    // It is asked only about blocked requests, and an empty main engine blocks nothing.
    assert!(!b.should_block("https://tracker.example/t.gif", PAGE, PAGE, "image", "GET"));
    assert_eq!(b.trackers, 0);
}

#[test]
fn hidden_elements_are_counted_and_rules_can_be_counted() {
    let mut b = Blocker::new(&[FilterList::Standard("##.ad-box\nnews.test###ad-slot\nnews.test##.side\n")]);
    let cosmetic = b.cosmetic(PAGE).expect("web page");
    assert_eq!(cosmetic.rule_count(), 2);
    assert_eq!(rules_in(&cosmetic.css), 2);
    let report = r#"{"c":["ad-box","other"],"i":["ad-slot"]}"#;
    assert_eq!(b.generic_count(&cosmetic, report), 1);
    assert_eq!(b.generic_count(&cosmetic, r#"{"c":["ad-box"],"i":["other"]}"#), 1);
    let css = b.generic_css(&cosmetic, report);
    assert_eq!(css.matches(".ad-box").count(), 1);
    assert_eq!(rules_in(&css), 1);
    // A rule repeats only when the report repeats a name, which the page scripts never do.
    assert_eq!(b.generic_count(&cosmetic, r#"{"c":["ad-box","ad-box"],"i":[]}"#), 2);
    assert_eq!(rules_in(""), 0);
    assert_eq!(rules_in("a{display:none!important}"), 0, "not a whole rule");

    b.note_hidden(cosmetic.rule_count());
    b.note_hidden(rules_in(&css));
    assert_eq!(b.hidden, 3);
    assert_eq!(b.stats, browser_core::adblock::Stats::default(), "hiding blocks no request");
}

#[test]
fn a_site_can_be_paused_until_the_engine_is_reloaded() {
    let mut b = blocker_with_trackers();
    let url = "https://m.news.test/page";
    assert!(b.cosmetic(url).is_some());
    b.pause_site("News.test");
    assert!(b.site_paused(url) && b.site_allowed(url));
    assert!(b.cosmetic(url).is_none());
    assert!(!b.should_block("https://tracker.example/t.gif", url, url, "image", "GET"));
    assert!(!b.site_paused("https://other.test/"));
    assert_eq!(b.stats, browser_core::adblock::Stats { blocked: 0, allowed: 1 });

    // A pause is not the persistent allowlist entry.
    let mut fresh = Blocker::deserialize(&b.serialize()).expect("round trip");
    assert!(!fresh.site_allowed(url), "a loaded engine starts with no pauses");
    assert!(fresh.should_block("https://tracker.example/t.gif", url, url, "image", "GET"));

    b.resume_site("news.test");
    assert!(!b.site_allowed(url) && !b.site_paused(url));
    b.allow_site("news.test");
    assert!(b.site_allowed(url) && !b.site_paused(url));
}

#[test]
fn site_host_is_the_host_a_page_is_known_by() {
    let cases = [
        ("https://news.test/page?a=1#b", Some("news.test")),
        ("https://News.Test:8765/", Some("news.test")),
        ("http://[::1]:8765/x.html", Some("[::1]")),
        ("https://例子.测试/", Some("xn--fsqu00a.xn--0zwm56d")),
        ("https://user:pw@host.test/", Some("host.test")),
        ("about:blank", None),
        ("habrow://settings", None),
        ("file:///C:/x.html", None),
        ("data:text/html,x", None),
        ("not a url", None),
        ("", None),
    ];
    for (url, host) in cases {
        assert_eq!(site_host(url).as_deref(), host, "{url}");
    }
    // The host is the one `site_allowed` compares, so allowing it works.
    let mut b = blocker_with_trackers();
    let url = "http://[::1]:8765/x.html";
    b.allow_site(&site_host(url).expect("ipv6 host"));
    assert!(b.site_allowed(url));
}

#[test]
fn page_reports_are_checked_before_any_rule_is_looked_up() {
    let (classes, ids) = names_from_report(r#" {"c":["a","b"],"i":["x"],"extra":1} "#).expect("valid");
    assert_eq!(classes, ["a", "b"]);
    assert_eq!(ids, ["x"]);
    assert_eq!(names_from_report(r#"{"c":[],"i":[]}"#), Some((vec![], vec![])));

    let names = vec![r#""x""#; 20_000].join(",");
    assert!(names_from_report(&format!(r#"{{"c":[{names}],"i":[]}}"#)).is_some(), "20 000 names");
    let names = vec![r#""x""#; 20_001].join(",");
    assert_eq!(names_from_report(&format!(r#"{{"c":[{names}],"i":[]}}"#)), None, "one too many");

    for junk in [
        "",
        "null",
        "[]",
        "[1]",
        "1",
        r#""text""#,
        "{",
        r#"{"c":["a"]}"#,
        r#"{"i":["a"]}"#,
        r#"{"c":"a","i":[]}"#,
        r#"{"c":[["a"]],"i":[]}"#,
        r#"{"c":[1,{}],"i":[]}"#,
        r#"{"c":[null],"i":[]}"#,
        r#"{"c":[{"c":["a"]}],"i":[]}"#,
    ] {
        assert_eq!(names_from_report(junk), None, "{junk}");
    }
    assert_eq!(names_from_report(&" ".repeat(1 << 20)), None);
    assert_eq!(names_from_report(&format!(r#"{{"c":["{}"],"i":[]}}"#, "x".repeat(1 << 20))), None);
}

#[test]
fn a_report_the_page_made_up_gives_no_rules() {
    let b = Blocker::new(&[FilterList::Standard("##.ad-box\n")]);
    let cosmetic = b.cosmetic(PAGE).expect("web page");
    for junk in ["", "null", "[1]", r#"{"c":"ad-box"}"#, r#"{"c":[1,{}],"i":[]}"#, r#"{"c":["ad-box"]}"#] {
        assert_eq!(b.generic_css(&cosmetic, junk), "", "{junk}");
        assert_eq!(b.generic_count(&cosmetic, junk), 0, "{junk}");
    }
    assert_eq!(b.generic_css(&cosmetic, &" ".repeat(2 << 20)), "");
    // A class name cannot fetch a rule that does not start with it.
    assert_eq!(b.generic_css(&cosmetic, r#"{"c":["ad","ad-boxx",".ad-box","{\"display:none}"],"i":[]}"#), "");
}

#[test]
fn the_observer_script_only_reports_names_and_stops_on_its_own() {
    assert!(OBSERVER_SCRIPT.contains("MutationObserver"));
    assert!(OBSERVER_SCRIPT.contains("postMessage"));
    for forbidden in [
        "innerHTML",
        "outerHTML",
        "textContent",
        "innerText",
        "insertAdjacentHTML",
        "eval(",
        "document.write",
        "style.",
        "remove()",
    ] {
        assert!(!OBSERVER_SCRIPT.contains(forbidden), "{forbidden}");
    }
    for needed in [
        "childList",
        "subtree",
        "attributeFilter",
        "\"class\"",
        "\"id\"",
        "5000",
        "250",
        "60000",
        "20",
        "disconnect",
    ] {
        assert!(OBSERVER_SCRIPT.contains(needed), "{needed}");
    }
    assert!(OBSERVER_SCRIPT.len() <= 1_200, "{} bytes", OBSERVER_SCRIPT.len());
    assert!(COLLECT_NAMES.contains("20000"));
}

#[test]
fn a_rule_that_names_two_classes_is_given_once() {
    let text = "##.ad-banner.wide\n";
    // The engine keeps a rule under the first class it names only, so a page with both
    // classes gets it once, not once per class.
    let raw = engine(&[FilterList::Standard(text)]).hidden_class_id_selectors(
        ["ad-banner", "wide"],
        std::iter::empty::<&str>(),
        &Default::default(),
    );
    assert_eq!(raw, [".ad-banner.wide"]);

    let b = Blocker::new(&[FilterList::Standard(text)]);
    let cosmetic = b.cosmetic(PAGE).expect("web page");
    assert_eq!(b.generic_count(&cosmetic, r#"{"c":["ad-banner","wide"],"i":[]}"#), 1);
}

#[test]
fn reports_sent_as_text_are_read_and_comment_markers_are_refused() {
    use browser_core::adblock::names_from_report;
    // WebView2 hands a string message over as the JSON text of that string.
    let as_text = "\"{\\\"c\\\":[\\\"ad-box\\\"],\\\"i\\\":[]}\"";
    assert_eq!(names_from_report(as_text).map(|(c, i)| (c.len(), i.len())), Some((1, 0)));
    assert_eq!(
        names_from_report(r#"{"c":["ad-box"],"i":[]}"#).map(|(c, _)| c),
        Some(vec!["ad-box".to_string()])
    );
    assert!(names_from_report(r#""not a report""#).is_none());
    // A selector with a comment marker would switch off every rule after it in the sheet.
    for rule in ["##.ad/*", "##.ad */", "##.x:-abp-properties(margin)", "##.a:matches-attr(href)"] {
        assert_eq!(rules::check(rule), Err(rules::Problem::Unsupported), "{rule}");
    }
}
