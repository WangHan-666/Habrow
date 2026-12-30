//! Repeatable measurements of the ad blocker with lists of a realistic size, run on demand
//! (they take seconds):
//!
//!     cargo test --release -p browser-core --test adblock_bench -- --ignored --nocapture
//!
//! Each test prints one `BENCH name value unit` line. Compare runs on the same machine only.
//! The lists are synthetic and stand in for EasyList and EasyPrivacy: 60 000 rules in two
//! lists, 40 000 and 20 000, each a mix of hostname, address-pattern and cosmetic rules.

use std::time::Instant;

use browser_core::adblock::{Blocker, FilterList, engine, tracker_engine};

const ADS: usize = 40_000;
const PRIVACY: usize = 20_000;

/// Rules of the three common shapes, in equal parts, like a real list. `tag` keeps the
/// hosts of the two lists apart.
fn list(count: usize, tag: &str) -> String {
    let mut text = String::from("[Adblock Plus 2.0]\n");
    for i in 0..count {
        match i % 3 {
            0 => text.push_str(&format!("||{tag}{i}.example^\n")),
            1 => text.push_str(&format!("##.cls-{tag}-{i}\n")),
            _ => text.push_str(&format!("/banner-{tag}-{i}.$image\n")),
        }
    }
    text
}

/// The blocker the browser has with both lists on: the privacy list is in the main engine
/// and, parsed for network rules only, in the tracker engine.
fn build(ads: &str, privacy: &str) -> Blocker {
    let main = engine(&[FilterList::Standard(ads), FilterList::Standard(privacy)]);
    Blocker::with_engines(main, Some(tracker_engine(privacy)))
}

fn report(name: &str, per_iteration: f64, unit: &str, iterations: usize) {
    println!("BENCH {name} {per_iteration:.3} {unit} ({iterations} iterations)");
}

const PAGE: &str = "https://news.example/";

#[test]
#[ignore]
fn build_and_cache_load() {
    let (ads, privacy) = (list(ADS, "ad"), list(PRIVACY, "tr"));
    let start = Instant::now();
    let blocker = build(&ads, &privacy);
    report("engine_build_60k_two_lists_with_tracker_engine", start.elapsed().as_secs_f64() * 1000.0, "ms", 1);

    // The start-up path once the lists are unchanged and the cached engine is trusted.
    let data = blocker.serialize();
    println!("BENCH engine_cache_size {:.3} MB (1 iterations)", data.len() as f64 / 1e6);
    let mut best = f64::MAX;
    for _ in 0..5 {
        let start = Instant::now();
        let restored = Blocker::deserialize(&data).expect("just written");
        best = best.min(start.elapsed().as_secs_f64() * 1000.0);
        assert_eq!(restored.stats.blocked, 0);
    }
    report("engine_load_60k_from_cache", best, "ms", 5);
}

#[test]
#[ignore]
fn lookups() {
    let (ads, privacy) = (list(ADS, "ad"), list(PRIVACY, "tr"));
    let mut with = build(&ads, &privacy);
    let mut without = Blocker::new(&[FilterList::Standard(&ads), FilterList::Standard(&privacy)]);

    // 1 000 addresses: a quarter ad hosts, a quarter tracker hosts, half not in any list.
    // The lists hold a host every third rule (`ad0`, `ad3`, ...), hence the multiples of 3.
    let urls = (0..1000)
        .map(|i| match i % 4 {
            0 => format!("https://ad{}.example/x.js", i / 4 * 3),
            1 => format!("https://tr{}.example/x.gif", i / 4 * 3),
            _ => format!("https://ok{i}.example/x.js"),
        })
        .collect::<Vec<_>>();
    let rounds = 200;
    let start = Instant::now();
    for _ in 0..rounds {
        for url in &urls {
            let _ = with.should_block(url, PAGE, PAGE, "script", "GET");
        }
    }
    assert_eq!(with.stats.blocked, 100_000, "half of the addresses are blocked");
    assert_eq!(with.trackers, 50_000, "and half of those are trackers");
    report("lookup_200k_half_blocked", start.elapsed().as_secs_f64() * 1e9 / 200_000.0, "ns", 200_000);

    // The price of telling trackers from ads: the same blocked requests, with and without.
    let blocked = (0..500)
        .map(|i| {
            if i % 2 == 0 {
                format!("https://ad{}.example/x.js", i / 4 * 3)
            } else {
                format!("https://tr{}.example/x.gif", i / 4 * 3)
            }
        })
        .collect::<Vec<_>>();
    let rounds = 200;
    let start = Instant::now();
    for _ in 0..rounds {
        for url in &blocked {
            let _ = with.should_block(url, PAGE, PAGE, "script", "GET");
        }
    }
    report(
        "lookup_blocked_with_tracker_classification",
        start.elapsed().as_secs_f64() * 1e9 / 100_000.0,
        "ns",
        100_000,
    );
    let start = Instant::now();
    for _ in 0..rounds {
        for url in &blocked {
            let _ = without.should_block(url, PAGE, PAGE, "script", "GET");
        }
    }
    report(
        "lookup_blocked_without_tracker_classification",
        start.elapsed().as_secs_f64() * 1e9 / 100_000.0,
        "ns",
        100_000,
    );
}
