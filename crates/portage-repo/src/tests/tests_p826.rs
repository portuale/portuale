//! The default solver keeps a provider where it is for an installed consumer
//! outside the walk that cannot follow the move (`p573virt-1`, recorded
//! `=p569prov-5.42*`, kept by a depclean through the profile set), so no package that stays is left with an unmet
//! dependency. Expected behaviour: the charter ("Dependencies hold") and the
//! owner rule that no request atom and no planned package lifts the hold.

use super::tests_consumer_pin_conflict::request_in;
use super::tests_p698::{keep_consumers, merged, p698_root, p698_root_without_virt};
use super::*;

const PROVIDER_NEW: &str = "dev-libs/p569prov-5.44";

/// The `-uD @world` request of the CLI: the world is requested, set arguments
/// and the complete-graph seeds.
fn world_request(root: &Path, world: &[&str]) -> ResolveRequest {
    let mut req = request_in(root, world);
    req.selective = false;
    req.update = true;
    req.deep = Deep::Unlimited;
    req.set_args = world.iter().map(|w| (*w).to_string()).collect();
    req.config.complete_seed_atoms = world.iter().map(|w| (*w).to_string()).collect();
    keep_consumers(root, &mut req);
    req
}

fn resolve(req: &ResolveRequest) -> GraphResult {
    active_resolver_for(SolverKind::Portage)
        .resolve(req)
        .expect("the request resolves")
}

/// `p573virt-1` only: installed, recording the pin, outside the world.
fn root_with_virt(world: &[&str]) -> TempDir {
    let base = p698_root_without_virt(world);
    let dir = base.join("var/db/pkg/dev-libs/p573virt-1");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("CATEGORY"), "dev-libs\n").unwrap();
    fs::write(dir.join("EAPI"), "8\n").unwrap();
    fs::write(
        dir.join("RDEPEND"),
        "=dev-libs/p569prov-5.42* dev-libs/p569prov:0/5.42=\n",
    )
    .unwrap();
    fs::write(dir.join("SLOT"), "0\n").unwrap();
    fs::write(dir.join("repository"), "testrepo\n").unwrap();
    base
}

/// A root with no holder but `p573virt-1`: the provider stays at 5.42 and the
/// skip block names both recorded atoms of the consumer.
#[test]
fn p826_default_solver_holds_the_provider_for_an_out_of_walk_recorded_pin() {
    let world = ["dev-libs/p569prov"];
    let root = root_with_virt(&world);
    let result = resolve(&world_request(&root, &world));
    assert!(
        !merged(&result).contains(&PROVIDER_NEW.to_string()),
        "{:?}",
        merged(&result)
    );
    let mut atoms: Vec<&str> = result
        .skipped_updates
        .iter()
        .map(|r| r.atom.as_str())
        .collect();
    atoms.sort();
    assert_eq!(
        atoms,
        ["=dev-libs/p569prov-5.42*", "dev-libs/p569prov:0/5.42="]
    );
    assert!(
        result
            .skipped_updates
            .iter()
            .all(|r| r.consumer_cpv.starts_with("dev-libs/p573virt-1") && r.consumer_installed)
    );
    assert!(result.stale_pin_refusals.is_empty());
    assert!(result.held_back_no_route.is_empty());
    // The bare request for the provider holds too (a reinstall of 5.42 may appear).
    let mut bare = request_in(&root, &["dev-libs/p569prov"]);
    bare.selective = false;
    bare.config.complete_seed_atoms = vec!["dev-libs/p569prov".to_string()];
    keep_consumers(&root, &mut bare);
    let result = resolve(&bare);
    assert!(
        !merged(&result).contains(&PROVIDER_NEW.to_string()),
        "{:?}",
        merged(&result)
    );
}

/// The held result names the consumer and the provider, so the skip block can
/// say what the user can do (unmerge the consumer); an unheld plan names none.
#[test]
fn p837_a_held_result_names_the_consumer_that_holds_the_provider() {
    let world = ["dev-libs/p569prov"];
    let root = root_with_virt(&world);
    let result = resolve(&world_request(&root, &world));
    assert_eq!(
        result.pin_holds,
        [(
            "dev-libs/p573virt-1".to_string(),
            "dev-libs/p569prov".to_string()
        )]
    );
    let free = p698_root_without_virt(&world);
    assert!(resolve(&world_request(&free, &world)).pin_holds.is_empty());
}

