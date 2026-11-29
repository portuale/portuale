//! A blocker that unmerges a package leaves no installed consumer unmet:
//! a consumer a `--depclean` removes anyway is unmerged in the same run, before
//! what it needs; one it keeps makes the plan try the owner's older version, and
//! else refuse naming the consumer and `emerge --unmerge`. Expected behaviour:
//! the charter ("Dependencies hold") and the owner rule that the end state of a
//! plan is consistent.

use super::tests_consumer_pin_conflict::{hermetic_root, request_in};
use super::tests_p698::merged;
use super::*;

const PIN: &str = "=dev-libs/p569prov-5.42* dev-libs/p569prov:0/5.42=";

fn record(base: &Path, cpv: &str, rdepend: &str, depend: &str) {
    let dir = base.join("var/db/pkg").join(cpv);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("CATEGORY"), "dev-libs\n").unwrap();
    fs::write(dir.join("EAPI"), "8\n").unwrap();
    fs::write(dir.join("RDEPEND"), format!("{rdepend}\n")).unwrap();
    if !depend.is_empty() {
        fs::write(dir.join("DEPEND"), format!("{depend}\n")).unwrap();
    }
    fs::write(dir.join("SLOT"), "0\n").unwrap();
    fs::write(dir.join("repository"), "testrepo\n").unwrap();
}

/// The `-uD @world` request of the CLI over `world`.
fn resolve(root: &Path, world: &[&str], solver: SolverKind) -> GraphResult {
    let mut req = request_in(root, world);
    // `--update` is selective: an installed world package is not merged again.
    req.selective = true;
    req.update = true;
    req.deep = Deep::Unlimited;
    req.set_args = world.iter().map(|w| (*w).to_string()).collect();
    req.config.complete_seed_atoms = world.iter().map(|w| (*w).to_string()).collect();
    if solver == SolverKind::PubGrub {
        req.solver = solver;
        req.rebuild_if_new_slot = true;
    }
    active_resolver_for(solver)
        .resolve(&req)
        .expect("the request resolves")
}

const SOLVERS: [SolverKind; 2] = [SolverKind::Portage, SolverKind::PubGrub];

/// `cat/pkg-ver` of each `Uninstall` row, in plan order.
fn uninstalls(result: &GraphResult) -> Vec<String> {
    result
        .entries
        .iter()
        .filter_map(|e| match &e.outcome {
            PretendOutcome::Uninstall { version } => {
                Some(format!("{}/{}-{version}", e.category, e.package))
            }
            _ => None,
        })
        .collect()
}

/// Root `blk`: `p573virt-1` (needs the provider) is outside the world, so a
/// depclean removes it; the plan unmerges it before the provider.
#[test]
fn p844_a_consumer_a_depclean_removes_is_unmerged_before_its_provider() {
    for (owner, merged_owner) in [
        ("dev-libs/p838blk", "dev-libs/p838blk-2"),
        ("dev-libs/p844blk", "dev-libs/p844blk-1"),
    ] {
        let world = [owner];
        let root = hermetic_root(&world);
        record(&root, "dev-libs/p573virt-1", PIN, "");
        for solver in SOLVERS {
            let result = resolve(&root, &world, solver);
            assert!(
                merged(&result).contains(&merged_owner.to_string()),
                "{solver:?}"
            );
            let rows = uninstalls(&result);
            let at = |cpv: &str| rows.iter().position(|r| r == cpv);
            let (virt, prov) = (at("dev-libs/p573virt-1"), at("dev-libs/p569prov-5.42"));
            assert!(virt.is_some() && prov.is_some(), "{solver:?} {rows:?}");
            assert!(virt < prov, "{solver:?} {rows:?}");
            assert!(result.blocked_orphan_hints.is_empty(), "{solver:?}");
        }
    }
}

/// Root `blkw`: the consumer is in the world, so a depclean keeps it. The owner
/// has an older version that does not block: the plan takes it, unmerging nothing.
#[test]
fn p844_a_kept_consumer_makes_the_plan_take_the_owners_older_version() {
    let world = ["dev-libs/p838blk", "dev-libs/p573virt"];
    let root = hermetic_root(&world);
    record(&root, "dev-libs/p573virt-1", PIN, "");
    for solver in SOLVERS {
        let result = resolve(&root, &world, solver);
        assert!(
            merged(&result).contains(&"dev-libs/p838blk-1".to_string()),
            "{solver:?}"
        );
        assert!(uninstalls(&result).is_empty(), "{solver:?}");
        assert!(result.blocked_orphan_hints.is_empty(), "{solver:?}");
    }
}

/// Roots `b44w` and `b44b`: the owner has one version only. The consumer is
/// kept by the world, or only through a build-time edge of a world package.
/// The plan is refused and names the consumer and the one action.
#[test]
fn p844_a_kept_consumer_with_no_older_owner_is_refused_naming_the_action() {
    let shapes: [&[&str]; 2] = [
        &["dev-libs/p844blk", "dev-libs/p573virt"],
        &["dev-libs/p844blk", "dev-libs/p844bd"],
    ];
    for world in shapes {
        let root = hermetic_root(world);
        record(&root, "dev-libs/p573virt-1", PIN, "");
        if world.contains(&"dev-libs/p844bd") {
            record(&root, "dev-libs/p844bd-1", "", "dev-libs/p573virt");
        }
        for solver in SOLVERS {
            let result = resolve(&root, world, solver);
            assert!(uninstalls(&result).is_empty(), "{solver:?} {world:?}");
            let [hint] = &result.blocked_orphan_hints[..] else {
                panic!("{solver:?} {world:?}: {:?}", result.blocked_orphan_hints);
            };
            assert!(hint.contains("dev-libs/p573virt-1"), "{hint}");
            assert!(
                hint.contains("emerge --unmerge dev-libs/p573virt"),
                "{hint}"
            );
        }
    }
}
