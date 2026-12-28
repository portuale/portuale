use crate::ebuild_merge::MergeOptions;
use crate::ebuild_merge::from_binpkg::{ExtractLogFacts, binary_hook_env, extract_log_text};

/// The setup phase's header lists only the `_features_display` tokens, in
/// Portage's order, colored even off a terminal, between the two
/// `Extracting` lines.
/// Portage: _emerge/Binpkg.py, _unpack_metadata; _emerge/EbuildPhase.py, _async_start
#[test]
fn extract_log_text_matches_the_portage_log_shape() {
    let text = extract_log_text(&ExtractLogFacts {
        cpv: "dev-util/f459-good-1",
        slot: "0/1.2",
        repository: Some("fetchrepo"),
        built_use: "",
        features: "xz sandbox preserve-libs news",
    });
    let bullet = "\x1b[32m * \x1b[39;49;00m";
    assert_eq!(
        text,
        format!(
            ">>> Extracting info\n{bullet}Package:    dev-util/f459-good-1:0/1.2\n\
             {bullet}Repository: fetchrepo\n{bullet}USE:        \n\
             {bullet}FEATURES:   preserve-libs sandbox\n>>> Extracting dev-util/f459-good-1\n"
        )
    );
}

/// No repository record and no displayable feature drop their lines.
#[test]
fn extract_log_text_omits_absent_repository_and_features() {
    let text = extract_log_text(&ExtractLogFacts {
        cpv: "a/b-1",
        slot: "0",
        repository: None,
        built_use: "x -y",
        features: "news",
    });
    assert!(!text.contains("Repository:") && !text.contains("FEATURES:"));
    assert!(text.contains("USE:        x -y\n"));
}

/// A binary-merge hook sees `QEMU_SOFTMMU_TARGETS=""` for a package built
/// without any `qemu_softmmu_targets_*` flag, not the profile's value, and
/// `qemu_softmmu_targets_x86_64` in the binpkg's `USE` yields `x86_64`.
/// Expected values from the L1 bash merge on Portage
/// (`declare -x QEMU_SOFTMMU_TARGETS=""` in the captured environment).
/// Portage: config.py, setcpv/environ
#[test]
fn binary_hook_env_recomputes_use_expand_from_the_binpkg() {
    let mut config = portage_profile::Config::default();
    config.use_expand.insert("QEMU_SOFTMMU_TARGETS".into());
    let mut options = MergeOptions {
        build_env: vec![("QEMU_SOFTMMU_TARGETS".into(), "x86_64".into())],
        resolved_config: Some(std::sync::Arc::new(config)),
        ..MergeOptions::default()
    };
    let iuse = "qemu_softmmu_targets_x86_64 foo";
    let get = |env: &[(String, String)]| {
        env.iter()
            .find(|(k, _)| k == "QEMU_SOFTMMU_TARGETS")
            .map(|(_, v)| v.clone())
    };
    assert_eq!(
        get(&binary_hook_env(&options, iuse, "foo")),
        Some(String::new())
    );
    assert_eq!(
        get(&binary_hook_env(
            &options,
            iuse,
            "qemu_softmmu_targets_x86_64"
        )),
        Some("x86_64".to_string())
    );
    options.resolved_config = None;
    assert_eq!(
        get(&binary_hook_env(&options, iuse, "foo")),
        Some("x86_64".to_string())
    );
}

