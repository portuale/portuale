//! Unit pins for the `--binpkg-respect-user-patches` filter, the
//! `user patches` mask reason, the ignored-binaries block renderer and
//! the `_eliminate_ignored_binaries` port.

use super::*;

fn patch_config(tag: &str, content: &[u8]) -> portage_profile::Config {
    let dir = TempDir::new(&format!("portage-repo-test-user-patches-{tag}"));
    let patch_dir = dir.join("etc/portage/patches/app-misc/up");
    std::fs::create_dir_all(&patch_dir).expect("patch dir");
    std::fs::write(patch_dir.join("user.patch"), content).expect("patch file");
    let mut config = test_config();
    config.user_patches = portage_profile::UserPatchSet::load(&dir);
    assert!(config.user_patches.is_some(), "patch sets load");
    config
}

fn binary_with_digest(version: &str, digest: &str) -> Candidate {
    let mut c = candidate(version, &["amd64"]);
    c.source = CandidateSource::Binary;
    c.binary_use = Some(HashSet::new());
    c.repo_name = "testrepo".to_string();
    c.user_patches = digest.to_string();
    c
}

#[test]
fn filter_accepts_a_matching_digest_and_rejects_a_differing_one() {
    let content = b"--- /dev/null\n+++ b/x\n@@ -0,0 +1 @@\n+a\n";
    let config = patch_config("filter", content);
    // The module's own digest is the comparison half.
    let set = config.user_patches.clone().expect("sets");
    let matching = set.digest("app-misc", "up", "1.0", "0");
    assert!(!matching.is_empty());
    assert!(binary_user_patches_ok(
        &binary_with_digest("1.0", &matching),
        "app-misc",
        "up",
        &config
    ));
    assert!(!binary_user_patches_ok(
        &binary_with_digest("1.0", &"0".repeat(64)),
        "app-misc",
        "up",
        &config
    ));
    // No patches directory at all: `""` matches `""` (bug 984255).
    let bare = test_config();
    assert!(bare.user_patches.is_none());
    assert!(binary_user_patches_ok(
        &binary_with_digest("1.0", ""),
        "app-misc",
        "up",
        &bare
    ));
    assert!(!binary_user_patches_ok(
        &binary_with_digest("1.0", &matching),
        "app-misc",
        "up",
        &bare
    ));
}

#[test]
fn mask_reason_is_user_patches_after_changed_deps() {
    let content = b"--- /dev/null\n+++ b/x\n@@ -0,0 +1 @@\n+a\n";
    let config = patch_config("mask", content);
    let set = config.user_patches.clone().expect("sets");
    let matching = set.digest("app-misc", "up", "1.0", "0");
    let mut mismatched = binary_with_digest("1.0", &"0".repeat(64));
    // Visible (keywords accepted, license default): the gate decides.
    let gate = || BinaryGate {
        respect_use: false,
        newuse: false,
        changed_use: false,
        user_patches: true,
        ebuilds: &[],
        changed_deps: None,
        ebuild_required: None,
    };
    let rows = binary_masked_rows_for_atom(BinaryMaskedRowsArgs {
        binaries: std::slice::from_ref(&mismatched),
        atom_str: "app-misc/up",
        config: &config,
        gate: gate(),
    })
    .expect("a dropped binary reports");
    assert_eq!(
        rows,
        vec![(
            "app-misc/up-1.0::testrepo".to_string(),
            vec!["user patches".to_string()]
        )]
    );
    // Gate off: selectable, no rows.
    let off = BinaryGate {
        user_patches: false,
        ..gate()
    };
    assert!(
        binary_masked_rows_for_atom(BinaryMaskedRowsArgs {
            binaries: std::slice::from_ref(&mismatched),
            atom_str: "app-misc/up",
            config: &config,
            gate: off,
        })
        .is_none()
    );
    // A matching digest is selectable even with the gate on.
    mismatched.user_patches = matching;
    assert!(
        binary_masked_rows_for_atom(BinaryMaskedRowsArgs {
            binaries: std::slice::from_ref(&mismatched),
            atom_str: "app-misc/up",
            config: &config,
            gate: gate(),
        })
        .is_none()
    );
}

fn ignored(cpv: &str, reason: BinaryRejection) -> IgnoredBinary {
    IgnoredBinary {
        cpv: cpv.to_string(),
        repo_name: "gentoo".to_string(),
        reason,
    }
}

#[test]
fn the_notice_has_one_block_per_reason() {
    let use_differs = BinaryRejection::UseMismatch(vec!["foo".into(), "-bar".into()]);
    let patches = BinaryRejection::UserPatches(vec!["app-misc/c/user.patch".into()]);
    let rows = [
        ignored("app-misc/a-1", use_differs),
        ignored("app-misc/b-1", BinaryRejection::ChangedDeps),
        ignored("app-misc/c-1", patches),
    ];
    let note = |option: &str| {
        format!(
            "\nNOTE: The {option}=n option will prevent emerge\n      from ignoring these \
             binary packages if possible.\n      Using {option}=y will silence this warning.\n"
        )
    };
    let head = "\n!!! The following binary packages have been ignored due to";
    let expected = [
        format!("{head} non matching USE:\n\n    =app-misc/a-1 foo -bar\n"),
        note("--binpkg-respect-use"),
        format!("{head} changed dependencies:\n\n    app-misc/b-1::gentoo\n"),
        note("--binpkg-changed-deps"),
        format!("{head} user patches:\n\n    app-misc/c-1::gentoo\n"),
        note("--binpkg-respect-user-patches"),
    ]
    .concat();
    assert_eq!(render_ignored_binaries(&rows, false), expected);
    let verbose = render_ignored_binaries(&rows, true);
    assert!(verbose.contains("triggering this warning:\n\n    app-misc/c/user.patch\n"));
    assert_eq!(render_ignored_binaries(&[], true), "");
}
