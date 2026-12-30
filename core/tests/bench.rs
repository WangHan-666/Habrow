//! Repeatable measurements of the hot paths, run on demand (they take seconds):
//!
//!     cargo test --release -p browser-core --test bench -- --ignored --nocapture
//!
//! Each test prints one `BENCH name value unit` line. Compare runs on the same machine only.
//! An adblock engine built from the real EasyList + EasyPrivacy is measured by
//! `scripts/cpu.ps1` / `scripts/features.ps1` on Windows; here a synthetic list stands in.

use std::time::Instant;

use browser_core::{
    adblock::{Blocker, FilterList},
    history::History,
    settings::Shortcut,
    suggest::suggest,
};

/// Rules of the three common shapes, in equal parts, like a real list.
fn list(count: usize) -> String {
    let mut text = String::from("[Adblock Plus 2.0]\n");
    for i in 0..count {
        match i % 3 {
            0 => text.push_str(&format!("||ad{i}.example^\n")),
            1 => text.push_str(&format!("##.cls-{i}\n")),
            _ => text.push_str(&format!("/banner-{i}.$image\n")),
        }
    }
    text
}

fn report(name: &str, per_iteration: f64, unit: &str, iterations: usize) {
    println!("BENCH {name} {per_iteration:.3} {unit} ({iterations} iterations)");
}

#[test]
#[ignore]
fn engine_build() {
    let text = list(30_000);
    let start = Instant::now();
    let blocker = Blocker::new(&[FilterList::Standard(&text)]);
    let ms = start.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(blocker.stats.blocked, 0);
    report("engine_build_30k_rules", ms, "ms", 1);
}

#[test]
#[ignore]
fn network_lookup() {
    let mut blocker = Blocker::new(&[FilterList::Standard(&list(30_000))]);
    let urls = (0..1000)
        .map(|i| {
            if i % 2 == 0 {
                format!("https://ad{i}.example/x.js")
            } else {
                format!("https://ok{i}.example/x.js")
            }
        })
        .collect::<Vec<_>>();
    let page = "https://news.example/";
    let n = 200;
    let start = Instant::now();
    for _ in 0..n {
        for url in &urls {
            let _ = blocker.should_block(url, page, page, "script", "GET");
        }
    }
    let calls = n * urls.len();
    report("network_lookup", start.elapsed().as_secs_f64() * 1e9 / calls as f64, "ns", calls);
}

#[test]
#[ignore]
fn generic_css() {
    let mut rules = list(10_000);
    rules.push_str("##.ad-box\n###ad-slot\nnews.example#@#.kept\n");
    let blocker = Blocker::new(&[FilterList::Standard(&rules)]);
    let page = "https://news.example/";
    let cosmetic = blocker.cosmetic(page).expect("web page");
    let names = (0..10_000).map(|i| format!("\"c-{i}\"")).collect::<Vec<_>>().join(",");
    let report_text = format!(r#"{{"c":[{names}],"i":["ad-slot"]}}"#);
    assert!(blocker.generic_css(&cosmetic, &report_text).contains("#ad-slot"));
    let n = 200;
    let start = Instant::now();
    for _ in 0..n {
        let _ = blocker.generic_css(&cosmetic, &report_text);
    }
    report("generic_css_10k_names", start.elapsed().as_secs_f64() * 1e6 / n as f64, "us", n);
}

#[test]
#[ignore]
fn history_and_suggestions() {
    let mut history = History::default();
    for i in 0..2000 {
        let site = i % 200;
        history.record(&format!("https://site{site}.example/page{i}"), &format!("Page {i} of site"), i);
    }
    let start = Instant::now();
    for i in 0..1000 {
        let page = i % 97;
        let _ = history.search(&format!("page{page}"));
    }
    report("history_search_2000", start.elapsed().as_secs_f64() * 1e6 / 1000.0, "us", 1000);
    let shortcuts = [Shortcut { url: "https://mail.example/".into(), title: "Mail".into() }];
    let start = Instant::now();
    for i in 0..1000 {
        let site = i % 50;
        let _ = suggest(&history, &shortcuts, &format!("site{site}"), 6);
    }
    report("suggest_2000_visits", start.elapsed().as_secs_f64() * 1e6 / 1000.0, "us", 1000);
}
