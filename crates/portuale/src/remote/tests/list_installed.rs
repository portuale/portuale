use super::*;

/// Arguments of [`write_vdb_entry`].
struct VdbEntryArgs<'a> {
    vdb: &'a std::path::Path,
    category: &'a str,
    pf: &'a str,
    slot: Option<&'a str>,
    repository: Option<&'a str>,
    build_time: Option<&'a str>,
}

/// One installed package in a scratch VDB: the files the listing reads
/// (`CATEGORY`/`PF` name the entry, `SLOT`/`repository`/`BUILD_TIME` are
/// the listed fields). Missing files are simply not written.
fn write_vdb_entry(args: VdbEntryArgs<'_>) {
    let VdbEntryArgs {
        vdb,
        category,
        pf,
        slot,
        repository,
        build_time,
    } = args;
    let dir = vdb.join(category).join(pf);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("CATEGORY"), format!("{category}\n")).unwrap();
    std::fs::write(dir.join("PF"), format!("{pf}\n")).unwrap();
    std::fs::write(dir.join("CONTENTS"), "dir /usr\n").unwrap();
    if let Some(slot) = slot {
        std::fs::write(dir.join("SLOT"), format!("{slot}\n")).unwrap();
    }
    if let Some(repository) = repository {
        std::fs::write(dir.join("repository"), format!("{repository}\n")).unwrap();
    }
    if let Some(build_time) = build_time {
        std::fs::write(dir.join("BUILD_TIME"), build_time).unwrap();
    }
}

/// A scratch client: its root (holding `var/db/pkg`), a workdir, and the
/// temp dir that owns both. Removed on drop by `TempDir`.
struct ListTree {
    tmp: TempDir,
    root: std::path::PathBuf,
    work: std::path::PathBuf,
}

impl ListTree {
    fn fresh(tag: &str) -> Self {
        let tmp = TempDir::new(&format!("portuale-remote-list-{tag}"));
        let root = tmp.join("root");
        let work = tmp.join("work");
        std::fs::create_dir_all(root.join("var/db/pkg")).unwrap();
        std::fs::create_dir_all(&work).unwrap();
        Self { tmp, root, work }
    }

    fn vdb(&self) -> std::path::PathBuf {
        self.root.join("var/db/pkg")
    }
}