/// Owner rule (end state consistent): the world package whose newest version
/// needs the new provider moves to the older version that accepts 5.42, the
/// provider stays, and nothing is left unmet.
#[test]
fn p826_a_package_the_plan_installs_takes_the_older_version() {
    let world = ["dev-libs/p569pull"];
    let root = root_with_virt(&world);
    let result = resolve(&world_request(&root, &world));
    let plan = merged(&result);
    assert!(
        plan.contains(&"dev-libs/p569pull-1".to_string()),
        "{plan:?}"
    );
    assert!(
        !plan.contains(&"dev-libs/p569pull-2".to_string()),
        "{plan:?}"
    );
    assert!(!plan.contains(&PROVIDER_NEW.to_string()), "{plan:?}");
    assert!(result.stale_pin_refusals.is_empty());
}

/// Owner rule: a package of the plan that has no version accepting the kept
/// provider is refused with a message naming the consumer and the provider,
/// never planned with an unmet dependency.
#[test]
fn p826_no_consistent_version_refuses_with_a_message() {
    let world = ["dev-libs/p826only"];
    let root = root_with_virt(&world);
    let err = active_resolver_for(SolverKind::Portage)
        .resolve(&world_request(&root, &world))
        .expect_err("the plan would leave p573virt-1 unmet");
    let text = err.to_string();
    assert!(text.contains("dev-libs/p573virt-1"), "{text}");
    assert!(text.contains("dev-libs/p569prov"), "{text}");
    assert!(text.contains("dev-libs/p826only"), "{text}");
}

/// Owner rule Q1: naming a version of the provider on the command line does
/// not lift the hold; the request cannot be met and the plan says so.
#[test]
fn p826_a_request_for_the_provider_never_disables_the_hold() {
    let world = ["dev-libs/p569prov"];
    let root = root_with_virt(&world);
    let mut req = world_request(&root, &world);
    req.atoms.push("=dev-libs/p569prov-5.44".to_string());
    let refusal = active_resolver_for(SolverKind::Portage)
        .resolve(&req)
        .expect_err("the request cannot be met")
        .to_string();
    assert!(refusal.contains("=dev-libs/p569prov-5.44"), "{refusal}");
    assert!(refusal.contains("Unmerge dev-libs/p573virt-1"), "{refusal}");
}

/// An out-of-walk consumer with a route is not held: its tree accepts 5.44.
#[test]
fn p826_a_consumer_with_a_route_is_not_held() {
    let world = ["dev-libs/p569prov"];
    let root = p698_root_without_virt(&world);
    let result = resolve(&world_request(&root, &world));
    assert!(
        merged(&result).contains(&PROVIDER_NEW.to_string()),
        "{:?}",
        merged(&result)
    );
}

/// Without a world nobody is protected and the provider moves.
#[test]
fn p826_no_hold_without_a_world() {
    let root = root_with_virt(&[]);
    let mut req = request_in(&root, &["dev-libs/p569prov"]);
    req.update = true;
    req.deep = Deep::Unlimited;
    let result = resolve(&req);
    assert!(
        merged(&result).contains(&PROVIDER_NEW.to_string()),
        "{:?}",
        merged(&result)
    );
    assert!(!result.stale_pin_refusals.is_empty());
}

/// Holders with a route stay out of the plan when a route-less consumer holds
/// the provider.
#[test]
fn p826_the_hold_replaces_the_co_upgrade_of_holders_with_a_route() {
    let world = [
        "dev-libs/p698rebuild",
        "dev-libs/p698reinst",
        "dev-libs/p698upg",
    ];
    let root = p698_root(&world);
    let result = resolve(&world_request(&root, &world));
    let plan = merged(&result);
    assert!(plan.iter().all(|p| p.ends_with("-1")), "{plan:?}");
    assert!(
        result
            .skipped_updates
            .iter()
            .any(|r| r.consumer_cpv.starts_with("dev-libs/p573virt-1"))
    );
}

/// Owner rule: a world package whose newer version needs the provider move
/// stays at its installed version when the move would leave `p573virt-1` unmet.
#[test]
fn p826_a_named_upgrade_does_not_move_the_provider() {
    let world = [
        "dev-libs/p698rebuild",
        "dev-libs/p698reinst",
        "dev-libs/p698upg",
    ];
    let root = p698_root(&world);
    let mut req = world_request(&root, &world);
    req.atoms = vec!["dev-libs/p698upg".to_string()];
    let result = resolve(&req);
    let plan = merged(&result);
    assert!(
        !plan.contains(&"dev-libs/p698upg-2".to_string()),
        "{plan:?}"
    );
    assert!(!plan.contains(&PROVIDER_NEW.to_string()), "{plan:?}");
}

