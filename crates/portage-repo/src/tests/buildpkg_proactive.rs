//! `FEATURES="buildpkg-proactive"`, ported from Portage's
//! `test_buildpkg.py::testBuildPkgProactive` (including the 3.0.84
//! `--binpkg-respect-user-patches` cases).

use super::porting_3_0_84_backtrack::{
    binpkg, install_pkg, merged, request, scratch_root, write_ebuild,
};
use super::*;

const USER_PATCHES_DIGEST: &str =
    "b653983cf3124989d2e47059deaf912af7dc4774ab675244ae0f8965e75812f1";

/// The upstream fixture: `USE="static"`, `FEATURES="buildpkg buildpkg-proactive"`.
fn proactive_root(tag: &str) -> (TempDir, Vec<HashMap<String, String>>) {
    let root = scratch_root(tag);
    fs::write(
        root.join("repo/profiles/categories"),
        "app-misc\ndev-libs\nnet-misc\n",
    )
    .unwrap();
    for cpv in [
        "dev-libs/A-1",
        "dev-libs/B-1",
        "dev-libs/C-1",
        "dev-libs/D-1",
    ] {
        write_ebuild(&root, cpv, "0", &[]);
    }
    for cpv in ["dev-libs/E-1", "dev-libs/F-1", "dev-libs/G-1"] {
        write_ebuild(&root, cpv, "0", &[("IUSE", "static")]);
    }
    write_ebuild(&root, "dev-libs/H-1", "0", &[("IUSE", "doc")]);
    write_ebuild(
        &root,
        "app-misc/A-0",
        "0",
        &[("DEPEND", "app-misc/B"), ("RDEPEND", "app-misc/B")],
    );
    write_ebuild(&root, "app-misc/B-0", "0", &[]);
    write_ebuild(&root, "net-misc/A-0", "0", &[]);

    install_pkg(&root, "dev-libs/B-1", "0", &[]);
    install_pkg(&root, "dev-libs/C-1", "0", &[]);
    install_pkg(&root, "dev-libs/D-1", "0", &[]);
    install_pkg(&root, "dev-libs/E-1", "0", &[("IUSE", "static")]);
    install_pkg(&root, "dev-libs/F-1", "0", &[("IUSE", "static")]);
    install_pkg(
        &root,
        "dev-libs/G-1",
        "0",
        &[("IUSE", "static"), ("USE", "static")],
    );
    install_pkg(
        &root,
        "dev-libs/H-1",
        "0",
        &[("IUSE", "static"), ("USE", "static")],
    );
    install_pkg(&root, "app-misc/A-0", "0", &[]);
    install_pkg(&root, "net-misc/A-0", "0", &[]);

    let build = [("BUILD_ID", "1"), ("BUILD_TIME", "1")];
    let with_build = |extra: &[(&str, &str)]| -> Vec<(String, String)> {
        build
            .iter()
            .chain(extra)
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect()
    };
    let entry = |cpv: &str, extra: &[(&str, &str)]| {
        let fields = with_build(extra);
        let refs: Vec<(&str, &str)> = fields
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        binpkg(cpv, "0", &refs)
    };
    let binpkgs = vec![
        entry("dev-libs/C-1", &[]),
        entry("dev-libs/D-1", &[("KEYWORDS", "~amd64")]),
        entry("dev-libs/E-1", &[("IUSE", "static")]),
        entry("dev-libs/F-1", &[("IUSE", "static"), ("USE", "static")]),
        entry("dev-libs/G-1", &[("IUSE", "static")]),
        entry("dev-libs/H-1", &[("IUSE", "static"), ("USE", "static")]),
        entry("dev-libs/X-1", &[]),
        entry("app-misc/A-0", &[]),
        entry("net-misc/A-0", &[("USER_PATCHES", USER_PATCHES_DIGEST)]),
    ];
    (root, binpkgs)
}

/// `emerge --update <atom>` with the proactive feature on.
fn update_request(
    root: &Path,
    binpkgs: &[HashMap<String, String>],
    atom: &str,
    proactive: bool,
) -> ResolveRequest {
    let mut req = request(root, &[atom]);
    req.selective = true;
    req.update = true;
    req.config.conf_use_tokens = vec!["static".to_string()];
    req.config.scanned_binpkgs = Some(binpkgs.to_vec());
    req.buildpkg_proactive = proactive.then(|| BuildpkgProactive {
        buildpkg: true,
        buildpkg_live: true,
        ..BuildpkgProactive::default()
    });
    req
}

fn run(req: &ResolveRequest) -> Vec<String> {
    merged(&req.resolve().unwrap_or_else(|e| panic!("resolve: {e}")))
}

