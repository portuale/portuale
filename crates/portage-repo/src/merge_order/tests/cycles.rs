use super::*;

#[test]
fn elementary_cycles_counts_rotations_like_portage() {
    // Square 0->1->2->3->0: one ring per node (rotations), four
    // records -- the shape that trips Portage's `> 3` large-cycle advisory.
    let square = test_graph(
        4,
        &[
            (0, 1, prio(1)),
            (1, 2, prio(1)),
            (2, 3, prio(1)),
            (3, 0, prio(1)),
        ],
    );
    let cycles = elementary_cycles(&square, None, &square.order);
    assert_eq!(cycles.len(), 4);
    for c in &cycles {
        assert_eq!(c.len(), 4);
    }
    // Triangle: three rotations.
    let tri = test_graph(3, &[(0, 1, prio(1)), (1, 2, prio(1)), (2, 0, prio(1))]);
    assert_eq!(elementary_cycles(&tri, None, &tri.order).len(), 3);
    // Acyclic diamond: none.
    let dag = test_graph(
        4,
        &[
            (0, 1, prio(1)),
            (0, 2, prio(1)),
            (1, 3, prio(1)),
            (2, 3, prio(1)),
        ],
    );
    assert!(elementary_cycles(&dag, None, &dag.order).is_empty());
    // Self-loop: the singleton record, like Portage's
    // shortest_path(x, x) == [x].
    let slf = test_graph(1, &[(0, 0, prio(1))]);
    assert_eq!(elementary_cycles(&slf, None, &slf.order), vec![vec![0]]);
}

#[test]
fn elementary_cycles_honors_the_survival_filter() {
    // Same square, but the 1->2 edge is optional-only: under the
    // satisfied medium_soft rung it drops out, breaking the ring.
    let g = test_graph(
        4,
        &[
            (0, 1, prio(1)),
            (1, 2, prio(32)),
            (2, 3, prio(1)),
            (3, 0, prio(1)),
        ],
    );
    assert_eq!(elementary_cycles(&g, None, &g.order).len(), 4);
    assert!(
        elementary_cycles(&g, satisfied_medium_soft_rung(), &g.order).is_empty(),
        "a filter-dropped edge breaks every ring"
    );
}

#[test]
fn elementary_cycles_keeps_every_tied_shortest_path() {
    // 0->1, 0->2, 1->3, 2->3, 3->0: from 0 both children yield
    // length-3 paths ([1,3,0] and [2,3,0]) -- both recorded. The
    // other nodes contribute one each ([3,0,1], [3,0,2], and [0,1,3]
    // from 3, whose BFS reaches 3 via 1 first in sorted order).
    let g = test_graph(
        4,
        &[
            (0, 1, prio(1)),
            (0, 2, prio(1)),
            (1, 3, prio(1)),
            (2, 3, prio(1)),
            (3, 0, prio(1)),
        ],
    );
    let cycles = elementary_cycles(&g, None, &g.order);
    let from_zero: Vec<_> = cycles.iter().filter(|c| c.last() == Some(&0)).collect();
    assert_eq!(from_zero.len(), 2, "both tied paths recorded: {cycles:?}");
    assert_eq!(cycles.len(), 5);
    assert_eq!(cycle_sets(&cycles).len(), 2);
}

