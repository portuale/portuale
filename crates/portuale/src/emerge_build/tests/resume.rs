use super::*;

use std::collections::HashSet;

/// One dependent of `dev-libs/bad` with a single `RDEPEND` edge: `atom` is the
/// text the ebuild wrote, `evaluated` the same token with its conditionals
/// already resolved against the dependent's own `USE`.
fn dep_on_bad(atom: &str, evaluated: &str) -> GraphEntry {
    let mut entry = source_entry(
        "dependent",
        PretendOutcome::New {
            version: "1".into(),
        },
    );
    entry.deps = vec![portage_repo::DepEdge {
        atom: atom.into(),
        evaluated: evaluated.into(),
        category: "dev-libs".into(),
        package: "bad".into(),
        priority: portage_repo::DepPriority {
            runtime: true,
            ..portage_repo::DepPriority::default()
        },
        disjunctive: false,
        alt: None,
        key: 0,
        walk_chosen: false,
    }];
    entry
}

/// One installed `dev-libs/bad-<version>` vdb entry under `root`, merged from
/// `gentoo` with no enabled `USE` flags.
fn install_bad(root: &Path, version: &str, slot: &str, iuse: &str) {
    let dir = root
        .join("var/db/pkg/dev-libs")
        .join(format!("bad-{version}"));
    fs::create_dir_all(&dir).unwrap();
    for (name, value) in [
        ("SLOT", slot),
        ("repository", "gentoo"),
        ("USE", ""),
        ("IUSE", iuse),
    ] {
        fs::write(dir.join(name), value).unwrap();
    }
}

fn bad_cp() -> (String, String) {
    ("dev-libs".to_string(), "bad".to_string())
}

#[test]
fn sub_slot_mismatch_is_not_met() {
    // The dependent asks for the new sub-slot `0/2`; the installed copy is
    // `0/1`, so the resume cannot serve it.
    let root = tempdir();
    install_bad(&root, "1", "0/1", "");
    let dependent = dep_on_bad("dev-libs/bad:0/2", "dev-libs/bad:0/2");
    assert!(!met_by_installed_copy(
        &dependent,
        &bad_cp(),
        &root,
        &HashSet::new()
    ));
}

#[test]
fn use_dep_unmet_is_not_met() {
    // `[flag]` against an installed copy that does not declare the flag at
    // all: the atom names a flag the installed IUSE lacks.
    let root = tempdir();
    install_bad(&root, "1", "0/1", "");
    let dependent = dep_on_bad("dev-libs/bad[flag]", "dev-libs/bad[flag]");
    assert!(!met_by_installed_copy(
        &dependent,
        &bad_cp(),
        &root,
        &HashSet::new()
    ));
}

#[test]
fn use_dep_default_is_honoured() {
    // `[flag(+)]`: the installed copy lacks `flag` in IUSE, so the `(+)`
    // default supplies it and the atom is met.
    let root = tempdir();
    install_bad(&root, "1", "0/1", "");
    let dependent = dep_on_bad("dev-libs/bad[flag(+)]", "dev-libs/bad[flag(+)]");
    assert!(met_by_installed_copy(
        &dependent,
        &bad_cp(),
        &root,
        &HashSet::new()
    ));
}

#[test]
fn implicit_iuse_flips_met_by_installed_copy() {
    // `[flag(+)]` against a copy whose `IUSE` and `USE` both lack `flag`.
    // With an empty implicit set the `(+)` default excuses the missing flag,
    // so the atom is met; the profile's implicit `IUSE` counts as declared,
    // the default stops applying and the atom needs the (disabled) flag, so
    // it is unmet. A plain `[flag]` is unmet both ways, so the `(+)` shape is
    // what makes the set load-bearing.
    let root = tempdir();
    install_bad(&root, "1", "0/1", "");
    let dependent = dep_on_bad("dev-libs/bad[flag(+)]", "dev-libs/bad[flag(+)]");
    assert!(met_by_installed_copy(
        &dependent,
        &bad_cp(),
        &root,
        &HashSet::new()
    ));
    let implicit: HashSet<String> = ["flag".to_string()].into_iter().collect();
    assert!(!met_by_installed_copy(
        &dependent,
        &bad_cp(),
        &root,
        &implicit
    ));
}