/// The binary path exports no `PKGUSE`: `merge_binpkg` passes
/// `pkg_use: ""`, and the hook overlay only carries `USE_EXPAND` keys, so
/// a binary merge never writes the file. Portage writes `PKGUSE` only in
/// a source build's `__dyn_install`.
/// Portage: 3rdparty/portage/bin/phase-functions.sh:737
#[test]
fn binary_merge_exports_no_pkguse() {
    let mut config = portage_profile::Config::default();
    config.use_expand.insert("VIDEO_CARDS".into());
    let options = MergeOptions {
        build_env: vec![("VIDEO_CARDS".into(), "nvidia".into())],
        resolved_config: Some(std::sync::Arc::new(config)),
        ..MergeOptions::default()
    };
    let env = binary_hook_env(&options, "foo", "foo");
    assert!(
        env.iter().all(|(k, _)| k != "PKGUSE"),
        "the hook overlay carries USE_EXPAND keys only, got {env:?}"
    );
    // The overlay call itself passes `pkg_use: ""`: even unfiltered, an
    // empty match set yields no pair.
    let overlay = portage_profile::phase_environ_pkg(
        options.resolved_config.as_deref().unwrap(),
        Some(portage_profile::PhaseUse {
            iuse: &[],
            enabled: &[],
            pkg_use: "",
        }),
    );
    assert!(
        overlay.iter().all(|(k, _)| k != "PKGUSE"),
        "an empty match set exports no PKGUSE, got {overlay:?}"
    );
}

/// The `user_patch.digests` member parses exactly like Portage
/// (`strip(b"\0").split(b"\0")`, hex/basename validation, pairwise
/// count). Oracle: the shell-written bytes (`hash\0basename\0`, trailing
/// NUL included).
#[test]
fn parse_user_patch_digests_accepts_the_shell_format() {
    use crate::ebuild_merge::parse_user_patch_digests;

    let raw = b"813aab24dd88be987aee6db477fa25415712efddf7214ba779b03a715ac32b99\0user.patch\0";
    assert_eq!(
        parse_user_patch_digests(raw),
        Some(vec![(
            "813aab24dd88be987aee6db477fa25415712efddf7214ba779b03a715ac32b99".to_string(),
            "user.patch".to_string(),
        )]),
    );
    // Uppercase hashes are lowered (Portage `.decode().lower()`).
    let lower = "813aab24dd88be987aee6db477fa25415712efddf7214ba779b03a715ac32b99";
    let upper = format!("{}\0user.patch\0", lower.to_ascii_uppercase()).into_bytes();
    assert_eq!(upper.len(), 64 + 1 + 10 + 1);
    assert_eq!(
        parse_user_patch_digests(&upper).unwrap()[0],
        (lower.to_string(), "user.patch".to_string()),
    );
}

/// Malformed members are invalid, never a table. Oracle: Portage's
/// `else` arm (`This binary package has invalid user patch
/// digest metadata!!!`).
#[test]
fn parse_user_patch_digests_rejects_malformed_members() {
    use crate::ebuild_merge::parse_user_patch_digests;

    // Odd token count (a dangling hash with no basename).
    assert_eq!(parse_user_patch_digests(b"abc\0"), None);
    // Empty file: one empty token, odd.
    assert_eq!(parse_user_patch_digests(b""), None);
    // Only NULs: strips to empty, same as above.
    assert_eq!(parse_user_patch_digests(b"\0\0"), None);
    // Short hash.
    assert_eq!(parse_user_patch_digests(b"813aab\0user.patch\0"), None);
    // Non-hex hash.
    assert_eq!(
        parse_user_patch_digests(
            b"zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz\0user.patch\0"
        ),
        None
    );
    // Basename with a slash.
    assert_eq!(
        parse_user_patch_digests(
            b"813aab24dd88be987aee6db477fa25415712efddf7214ba779b03a715ac32b99\0sub/user.patch\0"
        ),
        None
    );
    // Basename without a patch/diff suffix.
    assert_eq!(
        parse_user_patch_digests(
            b"813aab24dd88be987aee6db477fa25415712efddf7214ba779b03a715ac32b99\0user.txt\0"
        ),
        None
    );
    // Bare `.patch` (Python `[^/]+\.` needs a character before the dot).
    assert_eq!(
        parse_user_patch_digests(
            b"813aab24dd88be987aee6db477fa25415712efddf7214ba779b03a715ac32b99\0.patch\0"
        ),
        None
    );
}

