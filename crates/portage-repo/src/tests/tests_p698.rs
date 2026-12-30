//! An upgrade is withheld only when an installed pin holder has no route
//! to the new version; otherwise the holders join the plan, in every solver.
//!
//! Expected behaviour comes from the charter (property 1: every kept package
//! keeps its dependencies; the system stays as up to date as it can), not from
//! Portage, which gives up and keeps the old version (`LLM/portage-quirks.md`).

use super::tests_consumer_pin_conflict::{hermetic_root, request_in};
use super::*;

/// The shared fixture vdb plus the installed holders, all recording the
/// pins the provider's old sub-slot left in them.
pub(super) fn p698_root(world: &[&str]) -> TempDir {
    let base = hermetic_root(world);
    let recorded = [
        ("dev-libs/p698rebuild-1", "dev-libs/p569prov:0/5.42="),
        (
            "dev-libs/p698reinst-1",
            "=dev-libs/p569prov-5.42* dev-libs/p569prov:0/5.42=",
        ),
        (
            "dev-libs/p698upg-1",
            "=dev-libs/p569prov-5.42* dev-libs/p569prov:0/5.42=",
        ),
        (
            "dev-libs/p573virt-1",
            "=dev-libs/p569prov-5.42* dev-libs/p569prov:0/5.42=",
        ),
        // `p733top` has `PDEPEND=p733dep`, and `p733dep` needs `p733top` back.
        ("dev-libs/p733top-1", ""),
        ("dev-libs/p733dep-1", "dev-libs/p733top"),
    ];
    for (cpv, rdepend) in recorded {
        let dir = base.join("var/db/pkg").join(cpv);
        fs::create_dir_all(&dir).unwrap();
        let (category, _) = cpv.split_once('/').unwrap();
        fs::write(dir.join("CATEGORY"), format!("{category}\n")).unwrap();
        fs::write(dir.join("EAPI"), "8\n").unwrap();
        fs::write(dir.join("RDEPEND"), format!("{rdepend}\n")).unwrap();
        fs::write(dir.join("SLOT"), "0\n").unwrap();
        fs::write(dir.join("repository"), "testrepo\n").unwrap();
    }
    base
}

/// The same root without the out-of-world `p573virt-1`: every holder the
/// world reaches has a route, so the co-upgrade is not held back.
pub(super) fn p698_root_without_virt(world: &[&str]) -> TempDir {
    let base = p698_root(world);
    fs::remove_dir_all(base.join("var/db/pkg/dev-libs/p573virt-1")).unwrap();
    base
}

/// Puts the holders a root has but no world package needs into the profile
/// set, so a depclean keeps them and the pins they record still count. The
/// walk does not start from them.
pub(super) fn keep_consumers(root: &Path, req: &mut ResolveRequest) {
    for name in ["p573virt", "p838dual"] {
        if root.join(format!("var/db/pkg/dev-libs/{name}-1")).exists() {
            let atom = format!("dev-libs/{name}");
            req.config.profile_packages.push(atom);
        }
    }
}

/// `(cat/pkg-version)` of every merge-bound entry, sorted.
pub(super) fn merged(result: &GraphResult) -> Vec<String> {
    let mut out: Vec<String> = result
        .entries
        .iter()
        .filter_map(|entry| {
            let version = match &entry.outcome {
                PretendOutcome::New { version } | PretendOutcome::Reinstall { version, .. } => {
                    version
                }
                PretendOutcome::Upgrade { to, .. } | PretendOutcome::Downgrade { to, .. } => to,
                _ => return None,
            };
            // match-str-ok: merge-list entry (Option slot/repo), not a Candidate
            Some(format!("{}/{}-{version}", entry.category, entry.package))
        })
        .collect();
    out.sort();
    out
}

fn resolve_with(kind: SolverKind, root: &Path, world: &[&str]) -> GraphResult {
    let mut req = request_in(root, &["dev-libs/p569prov"]);
    req.solver = kind;
    req.selective = false;
    req.config.complete_seed_atoms = world.iter().map(|w| (*w).to_string()).collect();
    keep_consumers(root, &mut req);
    active_resolver_for(kind)
        .resolve(&req)
        .expect("the #698 request resolves")
}