/// Spawn `portuale mrg --remote-list-installed` over the local transport
/// against `tree`, with `extra` argv appended.
fn list_run(tree: &ListTree, extra: &[&str]) -> std::process::Output {
    let bin = s8_portuale_bin();
    assert!(bin.is_file(), "run cargo build --release -p portuale first");
    let mut args = vec![
        "mrg",
        "--remote-hostname",
        "localtest",
        "--remote-transport",
        "local",
        "--remote-root",
        tree.root.to_str().unwrap(),
        "--remote-workdir",
        tree.work.to_str().unwrap(),
        "--remote-list-installed",
    ];
    args.extend(extra.iter().copied());
    std::process::Command::new(&bin)
        .args(&args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .output()
        .expect("portuale mrg spawns")
}

/// Three installed packages print as a JSON array sorted by
/// `category/package-version`, one object per package.
/// Portage has no remote mode; field semantics from `dbapi/vartree.py`
/// (`SLOT`, `repository`, `BUILD_TIME`) and the slot split from
/// `versions.py`.
#[test]
fn remote_list_installed_prints_sorted_json_array() {
    let tree = ListTree::fresh("sorted");
    let vdb = tree.vdb();
    write_vdb_entry(VdbEntryArgs {
        vdb: &vdb,
        category: "sys-apps",
        pf: "beta-2.0",
        slot: Some("0"),
        repository: Some("gentoo"),
        build_time: Some("1700000001"),
    });
    write_vdb_entry(VdbEntryArgs {
        vdb: &vdb,
        category: "dev-libs",
        pf: "alpha-1.2",
        slot: Some("0/1"),
        repository: Some("gentoo"),
        build_time: Some("1700000000"),
    });
    write_vdb_entry(VdbEntryArgs {
        vdb: &vdb,
        category: "app-misc",
        pf: "gamma-0.9",
        slot: Some("0/2"),
        repository: Some("gentoo"),
        build_time: Some("1700000002"),
    });
    let output = list_run(&tree, &[]);
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert_eq!(
        output.status.code(),
        Some(0),
        "the listing exits 0:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    let value: serde_json::Value =
        serde_json::from_str(stdout.trim()).expect("stdout is a JSON array");
    assert_eq!(
        value,
        serde_json::json!([
            {"cpv": "app-misc/gamma-0.9", "slot": "0/2", "repository": "gentoo", "build_time": 1700000002},
            {"cpv": "dev-libs/alpha-1.2", "slot": "0/1", "repository": "gentoo", "build_time": 1700000000},
            {"cpv": "sys-apps/beta-2.0", "slot": "0", "repository": "gentoo", "build_time": 1700000001},
        ]),
        "sorted array, one object per package:\n{stdout}"
    );
}

/// A package without a `repository` file lists `"repository":null`.
/// Portage has no remote mode; the served-field set is `dbapi/vartree.py`.
#[test]
fn remote_list_installed_missing_repository_is_null() {
    let tree = ListTree::fresh("no-repo");
    write_vdb_entry(VdbEntryArgs {
        vdb: &tree.vdb(),
        category: "dev-libs",
        pf: "alpha-1.2",
        slot: Some("0"),
        repository: None,
        build_time: Some("1700000000"),
    });
    let output = list_run(&tree, &[]);
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert_eq!(
        output.status.code(),
        Some(0),
        "the listing exits 0:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    let value: serde_json::Value =
        serde_json::from_str(stdout.trim()).expect("stdout is a JSON array");
    assert_eq!(
        value,
        serde_json::json!([
            {"cpv": "dev-libs/alpha-1.2", "slot": "0", "repository": null, "build_time": 1700000000},
        ]),
        "missing repository is null:\n{stdout}"
    );
}

/// An empty client VDB lists `[]`.
/// Portage has no remote mode; the served-field set is `dbapi/vartree.py`.
#[test]
fn remote_list_installed_empty_client_prints_empty_array() {
    let tree = ListTree::fresh("empty");
    let output = list_run(&tree, &[]);
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert_eq!(
        output.status.code(),
        Some(0),
        "the listing exits 0:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert_eq!(stdout.trim(), "[]", "an empty client lists []:\n{stdout}");
}

/// A package without a `SLOT` file lists `"0"`.
/// Portage has no remote mode; the invalid-slot default is
/// `portage-vdb`'s `aux_get`, slot split from `versions.py`.
#[test]
fn remote_list_installed_missing_slot_defaults_to_zero() {
    let tree = ListTree::fresh("no-slot");
    write_vdb_entry(VdbEntryArgs {
        vdb: &tree.vdb(),
        category: "dev-libs",
        pf: "alpha-1.2",
        slot: None,
        repository: Some("gentoo"),
        build_time: Some("1700000000"),
    });
    let output = list_run(&tree, &[]);
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert_eq!(
        output.status.code(),
        Some(0),
        "the listing exits 0:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    let value: serde_json::Value =
        serde_json::from_str(stdout.trim()).expect("stdout is a JSON array");
    assert_eq!(
        value,
        serde_json::json!([
            {"cpv": "dev-libs/alpha-1.2", "slot": "0", "repository": "gentoo", "build_time": 1700000000},
        ]),
        "missing SLOT is \"0\":\n{stdout}"
    );
}

/// A missing or unparseable `BUILD_TIME` lists `"build_time":null`.
/// Portage has no remote mode; written by `doebuild.py`, read from
/// `dbapi/vartree.py`.
#[test]
fn remote_list_installed_bad_build_time_is_null() {
    let tree = ListTree::fresh("bad-time");
    let vdb = tree.vdb();
    write_vdb_entry(VdbEntryArgs {
        vdb: &vdb,
        category: "dev-libs",
        pf: "alpha-1.2",
        slot: Some("0"),
        repository: Some("gentoo"),
        build_time: None,
    });
    write_vdb_entry(VdbEntryArgs {
        vdb: &vdb,
        category: "dev-libs",
        pf: "beta-1.0",
        slot: Some("0"),
        repository: Some("gentoo"),
        build_time: Some("not-a-number"),
    });
    let output = list_run(&tree, &[]);
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert_eq!(
        output.status.code(),
        Some(0),
        "the listing exits 0:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    let value: serde_json::Value =
        serde_json::from_str(stdout.trim()).expect("stdout is a JSON array");
    assert_eq!(
        value,
        serde_json::json!([
            {"cpv": "dev-libs/alpha-1.2", "slot": "0", "repository": "gentoo", "build_time": null},
            {"cpv": "dev-libs/beta-1.0", "slot": "0", "repository": "gentoo", "build_time": null},
        ]),
        "missing/unparseable BUILD_TIME is null:\n{stdout}"
    );
}

/// The listing takes no atoms: exit 2 naming the combination.
/// Portage has no remote mode; the refusal shape mirrors
/// `remote/plan.rs` (`--remote-binpkg` with atoms).
#[test]
fn remote_list_installed_with_an_atom_is_refused() {
    let tree = ListTree::fresh("atom");
    write_vdb_entry(VdbEntryArgs {
        vdb: &tree.vdb(),
        category: "dev-libs",
        pf: "alpha-1.2",
        slot: Some("0"),
        repository: Some("gentoo"),
        build_time: Some("1700000000"),
    });
    let output = list_run(&tree, &["sys-apps/portage"]);
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert_eq!(
        output.status.code(),
        Some(2),
        "a usage error exits 2:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(
        stderr.contains("--remote-list-installed cannot be combined with target atoms"),
        "the message names the combination:\n{stderr}"
    );
}

/// The listing takes no `--remote-binpkg`: exit 2 naming the combination.
/// Portage has no remote mode; the refusal shape mirrors
/// `remote/plan.rs` (`--remote-binpkg` with atoms).
#[test]
fn remote_list_installed_with_remote_binpkg_is_refused() {
    let tree = ListTree::fresh("binpkg");
    let output = list_run(&tree, &["--remote-binpkg", "/tmp/bin.pkg.tbz2"]);
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert_eq!(
        output.status.code(),
        Some(2),
        "a usage error exits 2:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(
        stderr.contains("--remote-list-installed cannot be combined with --remote-binpkg"),
        "the message names the combination:\n{stderr}"
    );
}

/// The listing takes no action: exit 2 naming the combination.
/// Portage has no remote mode; the refusal shape mirrors
/// `remote/plan.rs` (actions with `--remote-hostname`).
#[test]
fn remote_list_installed_with_an_action_is_refused() {
    let tree = ListTree::fresh("action");
    let output = list_run(&tree, &["--status"]);
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert_eq!(
        output.status.code(),
        Some(2),
        "a usage error exits 2:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(
        stderr.contains("--remote-list-installed cannot be combined with --status"),
        "the message names the combination:\n{stderr}"
    );
}

/// `--remote-vdb=server:<path>` reads that tree directly.
/// Portage has no remote mode; the placement reuses `load_vdb_shadow`'s
/// `Server` arm (`remote/binpkg_flow.rs`).
#[test]
fn remote_list_installed_reads_a_server_side_vdb_tree() {
    let tree = ListTree::fresh("server-vdb");
    let server = tree.tmp.join("server-pkg");
    write_vdb_entry(VdbEntryArgs {
        vdb: &server,
        category: "dev-libs",
        pf: "alpha-1.2",
        slot: Some("0/1"),
        repository: Some("gentoo"),
        build_time: Some("1700000000"),
    });
    let output = list_run(
        &tree,
        &["--remote-vdb", &format!("server:{}", server.display())],
    );
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert_eq!(
        output.status.code(),
        Some(0),
        "the listing exits 0:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    let value: serde_json::Value =
        serde_json::from_str(stdout.trim()).expect("stdout is a JSON array");
    assert_eq!(
        value,
        serde_json::json!([
            {"cpv": "dev-libs/alpha-1.2", "slot": "0/1", "repository": "gentoo", "build_time": 1700000000},
        ]),
        "the server tree is read:\n{stdout}"
    );
}

/// The listing installs nothing: the client binary directory stays absent.
/// Portage has no remote mode; the entry's read-only contract.
#[test]
fn remote_list_installed_installs_no_client_binary() {
    let tree = ListTree::fresh("no-install");
    write_vdb_entry(VdbEntryArgs {
        vdb: &tree.vdb(),
        category: "dev-libs",
        pf: "alpha-1.2",
        slot: Some("0"),
        repository: Some("gentoo"),
        build_time: Some("1700000000"),
    });
    let bindir = tree.tmp.join("bin");
    assert!(!bindir.exists());
    let output = list_run(&tree, &["--remote-portuale-dir", bindir.to_str().unwrap()]);
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert_eq!(
        output.status.code(),
        Some(0),
        "the listing exits 0:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(
        stdout.contains("dev-libs/alpha-1.2"),
        "the listing still prints the package:\n{stdout}"
    );
    assert!(
        !bindir.exists(),
        "the listing installs no client binary at {}",
        bindir.display()
    );
}

/// The client tree crosses the connection once; the server tree needs no
/// spawn. The lock serialises against the other in-process `pull_dir`
/// callers (every one holds it: config placements and merge stages).
/// Portage has no remote mode; the entry's one-round-trip demand, the
/// pull is `remote/ssh.rs` (`pull_dir`).
#[test]
fn list_installed_pulls_the_client_tree_once_and_reads_the_server_tree_directly() {
    let _env_guard = PLACED_CONFIG_ENV_LOCK.lock().unwrap();
    let tree = ListTree::fresh("one-connection");
    write_vdb_entry(VdbEntryArgs {
        vdb: &tree.vdb(),
        category: "dev-libs",
        pf: "alpha-1.2",
        slot: Some("0"),
        repository: Some("gentoo"),
        build_time: Some("1700000000"),
    });
    let mut ctx = local_ctx(tree.root.to_str().unwrap(), tree.work.to_str().unwrap());
    reset_pull_dir_calls();
    let _list = load_installed_list(&ctx, None).expect("the client tree loads");
    assert_eq!(
        pull_dir_calls(),
        1,
        "the client placement pulls exactly once"
    );
    ctx.vdb = ConfigPlacement::Server(tree.vdb().to_str().unwrap().to_string());
    reset_pull_dir_calls();
    let _list = load_installed_list(&ctx, None).expect("the server tree loads");
    assert_eq!(
        pull_dir_calls(),
        0,
        "the server placement reads directly, with no spawn"
    );
}

/// A failed client-tree read exits 1 with the cause on stderr.
/// Portage has no remote mode; the exit-1 arm is `remote/plan.rs`
/// (`run_list_installed`).
#[test]
fn remote_list_installed_unreadable_client_tree_exits_one() {
    let tree = ListTree::fresh("unreadable");
    let output = list_run(&tree, &["--remote-vdb", "client:/nonexistent"]);
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert_eq!(
        output.status.code(),
        Some(1),
        "a failed read exits 1:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(
        stderr.contains("/nonexistent"),
        "the message names the cause:\n{stderr}"
    );
}