/// The hold is a health guard, so it runs without `--deep`: a plain `--update`
/// of the world package whose newest version needs the provider move still
/// keeps the provider and plans the older version.
#[test]
fn p842_a_plain_update_holds_the_provider_a_plan_package_needs() {
    let world = ["dev-libs/p569pull"];
    let root = root_with_virt(&world);
    let mut req = world_request(&root, &world);
    req.deep = Deep::NotRequested;
    let plan = merged(&resolve(&req));
    assert!(
        plan.contains(&"dev-libs/p569pull-1".to_string()),
        "{plan:?}"
    );
    assert!(!plan.contains(&PROVIDER_NEW.to_string()), "{plan:?}");
}

/// The hold also runs with `--backtrack=0`: the scan that files the pin
/// refusals does not depend on the backtrack budget.
#[test]
fn p839_backtrack_zero_holds_the_provider() {
    let world = ["dev-libs/p569prov"];
    let root = root_with_virt(&world);
    let mut req = world_request(&root, &world);
    req.backtrack_max = 0;
    let result = resolve(&req);
    assert!(
        !merged(&result).contains(&PROVIDER_NEW.to_string()),
        "{:?}",
        merged(&result)
    );
    assert!(
        result
            .skipped_updates
            .iter()
            .all(|r| r.consumer_cpv.starts_with("dev-libs/p573virt-1"))
    );
    // A package that needs the move cannot take its older version without a
    // search, so the plan is the slot-conflict report, never a quiet upgrade.
    let world = ["dev-libs/p569pull"];
    let root = root_with_virt(&world);
    let mut req = world_request(&root, &world);
    req.backtrack_max = 0;
    assert!(!resolve(&req).slot_conflicts.is_empty());
}

/// The same `-uD @world` request on `--solver=pubgrub`.
fn pubgrub_request(root: &Path, world: &[&str]) -> ResolveRequest {
    let mut req = world_request(root, world);
    req.solver = SolverKind::PubGrub;
    req.rebuild_if_new_slot = true;
    req
}

fn resolve_pubgrub(req: &ResolveRequest) -> Result<GraphResult, Error> {
    active_resolver_for(SolverKind::PubGrub).resolve(req)
}

/// Owner rule of 2026-11-28 (the end state is consistent) supersedes the old
/// exception "a package the plan merges requires the move": pubgrub plans the
/// older `p569pull-1` and keeps the provider, as the default solver does.
#[test]
fn p840_pubgrub_a_package_the_plan_installs_takes_the_older_version() {
    let world = ["dev-libs/p569pull"];
    let root = root_with_virt(&world);
    let result = resolve_pubgrub(&pubgrub_request(&root, &world)).expect("resolves");
    let plan = merged(&result);
    assert!(
        plan.contains(&"dev-libs/p569pull-1".to_string()),
        "{plan:?}"
    );
    assert!(!plan.contains(&PROVIDER_NEW.to_string()), "{plan:?}");
    assert!(
        !plan.contains(&"dev-libs/p569pull-2".to_string()),
        "{plan:?}"
    );
}

/// Same rule: no version of the world package accepts the kept provider, so
/// pubgrub refuses and names consumer, provider and package.
#[test]
fn p840_pubgrub_no_consistent_version_refuses_with_a_message() {
    let world = ["dev-libs/p826only"];
    let root = root_with_virt(&world);
    let err = resolve_pubgrub(&pubgrub_request(&root, &world))
        .expect_err("the plan would leave p573virt-1 unmet");
    let text = err.to_string();
    assert!(text.contains("dev-libs/p573virt-1"), "{text}");
    assert!(text.contains("dev-libs/p569prov"), "{text}");
    assert!(text.contains("dev-libs/p826only"), "{text}");
}

/// Owner rule Q1: no request atom, versioned or not, lifts the hold; pubgrub
/// refuses `=p569prov-5.44` and names the consumer instead of upgrading.
#[test]
fn p836_pubgrub_a_versioned_request_never_lifts_the_hold() {
    let world = ["dev-libs/p569prov"];
    let root = root_with_virt(&world);
    let mut req = pubgrub_request(&root, &world);
    req.atoms.push("=dev-libs/p569prov-5.44".to_string());
    // The engine refuses; the default walk's slot-conflict report may stand in for
    // its text. Either way nothing upgrades the provider and leaves the consumer unmet.
    match resolve_pubgrub(&req) {
        Err(e) => {
            let text = e.to_string();
            assert!(text.contains("dev-libs/p573virt-1"), "{text}");
            assert!(text.contains("=dev-libs/p569prov-5.44"), "{text}");
        }
        Ok(result) => assert!(!result.slot_conflicts.is_empty(), "{:?}", merged(&result)),
    }
}