const SOLVERS: [SolverKind; 2] = [SolverKind::Portage, SolverKind::PubGrub];

/// Every holder the world reaches has a route: without `p573virt-1` the
/// provider moves to 5.44 and the holders come with it (rebuild, same-version
/// reinstall, upgrade to the version that accepts 5.44), nothing skipped.
/// With the root's out-of-world `p573virt-1`, which recorded `=p569prov-5.42*`
/// and has no visible version that accepts 5.44, both solvers keep the
/// provider at 5.42, nothing co-upgrades and `p573virt-1` is named. Owner rule:
/// a package that stays installed is never left with an unmet dependency, so
/// the default half moved to the pubgrub expectation.
#[test]
fn holders_with_a_route_join_the_upgrade() {
    let world = [
        "dev-libs/p698rebuild",
        "dev-libs/p698reinst",
        "dev-libs/p698upg",
    ];
    let root = p698_root(&world);
    let held = resolve_with(SolverKind::PubGrub, &root, &world);
    // The request names the provider, so the held 5.42 is reinstalled.
    assert_eq!(merged(&held), ["dev-libs/p569prov-5.42"]);
    assert_eq!(held.held_back_no_route, expected_no_route());
    let held = resolve_with(SolverKind::Portage, &root, &world);
    // Here too a reinstall of 5.42 may appear.
    assert!(
        !merged(&held).contains(&"dev-libs/p569prov-5.44".to_string()),
        "default: {:?}",
        merged(&held)
    );
    assert!(
        held.skipped_updates
            .iter()
            .any(|r| r.consumer_cpv.starts_with("dev-libs/p573virt-1") && r.consumer_installed),
        "the skip block names the route-less consumer: {:?}",
        held.skipped_updates
            .iter()
            .map(|r| (r.consumer_cpv.clone(), r.consumer_installed))
            .collect::<Vec<_>>()
    );
    let root = p698_root_without_virt(&world);
    for kind in SOLVERS {
        let result = resolve_with(kind, &root, &world);
        assert_eq!(
            merged(&result),
            [
                "dev-libs/p569core-1.0",
                "dev-libs/p569prov-5.44",
                "dev-libs/p569virt-1",
                "dev-libs/p698rebuild-1",
                "dev-libs/p698reinst-1",
                "dev-libs/p698upg-2",
            ],
            "{kind}: the complete plan"
        );
        assert!(
            result.skipped_updates.is_empty(),
            "{kind}: nothing is withheld when every holder has a route"
        );
    }
}

/// Charter property 5: a holder that joins the plan only because the provider
/// moves names that provider as its parent, so the plan says why it is there.
#[test]
fn p713_co_upgraded_holders_name_the_provider_as_parent() {
    let world = [
        "dev-libs/p698rebuild",
        "dev-libs/p698reinst",
        "dev-libs/p698upg",
    ];
    // Without the route-less `p573virt-1`, which now holds the provider back.
    let root = p698_root_without_virt(&world);
    let result = resolve_with(SolverKind::Portage, &root, &world);
    let provider = ("dev-libs".to_string(), "p569prov".to_string());
    for name in ["p698rebuild", "p698reinst", "p698upg"] {
        let entry = result
            .entries
            .iter()
            .find(|e| e.package == name)
            .unwrap_or_else(|| panic!("{name} is in the plan"));
        assert_eq!(entry.required_by, std::slice::from_ref(&provider), "{name}");
    }
}

/// Charter properties 1 and 5: the pubgrub bridge withholds the provider for
/// the route-less `p573virt-1` outside the world, so no holder joins the plan
/// with the provider as its parent, and the hold is named.
#[test]
fn p718_pubgrub_holders_name_the_provider_as_parent() {
    let world = [
        "dev-libs/p698rebuild",
        "dev-libs/p698reinst",
        "dev-libs/p698upg",
    ];
    let root = p698_root(&world);
    let result = resolve_with(SolverKind::PubGrub, &root, &world);
    let provider = ("dev-libs".to_string(), "p569prov".to_string());
    assert!(
        !result
            .entries
            .iter()
            .any(|e| e.required_by.contains(&provider)),
        "{:?}",
        merged(&result)
    );
    assert_eq!(result.held_back_no_route, expected_no_route());
}

