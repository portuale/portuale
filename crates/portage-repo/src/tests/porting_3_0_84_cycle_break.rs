//! Portage 3.0.84 resolver `--cycle-break` prompts (1061-1065). Grounded in
//! the upstream resolver tests and the charter's dependency/order properties.

use super::*;
use md5::Digest as _;
use std::fmt::Write as _;

fn scratch_root(tag: &str) -> TempDir {
    let root = TempDir::new(&format!("portage-repo-3084cb-{tag}"));
    let repo = root.join("repo");
    fs::create_dir_all(repo.join("profiles")).unwrap();
    fs::write(
        repo.join("profiles/categories"),
        "app-misc\ndev-libs\napp-editors\ndev-python\ndev-util\ndev-foo\ndev-lang\ndev-dotnet\nmedia-libs\nsys-apps\nsys-fs\nsys-libs\nsys-auth\nnet-misc\nnet-libs\napp-crypt\napp-crypt\nvirtual\n",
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
    let mut entry = "DEFINED_PHASES=-\nDESCRIPTION=\"cycle break 3.0.84\"\n".to_string();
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

fn request_with_use(root: &Path, atoms: &[&str], use_tokens: &[&str]) -> ResolveRequest {
    let mut config = test_config();
    config.use_tokens = use_tokens.iter().map(|s| (*s).to_string()).collect();
    config.use_flags = use_tokens
        .iter()
        .flat_map(|s| s.split_whitespace())
        .map(str::to_string)
        .collect();
    let mut req = ResolveRequest::new(
        root,
        root,
        &atoms.iter().map(|a| (*a).to_string()).collect::<Vec<_>>(),
        &config,
        &root.join("distfiles"),
    );
    req.selective = false;
    req.cycle_break = true;
    req.backtrack_max = 20;
    req
}

fn merged(result: &GraphResult) -> Vec<String> {
    result
        .entries
        .iter()
        .filter_map(|e| {
            let ver = merge_bound_version(&e.outcome)?;
            let prefix = if e.cycle_use_changes.is_some() {
                "[cycle-break]"
            } else {
                ""
            };
            Some(format!("{prefix}{}/{}-{ver}", e.category, e.package))
        })
        .collect()
}

fn cycle_world(root: &Path, use_tokens: &[&str]) {
    write_ebuild(
        root,
        "media-libs/freetype-1",
        "0",
        &[
            ("IUSE", "+harfbuzz"),
            ("DEPEND", "harfbuzz? ( media-libs/harfbuzz )"),
        ],
    );
    write_ebuild(
        root,
        "media-libs/harfbuzz-1",
        "0",
        &[("DEPEND", "media-libs/freetype")],
    );
    let _ = use_tokens;
}

#[test]
fn p1062_freetype_harfbuzz_cycle_break() {
    let root = scratch_root("freetype");
    cycle_world(&root, &["harfbuzz"]);
    let result = request_with_use(&root, &["media-libs/harfbuzz"], &["harfbuzz"])
        .resolve()
        .unwrap_or_else(|e| panic!("resolve: {e}"));
    assert_eq!(
        merged(&result),
        vec![
            "[cycle-break]media-libs/freetype-1",
            "media-libs/harfbuzz-1",
            "media-libs/freetype-1"
        ],
        "outcome {:?} circ {:?}",
        result.outcome,
        result.circular_deps
    );
    assert!(result.circular_deps.is_empty());
    let transient = result
        .entries
        .iter()
        .find(|e| e.cycle_use_changes.is_some())
        .expect("transient row");
    assert_eq!(
        transient.cycle_use_changes.as_deref(),
        Some(&[("harfbuzz".to_string(), false)][..])
    );
}

#[test]
fn p1062_default_use_builds_twice() {
    let root = scratch_root("defaultuse");
    cycle_world(&root, &[]);
    let mut req = request_with_use(&root, &["media-libs/harfbuzz"], &[]);
    req.cycle_break = true;
    let result = req.resolve().unwrap_or_else(|e| panic!("resolve: {e}"));
    assert_eq!(
        merged(&result),
        vec![
            "[cycle-break]media-libs/freetype-1",
            "media-libs/harfbuzz-1",
            "media-libs/freetype-1"
        ],
        "outcome {:?} circ {:?}",
        result.outcome,
        result.circular_deps
    );
}

#[test]
fn p1062_no_unnecessary_cycle_break() {
    let root = scratch_root("nocycle");
    write_ebuild(&root, "dev-libs/A-1", "0", &[("DEPEND", "dev-libs/B")]);
    write_ebuild(&root, "dev-libs/B-1", "0", &[]);
    let result = request_with_use(&root, &["dev-libs/A"], &[])
        .resolve()
        .unwrap_or_else(|e| panic!("resolve: {e}"));
    assert_eq!(merged(&result), vec!["dev-libs/B-1", "dev-libs/A-1"]);
    assert!(result.entries.iter().all(|e| e.cycle_use_changes.is_none()));
}

#[test]
fn p1062_self_build_dependency() {
    let root = scratch_root("selfbuild");
    write_ebuild(
        &root,
        "dev-lang/rust-2",
        "0",
        &[
            ("BDEPEND", "system-bootstrap? ( dev-lang/rust )"),
            ("IUSE", "+system-bootstrap"),
        ],
    );
    let result = request_with_use(&root, &["dev-lang/rust"], &["system-bootstrap"])
        .resolve()
        .unwrap_or_else(|e| panic!("resolve: {e}"));
    assert_eq!(
        merged(&result),
        vec!["[cycle-break]dev-lang/rust-2", "dev-lang/rust-2"],
        "outcome {:?} circ {:?}",
        result.outcome,
        result.circular_deps
    );
}

#[test]
fn p1062_mono_enabled_flag() {
    let root = scratch_root("mono");
    write_ebuild(
        &root,
        "dev-lang/mono-1",
        "0",
        &[
            ("DEPEND", "!minimal? ( dev-dotnet/libgdiplus )"),
            ("IUSE", "minimal"),
        ],
    );
    write_ebuild(
        &root,
        "dev-dotnet/libgdiplus-1",
        "0",
        &[("BDEPEND", "dev-lang/mono")],
    );
    let result = request_with_use(&root, &["dev-lang/mono"], &[])
        .resolve()
        .unwrap_or_else(|e| panic!("resolve: {e}"));
    assert_eq!(
        merged(&result),
        vec![
            "[cycle-break]dev-lang/mono-1",
            "dev-dotnet/libgdiplus-1",
            "dev-lang/mono-1"
        ],
        "outcome {:?} circ {:?} use {:?}",
        result.outcome,
        result.circular_deps,
        result.autounmask_use_changes
    );
}

fn cycle_ebuilds(root: &Path) {
    write_ebuild(
        root,
        "media-libs/freetype-1",
        "0",
        &[
            ("IUSE", "+harfbuzz"),
            ("DEPEND", "harfbuzz? ( media-libs/harfbuzz )"),
        ],
    );
    write_ebuild(
        root,
        "media-libs/harfbuzz-1",
        "0",
        &[("DEPEND", "media-libs/freetype")],
    );
}

#[test]
fn p1062_reverse_dependencies() {
    for atom in ["app-misc/foo", "app-misc/bar"] {
        let root = scratch_root("revdeps");
        cycle_ebuilds(&root);
        write_ebuild(
            &root,
            "app-misc/foo-1",
            "0",
            &[("DEPEND", "media-libs/freetype[harfbuzz]")],
        );
        write_ebuild(
            &root,
            "app-misc/bar-1",
            "0",
            &[("RDEPEND", "media-libs/freetype")],
        );
        let result = request_with_use(&root, &[atom], &["harfbuzz"])
            .resolve()
            .unwrap_or_else(|e| panic!("resolve: {e}"));
        assert_eq!(
            merged(&result),
            vec![
                "[cycle-break]media-libs/freetype-1".to_string(),
                "media-libs/harfbuzz-1".to_string(),
                "media-libs/freetype-1".to_string(),
                format!("{atom}-1"),
            ],
            "{atom}: outcome {:?} circ {:?}",
            result.outcome,
            result.circular_deps
        );
    }
}

#[test]
fn p1062_parent_use_dep_blocks_cycle_break() {
    let root = scratch_root("parentusedep");
    write_ebuild(
        &root,
        "media-libs/freetype-1",
        "0",
        &[
            ("IUSE", "+harfbuzz"),
            ("DEPEND", "harfbuzz? ( media-libs/harfbuzz )"),
        ],
    );
    write_ebuild(
        &root,
        "media-libs/harfbuzz-1",
        "0",
        &[("DEPEND", "media-libs/freetype[harfbuzz]")],
    );
    let result = request_with_use(&root, &["media-libs/harfbuzz"], &["harfbuzz"])
        .resolve()
        .unwrap_or_else(|e| panic!("resolve: {e}"));
    assert!(!matches!(result.outcome, ResolveOutcome::Complete));
    assert!(result.entries.iter().all(|e| e.cycle_use_changes.is_none()));
}

#[test]
fn p1062_cycle_through_other_child_is_not_broken() {
    let root = scratch_root("otherchild");
    write_ebuild(
        &root,
        "media-libs/freetype-1",
        "0",
        &[
            ("IUSE", "+harfbuzz"),
            ("DEPEND", "harfbuzz? ( media-libs/harfbuzz ) dev-libs/X"),
        ],
    );
    write_ebuild(
        &root,
        "media-libs/harfbuzz-1",
        "0",
        &[("DEPEND", "media-libs/freetype")],
    );
    write_ebuild(
        &root,
        "dev-libs/X-1",
        "0",
        &[("DEPEND", "media-libs/harfbuzz")],
    );
    let result = request_with_use(&root, &["media-libs/harfbuzz"], &["harfbuzz"])
        .resolve()
        .unwrap_or_else(|e| panic!("resolve: {e}"));
    assert!(!matches!(result.outcome, ResolveOutcome::Complete));
    assert!(result.entries.iter().all(|e| e.cycle_use_changes.is_none()));
}

#[test]
fn p1062_cycle_through_final_build() {
    let root = scratch_root("finalbuild");
    write_ebuild(
        &root,
        "sys-apps/p1062systemd-261",
        "0/2",
        &[
            ("IUSE", "+cryptsetup"),
            ("DEPEND", "cryptsetup? ( sys-fs/p1062cryptsetup:= )"),
            ("RDEPEND", "cryptsetup? ( sys-fs/p1062cryptsetup:= )"),
            ("PDEPEND", "sys-apps/p1062dbus"),
        ],
    );
    write_ebuild(
        &root,
        "sys-fs/p1062cryptsetup-2",
        "0/12",
        &[
            ("DEPEND", "virtual/p1062libudev:="),
            ("RDEPEND", "virtual/p1062libudev:="),
        ],
    );
    write_ebuild(
        &root,
        "virtual/p1062libudev-257",
        "0/1",
        &[("RDEPEND", "sys-apps/p1062systemd:0/2")],
    );
    write_ebuild(
        &root,
        "sys-apps/p1062dbus-1",
        "0",
        &[
            ("DEPEND", "sys-apps/p1062systemd:0="),
            ("RDEPEND", "sys-apps/p1062systemd:0="),
        ],
    );
    let result = request_with_use(&root, &["sys-apps/p1062systemd"], &["cryptsetup"])
        .resolve()
        .unwrap_or_else(|e| panic!("resolve: {e}"));
    assert_eq!(
        merged(&result),
        vec![
            "[cycle-break]sys-apps/p1062systemd-261",
            "virtual/p1062libudev-257",
            "sys-fs/p1062cryptsetup-2",
            "sys-apps/p1062systemd-261",
            "sys-apps/p1062dbus-1",
        ],
        "outcome {:?} circ {:?}",
        result.outcome,
        result.circular_deps
    );
}

#[test]
fn p1062_post_dependency_leads_to_cycle() {
    let root = scratch_root("postdep");
    write_ebuild(
        &root,
        "sys-libs/pam-1",
        "0",
        &[
            ("IUSE", "+systemd"),
            ("DEPEND", "systemd? ( sys-apps/systemd:= )"),
            ("RDEPEND", "systemd? ( sys-apps/systemd:= )"),
            ("PDEPEND", "sys-auth/pambase"),
        ],
    );
    write_ebuild(
        &root,
        "sys-apps/systemd-1",
        "0",
        &[("DEPEND", "sys-libs/pam:="), ("RDEPEND", "sys-libs/pam:=")],
    );
    write_ebuild(
        &root,
        "sys-auth/pambase-1",
        "0",
        &[("RDEPEND", "sys-auth/sssd")],
    );
    write_ebuild(
        &root,
        "sys-auth/sssd-1",
        "0",
        &[
            ("DEPEND", "sys-apps/systemd:="),
            ("RDEPEND", "sys-apps/systemd:="),
        ],
    );
    let result = request_with_use(&root, &["sys-libs/pam"], &["systemd"])
        .resolve()
        .unwrap_or_else(|e| panic!("resolve: {e}"));
    assert_eq!(
        merged(&result),
        vec![
            "[cycle-break]sys-libs/pam-1",
            "sys-apps/systemd-1",
            "sys-auth/sssd-1",
            "sys-auth/pambase-1",
            "sys-libs/pam-1",
        ],
        "outcome {:?} circ {:?}",
        result.outcome,
        result.circular_deps
    );
}

#[test]
fn p1062_longer_cycle_first() {
    let root = scratch_root("longer");
    write_ebuild(
        &root,
        "sys-apps/util-linux-1",
        "0",
        &[
            ("IUSE", "+cryptsetup +pam"),
            (
                "DEPEND",
                "cryptsetup? ( sys-fs/cryptsetup ) pam? ( sys-libs/pam )",
            ),
        ],
    );
    write_ebuild(
        &root,
        "sys-fs/cryptsetup-1",
        "0",
        &[("DEPEND", "sys-apps/util-linux")],
    );
    write_ebuild(
        &root,
        "sys-libs/pam-1",
        "0",
        &[
            ("IUSE", "+systemd"),
            ("DEPEND", "systemd? ( sys-apps/systemd )"),
        ],
    );
    write_ebuild(
        &root,
        "sys-apps/systemd-1",
        "0",
        &[("DEPEND", "sys-fs/cryptsetup")],
    );
    let result = request_with_use(
        &root,
        &["sys-apps/util-linux"],
        &["cryptsetup", "pam", "systemd"],
    )
    .resolve()
    .unwrap_or_else(|e| panic!("resolve: {e}"));
    assert_eq!(
        merged(&result),
        vec![
            "[cycle-break]sys-libs/pam-1",
            "[cycle-break]sys-apps/util-linux-1",
            "sys-fs/cryptsetup-1",
            "sys-apps/systemd-1",
            "sys-apps/util-linux-1",
            "sys-libs/pam-1",
        ],
        "outcome {:?} circ {:?}",
        result.outcome,
        result.circular_deps
    );
}

#[test]
fn p1062_build_time_cycle_behind_runtime_cycle() {
    let root = scratch_root("runtimecycle");
    write_ebuild(
        &root,
        "app-misc/a-1",
        "0",
        &[("IUSE", "+x"), ("DEPEND", "x? ( app-misc/b )")],
    );
    write_ebuild(&root, "app-misc/b-1", "0", &[("DEPEND", "app-misc/c")]);
    write_ebuild(&root, "app-misc/c-1", "0", &[("DEPEND", "app-misc/a")]);
    write_ebuild(
        &root,
        "app-misc/d-1",
        "0",
        &[("DEPEND", "app-misc/a"), ("RDEPEND", "app-misc/e")],
    );
    write_ebuild(&root, "app-misc/e-1", "0", &[("RDEPEND", "app-misc/d")]);
    let result = request_with_use(&root, &["app-misc/d"], &["x"])
        .resolve()
        .unwrap_or_else(|e| panic!("resolve: {e}"));
    assert_eq!(
        merged(&result),
        vec![
            "[cycle-break]app-misc/a-1",
            "app-misc/c-1",
            "app-misc/b-1",
            "app-misc/a-1",
            "app-misc/d-1",
            "app-misc/e-1",
        ],
        "outcome {:?} circ {:?}",
        result.outcome,
        result.circular_deps
    );
}

#[test]
fn p1062_more_flags_for_transient_build() {
    let root = scratch_root("moreflags");
    write_ebuild(
        &root,
        "sys-apps/systemd-1",
        "0",
        &[
            ("IUSE", "+cryptsetup +tpm"),
            (
                "DEPEND",
                "cryptsetup? ( sys-fs/cryptsetup ) tpm? ( app-crypt/tpm2-tss )",
            ),
        ],
    );
    write_ebuild(
        &root,
        "sys-fs/cryptsetup-1",
        "0",
        &[("RDEPEND", "virtual/tmpfiles")],
    );
    write_ebuild(
        &root,
        "app-crypt/tpm2-tss-1",
        "0",
        &[("RDEPEND", "virtual/tmpfiles")],
    );
    write_ebuild(
        &root,
        "virtual/tmpfiles-0",
        "0",
        &[("RDEPEND", "sys-apps/systemd")],
    );
    let result = request_with_use(&root, &["sys-apps/systemd"], &["cryptsetup", "tpm"])
        .resolve()
        .unwrap_or_else(|e| panic!("resolve: {e}"));
    assert_eq!(
        merged(&result),
        vec![
            "[cycle-break]sys-apps/systemd-1",
            "virtual/tmpfiles-0",
            "sys-fs/cryptsetup-1",
            "app-crypt/tpm2-tss-1",
            "sys-apps/systemd-1",
        ],
        "outcome {:?} circ {:?}",
        result.outcome,
        result.circular_deps
    );
}

#[test]
fn p1062_transient_build_used_by_another() {
    let root = scratch_root("usedbyanother");
    write_ebuild(
        &root,
        "sys-apps/systemd-1",
        "0",
        &[
            ("IUSE", "+cryptsetup"),
            ("DEPEND", "cryptsetup? ( sys-fs/cryptsetup ) net-misc/curl"),
        ],
    );
    write_ebuild(
        &root,
        "sys-fs/cryptsetup-1",
        "0",
        &[("DEPEND", "sys-apps/systemd")],
    );
    write_ebuild(
        &root,
        "net-misc/curl-1",
        "0",
        &[
            ("IUSE", "+http2"),
            ("DEPEND", "http2? ( net-libs/nghttp2 )"),
        ],
    );
    write_ebuild(
        &root,
        "net-libs/nghttp2-1",
        "0",
        &[("DEPEND", "sys-apps/systemd")],
    );
    let result = request_with_use(&root, &["sys-apps/systemd"], &["cryptsetup", "http2"])
        .resolve()
        .unwrap_or_else(|e| panic!("resolve: {e}"));
    assert_eq!(
        merged(&result),
        vec![
            "[cycle-break]net-misc/curl-1",
            "[cycle-break]sys-apps/systemd-1",
            "sys-fs/cryptsetup-1",
            "net-libs/nghttp2-1",
            "net-misc/curl-1",
            "sys-apps/systemd-1",
        ],
        "outcome {:?} circ {:?}",
        result.outcome,
        result.circular_deps
    );
}

#[test]
fn p1062_transient_build_still_in_cycle() {
    let root = scratch_root("stillcycle");
    write_ebuild(
        &root,
        "sys-apps/systemd-1",
        "0",
        &[
            ("IUSE", "+curl"),
            ("DEPEND", "curl? ( net-misc/curl ) app-crypt/tpm2-tss"),
        ],
    );
    write_ebuild(
        &root,
        "app-crypt/tpm2-tss-1",
        "0",
        &[("DEPEND", "net-misc/curl")],
    );
    write_ebuild(
        &root,
        "net-misc/curl-1",
        "0",
        &[
            ("IUSE", "+http2"),
            ("DEPEND", "http2? ( net-libs/nghttp2 )"),
        ],
    );
    write_ebuild(
        &root,
        "net-libs/nghttp2-1",
        "0",
        &[
            ("IUSE", "+systemd"),
            ("DEPEND", "systemd? ( sys-apps/systemd )"),
        ],
    );
    let result = request_with_use(&root, &["sys-apps/systemd"], &["curl", "http2", "systemd"])
        .resolve()
        .unwrap_or_else(|e| panic!("resolve: {e}"));
    assert_eq!(
        merged(&result),
        vec![
            "[cycle-break]net-misc/curl-1",
            "app-crypt/tpm2-tss-1",
            "sys-apps/systemd-1",
            "net-libs/nghttp2-1",
            "net-misc/curl-1",
        ],
        "outcome {:?} circ {:?}",
        result.outcome,
        result.circular_deps
    );
}

#[test]
fn p1062_enabled_flag_drops_dependency() {
    let root = scratch_root("enabledflag");
    write_ebuild(
        &root,
        "dev-lang/mono-1",
        "0",
        &[
            ("DEPEND", "!minimal? ( dev-dotnet/libgdiplus )"),
            ("IUSE", "minimal"),
        ],
    );
    write_ebuild(
        &root,
        "dev-dotnet/libgdiplus-1",
        "0",
        &[("BDEPEND", "dev-lang/mono")],
    );
    let result = request_with_use(&root, &["dev-lang/mono"], &[])
        .resolve()
        .unwrap_or_else(|e| panic!("resolve: {e}"));
    assert_eq!(
        merged(&result),
        vec![
            "[cycle-break]dev-lang/mono-1",
            "dev-dotnet/libgdiplus-1",
            "dev-lang/mono-1",
        ],
        "outcome {:?} circ {:?}",
        result.outcome,
        result.circular_deps
    );
}

#[test]
fn p1064_hint_for_cycle_break() {
    let root = scratch_root("hint");
    cycle_world(&root, &["harfbuzz"]);
    let mut req = request_with_use(&root, &["media-libs/harfbuzz"], &["harfbuzz"]);
    req.cycle_break = false;
    req.cycle_break_explicit = true;
    let result = req.resolve().unwrap_or_else(|e| panic!("resolve: {e}"));
    assert!(matches!(result.outcome, ResolveOutcome::Aborted { .. }));
    assert_eq!(
        result.cycle_break_hints,
        vec![(
            "media-libs/freetype-1".to_string(),
            vec![("harfbuzz".to_string(), false)]
        )]
    );
    assert_eq!(
        crate::cycle_break_hint("media-libs/freetype-1", &[("harfbuzz".to_string(), false)]),
        "Alternatively, emerge --cycle-break=y might build media-libs/freetype-1 twice,\nfirst with USE=\"-harfbuzz\" and then as requested.\n"
    );
    // Under --cycle-break=y that already failed, no hint is suggested.
    let root = scratch_root("hint_y");
    write_ebuild(
        &root,
        "media-libs/freetype-1",
        "0",
        &[
            ("IUSE", "+harfbuzz"),
            ("DEPEND", "harfbuzz? ( media-libs/harfbuzz ) dev-libs/X"),
        ],
    );
    write_ebuild(
        &root,
        "media-libs/harfbuzz-1",
        "0",
        &[("DEPEND", "media-libs/freetype")],
    );
    write_ebuild(
        &root,
        "dev-libs/X-1",
        "0",
        &[("DEPEND", "media-libs/harfbuzz")],
    );
    let result = request_with_use(&root, &["media-libs/harfbuzz"], &["harfbuzz"])
        .resolve()
        .unwrap_or_else(|e| panic!("resolve: {e}"));
    assert!(
        matches!(result.outcome, ResolveOutcome::Aborted { .. }),
        "{:?} entries={:?}",
        result.outcome,
        result
            .entries
            .iter()
            .map(|e| (
                &e.category,
                &e.package,
                &e.cycle_use_changes,
                e.bootstrap.is_some()
            ))
            .collect::<Vec<_>>()
    );
    assert!(result.cycle_break_hints.is_empty());
}

#[test]
fn p1065_hint_with_autounmask_use_change() {
    let root = scratch_root("mono_hint");
    write_ebuild(
        &root,
        "dev-lang/mono-1",
        "0",
        &[
            ("DEPEND", "!minimal? ( dev-dotnet/libgdiplus )"),
            ("IUSE", "minimal"),
        ],
    );
    write_ebuild(
        &root,
        "dev-dotnet/libgdiplus-1",
        "0",
        &[("BDEPEND", "dev-lang/mono")],
    );
    // --autounmask=n: the cycle is reported with the hint.
    let mut req = request_with_use(&root, &["dev-lang/mono"], &[]);
    req.cycle_break = false;
    req.cycle_break_explicit = true;
    let result = req.resolve().unwrap_or_else(|e| panic!("resolve: {e}"));
    assert!(matches!(result.outcome, ResolveOutcome::Aborted { .. }));
    assert_eq!(
        result.cycle_break_hints,
        vec![(
            "dev-lang/mono-1".to_string(),
            vec![("minimal".to_string(), true)]
        )]
    );
    // Default autounmask applies the USE change; the note/hint follow it.
    let mut req = request_with_use(&root, &["dev-lang/mono"], &[]);
    req.cycle_break = false;
    req.cycle_break_explicit = true;
    req.autounmask_suggest_use = true;
    let result = req.resolve().unwrap_or_else(|e| panic!("resolve: {e}"));
    assert_eq!(result.autounmask_use_changes.len(), 1);
    assert_eq!(result.autounmask_use_changes[0].token, "minimal");
    assert_eq!(
        result.autounmask_cycle_break_hints,
        vec![(
            "dev-lang/mono-1".to_string(),
            vec![("minimal".to_string(), true)]
        )]
    );
}

#[test]
fn p1065_no_hint_when_flag_adds_a_dependency() {
    let root = scratch_root("hintnotadded");
    write_ebuild(
        &root,
        "media-libs/freetype-1",
        "0",
        &[
            ("IUSE", "bootstrap"),
            (
                "DEPEND",
                "!bootstrap? ( media-libs/harfbuzz ) bootstrap? ( dev-libs/Y )",
            ),
        ],
    );
    write_ebuild(
        &root,
        "media-libs/harfbuzz-1",
        "0",
        &[("DEPEND", "media-libs/freetype")],
    );
    write_ebuild(&root, "dev-libs/Y-1", "0", &[]);
    let mut req = request_with_use(&root, &["media-libs/harfbuzz"], &[]);
    req.autounmask_suggest_use = true;
    let result = req.resolve().unwrap_or_else(|e| panic!("resolve: {e}"));
    assert_eq!(result.autounmask_use_changes.len(), 1);
    assert!(result.autounmask_use_changes[0].token.contains("bootstrap"));
    assert!(result.autounmask_cycle_break_hints.is_empty());
    assert!(result.cycle_break_hints.is_empty());
}

#[test]
fn p1062_enabled_flag_that_adds_dependency_falls_back_to_use_change() {
    let root = scratch_root("enabledflagadded");
    write_ebuild(
        &root,
        "media-libs/freetype-1",
        "0",
        &[
            ("IUSE", "bootstrap"),
            (
                "DEPEND",
                "!bootstrap? ( media-libs/harfbuzz ) bootstrap? ( dev-libs/Y )",
            ),
        ],
    );
    write_ebuild(
        &root,
        "media-libs/harfbuzz-1",
        "0",
        &[("DEPEND", "media-libs/freetype")],
    );
    write_ebuild(&root, "dev-libs/Y-1", "0", &[]);
    let mut req = request_with_use(&root, &["media-libs/harfbuzz"], &[]);
    req.autounmask_suggest_use = true;
    let result = req.resolve().unwrap_or_else(|e| panic!("resolve: {e}"));
    assert_eq!(result.autounmask_use_changes.len(), 1);
    assert!(result.entries.iter().all(|e| e.cycle_use_changes.is_none()));
}

#[test]
fn p1062_enabled_flag_changing_use_dep_is_not_cycle_broken() {
    let root = scratch_root("enabledflagusedep");
    write_ebuild(
        &root,
        "media-libs/freetype-1",
        "0",
        &[
            ("IUSE", "bootstrap"),
            (
                "DEPEND",
                "!bootstrap? ( media-libs/harfbuzz ) dev-libs/Y[bootstrap?]",
            ),
        ],
    );
    write_ebuild(
        &root,
        "media-libs/harfbuzz-1",
        "0",
        &[("DEPEND", "media-libs/freetype")],
    );
    write_ebuild(&root, "dev-libs/Y-1", "0", &[("IUSE", "bootstrap")]);
    let mut req = request_with_use(&root, &["media-libs/harfbuzz"], &[]);
    req.autounmask_suggest_use = false;
    let result = req.resolve().unwrap_or_else(|e| panic!("resolve: {e}"));
    assert!(matches!(result.outcome, ResolveOutcome::Aborted { .. }));
    assert!(result.entries.iter().all(|e| e.cycle_use_changes.is_none()));
}

#[test]
fn p1062_limit_refuses_an_eleventh_package() {
    let root = scratch_root("limit");
    for i in 1..=11 {
        write_ebuild(
            &root,
            &format!("media-libs/p1062lima{i}-1"),
            "0",
            &[
                ("IUSE", "+x"),
                ("DEPEND", &format!("x? ( media-libs/p1062limb{i} )")),
            ],
        );
        write_ebuild(
            &root,
            &format!("media-libs/p1062limb{i}-1"),
            "0",
            &[("DEPEND", &format!("media-libs/p1062lima{i}"))],
        );
    }
    let atoms10: Vec<String> = (1..=10)
        .map(|i| format!("media-libs/p1062limb{i}"))
        .collect();
    let mut config = test_config();
    config.use_tokens = vec!["x".to_string()];
    config.use_flags = ["x".to_string()].into_iter().collect();
    let mut req = ResolveRequest::new(&root, &root, &atoms10, &config, &root.join("distfiles"));
    req.selective = false;
    req.cycle_break = true;
    req.backtrack_max = 20;
    let result = req.resolve().unwrap_or_else(|e| panic!("resolve: {e}"));
    assert!(
        matches!(result.outcome, ResolveOutcome::Complete),
        "{:?}",
        result.outcome
    );
    let transient_count = result
        .entries
        .iter()
        .filter(|e| e.cycle_use_changes.is_some())
        .count();
    assert_eq!(transient_count, 10);
    assert_eq!(MAX_CYCLE_BREAKS, 10);

    let atoms11: Vec<String> = (1..=11)
        .map(|i| format!("media-libs/p1062limb{i}"))
        .collect();
    let mut req = ResolveRequest::new(&root, &root, &atoms11, &config, &root.join("distfiles"));
    req.selective = false;
    req.cycle_break = true;
    req.backtrack_max = 20;
    let result = req.resolve().unwrap_or_else(|e| panic!("resolve: {e}"));
    assert!(
        !matches!(result.outcome, ResolveOutcome::Complete),
        "{:?}",
        result.outcome
    );
    assert_eq!(
        result
            .entries
            .iter()
            .filter(|e| e.cycle_use_changes.is_some())
            .count(),
        10
    );
}

#[test]
fn p1062_mono_enabled_flag_with_autounmask_default() {
    let root = scratch_root("mono_auto");
    write_ebuild(
        &root,
        "dev-lang/mono-1",
        "0",
        &[
            ("DEPEND", "!minimal? ( dev-dotnet/libgdiplus )"),
            ("IUSE", "minimal"),
        ],
    );
    write_ebuild(
        &root,
        "dev-dotnet/libgdiplus-1",
        "0",
        &[("BDEPEND", "dev-lang/mono")],
    );
    let mut req = request_with_use(&root, &["dev-lang/mono"], &[]);
    req.autounmask_suggest_use = true;
    let result = req.resolve().unwrap_or_else(|e| panic!("resolve: {e}"));
    assert_eq!(
        merged(&result),
        vec![
            "[cycle-break]dev-lang/mono-1",
            "dev-dotnet/libgdiplus-1",
            "dev-lang/mono-1"
        ],
        "outcome {:?} entries {:?}",
        result.outcome,
        result
            .entries
            .iter()
            .map(|e| (
                e.category.clone(),
                e.package.clone(),
                e.cycle_use_changes.clone(),
                e.use_flags_display.clone(),
                merge_bound_version(&e.outcome).cloned()
            ))
            .collect::<Vec<_>>()
    );
}

/// The hint sorts the rendered tokens, so a disabled flag sorts by its dash.
#[test]
fn cycle_break_hint_sorts_rendered_flags() {
    let solution = vec![
        ("b".to_string(), true),
        ("z".to_string(), false),
        ("a".to_string(), false),
        ("c".to_string(), true),
    ];
    assert_eq!(
        crate::cycle_break_hint("d/p-1", &solution),
        "Alternatively, emerge --cycle-break=y might build d/p-1 twice,\nfirst with USE=\"-a -z b c\" and then as requested.\n"
    );
}

/// The freetype/harfbuzz cycle with `deps` as freetype's DEPEND, plus gnutls.
fn turned_off_flag_world(tag: &str, deps: &str, hb_fields: &[(&str, &str)]) -> TempDir {
    let root = scratch_root(tag);
    write_ebuild(
        &root,
        "media-libs/freetype-1",
        "0",
        &[("IUSE", "+harfbuzz"), ("DEPEND", deps)],
    );
    write_ebuild(&root, "media-libs/harfbuzz-1", "0", hb_fields);
    write_ebuild(&root, "net-libs/gnutls-1", "0", &[("IUSE", "harfbuzz")]);
    root
}

fn resolve_harfbuzz(root: &Path) -> GraphResult {
    request_with_use(root, &["media-libs/harfbuzz"], &["harfbuzz"])
        .resolve()
        .unwrap_or_else(|e| panic!("resolve: {e}"))
}

#[test]
fn turned_off_flag_that_adds_a_dependency_is_not_used() {
    for (tag, deps) in [
        (
            "offnegated",
            "harfbuzz? ( media-libs/harfbuzz ) !harfbuzz? ( net-libs/gnutls )",
        ),
        (
            "offusedep",
            "harfbuzz? ( media-libs/harfbuzz ) net-libs/gnutls[harfbuzz=]",
        ),
        (
            "offnegatedusedep",
            "harfbuzz? ( media-libs/harfbuzz ) net-libs/gnutls[!harfbuzz?]",
        ),
    ] {
        let root = turned_off_flag_world(tag, deps, &[("DEPEND", "media-libs/freetype")]);
        let result = resolve_harfbuzz(&root);
        assert!(
            !matches!(result.outcome, ResolveOutcome::Complete),
            "{tag}: {:?}",
            merged(&result)
        );
        assert!(
            result.entries.iter().all(|e| e.cycle_use_changes.is_none()),
            "{tag}"
        );
        assert!(result.cycle_break_hints.is_empty(), "{tag}");
    }
}

#[test]
fn another_candidate_is_used_when_a_turned_off_flag_adds_a_dependency() {
    let root = turned_off_flag_world(
        "offother",
        "harfbuzz? ( media-libs/harfbuzz ) !harfbuzz? ( net-libs/gnutls )",
        &[
            ("IUSE", "+harfbuzz"),
            ("DEPEND", "harfbuzz? ( media-libs/freetype )"),
        ],
    );
    assert_eq!(
        merged(&resolve_harfbuzz(&root)),
        vec![
            "[cycle-break]media-libs/harfbuzz-1",
            "media-libs/freetype-1",
            "media-libs/harfbuzz-1",
        ]
    );
}

#[test]
fn turned_off_flag_that_adds_no_requirement_still_breaks_the_cycle() {
    for (tag, deps) in [
        // The atom is already needed, so it is not new.
        (
            "offalreadyneeded",
            "harfbuzz? ( media-libs/harfbuzz ) !harfbuzz? ( net-libs/gnutls ) net-libs/gnutls",
        ),
        // The atom only loses a USE dependency.
        (
            "offweakened",
            "harfbuzz? ( media-libs/harfbuzz ) net-libs/gnutls[harfbuzz?]",
        ),
    ] {
        let root = turned_off_flag_world(tag, deps, &[("DEPEND", "media-libs/freetype")]);
        let result = resolve_harfbuzz(&root);
        assert_eq!(
            merged(&result),
            vec![
                "net-libs/gnutls-1",
                "[cycle-break]media-libs/freetype-1",
                "media-libs/harfbuzz-1",
                "media-libs/freetype-1",
            ],
            "{tag}: {:?}",
            result.circular_deps
        );
    }
}