#[test]
fn reduced_merge_order_drains_a_set_in_leaf_order() {
    // Square with a downstream outsider (4, depending on 0), all in
    // the drain set like Portage's stuck remainder: leaf-drain order,
    // outsider with the rest.
    let g = test_graph(
        5,
        &[
            (0, 1, prio(1)),
            (1, 2, prio(1)),
            (2, 3, prio(1)),
            (3, 0, prio(1)),
            (4, 0, prio(1)),
        ],
    );
    let drain: HashSet<usize> = [0, 1, 2, 3, 4].into_iter().collect();
    let order = reduced_merge_order(&g, &drain);
    assert_eq!(order.len(), 5);
    assert_eq!(
        order.iter().copied().collect::<HashSet<_>>(),
        drain,
        "the whole drain set, outsider included"
    );
    // Members-only drain: exactly the members.
    let members: HashSet<usize> = [0, 1, 2, 3].into_iter().collect();
    let order = reduced_merge_order(&g, &members);
    assert_eq!(order.len(), 4);
    assert_eq!(order.iter().copied().collect::<HashSet<_>>(), members);
    // Chain: tail-first.
    let chain = test_graph(4, &[(0, 1, prio(1)), (1, 2, prio(1)), (0, 3, prio(1))]);
    let members: HashSet<usize> = [0, 1, 2, 3].into_iter().collect();
    assert_eq!(reduced_merge_order(&chain, &members), vec![2, 3, 1, 0]);
}

#[test]
fn find_smallest_cycle_pins_the_ladder_and_smallest_pick() {
    // A three-ring (names "aa*") and a two-ring ("zz*"): the smaller
    // closure wins even though the bigger ring sorts first.
    let g = test_graph(
        5,
        &[
            (0, 1, prio(2)),
            (1, 2, prio(2)),
            (2, 0, prio(2)),
            (3, 4, prio(2)),
            (4, 3, prio(2)),
        ],
    );
    let entries = vec![
        new_entry("dev-libs", "aa1", "1.0", Vec::new()),
        new_entry("dev-libs", "aa2", "1.0", Vec::new()),
        new_entry("dev-libs", "aa3", "1.0", Vec::new()),
        new_entry("dev-libs", "zz1", "1.0", Vec::new()),
        new_entry("dev-libs", "zz2", "1.0", Vec::new()),
    ];
    let mut frontier = SerializeFrontier::build(&g);
    let (sub, ig) = find_smallest_cycle(FindSmallestCycleArgs {
        g: &g,
        frontier: Some(&mut frontier),
        entries: &entries,
        range: &NORMAL,
        asap: &[],
        prefer_asap: true,
        ineligible: &HashSet::new(),
    })
    .expect("a mergeable cycle exists");
    assert_eq!(sub, HashSet::from([3usize, 4]));
    assert!(ig.is_some());
    assert_eq!(
        ig.unwrap().ignores(&prio(4)),
        n_ignore_runtime_post(&prio(4)),
        "the lowest relaxed rung that produces a leaf"
    );
}

#[test]
fn harvest_cycle_pins_leaf_order_and_installed_preference() {
    // 0 -> 1 runtime; 1 has no children, so it is the first leaf and
    // 0 follows.
    let entries = [
        new_entry("dev-libs", "a", "1", vec![]),
        new_entry("dev-libs", "b", "1", vec![]),
    ];
    let g = test_graph(2, &[(0, 1, prio(2))]);
    let sub: HashSet<usize> = [0, 1].into_iter().collect();
    assert_eq!(harvest_cycle(&g, &entries, &sub), vec![1, 0]);
    // An installed leaf is preferred over a merge-bound one.
    let mut g = test_graph(2, &[]);
    g.installed[0] = true;
    let sub: HashSet<usize> = [0, 1].into_iter().collect();
    assert_eq!(
        harvest_cycle(&g, &entries, &sub),
        vec![0, 1],
        "the installed leaf is picked first"
    );
}

#[test]
fn cycle_report_reports_the_ring_and_its_requirer_cone() {
    let mut b = new_entry(
        "dev-libs",
        "b",
        "1.0",
        vec![runtime_edge("dev-libs/a", "dev-libs", "a")],
    );
    b.required_by = vec![("dev-libs".to_string(), "owner".to_string())];
    let entries = vec![
        new_entry(
            "dev-libs",
            "a",
            "1.0",
            vec![runtime_edge("dev-libs/b", "dev-libs", "b")],
        ),
        b,
        new_entry("dev-libs", "owner", "1.0", Vec::new()),
    ];
    let root = Path::new("/nonexistent-root-for-unit-test");
    let (cycles, display) = cycle_report(
        &entries,
        &["dev-libs/owner".to_string()],
        root,
        &HashMap::new(),
        false,
    );
    assert!(
        !cycles.is_empty(),
        "the runtime ring is recorded: {cycles:?}"
    );
    assert_eq!(
        display.len(),
        3,
        "the owner's cone joins the drain: {display:?}"
    );
    assert_eq!(
        display.iter().copied().collect::<HashSet<_>>(),
        HashSet::from([0, 1, 2])
    );
}