/// Charter property 5: a consumer rebuilt only because the provider's sub-slot changed
/// names that provider as its parent (the walk queues such rebuilds as parentless roots).
#[test]
fn p713_slot_operator_rebuilds_name_the_provider_as_parent() {
    let world = ["dev-libs/p715h1", "dev-libs/p715h2", "dev-libs/p715prov"];
    let root = p715_root(&world);
    let mut req = request_in(&root, &["dev-libs/p715prov"]);
    req.selective = false;
    req.config.complete_seed_atoms = world.iter().map(|w| (*w).to_string()).collect();
    let result = active_resolver_for(SolverKind::Portage)
        .resolve(&req)
        .expect("the #715 request resolves");
    let provider = ("dev-libs".to_string(), "p715prov".to_string());
    for name in ["p715h1", "p715h2"] {
        let entry = result
            .entries
            .iter()
            .find(|e| e.package == name)
            .unwrap_or_else(|| panic!("{name} is in the plan"));
        assert_eq!(entry.required_by, std::slice::from_ref(&provider), "{name}");
    }
}

/// One holder (`p573virt`, whose tree ebuild still pins `=5.42*`) has no route:
/// the provider stays at 5.42 and the update is reported as skipped.
#[test]
fn a_holder_without_a_route_still_withholds_the_upgrade() {
    let world = ["dev-libs/p698rebuild", "dev-libs/p573virt"];
    let root = p698_root(&world);
    for kind in SOLVERS {
        let result = resolve_with(kind, &root, &world);
        assert!(
            !merged(&result).contains(&"dev-libs/p569prov-5.44".to_string()),
            "{kind}: the provider must not move past a holder with no route"
        );
        // The bridge prints no skipped-update block.
        assert!(
            kind == SolverKind::PubGrub || !result.skipped_updates.is_empty(),
            "{kind}: the withheld update is reported"
        );
    }
}

/// The holders, the not-installed `p727top` (its `||` group lists the new
/// provider first) and a request for it, with the given `--update` setting.
fn p727_resolve(kind: SolverKind, root: &Path, atoms: &[&str], update: bool) -> GraphResult {
    let world = [
        "dev-libs/p698rebuild",
        "dev-libs/p698reinst",
        "dev-libs/p698upg",
    ];
    let mut req = request_in(root, atoms);
    req.solver = kind;
    req.selective = false;
    req.update = update;
    if update {
        req.deep = Deep::Unlimited;
    }
    req.config.complete_seed_atoms = world.iter().map(|w| (*w).to_string()).collect();
    keep_consumers(root, &mut req);
    active_resolver_for(kind)
        .resolve(&req)
        .expect("the #727 request resolves")
}