/// The table on the matching merge is byte-identical to the oracle
/// (`captures/14-merge-match.portage.out`, `term_columns` 80 off a
/// terminal): the header, the 77-wide bar, the padded digest row, the
/// closing bar and the blank line -- with no stderr.
#[test]
fn user_patch_table_matches_the_oracle_on_a_match() {
    use crate::ebuild_merge::user_patch_extract_report;

    let digest = "813aab24dd88be987aee6db477fa25415712efddf7214ba779b03a715ac32b99";
    let raw = format!("{digest}\0user.patch\0");
    let (stdout, stderr) =
        user_patch_extract_report(Some(raw.as_bytes()), true, digest, digest, 80)
            .expect("member present");
    assert_eq!(
        stdout,
        vec![
            "This binary package was built with user patches applied:".to_string(),
            "=".repeat(77),
            format!("user.patch  {digest}"),
            "=".repeat(77),
            String::new(),
        ]
    );
    assert!(stderr.is_empty());
}

/// A differing local set warns on stderr (oracle
/// `captures/16-merge-mismatch.portage.{out,err}`); so does a missing local
/// set, and a malformed member warns invalid instead of a table.
#[test]
fn user_patch_table_warns_on_mismatch_and_malformed_members() {
    use crate::ebuild_merge::user_patch_extract_report;

    let recorded = "b7bab6cdb78ca1425eeae16508c0124ccfc71953f3e2b7c6b1b753837a1a11d3";
    assert_eq!(recorded.len(), 64);
    let raw = format!("{recorded}\0user.patch\0");
    // Differing local digest: same table, plus the mismatch warning.
    let (stdout, stderr) = user_patch_extract_report(
        Some(raw.as_bytes()),
        true,
        "0000000000000000000000000000000000000000000000000000000000000000",
        recorded,
        80,
    )
    .expect("member present");
    assert_eq!(stdout.len(), 5);
    assert!(stdout[2].contains(recorded));
    assert_eq!(
        stderr,
        vec![
            String::new(),
            "User patches in binary package different than configured for ebuild!!!".to_string(),
            String::new(),
        ]
    );
    // No local patch set at all: the same warning (Portage's `not in` arm).
    let (_, stderr) = user_patch_extract_report(Some(raw.as_bytes()), false, "", recorded, 80)
        .expect("member present");
    assert_eq!(stderr.len(), 3);
    // Malformed member: no table, the invalid warning.
    let (stdout, stderr) =
        user_patch_extract_report(Some(b"nope\0"), true, "", "", 80).expect("member present");
    assert!(stdout.is_empty());
    assert_eq!(
        stderr,
        vec![
            String::new(),
            "This binary package has invalid user patch digest metadata!!!".to_string(),
            String::new(),
        ]
    );
    // No member at all: nothing, on either stream.
    assert_eq!(user_patch_extract_report(None, true, "", "", 80), None);
}