#[test]
fn conditional_use_dep_uses_the_dependents_use() {
    // Same installed copy both times (it declares `flag` but has it off).
    // With the dependent's `flag` on, the edge evaluates to `[flag]` and is
    // unmet; with it off, the conditional contributes nothing beyond the
    // IUSE gate and the atom is met.
    let root = tempdir();
    install_bad(&root, "1", "0/1", "flag");
    let on = dep_on_bad("dev-libs/bad[flag?]", "dev-libs/bad[flag]");
    assert!(!met_by_installed_copy(
        &on,
        &bad_cp(),
        &root,
        &HashSet::new()
    ));
    let off = dep_on_bad("dev-libs/bad[flag?]", "dev-libs/bad");
    assert!(met_by_installed_copy(
        &off,
        &bad_cp(),
        &root,
        &HashSet::new()
    ));
}

#[test]
fn repo_mismatch_is_not_met() {
    // The installed copy comes from `gentoo`; the dependent pins another
    // repository.
    let root = tempdir();
    install_bad(&root, "1", "0/1", "");
    let dependent = dep_on_bad("dev-libs/bad::otherrepo", "dev-libs/bad::otherrepo");
    assert!(!met_by_installed_copy(
        &dependent,
        &bad_cp(),
        &root,
        &HashSet::new()
    ));
}

#[test]
fn plain_version_atom_still_met() {
    // The everyday shape: `>=dev-libs/bad-1` is met by the installed
    // version, `>=dev-libs/bad-2` is not.
    let root = tempdir();
    install_bad(&root, "1", "0/1", "");
    let met = dep_on_bad(">=dev-libs/bad-1", ">=dev-libs/bad-1");
    assert!(met_by_installed_copy(
        &met,
        &bad_cp(),
        &root,
        &HashSet::new()
    ));
    let unmet = dep_on_bad(">=dev-libs/bad-2", ">=dev-libs/bad-2");
    assert!(!met_by_installed_copy(
        &unmet,
        &bad_cp(),
        &root,
        &HashSet::new()
    ));
}

#[test]
fn any_installed_slot_may_meet() {
    // An atom without a slot is met by an installed copy in any slot, even
    // when the failed entry was a new package in a different one.
    let root = tempdir();
    install_bad(&root, "1", "1", "");
    let dependent = dep_on_bad("dev-libs/bad", "dev-libs/bad");
    assert!(met_by_installed_copy(
        &dependent,
        &bad_cp(),
        &root,
        &HashSet::new()
    ));
}

#[test]
fn other_slot_does_not_meet_slotted_atom() {
    // The installed copy lives in slot 1; `:0/2` and `:2` both name another
    // slot, so neither is met.
    let root = tempdir();
    install_bad(&root, "1", "1", "");
    for atom in ["dev-libs/bad:0/2", "dev-libs/bad:2"] {
        let dependent = dep_on_bad(atom, atom);
        assert!(
            !met_by_installed_copy(&dependent, &bad_cp(), &root, &HashSet::new()),
            "{atom} must not be met by slot 1"
        );
    }
}

#[test]
fn no_installed_copy_is_not_met() {
    // No VDB entry at all, then an atom that does not parse: both count as
    // unmet.
    let root = tempdir();
    let dependent = dep_on_bad("dev-libs/bad", "dev-libs/bad");
    assert!(!met_by_installed_copy(
        &dependent,
        &bad_cp(),
        &root,
        &HashSet::new()
    ));
    install_bad(&root, "1", "0/1", "");
    let broken = dep_on_bad("dev-libs/bad[", "dev-libs/bad[");
    assert!(!met_by_installed_copy(
        &broken,
        &bad_cp(),
        &root,
        &HashSet::new()
    ));
}