#[test]
fn elementary_cycles_records_only_the_shortest_path_per_node() {
    // Node 0's first child leads to a length-3 path back to 0, its
    // second child to a length-2 one: only the shortest is recorded.
    let g = test_graph(
        4,
        &[
            (0, 1, prio(2)),
            (1, 2, prio(2)),
            (2, 0, prio(2)),
            (0, 3, prio(2)),
            (3, 0, prio(2)),
        ],
    );
    let cycles = elementary_cycles(&g, None, &g.order);
    let to_zero: Vec<Vec<usize>> = cycles
        .iter()
        .filter(|c| c.last() == Some(&0))
        .cloned()
        .collect();
    assert_eq!(
        to_zero,
        vec![vec![3usize, 0]],
        "the longer tied candidate is dropped once a shorter one appears"
    );
}

#[test]
fn find_smallest_cycle_keeps_the_first_of_two_equal_rings() {
    // A 3-ring ("aa*") then two 2-rings ("mm*", "zz*"): the first
    // smallest closure wins; `<=` would replace it with the later
    // equal-size one.
    let g = test_graph(
        7,
        &[
            (0, 1, prio(2)),
            (1, 2, prio(2)),
            (2, 0, prio(2)),
            (3, 4, prio(2)),
            (4, 3, prio(2)),
            (5, 6, prio(2)),
            (6, 5, prio(2)),
        ],
    );
    let entries = vec![
        new_entry("dev-libs", "aa1", "1.0", Vec::new()),
        new_entry("dev-libs", "aa2", "1.0", Vec::new()),
        new_entry("dev-libs", "aa3", "1.0", Vec::new()),
        new_entry("dev-libs", "mm1", "1.0", Vec::new()),
        new_entry("dev-libs", "mm2", "1.0", Vec::new()),
        new_entry("dev-libs", "zz1", "1.0", Vec::new()),
        new_entry("dev-libs", "zz2", "1.0", Vec::new()),
    ];
    let mut frontier = SerializeFrontier::build(&g);
    let (sub, _) = find_smallest_cycle(FindSmallestCycleArgs {
        g: &g,
        frontier: Some(&mut frontier),
        entries: &entries,
        range: &NORMAL,
        asap: &[],
        prefer_asap: true,
        ineligible: &HashSet::new(),
    })
    .expect("a mergeable cycle exists");
    assert_eq!(
        sub,
        HashSet::from([3usize, 4]),
        "the first of the equal-size rings is kept"
    );
}

#[test]
fn version_order_is_total_with_missing_and_unparseable_versions() {
    use std::cmp::Ordering::*;
    let vs = [
        None,
        Some(""),
        Some("not a version"),
        Some("22.1.8"),
        Some("23.1.4"),
    ];
    for &a in &vs {
        for &b in &vs {
            assert_eq!(
                version_order(a, b),
                version_order(b, a).reverse(),
                "{a:?} {b:?}"
            );
            for &c in &vs {
                if version_order(a, b) != Greater && version_order(b, c) != Greater {
                    assert_ne!(version_order(a, c), Greater, "{a:?} {b:?} {c:?}");
                }
            }
        }
    }
    assert_eq!(version_order(None, Some("1")), Less);
    assert_eq!(version_order(Some("22.1.8"), Some("23.1.4")), Less);
}