#[test]
fn buildpkg_proactive_rebuilds_installed_without_a_usable_binary() {
    let (root, binpkgs) = proactive_root("proactive");
    type Case<'a> = (&'a str, Option<bool>, Option<bool>, &'a [&'a str]);
    let atom_cases: &[Case] = &[
        ("dev-libs/A", None, None, &["dev-libs/A-1"]),
        ("dev-libs/B", None, None, &["dev-libs/B-1"]),
        ("dev-libs/C", None, None, &[]),
        ("dev-libs/D", None, None, &["dev-libs/D-1"]),
        ("dev-libs/E", Some(true), None, &["dev-libs/E-1"]),
        ("dev-libs/E", Some(false), None, &[]),
        ("dev-libs/F", Some(true), None, &[]),
        ("dev-libs/F", Some(false), None, &[]),
        ("dev-libs/G", Some(true), None, &["dev-libs/G-1"]),
        ("dev-libs/G", Some(false), None, &[]),
        ("dev-libs/H", Some(true), None, &["dev-libs/H-1"]),
        ("dev-libs/H", Some(false), None, &[]),
        ("app-misc/A", None, None, &["app-misc/B-0", "app-misc/A-0"]),
        // `--binpkg-respect-user-patches`: n accepts the stale binary, y rebuilds.
        ("net-misc/A", None, Some(false), &[]),
        ("net-misc/A", None, Some(true), &["net-misc/A-0"]),
    ];
    for &(atom, respect_use, respect_patches, expected) in atom_cases {
        let mut req = update_request(&root, &binpkgs, atom, true);
        req.binpkg_respect_use = respect_use.unwrap_or(false);
        req.binpkg_respect_user_patches = respect_patches.unwrap_or(true);
        assert_eq!(
            run(&req),
            expected,
            "{atom} respect-use={respect_use:?} respect-user-patches={respect_patches:?}"
        );
    }
}

#[test]
fn buildpkg_proactive_does_nothing_unless_enabled_wanted_and_updating() {
    let (root, binpkgs) = proactive_root("proactive-off");
    // Feature off: the installed instance without a binary stays.
    assert_eq!(
        run(&update_request(&root, &binpkgs, "dev-libs/B", false)),
        Vec::<String>::new()
    );
    // Without `--update` the installed instance is kept.
    let mut req = update_request(&root, &binpkgs, "dev-libs/B", true);
    req.update = false;
    req.selective = true;
    req.atoms = vec!["dev-libs/B".to_string()];
    assert_eq!(run(&req), Vec::<String>::new());
    // `--buildpkg-exclude` matching the package: not wanted, so not rebuilt.
    let mut req = update_request(&root, &binpkgs, "dev-libs/B", true);
    req.buildpkg_proactive.as_mut().unwrap().exclude = vec!["dev-libs/B".to_string()];
    assert_eq!(run(&req), Vec::<String>::new());
    // Neither `buildpkg` nor `buildsyspkg`: nothing is wanted.
    let mut req = update_request(&root, &binpkgs, "dev-libs/B", true);
    req.buildpkg_proactive.as_mut().unwrap().buildpkg = false;
    assert_eq!(run(&req), Vec::<String>::new());
}

#[test]
fn buildpkg_proactive_honours_binpkg_changed_deps() {
    // `app-misc/A` gained a dependency since its binary package was built.
    // `--binpkg-changed-deps=n` accepts the binary, `=y` rebuilds. Called
    // directly: the option is a process-global that parallel tests share.
    let (root, binpkgs) = proactive_root("proactive-deps");
    let config = {
        let mut config = test_config();
        config.scanned_binpkgs = Some(binpkgs);
        config
    };
    let repos = hermetic_find_repos(&root).expect("scratch repos.conf");
    let local = build_local_binpkg_index(&config);
    let rule = BuildpkgProactive {
        buildpkg: true,
        buildpkg_live: true,
        ..BuildpkgProactive::default()
    };
    let rebuild_wanted = |changed_deps_active: bool| {
        proactive_rebuild_wanted(ProactiveRebuildArgs {
            rule: &rule,
            root: &root,
            config: &config,
            gate: crate::test_gate(&repos),
            local_binpkg: &local,
            category: "app-misc",
            package: "A",
            version: "0",
            newuse: false,
            changed_use: false,
            respect_use: false,
            respect_user_patches: true,
            changed_deps_active,
            with_bdeps: true,
            getbinpkg: false,
        })
    };
    assert!(!rebuild_wanted(false));
    assert!(rebuild_wanted(true));
}