#[test]
fn resume_cpv_maps_source_and_binary_and_skips_non_merges() {
    // The up-front resume save records every entry that will actually
    // merge -- source and binary alike -- and nothing else.
    let src = resume_entry(ResumeEntryArgs {
        category: "dev-libs",
        package: "src-pkg",
        version: "1.0",
        source: CandidateSource::Ebuild,
        repos: &[],
        binary_repo: None,
    });
    assert_eq!(
        resume_cpv(&src),
        Some((
            crate::mtimedb::ResumeEntryKind::Ebuild,
            "dev-libs".to_string(),
            "src-pkg".to_string(),
            "1.0".to_string(),
        ))
    );
    let bin = resume_entry(ResumeEntryArgs {
        category: "dev-libs",
        package: "bin-pkg",
        version: "2.0",
        source: CandidateSource::Binary,
        repos: &[],
        binary_repo: None,
    });
    assert_eq!(
        resume_cpv(&bin),
        Some((
            crate::mtimedb::ResumeEntryKind::Binary,
            "dev-libs".to_string(),
            "bin-pkg".to_string(),
            "2.0".to_string(),
        ))
    );
    let mut installed = resume_entry(ResumeEntryArgs {
        category: "dev-libs",
        package: "old-pkg",
        version: "3.0",
        source: CandidateSource::Ebuild,
        repos: &[],
        binary_repo: None,
    });
    installed.outcome = PretendOutcome::AlreadyInstalled {
        version: "3.0".into(),
    };
    assert_eq!(resume_cpv(&installed), None);
    let mut uninstalled = resume_entry(ResumeEntryArgs {
        category: "dev-libs",
        package: "gone-pkg",
        version: "4.0",
        source: CandidateSource::Ebuild,
        repos: &[],
        binary_repo: None,
    });
    uninstalled.outcome = PretendOutcome::NoVisibleCandidate;
    assert_eq!(resume_cpv(&uninstalled), None);
}

#[test]
fn resume_binary_repo_comes_from_the_binary_pool_not_the_ebuild_repos() {
    // The resumed `cpv::repo` line names the binary's own repository: local
    // `$PKGDIR` index first, then remote binhosts; a record without `REPO`
    // is `"__unknown__"`, and nothing anywhere is `None`.
    use std::collections::HashMap;
    let record = |cpv: &str, repo: Option<&str>| {
        let mut m = HashMap::new();
        m.insert("CPV".to_string(), cpv.to_string());
        if let Some(r) = repo {
            m.insert("REPO".to_string(), r.to_string());
        }
        m
    };
    let local = portage_repo::BinaryIndex::from_entries(vec![
        record("dev-libs/bin-a-1.0", Some("binhostrepo")),
        record("dev-libs/bin-norepo-1.0", None),
        record("dev-libs/bin-s-1.0", Some("localrepo")),
    ]);
    let here = Path::new("/");
    assert_eq!(
        resume_binary_repo(ResumeBinaryRepoArgs {
            local: &local,
            binrepos: &[],
            root: here,
            category: "dev-libs",
            package: "bin-a",
            version: "1.0"
        }),
        Some("binhostrepo".to_string())
    );
    assert_eq!(
        resume_binary_repo(ResumeBinaryRepoArgs {
            local: &local,
            binrepos: &[],
            root: here,
            category: "dev-libs",
            package: "bin-norepo",
            version: "1.0"
        }),
        Some("__unknown__".to_string())
    );
    assert_eq!(
        resume_binary_repo(ResumeBinaryRepoArgs {
            local: &local,
            binrepos: &[],
            root: here,
            category: "dev-libs",
            package: "missing",
            version: "1.0"
        }),
        None
    );

    // Remote hit through a `file://` binhost the local index lacks.
    let remote_dir = tempdir();
    fs::write(
        remote_dir.join("Packages"),
        "TIMESTAMP: 0\nPACKAGES: 2\n\nCPV: dev-libs/bin-r-2.0\nREPO: remoterepo\n\nCPV: dev-libs/bin-s-1.0\nREPO: remoterepo\n",
    )
    .unwrap();
    let binrepos = vec![portage_profile::BinRepo {
        name: "tmpremote".to_string(),
        sync_uri: format!("file://{}", remote_dir.display()),
        priority: 1,
        location: None,
        verify_signature: false,
        frozen: false,
        fetchcommand: None,
        resumecommand: None,
        getbinpkg_exclude: Vec::new(),
        getbinpkg_include: Vec::new(),
    }];
    assert_eq!(
        resume_binary_repo(ResumeBinaryRepoArgs {
            local: &local,
            binrepos: &binrepos,
            root: here,
            category: "dev-libs",
            package: "bin-r",
            version: "2.0"
        }),
        Some("remoterepo".to_string())
    );
    // The local index shadows the binhost for the same version.
    assert_eq!(
        resume_binary_repo(ResumeBinaryRepoArgs {
            local: &local,
            binrepos: &binrepos,
            root: here,
            category: "dev-libs",
            package: "bin-s",
            version: "1.0"
        }),
        Some("localrepo".to_string())
    );
    let _ = fs::remove_dir_all(&remote_dir);
}