/// `get_term_size` queries the given descriptor with `TIOCGWINSZ`, not
/// `stty`, and returns `(0, 0)` when it is not a terminal or is invalid.
/// Portage: output.py, `get_term_size`
#[test]
fn get_term_size_reads_the_tty_width_and_returns_zero_off_a_tty() {
    use crate::ebuild_merge::get_term_size;

    assert_eq!(get_term_size(-1), (0, 0));
    let mut pipe = [0 as libc::c_int; 2];
    // SAFETY: `pipe` is a live two-int array; `close` releases both fds.
    unsafe {
        assert_eq!(libc::pipe(pipe.as_mut_ptr()), 0);
        assert_eq!(get_term_size(pipe[0]), (0, 0));
        libc::close(pipe[0]);
        libc::close(pipe[1]);
    }

    // A real pty: set the size on the master and read it from the slave.
    // SAFETY: plain libc calls on descriptors this test owns.
    unsafe {
        let master = libc::posix_openpt(libc::O_RDWR | libc::O_NOCTTY);
        assert!(master >= 0, "posix_openpt");
        assert_eq!(libc::grantpt(master), 0);
        assert_eq!(libc::unlockpt(master), 0);
        let name = crate::test_pty::slave_path(master);
        let slave = libc::open(name.as_ptr(), libc::O_RDWR | libc::O_NOCTTY);
        assert!(slave >= 0, "open pty slave");
        let size = libc::winsize {
            ws_row: 33,
            ws_col: 120,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        assert_eq!(libc::ioctl(master, libc::TIOCSWINSZ as _, &size), 0);
        assert_eq!(get_term_size(slave), (33, 120));
        libc::close(slave);
        libc::close(master);
    }
}

/// Truncation mirrors Portage's character-count rules (long
/// basenames cut to `max(term_columns - 8 - 6, 25)`, digests to
/// `max(term_columns - len(basename) - 6, 8)`, rows padded to
/// `term_columns - 4`).
#[test]
fn user_patch_table_truncates_long_names_like_portage() {
    use crate::ebuild_merge::user_patch_extract_report;

    let digest = "8".repeat(64);
    let long_base = format!("{}.patch", "p".repeat(100));
    let raw = format!("{digest}\0{long_base}\0");
    let (stdout, _) = user_patch_extract_report(Some(raw.as_bytes()), true, &digest, &digest, 80)
        .expect("member present");
    // `max_basename` is 66 at width 80; the row is 66 + pad + 8 = 76 wide.
    let row = &stdout[2];
    assert_eq!(row.chars().count(), 76, "{row}");
    assert!(row.starts_with(&"p".repeat(66)));
    assert!(row.ends_with(&"8".repeat(8)));
}

/// `CATEGORY` and `PF` come from the package file and name the directory the
/// merge clears first, before any signature is checked: a name that leads
/// elsewhere is refused and nothing is removed.
#[test]
fn a_binpkg_naming_a_path_outside_the_build_directory_removes_nothing() {
    use crate::ebuild_merge::{PretendBinaryEntryArgs, merge_binpkg, pretend_binary_entry};
    let tmp = portage_util::TempDir::new("portuale-binpkg-name-test");
    let kept = tmp.join("victim/keep-1/file");
    for dir in ["build/portage", "root", "victim/keep-1"] {
        std::fs::create_dir_all(tmp.join(dir)).unwrap();
    }
    std::fs::write(&kept, "x").unwrap();
    let binpkg = tmp.join("a-1.tbz2");
    let options = MergeOptions::default();
    for (category, pf) in [
        ("../../victim", "keep-1"),
        ("dev-libs", "../../../victim/keep-1"),
        ("..", "a-1"),
        ("dev-libs", "a"),
        ("dev-libs", "a-1:0"),
    ] {
        let xpak = crate::binpkg::xpak_segment(&[
            ("CATEGORY", category),
            ("PF", pf),
            ("EAPI", "8"),
            ("SLOT", "0"),
            ("DEFINED_PHASES", "pretend"),
        ]);
        std::fs::write(&binpkg, crate::binpkg::join_tbz2(b"", &xpak)).unwrap();
        let (root, build) = (tmp.join("root"), tmp.join("build"));
        let merged = merge_binpkg(&binpkg, &root, &build, &options).unwrap_err();
        let pretended = pretend_binary_entry(PretendBinaryEntryArgs {
            binpkg_path: &binpkg,
            root: &root,
            portage_tmpdir: &build,
            options: &options,
        })
        .unwrap_err();
        assert!(kept.is_file(), "{category}/{pf} removed a file elsewhere");
        for message in [merged, pretended] {
            assert!(
                message.contains(&format!(
                    "invalid package name {:?}",
                    format!("{category}/{pf}")
                )),
                "{message}"
            );
        }
    }
}