/// Owner decision 2026-11-12 (smallest plan): a request that names neither the
/// provider nor `--update` leaves the provider where it is, in every solver; the
/// co-upgrade applies when the provider is requested or the request updates deeply.
/// The root holds the route-less `p573virt-1`, so the default solver now keeps
/// the provider too, even when the request names it (owner rule: a package that
/// stays installed is never left with an unmet dependency).
#[test]
fn p727_a_plain_request_leaves_the_provider_where_it_is() {
    let world = [
        "dev-libs/p698rebuild",
        "dev-libs/p698reinst",
        "dev-libs/p698upg",
    ];
    let root = p698_root(&world);
    for kind in SOLVERS {
        let plain = p727_resolve(kind, &root, &["dev-libs/p727top"], false);
        assert_eq!(
            merged(&plain),
            ["dev-libs/p727top-1"],
            "{kind}: plain request"
        );
        let updating = p727_resolve(kind, &root, &["dev-libs/p727top"], true);
        // The out-of-world `p573virt-1` cannot follow 5.44 (charter property 1).
        assert_eq!(merged(&updating), ["dev-libs/p727top-1"], "{kind}");
        if kind == SolverKind::PubGrub {
            assert_eq!(updating.held_back_no_route, expected_no_route());
        } else {
            assert!(!updating.skipped_updates.is_empty(), "{kind}: named");
        }
        // Owner rule: naming the provider never lifts the hold either.
        let named = p727_resolve(
            kind,
            &root,
            &["dev-libs/p727top", "dev-libs/p569prov"],
            false,
        );
        assert!(
            !merged(&named).contains(&"dev-libs/p569prov-5.44".to_string()),
            "{kind}: the provider stays where it is"
        );
    }
    // Without the route-less consumer the co-upgrade follows the update.
    let free = p698_root_without_virt(&world);
    let updating = p727_resolve(SolverKind::Portage, &free, &["dev-libs/p727top"], true);
    assert_eq!(
        merged(&updating),
        [
            "dev-libs/p569core-1.0",
            "dev-libs/p569prov-5.44",
            "dev-libs/p569virt-1",
            "dev-libs/p698rebuild-1",
            "dev-libs/p698reinst-1",
            "dev-libs/p698upg-2",
            "dev-libs/p727top-1",
        ],
        "--update --deep"
    );
}

/// Charter property 1: `p727virt-2` accepts only the new provider through an `||` arm
/// whose package has no ebuild (like `virtual/perl-Storable`); with the provider kept at 5.42
/// every solver plans `-1`, the virtual that accepts it.
#[test]
fn p730_a_kept_provider_picks_the_virtual_that_accepts_it() {
    let world = [
        "dev-libs/p698rebuild",
        "dev-libs/p698reinst",
        "dev-libs/p698upg",
    ];
    let root = p698_root(&world);
    for kind in SOLVERS {
        let plan = p727_resolve(kind, &root, &["dev-libs/p727top2"], false);
        assert_eq!(
            merged(&plan),
            ["dev-libs/p727top2-1", "dev-libs/p727virt-1"],
            "{kind}"
        );
    }
}

/// A kept installed package is a leaf without `--deep`, so its entry carries no
/// dependency edges; the `--tree` would otherwise nest the requested `p733top` under
/// the hidden `p733dep` that needs it back.
#[test]
fn p733_a_kept_installed_package_carries_no_edges_without_deep() {
    let root = p698_root(&[]);
    for kind in SOLVERS {
        let result = p727_resolve(kind, &root, &["dev-libs/p733top"], false);
        let kept = result
            .entries
            .iter()
            .find(|e| e.package == "p733dep")
            .unwrap_or_else(|| panic!("{kind}: p733dep is in the plan"));
        assert!(kept.deps.is_empty(), "{kind}: the leaf has edges");
    }
}

/// Every merge-bound pubgrub entry carries the dependency data `--json`
/// reports. The provider stays at 5.42 here (the out-of-world `p573virt-1`
/// cannot follow it, charter property 1), so the plan is `p727top` alone.
#[test]
fn p732_every_merge_bound_pubgrub_entry_carries_its_dep_input() {
    let world = [
        "dev-libs/p698rebuild",
        "dev-libs/p698reinst",
        "dev-libs/p698upg",
    ];
    let root = p698_root(&world);
    let result = p727_resolve(SolverKind::PubGrub, &root, &["dev-libs/p727top"], true);
    assert_eq!(merged(&result), ["dev-libs/p727top-1"]);
    for entry in &result.entries {
        if !matches!(entry.outcome, PretendOutcome::AlreadyInstalled { .. }) {
            assert!(
                entry.dep_input.is_some(),
                "{} has no dep input",
                entry.package
            );
        }
    }
}