#[test]
fn resume_entry_uses_the_binary_repo_for_binary_entries_only() {
    // `binary_repo` wins for a `Binary` entry, is ignored for an `Ebuild`
    // entry, and `None` keeps the ebuild fallback.
    let bin = resume_entry(ResumeEntryArgs {
        category: "dev-libs",
        package: "bin-pkg",
        version: "2.0",
        source: CandidateSource::Binary,
        repos: &[],
        binary_repo: Some("binhostrepo"),
    });
    assert_eq!(bin.repo_name.as_deref(), Some("binhostrepo"));
    let src = resume_entry(ResumeEntryArgs {
        category: "dev-libs",
        package: "src-pkg",
        version: "1.0",
        source: CandidateSource::Ebuild,
        repos: &[],
        binary_repo: Some("binhostrepo"),
    });
    assert_eq!(src.repo_name, None);
    let fallback = resume_entry(ResumeEntryArgs {
        category: "dev-libs",
        package: "bin-pkg",
        version: "2.0",
        source: CandidateSource::Binary,
        repos: &[],
        binary_repo: None,
    });
    assert_eq!(fallback.repo_name, None);
}

#[test]
fn run_merge_loop_shrinks_the_saved_resume_list_per_successful_merge() {
    // With the full mergelist saved up front, each successful merge removes
    // exactly that entry, so a SIGKILL mid-run leaves the tail and the last
    // merge deletes the key.
    let root = tempdir();
    let entries = vec![
        resume_entry(ResumeEntryArgs {
            category: "dev-libs",
            package: "loop-a",
            version: "1.0",
            source: CandidateSource::Ebuild,
            repos: &[],
            binary_repo: None,
        }),
        resume_entry(ResumeEntryArgs {
            category: "dev-libs",
            package: "loop-b",
            version: "1.0",
            source: CandidateSource::Ebuild,
            repos: &[],
            binary_repo: None,
        }),
        resume_entry(ResumeEntryArgs {
            category: "dev-libs",
            package: "loop-c",
            version: "1.0",
            source: CandidateSource::Ebuild,
            repos: &[],
            binary_repo: None,
        }),
    ];
    let full: Vec<crate::mtimedb::ResumeCpv> =
        entries.iter().map(|e| resume_cpv(e).unwrap()).collect();
    crate::mtimedb::write_resume_list(
        &root,
        &["dev-libs/loop-a"],
        &full,
        &crate::mtimedb::ResumeOpts::default(),
    )
    .unwrap();

    let no_paths = |_: &GraphEntry| None;
    let report = FailReport {
        root: &root,
        source_paths: &no_paths,
        features: String::new(),
        quiet: false,
        background: false,
        quiet_fail: false,
        implicit_iuse: Default::default(),
    };
    run_merge_loop(&entries, false, &report, |_, entry, _| {
        // By the time this entry's own merge runs, every earlier entry
        // has already left the on-disk list.
        let pos = full
            .iter()
            .position(|(_, _, p, _)| p == &entry.package)
            .expect("loop entry is in the saved list");
        let (_, remaining, _) =
            crate::mtimedb::read_resume_list(&root).expect("resume list mid-run");
        assert_eq!(remaining, full[pos..]);
        Ok(())
    })
    .unwrap();

    assert!(crate::mtimedb::read_resume_list(&root).is_none());
    let _ = fs::remove_dir_all(&root);
}