#[test]
fn find_smallest_cycle_ignores_input_order_with_a_versionless_entry() {
    // Three nodes of one cp (a real version, a `NoVisibleCandidate`, a
    // second version), each in a 2-ring with a filler: the pick must not
    // depend on the order `cand` arrives in (it comes from a HashSet).
    let g = test_graph(
        6,
        &[
            (0, 3, prio(2)),
            (3, 0, prio(2)),
            (1, 4, prio(2)),
            (4, 1, prio(2)),
            (2, 5, prio(2)),
            (5, 2, prio(2)),
        ],
    );
    let mut entries = vec![
        new_entry("llvm-core", "llvm", "22.1.8", Vec::new()),
        new_entry("llvm-core", "llvm", "x", Vec::new()),
        new_entry("llvm-core", "llvm", "23.1.4", Vec::new()),
        new_entry("dev-libs", "f1", "1", Vec::new()),
        new_entry("dev-libs", "f2", "1", Vec::new()),
        new_entry("dev-libs", "f3", "1", Vec::new()),
    ];
    entries[1].outcome = PretendOutcome::NoVisibleCandidate;
    let mut seen = HashSet::new();
    for asap in [
        [0usize, 1, 2],
        [2, 1, 0],
        [1, 0, 2],
        [1, 2, 0],
        [0, 2, 1],
        [2, 0, 1],
    ] {
        let mut frontier = SerializeFrontier::build(&g);
        let (sub, _) = find_smallest_cycle(FindSmallestCycleArgs {
            g: &g,
            frontier: Some(&mut frontier),
            entries: &entries,
            range: &NORMAL,
            asap: &asap,
            prefer_asap: true,
            ineligible: &HashSet::new(),
        })
        .expect("a mergeable cycle exists");
        let mut v: Vec<usize> = sub.into_iter().collect();
        v.sort();
        seen.insert(v);
    }
    assert_eq!(seen.len(), 1, "same pick for every input order: {seen:?}");
}

/// Stand-in for Portage's `gather_deps`: the closure of `node` under `ig`.
fn closure(
    g: &Digraph,
    node: usize,
    ig: Option<Ignore>,
    mergeable: &[usize],
    bound: Option<usize>,
) -> Option<HashSet<usize>> {
    let mut flags = vec![false; g.alive.len()];
    for &m in mergeable {
        flags[m] = true;
    }
    gather_bounded(g, node, ig, &mut Stamps::new(flags), bound).map(|v| v.into_iter().collect())
}

#[test]
fn gather_bounded_collects_the_filtered_closure_and_rejects_escapes() {
    let mut g = test_graph(4, &[(0, 1, prio(2)), (1, 2, prio(2)), (0, 3, prio(32))]);
    assert_eq!(
        closure(&g, 0, None, &[0, 1, 2, 3], None),
        Some(HashSet::from([0, 1, 2, 3]))
    );
    // The optional child 3 escapes the mergeable set.
    assert_eq!(closure(&g, 0, None, &[0, 1, 2], None), None);
    // The filter drops the escaping optional edge.
    assert_eq!(
        closure(&g, 0, Some(Ignore::NOptional), &[0, 1, 2], None),
        Some(HashSet::from([0, 1, 2]))
    );
    // A deeper escape is rejected too.
    assert_eq!(closure(&g, 0, None, &[0], None), None, "1 escapes");
    // A dead child is not followed.
    g.alive[1] = false;
    assert_eq!(
        closure(&g, 0, Some(Ignore::NOptional), &[0], None),
        Some(HashSet::from([0]))
    );
}

#[test]
fn gather_bounded_gives_up_once_the_closure_outgrows_the_bound() {
    let g = test_graph(3, &[(0, 1, prio(2)), (1, 2, prio(2))]);
    let all = [0, 1, 2];
    // Bound = best size + 1: a closure of that size cannot improve on it.
    assert_eq!(closure(&g, 0, None, &all, Some(3)), None);
    assert_eq!(
        closure(&g, 0, None, &all, Some(4)),
        Some(HashSet::from([0, 1, 2]))
    );
}
