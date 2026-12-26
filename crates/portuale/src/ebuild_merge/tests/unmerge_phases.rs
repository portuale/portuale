use super::*;
use std::io::Write as _;

fn bz2(text: &str) -> Vec<u8> {
    let mut enc = bzip2::write::BzEncoder::new(Vec::new(), bzip2::Compression::default());
    enc.write_all(text.as_bytes()).unwrap();
    enc.finish().unwrap()
}

/// A scratch vdb entry with the given saved environment (compressed), or
/// none when `env` is `None`.
fn seed_entry(root: &Path, pf: &str, slot: &str, env: Option<&[u8]>) {
    let entry = root.join("var/db/pkg/dev-libs").join(pf);
    std::fs::create_dir_all(&entry).unwrap();
    std::fs::write(entry.join("SLOT"), format!("{slot}\n")).unwrap();
    if let Some(env) = env {
        std::fs::write(entry.join("environment.bz2"), env).unwrap();
    }
}

fn phases(root: &Path, pf: &str, options: &MergeOptions) -> Vec<String> {
    let (package, version) = portage_repo::split_pf(pf).unwrap();
    unmerge_phases_to_run(UnmergePhasesToRunArgs {
        root,
        category: "dev-libs",
        package: &package,
        version: &version,
        pf,
        options,
    })
    .into_iter()
    .collect()
}

#[test]
fn phases_follow_the_saved_environment_and_default_to_both_when_missing() {
    let tmp = tempdir();
    let root = tmp.join("root");
    let env_a = bz2("src_install () \n{\n    :\n}\nxdg_pkg_postrm () \n{\n    :\n}\n");
    let env_b = bz2("pkg_prerm () \n{\n    :\n}\n");
    let env_c = bz2("post_pkg_postrm () \n{\n    :\n}\n");
    seed_entry(&root, "A-1", "0", Some(&env_a));
    seed_entry(&root, "B-1", "0", Some(&env_b));
    seed_entry(&root, "C-1", "0", Some(&env_c));
    seed_entry(&root, "D-1", "0", None);
    let options = MergeOptions::default();

    assert_eq!(
        phases(&root, "A-1", &options),
        Vec::<String>::new(),
        "xdg_pkg_postrm is not an exported phase function"
    );
    assert_eq!(phases(&root, "B-1", &options), vec!["prerm"]);
    assert_eq!(phases(&root, "C-1", &options), vec!["postrm"]);
    assert_eq!(phases(&root, "D-1", &options), vec!["postrm", "prerm"]);

    // An empty saved environment decodes to an empty environment in
    // Python (`bz2.decompress(b"") == b""`), so no hook runs.
    seed_entry(&root, "E-1", "0", Some(b""));
    assert_eq!(phases(&root, "E-1", &options), Vec::<String>::new());
    // A rejected stream stays the conservative answer for phase selection;
    // the caller skips the failed phase rather than failing the removal.
    seed_entry(&root, "F-1", "0", Some(b"not bzip2"));
    assert_eq!(phases(&root, "F-1", &options), vec!["postrm", "prerm"]);
}

#[test]
fn hook_files_and_profile_bashrc_make_a_phase_run() {
    let tmp = tempdir();
    let root = tmp.join("root");
    let cfg = tmp.join("cfg");
    let env_a = bz2("src_install () \n{\n    :\n}\n");
    seed_entry(&root, "A-1", "0", Some(&env_a));

    let mut options = MergeOptions {
        config_root: cfg.clone(),
        ..MergeOptions::default()
    };
    let hook = cfg.join("etc/portage/env/dev-libs/A");
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    std::fs::write(&hook, "pre_pkg_prerm() { :; }\n").unwrap();
    assert_eq!(phases(&root, "A-1", &options), vec!["prerm"]);

    std::fs::write(&hook, "post_pkg_postrm() { :; }\n").unwrap();
    assert_eq!(phases(&root, "A-1", &options), vec!["postrm"]);

    let bashrc = cfg.join("etc/portage/bashrc");
    std::fs::write(
        &bashrc,
        "# source anything here\nif true; then\n\t. \"/etc/portage/hook.sh\"\nfi\n",
    )
    .unwrap();
    std::fs::remove_file(&hook).unwrap();
    assert_eq!(phases(&root, "A-1", &options), vec!["postrm", "prerm"]);

    std::fs::write(&bashrc, "# source /etc/portage/hook.sh\n").unwrap();
    assert_eq!(phases(&root, "A-1", &options), Vec::<String>::new());

    std::fs::remove_file(&bashrc).unwrap();
    let profile = cfg.join("profile.bashrc");
    std::fs::write(&profile, "post_pkg_postrm() { :; }\n").unwrap();
    let config = portage_profile::Config {
        profile_bashrc_nodes: vec![portage_profile::ProfileBashrcNode {
            profile_bashrc: Some(profile),
            package_bashrc: Vec::new(),
        }],
        ..portage_profile::Config::default()
    };
    options.resolved_config = Some(std::sync::Arc::new(config));
    assert_eq!(phases(&root, "A-1", &options), vec!["postrm"]);
}

