//! The missed OpenSSL slot-operator update (bug 984929).
//!
//! Portage 3.0.84's `test_slot_operator_missed_update.py`: a `||` arm chosen
//! from an installed match must not veto a provider update the parent can
//! satisfy through another arm.

use super::*;
use md5::Digest as _;
use std::fmt::Write as _;

/// Create a minimal config root + repo at `root` with categories and `testrepo`.
fn repo_root(tag: &str) -> TempDir {
    let root = TempDir::new(&format!("portage-repo-missed-update-{tag}"));
    let repo = root.join("repo");
    fs::create_dir_all(repo.join("profiles")).unwrap();
    fs::write(
        repo.join("profiles/categories"),
        "app-misc\ndev-libs\nx11-drivers\n",
    )
    .unwrap();
    fs::write(repo.join("profiles/repo_name"), "testrepo\n").unwrap();
    fs::create_dir_all(root.join("etc/portage")).unwrap();
    fs::write(
        root.join("etc/portage/repos.conf"),
        format!(
            "[DEFAULT]\nmain-repo = testrepo\n\n[testrepo]\nlocation = {}\n",
            repo.display()
        ),
    )
    .unwrap();
    fs::create_dir_all(root.join("distfiles")).unwrap();
    root
}

/// Write one ebuild and its md5-cache entry under `root/repo`.
fn write_ebuild(root: &Path, cpv: &str, slot: &str, fields: &[(&str, &str)]) {
    let (category, pf) = cpv.split_once('/').expect("category/pf");
    let package = pf.rsplit_once('-').expect("pf").0;
    let mut vars = vec![("EAPI", "8"), ("SLOT", slot), ("KEYWORDS", "amd64")];
    vars.extend_from_slice(fields);
    let body: String = vars.iter().map(|(k, v)| format!("{k}=\"{v}\"\n")).collect();
    let dir = root.join("repo").join(category).join(package);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join(format!("{pf}.ebuild")), body.as_bytes()).unwrap();
    let md5 = portage_util::hex_lower(&md5::Md5::digest(body.as_bytes()));
    let mut entry = "DEFINED_PHASES=-\nDESCRIPTION=\"slot operator missed update\"\n".to_string();
    for (k, v) in [("EAPI", "8"), ("SLOT", slot), ("KEYWORDS", "amd64")]
        .into_iter()
        .chain(fields.iter().copied())
    {
        writeln!(entry, "{k}={v}").unwrap();
    }
    writeln!(entry, "_md5_={md5}").unwrap();
    let cachedir = root.join("repo/metadata/md5-cache").join(category);
    fs::create_dir_all(&cachedir).unwrap();
    fs::write(cachedir.join(pf), entry).unwrap();
}

/// Write one installed package into `root`'s vdb.
fn install_pkg(root: &Path, cpv: &str, slot: &str, fields: &[(&str, &str)]) {
    let (category, pf) = cpv.split_once('/').expect("category/pf");
    let dir = root.join("var/db/pkg").join(category).join(pf);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("CATEGORY"), format!("{category}\n")).unwrap();
    fs::write(dir.join("EAPI"), "8\n").unwrap();
    fs::write(dir.join("SLOT"), format!("{slot}\n")).unwrap();
    fs::write(dir.join("repository"), "testrepo\n").unwrap();
    for (k, v) in fields {
        fs::write(dir.join(k), format!("{v}\n")).unwrap();
    }
}

fn request_at_world(root: &Path) -> ResolveRequest {
    let mut req = ResolveRequest::new(
        root,
        root,
        &[
            "x11-drivers/p984drv".to_string(),
            "app-misc/p984foo".to_string(),
        ],
        &test_config(),
        &root.join("distfiles"),
    );
    req.update = true;
    req.deep = Deep::Unlimited;
    req.backtrack_max = 20;
    req.set_args.insert("x11-drivers/p984drv".to_string());
    req.argument_sets
        .insert("x11-drivers/p984drv".to_string(), "@world".to_string());
    req.config.complete_seed_atoms = vec!["x11-drivers/p984drv".to_string()];
    req.config.blocker_retry_seed_atoms = vec!["x11-drivers/p984drv".to_string()];
    req
}

