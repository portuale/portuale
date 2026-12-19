//! Portage 3.0.84 resolver backtracking and circular-dependency prompts
//! (1011-1014, 1016-1018). Grounded in the upstream resolver tests and the
//! charter's ordering/dependency properties.

use super::*;
use md5::Digest as _;
use std::fmt::Write as _;

/// A scratch config root and repository at `root` with categories and `testrepo`.
pub(super) fn scratch_root(tag: &str) -> TempDir {
    let root = TempDir::new(&format!("portage-repo-3084-{tag}"));
    let repo = root.join("repo");
    fs::create_dir_all(repo.join("profiles")).unwrap();
    fs::write(
        repo.join("profiles/categories"),
        "app-misc\ndev-libs\napp-editors\ndev-python\ndev-util\ndev-foo\ndev-lang\nmedia-libs\n",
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
pub(super) fn write_ebuild(root: &Path, cpv: &str, slot: &str, fields: &[(&str, &str)]) {
    let (category, pf) = cpv.split_once('/').expect("category/pf");
    let package = pf.rsplit_once('-').expect("pf").0;
    let mut vars = vec![("EAPI", "8"), ("SLOT", slot), ("KEYWORDS", "amd64")];
    vars.extend_from_slice(fields);
    let body: String = vars.iter().map(|(k, v)| format!("{k}=\"{v}\"\n")).collect();
    let dir = root.join("repo").join(category).join(package);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join(format!("{pf}.ebuild")), body.as_bytes()).unwrap();
    let md5 = portage_util::hex_lower(&md5::Md5::digest(body.as_bytes()));
    let mut entry = "DEFINED_PHASES=-\nDESCRIPTION=\"backtracking 3.0.84\"\n".to_string();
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
pub(super) fn install_pkg(root: &Path, cpv: &str, slot: &str, fields: &[(&str, &str)]) {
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

/// One `Packages` index entry for the scratch local `$PKGDIR`.
pub(super) fn binpkg(cpv: &str, slot: &str, fields: &[(&str, &str)]) -> HashMap<String, String> {
    let mut m = HashMap::from([
        ("CPV".to_string(), cpv.to_string()),
        ("SLOT".to_string(), slot.to_string()),
        ("KEYWORDS".to_string(), "amd64".to_string()),
        ("REPO".to_string(), "testrepo".to_string()),
        ("EAPI".to_string(), "8".to_string()),
    ]);
    for (k, v) in fields {
        m.insert((*k).to_string(), (*v).to_string());
    }
    m
}

pub(super) fn request(root: &Path, atoms: &[&str]) -> ResolveRequest {
    let mut req = ResolveRequest::new(
        root,
        root,
        &atoms.iter().map(|a| (*a).to_string()).collect::<Vec<_>>(),
        &test_config(),
        &root.join("distfiles"),
    );
    req.selective = false;
    req
}

fn world_request(root: &Path, world: &[&str]) -> ResolveRequest {
    let mut req = request(root, world);
    req.selective = true;
    req.update = true;
    req.deep = Deep::Unlimited;
    req.set_args = world.iter().map(|w| (*w).to_string()).collect();
    req.config.complete_seed_atoms = world.iter().map(|w| (*w).to_string()).collect();
    req
}

pub(super) fn merged(result: &GraphResult) -> Vec<String> {
    result
        .entries
        .iter()
        .filter_map(|e| {
            let ver = merge_bound_version(&e.outcome)?;
            let (binary, build) = if e.source == CandidateSource::Binary {
                (
                    "[binary]",
                    e.build_id
                        .as_deref()
                        .filter(|id| !id.is_empty())
                        .map(|id| format!("-{id}"))
                        .unwrap_or_default(),
                )
            } else {
                ("", String::new())
            };
            Some(format!("{binary}{}/{}-{ver}{build}", e.category, e.package))
        })
        .collect()
}

#[test]
fn p1016_ignored_runtime_deps() {
    let root = scratch_root("1016");
    write_ebuild(
        &root,
        "app-misc/p1016a-1",
        "0",
        &[("RDEPEND", "app-misc/p1016b")],
    );
    write_ebuild(
        &root,
        "app-misc/p1016b-1",
        "0",
        &[("RDEPEND", "app-misc/p1016a")],
    );
    let req = request(&root, &["app-misc/p1016a"]);
    let result = req.resolve().unwrap_or_else(|e| panic!("resolve: {e}"));
    assert_eq!(
        result.ignored_runtime_deps,
        vec![IgnoredRuntimeDep {
            package: "app-misc/p1016a-1".to_string(),
            requires: vec!["app-misc/p1016b-1".to_string()],
        }]
    );
    assert_eq!(
        merged(&result),
        vec!["app-misc/p1016a-1", "app-misc/p1016b-1"]
    );
}

#[test]
fn p1010_backtrack_restart_causes() {
    let root = scratch_root("1010");
    write_ebuild(
        &root,
        "app-misc/p1010a-1",
        "0",
        &[("RDEPEND", "=dev-libs/p1010c-1")],
    );
    write_ebuild(
        &root,
        "app-misc/p1010b-1",
        "0",
        &[("RDEPEND", "=dev-libs/p1010c-2")],
    );
    write_ebuild(&root, "dev-libs/p1010c-1", "0", &[]);
    write_ebuild(&root, "dev-libs/p1010c-2", "0", &[]);
    write_ebuild(&root, "dev-libs/p1010d-1", "0", &[]);
    let mut req = request(&root, &["app-misc/p1010a", "app-misc/p1010b"]);
    req.backtrack_max = 5;
    let result = req.resolve().unwrap_or_else(|e| panic!("resolve: {e}"));
    let root_str = root.display().to_string();
    let causes = result
        .backtrack_restart_causes
        .expect("a failed backtracking search reports its restart causes");
    assert_eq!(causes.backtracked, 4);
    assert_eq!(
        causes.causes,
        vec![
            BacktrackRestartCause {
                root: root_str.clone(),
                category: "dev-libs".to_string(),
                package: "p1010c".to_string(),
                description: "slot conflict for dev-libs/p1010c:0".to_string(),
                count: 1,
            },
            BacktrackRestartCause {
                root: root_str.clone(),
                category: "dev-libs".to_string(),
                package: "p1010c".to_string(),
                description: "=dev-libs/p1010c-1 required by app-misc/p1010a-1 is unsatisfied"
                    .to_string(),
                count: 1,
            },
            BacktrackRestartCause {
                root: root_str.clone(),
                category: "dev-libs".to_string(),
                package: "p1010c".to_string(),
                description: "=dev-libs/p1010c-2 required by app-misc/p1010b-1 is unsatisfied"
                    .to_string(),
                count: 1,
            },
        ]
    );

    // Backtracking disabled: no restart causes.
    let mut req = request(&root, &["app-misc/p1010a", "app-misc/p1010b"]);
    req.backtrack_max = 0;
    let result = req.resolve().unwrap_or_else(|e| panic!("resolve: {e}"));
    assert!(result.backtrack_restart_causes.is_none());

    // Success: no restart causes even if a retry happened.
    let result = request(&root, &["dev-libs/p1010d"])
        .resolve()
        .unwrap_or_else(|e| panic!("resolve: {e}"));
    assert!(result.backtrack_restart_causes.is_none());
}

#[test]
fn p1017_circular_use_solution() {
    let root = scratch_root("1017");
    write_ebuild(
        &root,
        "media-libs/p1017free-1",
        "0",
        &[
            ("IUSE", "+harfbuzz"),
            ("DEPEND", "harfbuzz? ( media-libs/p1017hb )"),
        ],
    );
    write_ebuild(
        &root,
        "media-libs/p1017hb-1",
        "0",
        &[("DEPEND", "media-libs/p1017free")],
    );
    // The automatic charter 2a bootstrap handles this single-flag cycle
    // when --cycle-break is not explicit.
    let boot = request(&root, &["media-libs/p1017hb"])
        .resolve()
        .unwrap_or_else(|e| panic!("resolve bootstrap: {e}"));
    assert!(
        boot.entries.iter().any(|e| e.bootstrap.is_some()),
        "{:?}",
        boot.entries
    );

    // With explicit --cycle-break the bootstrap is bypassed: the cycle is
    // broken by an autounmask USE change; with autounmask backtracking off
    // the change is asked for, not followed.
    let mut req = request(&root, &["media-libs/p1017hb"]);
    req.cycle_break_explicit = true;
    req.autounmask_suggest_use = true;
    req.backtrack_max = 20;
    let result = req.resolve().unwrap_or_else(|e| panic!("resolve: {e}"));
    assert!(
        result.circular_deps.is_empty(),
        "{:?}",
        result.circular_deps
    );
    assert_eq!(result.autounmask_use_changes.len(), 1);
    let change = &result.autounmask_use_changes[0];
    assert!(
        change.atom.starts_with(">=media-libs/p1017free-1"),
        "{}",
        change.atom
    );
    assert_eq!(change.token, "-harfbuzz");

    // With --autounmask-backtrack=y the resolver follows the change and
    // produces the merge list with freetype first.
    let mut req2 = request(&root, &["media-libs/p1017hb"]);
    req2.cycle_break_explicit = true;
    req2.autounmask_suggest_use = true;
    req2.config.autounmask_backtrack = true;
    req2.backtrack_max = 20;
    let result2 = req2.resolve().unwrap_or_else(|e| panic!("resolve2: {e}"));
    assert!(
        result2.circular_deps.is_empty(),
        "{:?}",
        result2.circular_deps
    );
    assert_eq!(
        result2.autounmask_use_changes,
        vec![AutounmaskChange {
            atom: change.atom.clone(),
            token: "-harfbuzz".to_string(),
            dep_chain: change.dep_chain.clone(),
            trigger: change.trigger.clone(),
            mask_entry: None,
        }]
    );
    assert_eq!(
        merged(&result2),
        vec!["media-libs/p1017free-1", "media-libs/p1017hb-1"]
    );

    // A flag explicitly set by the user is not changed.
    let mut req3 = request(&root, &["media-libs/p1017hb"]);
    req3.autounmask_suggest_use = true;
    req3.backtrack_max = 20;
    req3.config.package_use_user = vec![(
        "=media-libs/p1017free-1".to_string(),
        vec!["harfbuzz".to_string()],
    )];
    let result3 = req3.resolve().unwrap_or_else(|e| panic!("resolve3: {e}"));
    assert!(result3.autounmask_use_changes.is_empty());
    // With the flag protected, the charter's single-flag bootstrap still
    // needs an unresolved cycle: either it bootstraps or reports, never
    // applies the autounmask change.
    assert_eq!(result3.autounmask_use_changes.len(), 0);
}

#[test]
fn p1018_older_version() {
    let root = scratch_root("1018-older");
    write_ebuild(&root, "dev-libs/p1018a-1.9", "0", &[]);
    write_ebuild(
        &root,
        "dev-libs/p1018a-1.10",
        "0",
        &[("DEPEND", "dev-libs/p1018b")],
    );
    write_ebuild(
        &root,
        "dev-libs/p1018b-1",
        "0",
        &[("DEPEND", "dev-libs/p1018a")],
    );
    let req = request(&root, &["dev-libs/p1018b"]);
    let result = req.resolve().unwrap_or_else(|e| panic!("resolve: {e}"));
    assert!(
        result.circular_deps.is_empty(),
        "{:?}",
        result.circular_deps
    );
    assert_eq!(
        merged(&result),
        vec!["dev-libs/p1018a-1.9", "dev-libs/p1018b-1"]
    );
    let skip = result
        .circular_dependency_skips
        .first()
        .expect("masked newer version reported");
    assert_eq!(skip.package.cpv(), "dev-libs/p1018a-1.10");
    assert_eq!(
        skip.members.iter().map(|m| m.cpv()).collect::<Vec<_>>(),
        vec!["dev-libs/p1018b-1"]
    );
}

#[test]
fn p1018_no_downgrade_of_installed() {
    let root = scratch_root("1018-nodowngrade");
    write_ebuild(&root, "dev-libs/p1018a-1", "0", &[("IUSE", "+foo")]);
    write_ebuild(
        &root,
        "dev-libs/p1018a-3",
        "0",
        &[("IUSE", "+foo"), ("DEPEND", "dev-libs/p1018b")],
    );
    write_ebuild(
        &root,
        "dev-libs/p1018b-1",
        "0",
        &[("DEPEND", "dev-libs/p1018a[foo]")],
    );
    install_pkg(
        &root,
        "dev-libs/p1018a-2",
        "0",
        &[("IUSE", "foo"), ("USE", "")],
    );
    let req = request(&root, &["dev-libs/p1018b"]);
    let result = req.resolve().unwrap_or_else(|e| panic!("resolve: {e}"));
    assert!(matches!(
        result.outcome,
        ResolveOutcome::Aborted {
            reason: AbortReason::UnserializableCycle { .. },
            ..
        }
    ));
    assert!(!result.circular_deps.is_empty());
    assert!(result.circular_dependency_skips.is_empty());
}

#[test]
fn p1018_argument_version_is_not_replaced() {
    let root = scratch_root("1018-arg");
    write_ebuild(&root, "dev-libs/p1018a-1", "0", &[]);
    write_ebuild(
        &root,
        "dev-libs/p1018a-2",
        "0",
        &[("DEPEND", "dev-libs/p1018b")],
    );
    write_ebuild(
        &root,
        "dev-libs/p1018b-1",
        "0",
        &[("DEPEND", "dev-libs/p1018a")],
    );
    let result = request(&root, &["dev-libs/p1018a", "dev-libs/p1018b"])
        .resolve()
        .unwrap_or_else(|e| panic!("resolve: {e}"));
    assert_eq!(
        merged(&result),
        vec!["dev-libs/p1018a-1", "dev-libs/p1018b-1"]
    );
    let result = request(&root, &["=dev-libs/p1018a-2", "dev-libs/p1018b"])
        .resolve()
        .unwrap_or_else(|e| panic!("resolve: {e}"));
    assert!(matches!(
        result.outcome,
        ResolveOutcome::Aborted {
            reason: AbortReason::UnserializableCycle { .. },
            ..
        }
    ));
    assert!(result.circular_dependency_skips.is_empty());
}

#[test]
fn p1018_parent_atom_selects_the_replaceable_member() {
    let root = scratch_root("1018-parent");
    write_ebuild(&root, "dev-libs/p1018a-1", "0", &[]);
    write_ebuild(
        &root,
        "dev-libs/p1018a-2",
        "0",
        &[("DEPEND", "dev-libs/p1018b")],
    );
    write_ebuild(&root, "dev-libs/p1018b-1", "0", &[]);
    write_ebuild(
        &root,
        "dev-libs/p1018b-2",
        "0",
        &[("DEPEND", "dev-libs/p1018a")],
    );
    write_ebuild(
        &root,
        "dev-libs/p1018c-1",
        "0",
        &[("DEPEND", ">=dev-libs/p1018a-2 dev-libs/p1018b")],
    );
    write_ebuild(
        &root,
        "dev-libs/p1018d-1",
        "0",
        &[("DEPEND", "dev-libs/p1018a >=dev-libs/p1018b-2")],
    );
    let result = request(&root, &["dev-libs/p1018c"])
        .resolve()
        .unwrap_or_else(|e| panic!("resolve: {e}"));
    assert_eq!(
        merged(&result),
        vec![
            "dev-libs/p1018b-1",
            "dev-libs/p1018a-2",
            "dev-libs/p1018c-1"
        ]
    );
    let result = request(&root, &["dev-libs/p1018d"])
        .resolve()
        .unwrap_or_else(|e| panic!("resolve: {e}"));
    assert_eq!(
        merged(&result),
        vec![
            "dev-libs/p1018a-1",
            "dev-libs/p1018b-2",
            "dev-libs/p1018d-1"
        ]
    );
}

#[test]
fn p1018_install_time_dependency_counts() {
    let root = scratch_root("1018-idepend");
    write_ebuild(&root, "dev-libs/p1018a-1", "0", &[]);
    write_ebuild(
        &root,
        "dev-libs/p1018a-2",
        "0",
        &[("DEPEND", "dev-libs/p1018b")],
    );
    write_ebuild(
        &root,
        "dev-libs/p1018b-1",
        "0",
        &[("IDEPEND", "dev-libs/p1018a")],
    );
    write_ebuild(
        &root,
        "dev-libs/p1018b-2",
        "0",
        &[("DEPEND", "dev-libs/p1018a")],
    );
    write_ebuild(
        &root,
        "dev-libs/p1018c-1",
        "0",
        &[("DEPEND", "dev-libs/p1018a dev-libs/p1018b")],
    );
    let result = request(&root, &["dev-libs/p1018c"])
        .resolve()
        .unwrap_or_else(|e| panic!("resolve: {e}"));
    assert_eq!(
        merged(&result),
        vec![
            "dev-libs/p1018a-1",
            "dev-libs/p1018b-2",
            "dev-libs/p1018c-1"
        ]
    );
}

#[test]
fn p1018_binary_older_version() {
    let root = scratch_root("1018-binary");
    write_ebuild(
        &root,
        "dev-libs/p1018a-1",
        "0",
        &[("DEPEND", "dev-libs/p1018b")],
    );
    write_ebuild(
        &root,
        "dev-libs/p1018a-2",
        "0",
        &[("RDEPEND", "dev-libs/p1018b")],
    );
    write_ebuild(
        &root,
        "dev-libs/p1018b-1",
        "0",
        &[("DEPEND", "dev-libs/p1018a")],
    );
    let mut config = test_config();
    config.scanned_binpkgs = Some(vec![
        binpkg("dev-libs/p1018a-1", "0", &[("DEPEND", "dev-libs/p1018b")]),
        binpkg("dev-libs/p1018a-2", "0", &[("RDEPEND", "dev-libs/p1018b")]),
    ]);
    let mut req = request(&root, &["dev-libs/p1018b"]);
    req.config.scanned_binpkgs = config.scanned_binpkgs.clone();
    req.usepkg = true;
    let result = req.resolve().unwrap_or_else(|e| panic!("resolve: {e}"));
    assert_eq!(
        merged(&result),
        vec!["[binary]dev-libs/p1018a-1", "dev-libs/p1018b-1"]
    );

    // Without --usepkg the older ebuild still has its build-time dependency.
    let req = request(&root, &["dev-libs/p1018b"]);
    let result = req.resolve().unwrap_or_else(|e| panic!("resolve: {e}"));
    assert!(matches!(
        result.outcome,
        ResolveOutcome::Aborted {
            reason: AbortReason::UnserializableCycle { .. },
            ..
        }
    ));
    assert!(result.circular_dependency_skips.is_empty());
}

fn p1014_root(tag: &str) -> TempDir {
    let root = scratch_root(tag);
    write_ebuild(&root, "dev-lang/p1014foo-1.0", "0/1.0", &[]);
    write_ebuild(&root, "dev-lang/p1014foo-2.0", "0/2.0", &[]);
    write_ebuild(
        &root,
        "dev-foo/p1014barlib-1.0",
        "0",
        &[("RDEPEND", ">=dev-lang/p1014foo-1.0:=")],
    );
    write_ebuild(
        &root,
        "dev-foo/p1014barlib-2.0",
        "0",
        &[("RDEPEND", ">=dev-lang/p1014foo-2.0:=")],
    );
    write_ebuild(
        &root,
        "dev-foo/p1014otherlib-1.0",
        "0",
        &[("RDEPEND", ">=dev-lang/p1014foo-1.0:=")],
    );
    install_pkg(&root, "dev-lang/p1014foo-1.0", "0/1.0", &[]);
    install_pkg(
        &root,
        "dev-foo/p1014barlib-1.0",
        "0",
        &[("RDEPEND", ">=dev-lang/p1014foo-1.0:0/1.0=")],
    );
    install_pkg(
        &root,
        "dev-foo/p1014otherlib-1.0",
        "0",
        &[("RDEPEND", ">=dev-lang/p1014foo-1.0:0/1.0=")],
    );
    root
}

fn p1014_request(root: &Path, entries: Vec<HashMap<String, String>>) -> ResolveRequest {
    let mut req = request(root, &["dev-foo/p1014barlib"]);
    req.config.scanned_binpkgs = Some(entries);
    req.config.complete_seed_atoms = vec![
        "dev-foo/p1014barlib".to_string(),
        "dev-foo/p1014otherlib".to_string(),
    ];
    req.usepkg = true;
    req.backtrack_max = 2;
    req
}

fn p1014_binpkgs(stale_builds: usize, with_new_build: bool) -> Vec<HashMap<String, String>> {
    let mut entries: Vec<HashMap<String, String>> = (1..=stale_builds)
        .map(|i| {
            let id = i.to_string();
            binpkg(
                "dev-foo/p1014otherlib-1.0",
                "0",
                &[
                    ("RDEPEND", ">=dev-lang/p1014foo-1.0:0/1.0="),
                    ("BUILD_ID", &id),
                    ("BUILD_TIME", &id),
                ],
            )
        })
        .collect();
    if with_new_build {
        entries.push(binpkg(
            "dev-foo/p1014otherlib-1.0",
            "0",
            &[
                ("RDEPEND", ">=dev-lang/p1014foo-1.0:0/2.0="),
                ("BUILD_ID", "6"),
                ("BUILD_TIME", "6"),
            ],
        ));
    }
    entries
}

#[test]
fn p1014_slot_operator_stale_binpkgs() {
    let root = p1014_root("1014-a");
    let result = p1014_request(&root, p1014_binpkgs(5, false))
        .resolve()
        .unwrap_or_else(|e| panic!("resolve: {e}"));
    assert_eq!(
        merged(&result),
        vec![
            "dev-lang/p1014foo-2.0",
            "dev-foo/p1014barlib-2.0",
            "dev-foo/p1014otherlib-1.0"
        ]
    );
    let other = result
        .entries
        .iter()
        .find(|e| e.package == "p1014otherlib")
        .expect("otherlib rebuilt");
    assert_eq!(other.source, CandidateSource::Ebuild);
}

#[test]
fn p1014_slot_operator_new_subslot_binary_stays() {
    let root = p1014_root("1014-b");
    let result = p1014_request(&root, p1014_binpkgs(5, true))
        .resolve()
        .unwrap_or_else(|e| panic!("resolve: {e}"));
    assert_eq!(
        merged(&result),
        vec![
            "dev-lang/p1014foo-2.0",
            "dev-foo/p1014barlib-2.0",
            "[binary]dev-foo/p1014otherlib-1.0-6"
        ]
    );
}

fn p1012_root(tag: &str) -> TempDir {
    let root = scratch_root(tag);
    write_ebuild(
        &root,
        "app-misc/p1012a-1",
        "0",
        &[("RDEPEND", "=dev-libs/p1012l-1")],
    );
    write_ebuild(&root, "app-misc/p1012c-1", "0", &[]);
    write_ebuild(
        &root,
        "app-misc/p1012c-2",
        "0",
        &[("RDEPEND", "=dev-libs/p1012l-2")],
    );
    write_ebuild(
        &root,
        "app-misc/p1012c-3",
        "0",
        &[("RDEPEND", ">=dev-libs/p1012l-2")],
    );
    write_ebuild(
        &root,
        "app-misc/p1012c-4",
        "0",
        &[("RDEPEND", ">=dev-libs/p1012l-2")],
    );
    write_ebuild(&root, "dev-libs/p1012l-1", "0", &[("IUSE", "+foo")]);
    write_ebuild(&root, "dev-libs/p1012l-2", "0", &[("IUSE", "+foo")]);
    install_pkg(
        &root,
        "app-misc/p1012a-1",
        "0",
        &[("RDEPEND", "=dev-libs/p1012l-1")],
    );
    install_pkg(&root, "app-misc/p1012c-1", "0", &[]);
    install_pkg(
        &root,
        "dev-libs/p1012l-1",
        "0",
        &[("IUSE", "foo"), ("USE", "")],
    );
    root
}

#[test]
fn p1012_p1013_backtrack_mask_similar() {
    // The C updates have to be skipped since A needs L-1. L-1 is rebuilt due
    // to --newuse, so the slot conflict involves the L-1 ebuild; when the
    // backtracker masks it, the installed L-1 is masked in the same step.
    // The installed A and its ebuild, and the C updates, also have an
    // unsatisfied dependency after one of the L versions is masked, so their
    // masks join the same step too.
    let root = p1012_root("1012");
    let mut req = world_request(&root, &["app-misc/p1012a", "app-misc/p1012c"]);
    req.newuse = true;
    req.backtrack_max = 4;
    let result = req.resolve().unwrap_or_else(|e| panic!("resolve: {e}"));
    assert!(
        matches!(result.outcome, ResolveOutcome::Complete),
        "{:?}",
        result.outcome
    );
    assert_eq!(merged(&result), vec!["dev-libs/p1012l-1"]);
    assert!(result.slot_conflicts.is_empty());
}

fn p1011_root(tag: &str) -> TempDir {
    let root = scratch_root(tag);
    write_ebuild(&root, "dev-libs/p1011ts-0.25.10", "0/0.25.10", &[]);
    write_ebuild(&root, "dev-libs/p1011ts-0.26.12", "0/0.26.12", &[]);
    write_ebuild(
        &root,
        "app-editors/p1011nvim-1",
        "0",
        &[("RDEPEND", "=dev-libs/p1011ts-0.25*:=")],
    );
    write_ebuild(
        &root,
        "dev-python/p1011pyts-0.25",
        "0",
        &[("RDEPEND", ">=dev-libs/p1011ts-0.25:=")],
    );
    write_ebuild(
        &root,
        "dev-python/p1011pyts-0.26",
        "0",
        &[
            ("DEPEND", ">=dev-libs/p1011ts-0.26.1:="),
            ("RDEPEND", ">=dev-libs/p1011ts-0.26:="),
        ],
    );
    write_ebuild(
        &root,
        "dev-util/p1011pc-1",
        "0",
        &[("RDEPEND", ">=dev-python/p1011pyts-0.25")],
    );
    write_ebuild(
        &root,
        "dev-util/p1011pc-2",
        "0",
        &[("RDEPEND", ">=dev-python/p1011pyts-0.26")],
    );
    install_pkg(&root, "dev-libs/p1011ts-0.25.10", "0/0.25.10", &[]);
    install_pkg(
        &root,
        "app-editors/p1011nvim-1",
        "0",
        &[("RDEPEND", "=dev-libs/p1011ts-0.25*:0/0.25.10=")],
    );
    install_pkg(
        &root,
        "dev-python/p1011pyts-0.25",
        "0",
        &[("RDEPEND", ">=dev-libs/p1011ts-0.25:0/0.25.10=")],
    );
    install_pkg(
        &root,
        "dev-util/p1011pc-1",
        "0",
        &[("RDEPEND", ">=dev-python/p1011pyts-0.25")],
    );
    root
}

#[test]
fn p1011_slot_conflict_stale_binpkgs() {
    // The pkgcheck update must be skipped and the old tree-sitter binary
    // packages masked together with tree-sitter-0.25.10 in a single
    // backtracking step.
    let root = p1011_root("1011");
    let mut req = world_request(&root, &["app-editors/p1011nvim", "dev-util/p1011pc"]);
    req.usepkg = true;
    req.backtrack_max = 6;
    // The same request with an empty `$PKGDIR` is the reference: the stale
    // binary packages must not cost a single extra restart.
    req.config.scanned_binpkgs = Some(Vec::new());
    let reference = req.resolve().unwrap_or_else(|e| panic!("resolve: {e}"));
    req.config.scanned_binpkgs = Some(
        (1..5)
            .map(|i| {
                binpkg(
                    &format!("dev-libs/p1011ts-0.25.{i}"),
                    &format!("0/0.25.{i}"),
                    &[],
                )
            })
            .collect(),
    );
    let result = req.resolve().unwrap_or_else(|e| panic!("resolve: {e}"));
    assert!(
        matches!(result.outcome, ResolveOutcome::Complete),
        "{:?}",
        result.outcome
    );
    assert_eq!(result.backtrack_restarts, reference.backtrack_restarts);
    assert!(result.backtrack_restarts <= 6);
    assert_eq!(merged(&result), Vec::<String>::new());
    assert!(result.slot_conflicts.is_empty());
}

#[test]
fn installed_deps_changed_sees_idepend_changes() {
    let root = scratch_root("1085");
    write_ebuild(
        &root,
        "dev-libs/p1085a-1",
        "0",
        &[("IDEPEND", "dev-libs/new")],
    );
    write_ebuild(
        &root,
        "dev-libs/p1085b-1",
        "0",
        &[("IDEPEND", "dev-libs/same")],
    );
    install_pkg(
        &root,
        "dev-libs/p1085a-1",
        "0",
        &[("IDEPEND", "dev-libs/old")],
    );
    install_pkg(
        &root,
        "dev-libs/p1085b-1",
        "0",
        &[("IDEPEND", "dev-libs/same")],
    );
    let repos = find_repos(&root).expect("scratch repos.conf resolves");
    let gate = crate::test_gate(&repos);
    assert!(installed_deps_changed(
        &root,
        ("dev-libs", "p1085a", "1"),
        gate
    ));
    assert!(!installed_deps_changed(
        &root,
        ("dev-libs", "p1085b", "1"),
        gate
    ));
}
