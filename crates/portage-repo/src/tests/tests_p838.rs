//! A consumer outside the walk that records two provider pins holds both
//! providers, in every solver. Expected behaviour: the charter
//! ("Dependencies hold") and the owner rule that no package that stays is left
//! with an unmet dependency.

use super::tests_consumer_pin_conflict::{hermetic_root, request_in};
use super::tests_p698::merged;
use super::*;

const PIN_A: &str = "=dev-libs/p569prov-5.42* dev-libs/p569prov:0/5.42=";
const PIN_B: &str = "=dev-libs/p838b-1* dev-libs/p838b:0/1=";

fn record(base: &Path, cpv: &str, slot: &str, rdepend: &str) {
    let dir = base.join("var/db/pkg").join(cpv);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("CATEGORY"), "dev-libs\n").unwrap();
    fs::write(dir.join("EAPI"), "8\n").unwrap();
    fs::write(dir.join("RDEPEND"), format!("{rdepend}\n")).unwrap();
    fs::write(dir.join("SLOT"), format!("{slot}\n")).unwrap();
    fs::write(dir.join("repository"), "testrepo\n").unwrap();
}

/// The `-uD @world` request of the CLI over `world`.
fn request(root: &Path, world: &[&str], solver: SolverKind) -> ResolveRequest {
    let mut req = request_in(root, world);
    req.selective = false;
    req.update = true;
    req.deep = Deep::Unlimited;
    req.set_args = world.iter().map(|w| (*w).to_string()).collect();
    req.config.complete_seed_atoms = world.iter().map(|w| (*w).to_string()).collect();
    super::tests_p698::keep_consumers(root, &mut req);
    if solver == SolverKind::PubGrub {
        req.solver = solver;
        req.rebuild_if_new_slot = true;
    }
    req
}

fn resolve(req: &ResolveRequest) -> Result<GraphResult, Error> {
    active_resolver_for(req.solver).resolve(req)
}

const SOLVERS: [SolverKind; 2] = [SolverKind::Portage, SolverKind::PubGrub];

/// `p838dual-1` (outside the walk) pins `p569prov` and `p838b`; `p569pull-2`
/// needs the new `p569prov` and nothing needs the new `p838b`. The scan files
/// one refusal per consumer, yet both providers stay and `p569pull-1` is planned.
#[test]
fn p838_a_consumer_recording_two_pins_holds_both_providers() {
    let world = ["dev-libs/p569pull", "dev-libs/p838b"];
    let root = hermetic_root(&world);
    record(&root, "dev-libs/p838b-1", "0/1", "");
    record(
        &root,
        "dev-libs/p838dual-1",
        "0",
        &format!("{PIN_A} {PIN_B}"),
    );
    for solver in SOLVERS {
        let result = resolve(&request(&root, &world, solver)).expect("resolves");
        let plan = merged(&result);
        assert!(
            plan.contains(&"dev-libs/p569pull-1".to_string()),
            "{solver:?} {plan:?}"
        );
        for moved in [
            "dev-libs/p569prov-5.44",
            "dev-libs/p838b-2",
            "dev-libs/p569pull-2",
        ] {
            assert!(!plan.contains(&moved.to_string()), "{solver:?} {plan:?}");
        }
    }
}

fn skip_row(consumer: &str, atom: &str) -> SkippedUpdate {
    SkippedUpdate {
        category: "dev-libs".into(),
        package: "p569prov".into(),
        slot: "0".into(),
        skipped_version: "5.44".into(),
        skipped_sub_slot: "5.44".into(),
        skipped_repo: "testrepo".into(),
        skipped_use: Vec::new(),
        skipped_build_id: None,
        atom: atom.into(),
        consumer_cpv: format!("dev-libs/{consumer}-1:0/0::testrepo"),
        consumer_installed: true,
        consumer_build_id: None,
        consumer_use: Vec::new(),
        missed_targets_running_root: false,
        consumer_targets_running_root: false,
    }
}

/// The skip rows list an atom of a `||` menu with an arm off the provider only
/// when it is the one row left: `p569virt-1` is named for its binding, not for
/// the `=p569prov-5.42*` arm (the menu holds nothing back); `p573virt-1`
/// records the same atom outside any menu and keeps it. Charter "Messages help".
#[test]
fn p846_an_or_arm_with_a_way_out_is_not_listed_as_a_holder() {
    let root = hermetic_root(&[]);
    record(
        &root,
        "dev-libs/p569virt-1",
        "0",
        "|| ( =dev-libs/p569prov-5.42* ~dev-libs/p569core-1.0 ) dev-libs/p569prov:0/5.42=",
    );
    record(&root, "dev-libs/p573virt-1", "0", PIN_A);
    let arm = "=dev-libs/p569prov-5.42*";
    let bind = "dev-libs/p569prov:0/5.42=";
    let mut rows = vec![
        skip_row("p569virt", arm),
        skip_row("p569virt", bind),
        skip_row("p573virt", arm),
    ];
    drop_menu_rows(&root, &mut rows);
    let left: Vec<(&str, &str)> = rows
        .iter()
        .map(|r| (r.consumer_cpv.as_str(), r.atom.as_str()))
        .collect();
    assert_eq!(
        left,
        [
            ("dev-libs/p569virt-1:0/0::testrepo", bind),
            ("dev-libs/p573virt-1:0/0::testrepo", arm)
        ]
    );
    let mut only = vec![skip_row("p569virt", arm)];
    drop_menu_rows(&root, &mut only);
    assert_eq!(only.len(), 1, "a provider keeps one row");
}