/// One installed `dev-libs/<package>-1` vdb entry under `root`.
fn install_plain(root: &Path, package: &str) {
    let dir = root
        .join("var/db/pkg/dev-libs")
        .join(format!("{package}-1"));
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("SLOT"), "0\n").unwrap();
}

/// The merging `dev-libs/owner-2` whose blocker orders the removal of
/// `dev-libs/old-1`, and that removal row.
fn owner_and_removal() -> Vec<GraphEntry> {
    let mut owner = source_entry(
        "owner",
        PretendOutcome::New {
            version: "2".into(),
        },
    );
    owner.blockers = vec![portage_repo::BlockerConflict {
        atom_str: "!dev-libs/old".into(),
        strong: false,
        matched_category: "dev-libs".into(),
        matched_package: "old".into(),
        matched_version: "1".into(),
        unsolvable: false,
        satisfied_by: Some(portage_repo::BlockerSatisfiedBy::Uninstall {
            cpv: "dev-libs/old-1".into(),
            anchor: ("dev-libs".into(), "owner".into()),
        }),
        tree_scheduled_uninstall: false,
    }];
    let mut removal = source_entry(
        "old",
        PretendOutcome::Uninstall {
            version: "1".into(),
        },
    );
    removal.required_by = vec![("dev-libs".into(), "owner".into())];
    vec![owner, removal]
}

#[test]
fn planned_removals_names_the_package_that_blocked_the_removal() {
    assert_eq!(
        planned_removals(&owner_and_removal()),
        vec![crate::mtimedb::PlannedRemoval {
            cpv: "dev-libs/old-1".into(),
            reason: "blocker".into(),
            by: "dev-libs/owner".into(),
            by_version: "2".into(),
        }]
    );
}

/// The notice is the only use of the record: it says what changed in both
/// directions and stays silent when the two agree or the file has no record.
#[test]
fn planned_removals_notice_speaks_only_when_the_removals_differ() {
    let root = portage_util::TempDir::new("planned-removals-notice");
    install_plain(&root, "gone");
    install_plain(&root, "kept");
    let record = |package: &str| crate::mtimedb::PlannedRemoval {
        cpv: format!("dev-libs/{package}-1"),
        reason: "blocker".into(),
        by: "dev-libs/owner".into(),
        by_version: "2".into(),
    };
    let cause = |package: &str| portage_repo::RemovalCause {
        cpv: format!("dev-libs/{package}-1"),
        orphan: false,
        by: "dev-libs/owner".into(),
        by_version: "2".into(),
    };
    // The same removal: silent.
    let planned = Some(vec![record("gone")]);
    assert!(planned_removals_notice(&root, &planned, &[cause("gone")]).is_empty());
    // No record (an older file): silent, whatever this run removes.
    assert!(planned_removals_notice(&root, &None, &[cause("kept")]).is_empty());
    // A record of no removal is a record: a new removal is news.
    let lines = planned_removals_notice(&root, &Some(Vec::new()), &[cause("kept")]);
    assert_eq!(lines.len(), 1, "{lines:?}");
    // The plan removed `gone`; this run removes nothing.
    let lines = planned_removals_notice(&root, &planned, &[]);
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].contains("original plan removed dev-libs/gone-1"));
    assert!(lines[0].contains("dev-libs/owner-2 no longer blocks it"));
    // This run removes `kept`, which the plan did not.
    let lines = planned_removals_notice(&root, &planned, &[cause("gone"), cause("kept")]);
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].contains("Now also removing dev-libs/kept-1 (blocked by dev-libs/owner-2)"));
    // A planned removal that is already done is no news.
    let done = Some(vec![record("never-installed")]);
    assert!(planned_removals_notice(&root, &done, &[]).is_empty());
}
