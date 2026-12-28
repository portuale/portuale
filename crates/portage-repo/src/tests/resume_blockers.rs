use super::*;

use portage_util::TempDir;

fn install(root: &Path, package: &str) {
    let dir = root
        .join("var/db/pkg/dev-libs")
        .join(format!("{package}-1"));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("SLOT"), "0\n").unwrap();
    std::fs::write(dir.join("CATEGORY"), "dev-libs\n").unwrap();
}

fn blocker(owner: &str, target: &str) -> PendingBlocker {
    PendingBlocker {
        running: false,
        atom_str: format!("!dev-libs/{target}"),
        strong: false,
        buildtime: false,
        target_category: "dev-libs".into(),
        target_package: target.into(),
        owner_key: ("dev-libs".into(), owner.into()),
        owner_version: "2".into(),
        owner_merging: true,
        owner_installed: false,
    }
}

/// The removals come from the blockers of the rows being merged now, not
/// from any saved row: no blocker, no removal; a blocker, its target goes.
#[test]
fn a_resume_removes_what_the_current_blockers_name_and_nothing_else() {
    let root = TempDir::new("resume-blockers");
    install(&root, "old");
    let rows = vec![graph_entry("dev-libs", "owner", "2")];
    let none = removals_from_pending(&root, &test_config(), &[], rows.clone(), &[]);
    assert!(none.removals.is_empty() && none.unresolved.is_empty());

    let found = removals_from_pending(&root, &test_config(), &[blocker("owner", "old")], rows, &[]);
    assert!(found.unresolved.is_empty(), "{:?}", found.unresolved);
    let [removal] = found.removals.as_slice() else {
        panic!("one removal expected");
    };
    assert_eq!(removal.package, "old");
    assert_eq!(
        found.causes,
        vec![RemovalCause {
            cpv: "dev-libs/old-1".into(),
            orphan: false,
            by: "dev-libs/owner".into(),
            by_version: "2".into(),
        }]
    );
    assert!(matches!(&removal.outcome, PretendOutcome::Uninstall { version } if version == "1"));
    assert_eq!(
        removal.required_by,
        vec![("dev-libs".into(), "owner".into())]
    );
}

/// A blocked package the world still needs is reported, never removed.
#[test]
fn a_resume_does_not_remove_a_package_the_world_needs() {
    let root = TempDir::new("resume-blockers-world");
    install(&root, "old");
    let rows = vec![graph_entry("dev-libs", "owner", "2")];
    let found = removals_from_pending(
        &root,
        &test_config(),
        &[blocker("owner", "old")],
        rows,
        &["dev-libs/old".to_string()],
    );
    assert!(found.removals.is_empty());
    assert_eq!(found.unresolved.len(), 1, "{:?}", found.unresolved);
    assert!(found.unresolved[0].contains("dev-libs/owner-2 blocks dev-libs/old-1"));
}
