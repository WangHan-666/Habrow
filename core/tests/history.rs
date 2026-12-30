use browser_core::history::History;

fn history(times: &[u64]) -> History {
    let mut history = History::default();
    for &time in times {
        assert!(history.record(&format!("https://{time}.example/"), "", time));
    }
    history
}

fn times(history: &History) -> Vec<u64> {
    history.visits.iter().map(|v| v.time).collect()
}

#[test]
fn clear_since_takes_the_visits_from_that_moment_on() {
    let mut h = history(&[10, 20, 30]);
    assert_eq!(h.clear_since(31), 0);
    assert_eq!(h.clear_since(0), 3);
    assert!(h.visits.is_empty());
    assert_eq!(h.clear_since(0), 0, "nothing left to take");

    let mut h = history(&[10, 20, 30]);
    // The visit made exactly at `since` goes too; the earlier one stays.
    assert_eq!(h.clear_since(30), 1);
    assert_eq!(times(&h), [10, 20]);
    assert_eq!(h.clear_since(20), 1);
    assert_eq!(times(&h), [10]);
    assert_eq!(h.clear_since(0), 1);
    assert!(times(&h).is_empty());
    assert!(h.search("").is_empty());

    // What is left can still be saved and read, and added to.
    let mut h = history(&[10, 20, 30]);
    assert_eq!(h.clear_since(25), 1);
    assert_eq!(History::parse(&h.serialize()).visits, h.visits);
    assert!(h.record("https://new.example/", "New", 40));
    assert_eq!(times(&h), [10, 20, 40]);
}

#[test]
fn remove_takes_one_visit_out_and_returns_it() {
    let mut h = history(&[1, 2, 3]);
    let gone = h.remove(1);
    assert_eq!((gone.time, gone.url.as_str()), (2, "https://2.example/"));
    assert_eq!(times(&h), [1, 3]);
    assert!(h.search("2").is_empty(), "no longer found");
    assert_eq!(h.remove(0).time, 1);
    assert_eq!(h.remove(0).time, 3);
    assert!(h.visits.is_empty());
    assert_eq!(History::parse(&h.serialize()).visits, h.visits);
}

#[test]
fn day_ranges_group_neighbouring_visits_newest_first() {
    let day = |time: u64| time / 86_400;
    let h = history(&[0, 10, 86_400, 86_410, 86_420, 172_800]);
    assert_eq!(h.day_ranges(day), [(2, 5, 1), (1, 2, 3), (0, 0, 2)]);
    // Each range really is a run of the list with one key.
    for (key, first, count) in h.day_ranges(day) {
        assert!(h.visits[first..first + count].iter().all(|v| day(v.time) == key));
    }

    // An older visit that another window saved after newer ones is a run of its own,
    // and comes first as the newest entry of the list does.
    let mut h = history(&[86_400, 86_401]);
    h.record("https://old.example/", "", 1);
    assert_eq!(h.day_ranges(day), [(0, 2, 1), (1, 0, 2)]);
}

#[test]
fn day_ranges_with_one_key_are_one_group() {
    let h = history(&[5, 6, 7]);
    assert_eq!(h.day_ranges(|_| 9), [(9, 0, 3)]);
    assert!(History::default().day_ranges(|_| 9).is_empty());
    assert_eq!(history(&[1]).day_ranges(|time| time), [(1, 0, 1)]);
}