/// Charter property 3: a package rebuilt for the provider's new sub-slot moves to its
/// best visible version, in every solver. `p728virt` pins `p728core` with `~`, so both move
/// together and the plan stays consistent.
#[test]
fn p728_a_rebuilt_package_moves_to_its_best_visible_version() {
    let world = ["dev-libs/p728virt"];
    let root = hermetic_root(&world);
    for (cpv, rdepend) in [
        ("dev-libs/p728core-1", "dev-libs/p569prov:0/5.42="),
        (
            "dev-libs/p728virt-1",
            "~dev-libs/p728core-1 dev-libs/p569prov:0/5.42=",
        ),
    ] {
        let dir = root.join("var/db/pkg").join(cpv);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("CATEGORY"), "dev-libs\n").unwrap();
        fs::write(dir.join("EAPI"), "8\n").unwrap();
        fs::write(dir.join("RDEPEND"), format!("{rdepend}\n")).unwrap();
        fs::write(dir.join("SLOT"), "0\n").unwrap();
        fs::write(dir.join("repository"), "testrepo\n").unwrap();
    }
    for kind in SOLVERS {
        let result = resolve_with(kind, &root, &world);
        assert_eq!(
            merged(&result),
            [
                "dev-libs/p569core-1.0",
                "dev-libs/p569prov-5.44",
                "dev-libs/p569virt-1",
                "dev-libs/p728core-2",
                "dev-libs/p728virt-2",
            ],
            "{kind}"
        );
    }
}

/// The shared fixture vdb plus the installed provider (sub-slot `0/1`) and
/// two holders built against it (`p715prov:0/1=`).
fn p715_root(world: &[&str]) -> TempDir {
    let base = hermetic_root(world);
    for (cpv, slot, pin) in [
        ("dev-libs/p715prov-1", "0/1", ""),
        ("dev-libs/p715h1-1", "0", "dev-libs/p715prov:0/1="),
        ("dev-libs/p715h2-1", "0", "dev-libs/p715prov:0/1="),
    ] {
        let dir = base.join("var/db/pkg").join(cpv);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("CATEGORY"), "dev-libs\n").unwrap();
        fs::write(dir.join("EAPI"), "8\n").unwrap();
        fs::write(dir.join("SLOT"), format!("{slot}\n")).unwrap();
        fs::write(dir.join("repository"), "testrepo\n").unwrap();
        if !pin.is_empty() {
            fs::write(dir.join("RDEPEND"), format!("{pin}\n")).unwrap();
            fs::write(dir.join("DEPEND"), format!("{pin}\n")).unwrap();
        }
    }
    base
}

/// Position of each `dev-libs/<name>` entry in the merge order.
fn p715_order(kind: SolverKind) -> Vec<String> {
    let world = ["dev-libs/p715h1", "dev-libs/p715h2", "dev-libs/p715prov"];
    let root = p715_root(&world);
    let mut req = request_in(&root, &["dev-libs/p715prov"]);
    req.solver = kind;
    req.selective = false;
    req.config.complete_seed_atoms = world.iter().map(|w| (*w).to_string()).collect();
    let result = active_resolver_for(kind)
        .resolve(&req)
        .expect("the #715 request resolves");
    result
        .entries
        .iter()
        .map(|entry| entry.package.clone())
        .collect()
}

fn assert_provider_before_holders(kind: SolverKind) {
    let order = p715_order(kind);
    let at = |name: &str| {
        order
            .iter()
            .position(|p| p == name)
            .unwrap_or_else(|| panic!("{kind}: {name} is in the plan {order:?}"))
    };
    // PMS dependencies.tex, "Slot dependencies": a `:=` holder breaks unless the
    // provider's new slot/sub-slot is available, so it is rebuilt after it.
    assert!(at("p715lib") < at("p715prov"), "{kind}: {order:?}");
    for holder in ["p715h1", "p715h2"] {
        assert!(
            at("p715prov") < at(holder),
            "{kind}: {holder} is rebuilt before the provider it is rebuilt for: {order:?}"
        );
    }
}

/// (charter property 2): holders rebuilt for a new provider sub-slot come
/// after the provider, even when the provider waits for a dependency of its own.
#[test]
fn p715_pubgrub_rebuild_rows_follow_the_provider() {
    assert_provider_before_holders(SolverKind::PubGrub);
}

