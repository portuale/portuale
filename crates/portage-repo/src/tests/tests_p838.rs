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
