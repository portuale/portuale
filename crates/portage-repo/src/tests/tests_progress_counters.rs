//! The resolver's progress counters: the snapshot a resolve leaves behind
//! carries the same `backtrack: N/M` the text line prints.

use super::tests_consumer_pin_conflict::{hermetic_root, request_in};
use super::*;
use portage_util::{Phase, ProgressCounters};
use std::sync::Arc;

/// The request `request_in` builds for `r592atop`, with counters attached.
fn counted_request(root: &Path, atom: &str, max: u32) -> (ResolveRequest, Arc<ProgressCounters>) {
    let counters = Arc::new(ProgressCounters::new(0));
    let mut req = request_in(root, &[atom]);
    req.backtrack_max = max;
    req.progress = Some(Arc::clone(&counters));
    (req, counters)
}

#[test]
fn snapshot_carries_the_printed_backtrack_counts() {
    // `r592atop` prints `(backtrack: 1/20)` and `(backtrack: 1/1)` in the
    // r592 captures; the snapshot must agree with whichever budget ran.
    for max in [20u32, 1] {
        let root = hermetic_root(&[]);
        let (req, counters) = counted_request(&root, "dev-libs/r592atop", max);
        let result = req.resolve().expect("resolves");
        assert_eq!(result.backtrack_restarts, 1, "--backtrack={max}");
        let snapshot = counters.snapshot();
        assert_eq!(
            snapshot.restarts, result.backtrack_restarts,
            "--backtrack={max}: the stored count is the printed one"
        );
        assert_eq!(
            snapshot.max_restarts,
            u64::from(result.backtrack_max),
            "--backtrack={max}: the stored budget is the printed one"
        );
        assert_eq!(snapshot.max_restarts, u64::from(max));
        assert!(
            snapshot.nodes > 0,
            "--backtrack={max}: graph entries counted"
        );
        assert!(snapshot.deps > 0, "--backtrack={max}: queue pops counted");
        // The merge order is the resolve's last step.
        assert_eq!(snapshot.phase, Phase::Order, "--backtrack={max}");
    }
}

#[test]
fn a_request_without_counters_resolves_identically() {
    let root = hermetic_root(&[]);
    let (tracked_req, counters) = counted_request(&root, "dev-libs/r592atop", 20);
    let tracked = tracked_req.resolve().expect("resolves");
    let plain_req = request_in(&root, &["dev-libs/r592atop"]);
    assert!(plain_req.progress.is_none());
    let plain = plain_req.resolve().expect("resolves");
    assert_eq!(tracked, plain, "the counters must not move the result");
    assert!(counters.snapshot().nodes > 0);
}

#[test]
fn a_later_resolve_replaces_the_stored_count() {
    let root = hermetic_root(&[]);
    let counters = Arc::new(ProgressCounters::new(0));
    let mut first = request_in(&root, &["dev-libs/r592etop"]);
    first.progress = Some(Arc::clone(&counters));
    let first = first.resolve().expect("resolves");
    assert_eq!(first.backtrack_restarts, 6);
    let mut second = request_in(&root, &["dev-libs/r592atop"]);
    second.progress = Some(Arc::clone(&counters));
    let second = second.resolve().expect("resolves");
    assert_eq!(second.backtrack_restarts, 1);
    let snapshot = counters.snapshot();
    // Store, never add: the value belongs to the latest walk of the run.
    assert_eq!(snapshot.restarts, 1);
    assert_eq!(snapshot.max_restarts, 20);
    // The entry and queue counts stay cumulative over the run.
    assert!(snapshot.nodes > 0);
    assert!(snapshot.deps > 0);
}