/// A scratch ebuild installed by a real merge: its vdb `environment.bz2`
/// carries the functions its phases defined.
fn merge_scratch_pkg(tmp: &Path, body: &str) -> (PathBuf, PathBuf, PathBuf, MergeOptions) {
    let root = tmp.join("root");
    let portage_tmpdir = tmp.join("tmp");
    let pkg_dir = tmp.join("pkg/dev-libs/hookpkg");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&portage_tmpdir).unwrap();
    std::fs::create_dir_all(&pkg_dir).unwrap();
    let ebuild = pkg_dir.join("hookpkg-1.0.ebuild");
    std::fs::write(
        &ebuild,
        format!("EAPI=8\nSLOT=\"0\"\nS=\"${{WORKDIR}}\"\nsrc_install() {{ :; }}\n{body}\n"),
    )
    .unwrap();
    let options = MergeOptions::default();
    let status =
        run_merge(&ebuild, &root, &portage_tmpdir, &options, None).expect("scratch merge succeeds");
    assert_eq!(status, 0);
    (root, portage_tmpdir, tmp.join("scratch"), options)
}

fn unmerge(root: &Path, portage_tmpdir: &Path, scratch: &Path, options: &MergeOptions) {
    unmerge_one_installed(UnmergeOneInstalledArgs {
        root,
        category: "dev-libs",
        package: "hookpkg",
        pf: "hookpkg-1.0",
        also_keep: &[],
        scratch_dir: scratch,
        portage_tmpdir,
        options,
        backup: None,
        is_replacement: false,
        replaced_by_version: None,
        replacement_preserved: &BTreeMap::new(),
        replacement_needed: &[],
        deferred_delete: None,
    })
    .expect("unmerge succeeds");
}

#[test]
fn postrm_sees_variables_set_by_prerm() {
    let tmp = tempdir();
    let (root, portage_tmpdir, scratch, options) = merge_scratch_pkg(
        &tmp,
        "pkg_prerm() { export PRERM_SET=from-prerm; }\n\
         pkg_postrm() { echo \"${PRERM_SET:-missing}\" > \"${EROOT}/postrm-marker\"; }\n",
    );
    unmerge(&root, &portage_tmpdir, &scratch, &options);
    assert_eq!(
        std::fs::read_to_string(root.join("postrm-marker"))
            .unwrap()
            .trim(),
        "from-prerm",
        "postrm must see the environment prerm left behind"
    );
}

#[test]
fn postrm_without_prerm_uses_the_saved_environment_and_ignores_a_stale_temp_env() {
    let tmp = tempdir();
    let (root, portage_tmpdir, scratch, options) = merge_scratch_pkg(
        &tmp,
        "pkg_postrm() { echo \"${POSTRM_VALUE:-missing}\" > \"${EROOT}/postrm-marker\"; }\n",
    );
    // Model the package's saved environment carrying POSTRM_VALUE. The
    // merge's install environment does not export it, so patch the saved
    // environment as an installed package's would.
    let entry = root.join("var/db/pkg/dev-libs/hookpkg-1.0");
    let mut decoder =
        bzip2::read::BzDecoder::new(std::fs::File::open(entry.join("environment.bz2")).unwrap());
    let mut env = String::new();
    std::io::Read::read_to_string(&mut decoder, &mut env).unwrap();
    let patched = format!("{env}\nexport POSTRM_VALUE=real\n");
    std::fs::write(entry.join("environment.bz2"), bz2(&patched)).unwrap();

    // keeptemp can leave a stale ${T}/environment from an earlier run.
    let t_dir = portage_tmpdir.join("portage/._unmerge_/dev-libs/hookpkg-1.0/temp");
    std::fs::create_dir_all(&t_dir).unwrap();
    std::fs::write(
        t_dir.join("environment"),
        "pkg_postrm() { echo stale > \"${EROOT}/postrm-marker\"; }\n",
    )
    .unwrap();
    unmerge(&root, &portage_tmpdir, &scratch, &options);
    assert_eq!(
        std::fs::read_to_string(root.join("postrm-marker"))
            .unwrap()
            .trim(),
        "real",
        "a stale ${{T}}/environment must not win over the saved environment"
    );
}