fn merge_versions(result: &GraphResult) -> Vec<(String, String)> {
    result
        .entries
        .iter()
        .filter_map(|e| {
            let version = merge_bound_version(&e.outcome)?;
            Some((format!("{}/{}", e.category, e.package), version.clone()))
        })
        .collect()
}

/// The openssl-compat arm is available: the update goes through and the
/// parent moves to it.
#[test]
fn or_choice_does_not_block_the_slot_operator_update() {
    let root = repo_root("available");
    write_ebuild(
        &root,
        "app-misc/p984foo-1.0.0",
        "0",
        &[
            ("RDEPEND", "dev-libs/p984prov:="),
            ("DEPEND", "dev-libs/p984prov:="),
        ],
    );
    write_ebuild(&root, "dev-libs/p984prov-3.6.5", "0/3", &[]);
    write_ebuild(&root, "dev-libs/p984prov-4.1.0", "0/4", &[]);
    write_ebuild(&root, "dev-libs/p984compat-3.6.5", "3", &[]);
    write_ebuild(
        &root,
        "x11-drivers/p984drv-615.78.08",
        "0",
        &[(
            "RDEPEND",
            "|| ( dev-libs/p984compat:3 dev-libs/p984prov:0/3 )",
        )],
    );
    install_pkg(
        &root,
        "app-misc/p984foo-1.0.0",
        "0",
        &[
            ("RDEPEND", "dev-libs/p984prov:0/3="),
            ("DEPEND", "dev-libs/p984prov:0/3="),
        ],
    );
    install_pkg(&root, "dev-libs/p984prov-3.6.5", "0/3", &[]);
    install_pkg(
        &root,
        "x11-drivers/p984drv-615.78.08",
        "0",
        &[(
            "RDEPEND",
            "|| ( dev-libs/p984compat:3 dev-libs/p984prov:0/3 )",
        )],
    );
    let result = request_at_world(&root)
        .resolve()
        .unwrap_or_else(|e| panic!("resolving failed: {e}"));
    assert!(
        matches!(result.outcome, ResolveOutcome::Complete),
        "outcome: {:?}, entries: {:?}",
        result.outcome,
        merge_versions(&result)
    );
    assert_eq!(
        merge_versions(&result),
        vec![
            ("dev-libs/p984prov".to_string(), "4.1.0".to_string()),
            ("dev-libs/p984compat".to_string(), "3.6.5".to_string()),
            ("app-misc/p984foo".to_string(), "1.0.0".to_string()),
        ],
        "the update swaps openssl and pulls the compat arm"
    );
    let _ = fs::remove_dir_all(&root);
}

/// The openssl-compat arm is unavailable: openssl must stay at 0/3.
#[test]
fn missing_any_of_alternative_keeps_openssl_at_its_old_slot() {
    let root = repo_root("unavailable");
    write_ebuild(
        &root,
        "app-misc/p984foo-1.0.0",
        "0",
        &[("RDEPEND", "dev-libs/p984prov:=")],
    );
    write_ebuild(&root, "dev-libs/p984prov-3.6.5", "0/3", &[]);
    write_ebuild(&root, "dev-libs/p984prov-4.1.0", "0/4", &[]);
    write_ebuild(
        &root,
        "x11-drivers/p984drv-615.78.08",
        "0",
        &[(
            "RDEPEND",
            "|| ( dev-libs/p984compat:3 dev-libs/p984prov:0/3 )",
        )],
    );
    install_pkg(
        &root,
        "app-misc/p984foo-1.0.0",
        "0",
        &[("RDEPEND", "dev-libs/p984prov:0/3=")],
    );
    install_pkg(&root, "dev-libs/p984prov-3.6.5", "0/3", &[]);
    install_pkg(
        &root,
        "x11-drivers/p984drv-615.78.08",
        "0",
        &[(
            "RDEPEND",
            "|| ( dev-libs/p984compat:3 dev-libs/p984prov:0/3 )",
        )],
    );
    let result = request_at_world(&root)
        .resolve()
        .unwrap_or_else(|e| panic!("resolving failed: {e}"));
    assert!(
        matches!(result.outcome, ResolveOutcome::Complete),
        "outcome: {:?}",
        result.outcome
    );
    assert!(
        merge_versions(&result).is_empty(),
        "mergelist should be empty: {:?}",
        merge_versions(&result)
    );
    let _ = fs::remove_dir_all(&root);
}