/// The default solver already orders the same plan correctly.
#[test]
fn p715_portage_rebuild_rows_follow_the_provider() {
    assert_provider_before_holders(SolverKind::Portage);
}

/// The note records: the provider slot, both versions and each route-less
/// holder with the recorded atom that pins the old version. `p698rebuild` has a
/// route, so it is not listed.
fn expected_no_route() -> Vec<HeldBackNoRoute> {
    vec![HeldBackNoRoute {
        category: "dev-libs".to_string(),
        package: "p569prov".to_string(),
        slot: "0".to_string(),
        installed_version: "5.42".to_string(),
        skipped_version: "5.44".to_string(),
        holders: vec![(
            "dev-libs/p573virt".to_string(),
            "1".to_string(),
            "=dev-libs/p569prov-5.42*".to_string(),
        )],
    }]
}

/// Charter property 5 (messages help): the withheld upgrade names the one
/// holder that cannot follow it (default solver).
#[test]
fn p703_route_less_holder_is_recorded() {
    let world = ["dev-libs/p698rebuild", "dev-libs/p573virt"];
    let root = p698_root(&world);
    let result = resolve_with(SolverKind::Portage, &root, &world);
    // The skipped-update block already names the holder: no second note.
    assert!(result.held_back_no_route.is_empty());
    assert!(!result.skipped_updates.is_empty());
}

/// Same record from the pubgrub bridge, which prints no skipped-update block.
#[test]
fn p703_route_less_holder_is_recorded_pubgrub() {
    let world = ["dev-libs/p698rebuild", "dev-libs/p573virt"];
    let root = p698_root(&world);
    let result = resolve_with(SolverKind::PubGrub, &root, &world);
    assert_eq!(result.held_back_no_route, expected_no_route());
}

/// `p698_root` plus an installed holder of the given version, with the pin the
/// old provider left in it.
fn p698_root_with(world: &[&str], extra: &[&str]) -> TempDir {
    let base = p698_root(world);
    for cpv in extra {
        let dir = base.join("var/db/pkg").join(cpv);
        fs::create_dir_all(&dir).unwrap();
        let (category, _) = cpv.split_once('/').unwrap();
        fs::write(dir.join("CATEGORY"), format!("{category}\n")).unwrap();
        fs::write(dir.join("EAPI"), "8\n").unwrap();
        fs::write(
            dir.join("RDEPEND"),
            "=dev-libs/p569prov-5.42* dev-libs/p569prov:0/5.42=\n",
        )
        .unwrap();
        fs::write(dir.join("SLOT"), "0\n").unwrap();
        fs::write(dir.join("repository"), "testrepo\n").unwrap();
    }
    base
}

/// Charter properties 1 and 5: the only version of a holder that accepts
/// the new provider (`p774mask-2`) is keyword-masked, so the holder has no
/// route the user can install. The provider stays where it is and the holder is
/// named, in every solver. Source: charter, not Portage.
#[test]
fn p774_a_masked_only_version_is_not_a_route() {
    let world = ["dev-libs/p774mask"];
    let root = p698_root_with(&world, &["dev-libs/p774mask-1"]);
    for kind in SOLVERS {
        let result = resolve_with(kind, &root, &world);
        let plan = merged(&result);
        assert!(
            !plan.contains(&"dev-libs/p569prov-5.44".to_string()),
            "{kind}: the provider must not move past a holder with no visible route: {plan:?}"
        );
        assert!(
            !plan.contains(&"dev-libs/p774mask-2".to_string()),
            "{kind}: a masked version is never planned: {plan:?}"
        );
    }
    // The pubgrub bridge prints no skipped-update block: its record names the holder.
    let result = resolve_with(SolverKind::PubGrub, &root, &world);
    assert_eq!(
        result.held_back_no_route.first().map(|n| n.holders.clone()),
        Some(vec![(
            "dev-libs/p774mask".to_string(),
            "1".to_string(),
            "=dev-libs/p569prov-5.42*".to_string()
        )])
    );
}
