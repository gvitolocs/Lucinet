use lucinanet_history::ledger::Ledger;
use lucinanet_history::policy::*;

/// nsSHistory.cpp CalcMaxTotalViewers (gecko-dev f6049f2e, desktop, bias 14), as C++ computes it.
fn firefox_formula(mib: u64) -> u32 {
    let kib = (mib * 1024) as f64;
    let x = kib.ln() / 2f64.ln() - 14.0;
    let mut viewers = 0u32;
    if x > 0.0 {
        viewers = (x * x - x + 2.001) as u32;
        viewers /= 4;
    }
    viewers.min(8)
}

fn urls(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

#[test]
fn viewers_follow_the_firefox_formula_and_its_table() {
    for mib in 1..=65536u64 {
        assert_eq!(viewers_for_ram(mib), firefox_formula(mib), "{mib} MiB");
    }
    assert_eq!(viewers_for_ram(0), 0);
    // RAM | DocumentViewers (desktop column of the table in nsSHistory.cpp)
    for (mib, n) in [(32, 0), (64, 1), (128, 2), (256, 3), (512, 5), (768, 6), (1024, 8), (2048, 8), (3072, 8), (4096, 8)] {
        assert_eq!(viewers_for_ram(mib), n, "{mib} MiB");
    }
}

#[test]
fn memory_and_pressure_together_set_what_a_tab_may_keep() {
    assert_eq!(reserve_mib(0), 500);
    assert_eq!(reserve_mib(4096), 512);
    assert_eq!(reserve_mib(61440), 7680);
    assert_eq!(ttl_secs(4096), 600);
    assert_eq!(ttl_secs(8191), 600);
    assert_eq!(ttl_secs(8192), 1800);
    for total in [0, 1, 31, 32, 63] {
        for avail in [0, total, 100_000] {
            assert_eq!(max_entries(total, avail, 0), 0, "a machine this small keeps nothing");
        }
    }
    // What is above the reserve is split among the tabs, and every tab keeps at least the reserve share.
    assert_eq!(shared_available(4096, 3000, 0), 3000);
    assert_eq!(shared_available(4096, 3000, 1), 3000);
    assert_eq!(shared_available(4096, 3000, 2), 512 + (3000 - 512) / 2);
    assert_eq!(shared_available(4096, 512, 4), 512);
    assert_eq!(shared_available(4096, 100, 4), 100);
    // Four tabs on Juno with 3000 MiB free: 512 + 622 = 1134 each, so 2 pages in all per tab, not 4.
    assert_eq!(max_entries(4096, shared_available(4096, 3000, 4), 0), 2);
    // The pressure levels are where the polling says they are.
    for (avail, p) in [(0, PRESSURE_CRITICAL), (299, PRESSURE_CRITICAL), (300, PRESSURE_LOW), (499, PRESSURE_LOW), (500, PRESSURE_NORMAL)] {
        assert_eq!(pressure_from_available(avail), p, "{avail} MiB");
    }
    assert_eq!(pressure_from_available(u64::MAX), PRESSURE_NORMAL);
    // The side depth is the viewer window at most, and nothing at all under pressure.
    assert_eq!(side_depth(61440, 50000, 0), 3);
    assert_eq!(side_depth(4096, 3000, 0), 3); // 4 in all, 3 per side
    assert_eq!(side_depth(4096, 512 + 250, 0), 1);
    assert_eq!(side_depth(4096, 512 + 500, 0), 2);
    assert_eq!(side_depth(61440, 50000, PRESSURE_CRITICAL), 0);
    assert_eq!(side_depth(61440, 50000, PRESSURE_LOW), 3);
    assert_eq!(side_depth(4096, 400, 0), 0);
    // Juno, 4096 MiB: never a fixed 0 or 2, it follows the memory left, monotonically and gradually.
    let mut last = 0;
    let mut seen = std::collections::BTreeSet::new();
    for avail in 0..=4096u64 {
        let n = max_entries(4096, avail, pressure_from_available(avail));
        assert!(n >= last, "not monotone at {avail}");
        assert!(n <= 8);
        last = n;
        seen.insert(n);
    }
    assert_eq!(seen.into_iter().collect::<Vec<_>>(), vec![0, 1, 2, 3, 4]);
    assert_eq!(max_entries(4096, 512, 0), 0, "at the reserve: nothing");
    assert_eq!(max_entries(4096, 512 + 250, 0), 1);
    assert_eq!(max_entries(4096, 512 + 500, 0), 2);
    assert_eq!(max_entries(4096, 3000, 0), 4); // a quarter of the machine, 1024 / 250
    // A big machine reaches the cap; pressure overrides the memory, and low pressure never adds to it.
    assert_eq!(max_entries(61440, 19000, 0), 8);
    assert_eq!(max_entries(61440, 8000, 0), 1); // 8000 - 7680 = 320
    assert_eq!(max_entries(61440, 7680, 0), 0);
    assert_eq!(max_entries(61440, 50000, PRESSURE_CRITICAL), 0);
    assert_eq!(max_entries(61440, 50000, 200), 0);
    assert_eq!(max_entries(61440, 50000, PRESSURE_LOW), 3); // Chromium: 3 on moderate pressure
    assert_eq!(max_entries(4096, 600, PRESSURE_LOW), 0);

    // And over the whole range it never leaves its bounds.
    for total in (0..=16384u64).step_by(64) {
        for avail in (0..=total + 512).step_by(37) {
            for p in 0..=3u8 {
                let n = max_entries(total, avail, p);
                assert!(n <= MAX_ENTRIES && n <= viewers_for_ram(total));
                if avail <= reserve_mib(total) || p >= 2 {
                    assert_eq!(n, 0);
                }
                if p == 1 {
                    assert!(n <= 3);
                }
                assert!(side_depth(total, avail, p) <= VIEWER_WINDOW);
            }
        }
    }
}

#[test]
fn a_plan_keeps_the_freshest_and_evicts_the_rest() {
    // Freshness counts from the newest and stops at the first stale entry.
    assert_eq!(fresh_entries(&[], 600), 0);
    assert_eq!(fresh_entries(&[5], 600), 1);
    assert_eq!(fresh_entries(&[601], 600), 0);
    assert_eq!(fresh_entries(&[700, 601, 600, 10], 600), 2);
    assert_eq!(fresh_entries(&[10, 20, 30], 600), 3);
    assert_eq!(fresh_entries(&[10, 900, 30], 600), 1);

    // Big machine, ttl 1800: every entry fresh, cap 8.
    let p = plan(61440, 30000, 0, &[900, 800, 100, 50, 10]);
    assert_eq!((p.keep, p.evict), (5, 0));
    // More entries than the cap: the oldest go.
    let ages: Vec<u64> = (1..=12).rev().collect();
    let p = plan(61440, 30000, 0, &ages);
    assert_eq!((p.keep, p.evict), (8, 4));
    // Juno: ttl 600, two stale.
    let ages = [2000, 700, 300, 100];
    let p = plan(4096, 3000, 0, &ages);
    assert_eq!((p.keep, p.evict), (2, 2));
    // Pressure: three (Chromium, moderate), then none.
    assert_eq!(plan(4096, 3000, PRESSURE_LOW, &[1, 2, 3, 4]).keep, 3);
    assert_eq!(plan(4096, 3000, PRESSURE_CRITICAL, &[1, 2, 3]).evict, 3);
    assert_eq!((plan(4096, 3000, 0, &[]).keep, plan(4096, 3000, 0, &[]).evict), (0, 0));

    // A plan always says what happened to every entry it was given.
    for len in 0..20usize {
        let ages: Vec<u64> = (0..len as u64).rev().map(|a| a * 120).collect();
        for avail in [0u64, 800, 1500, 3000, 4000] {
            let p = plan(4096, avail, pressure_from_available(avail), &ages);
            assert_eq!(p.keep + p.evict, len);
            assert!(p.keep <= 8);
        }
    }
}

#[test]
fn the_ledger_ages_what_left_backwards_and_what_will_go_forwards() {
    let mut l = Ledger::default();
    l.update(&urls(&["a"]), 0, 0);
    l.update(&urls(&["a", "b"]), 1, 10); // a left at 10
    l.update(&urls(&["a", "b", "c"]), 2, 100); // b left at 100
    let (past, future) = l.ages(130);
    assert_eq!(past, vec![120, 30]); // a, then b (closest last)
    assert!(future.is_empty());
    l.update(&urls(&["a", "b", "c"]), 1, 200); // back to b: c left at 200
    let (past, future) = l.ages(230);
    assert_eq!(past, vec![220]);
    assert_eq!(future, vec![30]);
    // A new page from b drops c: d is new.
    l.update(&urls(&["a", "b", "d"]), 2, 300);
    let (past, future) = l.ages(310);
    assert_eq!(past, vec![300, 10]);
    assert!(future.is_empty());
    // Forwards, the farthest is first and the closest last.
    let mut l = Ledger::default();
    l.update(&urls(&["a", "b", "c", "d"]), 3, 0);
    l.update(&urls(&["a", "b", "c", "d"]), 0, 100); // d left at 100
    let (past, future) = l.ages(150);
    assert!(past.is_empty());
    assert_eq!(future, vec![50, 150, 150]); // d (left at 100) is farthest, then c, then b (the closest, last)
}
