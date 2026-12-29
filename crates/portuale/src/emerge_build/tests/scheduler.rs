use super::*;

use portage_fetch::manifest_write::{EntryType, ManifestEntries, hash_file};
use std::collections::{BTreeSet, HashSet};

/// Fix round 1: one failed `-jN` build fires each
/// failure event exactly once. Real `_build_exit`'s failure arm
/// assigns absolutely (`Scheduler.py:1662`, `failed =
/// len(self._failed_pkgs)` -- 1 for a single failure), then drops
/// the freed build slot (`running`, `:1663-1665`): exactly two
/// `>>> Jobs:` lines, ending at `failed == 1`. The pre-fix code
/// fired `job_failed` + `build_finished` twice (once in the `Err`
/// arm, once in the `Some` arm), reaching `failed == 2`. Drives
/// the real scheduler (`run_build_scheduler`) over the `schedbad`
/// fixture (its `src_install` dies) with a caller-owned display,
/// so the counters pin the wiring, not just the display.
#[test]
fn run_build_scheduler_single_failure_counts_failed_exactly_once() {
    let config_root = fixtures_root();
    let repos = find_repos(&config_root).unwrap();
    let root = tempdir();
    let distdir = tempdir();
    let portage_tmpdir = tempdir();

    let bad = source_entry(
        "schedbad",
        PretendOutcome::New {
            version: "1.0".into(),
        },
    );
    let entries = vec![bad];

    let options = ebuild_merge::MergeOptions {
        distdir: distdir.path().to_path_buf(),
        config_root: config_root.clone(),
        ..ebuild_merge::MergeOptions::default()
    };
    let display = StatusDisplay::new(
        StatusMode {
            background: true,
            show_jobs: false,
            verbose_level: 0,
        },
        1,
        crate::color::Colorizer::new(false),
    );
    let policy = mrg_director::LoadAwarePolicy::new(2, None);
    let err = run_build_scheduler(RunBuildSchedulerArgs {
        entries: &entries,
        repos: &repos,
        root: &root,
        portage_tmpdir: &portage_tmpdir,
        options: &options,
        keep_going: false,
        buildpkg: None,
        buildpkg_exclude: &[],
        policy: &policy,
        display: &display,
    })
    .expect_err("schedbad's own failure must fail the run");
    // The `Failed to emerge` block is printed; the error only says so.
    assert!(is_reported_failure(&err.message), "{err}");
    assert_eq!(
        display.jobs_line(),
        ">>> Jobs: 0 of 1 complete, 1 failed                                     "
    );
    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&portage_tmpdir);
}

#[test]
fn system_loadavg_1min_reads_a_plausible_value() {
    // Linux CI: /proc/loadavg exists and its first field is a
    // non-negative float. Anywhere it can't be read, the throttle is
    // simply disabled (0.0), never a stall.
    let la = system_loadavg_1min();
    assert!(la >= 0.0 && la.is_finite(), "{la}");
}

/// A build thread that panics reports a failure for its
/// entry instead of leaving the scheduler waiting forever on its result.
#[test]
fn a_panicking_build_thread_becomes_a_failure_message() {
    let entry = source_entry(
        "schedbad",
        PretendOutcome::New {
            version: "1.0".into(),
        },
    );
    let payload = std::panic::catch_unwind(|| panic!("boom {}", 7)).unwrap_err();
    let msg = super::scheduler::worker_panic_message(&entry, payload);
    assert!(msg.contains("schedbad"), "{msg}");
    assert!(msg.contains("build thread panicked: boom 7"), "{msg}");
}

fn vdb_mtime(root: &std::path::Path, cpv: &str) -> std::time::SystemTime {
    let dir = root.join("var/db/pkg").join(cpv);
    std::fs::metadata(&dir)
        .unwrap_or_else(|e| panic!("{} should exist after the run: {e}", dir.display()))
        .modified()
        .expect("mtime readable")
}

fn scope_options(
    config_root: &std::path::Path,
    system: &[&str],
    scope: crate::pretend::MergeWaitScope,
) -> ebuild_merge::MergeOptions {
    let distdir = tempdir();
    ebuild_merge::MergeOptions {
        distdir: distdir.path().to_path_buf(),
        config_root: config_root.to_path_buf(),
        resolved_config: Some(std::sync::Arc::new(portage_profile::Config {
            system_packages: system.iter().map(|s| s.to_string()).collect(),
            ..portage_profile::Config::default()
        })),
        merge_wait_scope: scope,
        // Pinned premise, not ambient state: without this the run-wide
        // list falls back to the process `$FEATURES`, so an exported
        // `FEATURES=merge-wait` would barrier even the `none` run.
        // `parallel-fetch` is inert here (no `SRC_URI` anywhere).
        features: "parallel-fetch".to_string(),
        ..ebuild_merge::MergeOptions::default()
    }
}

fn scheduler_display(max: usize) -> StatusDisplay {
    StatusDisplay::new(
        StatusMode {
            background: true,
            show_jobs: false,
            verbose_level: 0,
        },
        max,
        crate::color::Colorizer::new(false),
    )
}

/// The `@system` merge lands with the slow one, under `1 merge wait`.
#[test]
fn merge_wait_scope_deep_holds_a_system_merge_until_builds_drain() {
    let config_root = fixtures_root();
    let repos = find_repos(&config_root).unwrap();
    let root = tempdir();
    let portage_tmpdir = tempdir();
    let new = |p: &str| {
        source_entry(
            p,
            PretendOutcome::New {
                version: "1.0".into(),
            },
        )
    };
    let entries = vec![new("schedsys"), new("schedwait")];
    let options = scope_options(
        &config_root,
        &["*dev-libs/schedsys"],
        crate::pretend::MergeWaitScope::Deep,
    );
    let display = scheduler_display(2);
    let policy = mrg_director::LoadAwarePolicy::new(2, None);
    run_build_scheduler(RunBuildSchedulerArgs {
        entries: &entries,
        repos: &repos,
        root: &root,
        portage_tmpdir: &portage_tmpdir,
        options: &options,
        keep_going: false,
        buildpkg: None,
        buildpkg_exclude: &[],
        policy: &policy,
        display: &display,
    })
    .expect("both entries merge");
    assert!(
        vdb_mtime(&root, "dev-libs/schedsys-1.0") > vdb_mtime(&root, "dev-libs/schedwait-1.0"),
        "the system merge lands after the slow build drains"
    );
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&portage_tmpdir);
}

/// A system package merged into a separate target ROOT does not barrier:
/// no running job can see it. `--root-deps` installs build deps into ROOT
/// too, but builds do not use them there.
/// Portage: _emerge/Scheduler.py, _find_system_deps
#[test]
fn merge_wait_does_not_hold_system_packages_in_another_root() {
    let config_root = fixtures_root();
    let repos = find_repos(&config_root).unwrap();
    let root = tempdir();
    let portage_tmpdir = tempdir();
    let new = |p: &str| {
        source_entry(
            p,
            PretendOutcome::New {
                version: "1.0".into(),
            },
        )
    };
    let entries = vec![new("schedsys"), new("schedwait")];
    let mut options = scope_options(
        &config_root,
        &["*dev-libs/schedsys"],
        crate::pretend::MergeWaitScope::Deep,
    );
    options.running_root = Some("/elsewhere-running-root".to_string().into());
    let display = scheduler_display(2);
    let policy = mrg_director::LoadAwarePolicy::new(2, None);
    run_build_scheduler(RunBuildSchedulerArgs {
        entries: &entries,
        repos: &repos,
        root: &root,
        portage_tmpdir: &portage_tmpdir,
        options: &options,
        keep_going: false,
        buildpkg: None,
        buildpkg_exclude: &[],
        policy: &policy,
        display: &display,
    })
    .expect("both entries merge");
    assert!(
        vdb_mtime(&root, "dev-libs/schedsys-1.0") < vdb_mtime(&root, "dev-libs/schedwait-1.0"),
        "an invisible target-root system package merges while the slow build runs"
    );
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&portage_tmpdir);
}

/// Nothing barriers, so the fast system merge lands long before the slow one.
#[test]
fn merge_wait_scope_none_merges_everything_in_parallel() {
    let config_root = fixtures_root();
    let repos = find_repos(&config_root).unwrap();
    let root = tempdir();
    let portage_tmpdir = tempdir();
    let new = |p: &str| {
        source_entry(
            p,
            PretendOutcome::New {
                version: "1.0".into(),
            },
        )
    };
    let entries = vec![new("schedsys"), new("schedwait")];
    let options = scope_options(
        &config_root,
        &["*dev-libs/schedsys"],
        crate::pretend::MergeWaitScope::None,
    );
    let display = scheduler_display(2);
    let policy = mrg_director::LoadAwarePolicy::new(2, None);
    run_build_scheduler(RunBuildSchedulerArgs {
        entries: &entries,
        repos: &repos,
        root: &root,
        portage_tmpdir: &portage_tmpdir,
        options: &options,
        keep_going: false,
        buildpkg: None,
        buildpkg_exclude: &[],
        policy: &policy,
        display: &display,
    })
    .expect("both entries merge");
    assert!(
        vdb_mtime(&root, "dev-libs/schedsys-1.0") < vdb_mtime(&root, "dev-libs/schedwait-1.0"),
        "without a barrier the fast merge lands first"
    );
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&portage_tmpdir);
}

/// `schedcycb` installs before `schedcyca` (rc 0). Before the fix portuale
/// merged nothing here: every build waited on a merge that could never start.
#[test]
fn cycle_post_merge_dep_does_not_gate_the_build() {
    use portage_repo::{DepEdge, DepPriority};
    let edge = |package: &str, key: u8, priority: DepPriority| DepEdge {
        atom: format!("dev-libs/{package}"),
        evaluated: format!("dev-libs/{package}"),
        category: "dev-libs".into(),
        package: package.into(),
        priority,
        disjunctive: false,
        alt: None,
        key,
        walk_chosen: false,
    };
    let mut a = source_entry(
        "schedcyca",
        PretendOutcome::New {
            version: "1.0".into(),
        },
    );
    a.deps = vec![edge(
        "schedcycb",
        0,
        DepPriority {
            runtime: true,
            ..DepPriority::default()
        },
    )];
    a.required_by = vec![("dev-libs".into(), "schedcycb".into())];
    let mut b = source_entry(
        "schedcycb",
        PretendOutcome::New {
            version: "1.0".into(),
        },
    );
    b.deps = vec![edge(
        "schedcyca",
        2,
        DepPriority {
            runtime_post: true,
            ..DepPriority::default()
        },
    )];
    b.required_by = vec![("dev-libs".into(), "schedcyca".into())];
    let entries = vec![a, b];
    let config_root = fixtures_root();
    let repos = find_repos(&config_root).unwrap();
    let root = tempdir();
    let distdir = tempdir();
    let portage_tmpdir = tempdir();
    let options = ebuild_merge::MergeOptions {
        distdir: distdir.path().to_path_buf(),
        config_root: config_root.clone(),
        ..ebuild_merge::MergeOptions::default()
    };
    let display = scheduler_display(2);
    let policy = mrg_director::LoadAwarePolicy::new(2, None);
    run_build_scheduler(RunBuildSchedulerArgs {
        entries: &entries,
        repos: &repos,
        root: &root,
        portage_tmpdir: &portage_tmpdir,
        options: &options,
        keep_going: false,
        buildpkg: None,
        buildpkg_exclude: &[],
        policy: &policy,
        display: &display,
    })
    .expect("the cycle merges");
    assert!(
        vdb_mtime(&root, "dev-libs/schedcycb-1.0") < vdb_mtime(&root, "dev-libs/schedcyca-1.0"),
        "the post-merge edge breaks the cycle: cycb first, like Portage"
    );
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&portage_tmpdir);
}

/// A rebuild trigger is not a dependency. `schedcycb` (a reinstall caused by
/// `schedcyca`'s slot-operator change) lists `schedcyca` in its `required_by`
/// while `schedcyca` has no dependency on it, so the plan has one real edge,
/// `schedcycb -> schedcyca`. Reading the trigger as a second edge made the two
/// wait on each other: nothing was built and the run ended with rc 0
/// (seed-desk run 2026-11-25, `quazip` / `qmapshack`). Property: the build
/// order of the printed plan holds and every entry of the plan lands.
#[test]
fn a_rebuild_trigger_does_not_make_the_dependency_wait_for_its_dependent() {
    use portage_repo::{DepEdge, DepPriority};
    let edge = |package: &str| DepEdge {
        atom: format!("dev-libs/{package}"),
        evaluated: format!("dev-libs/{package}"),
        category: "dev-libs".into(),
        package: package.into(),
        priority: DepPriority {
            runtime: true,
            ..DepPriority::default()
        },
        disjunctive: false,
        alt: None,
        key: 0,
        walk_chosen: false,
    };
    let new = |package: &str| {
        source_entry(
            package,
            PretendOutcome::New {
                version: "1.0".into(),
            },
        )
    };
    let mut lib = new("schedcyca");
    lib.required_by = vec![("dev-libs".into(), "schedcycb".into())];
    let mut consumer = new("schedcycb");
    consumer.deps = vec![edge("schedcyca")];
    consumer.required_by = vec![("dev-libs".into(), "schedcyca".into())];
    let entries = vec![lib, consumer];
    let config_root = fixtures_root();
    let repos = find_repos(&config_root).unwrap();
    let root = tempdir();
    let distdir = tempdir();
    let portage_tmpdir = tempdir();
    let options = ebuild_merge::MergeOptions {
        distdir: distdir.path().to_path_buf(),
        config_root: config_root.clone(),
        ..ebuild_merge::MergeOptions::default()
    };
    let display = scheduler_display(2);
    let policy = mrg_director::LoadAwarePolicy::new(2, None);
    run_build_scheduler(RunBuildSchedulerArgs {
        entries: &entries,
        repos: &repos,
        root: &root,
        portage_tmpdir: &portage_tmpdir,
        options: &options,
        keep_going: true,
        buildpkg: None,
        buildpkg_exclude: &[],
        policy: &policy,
        display: &display,
    })
    .expect("both entries merge");
    assert!(
        vdb_mtime(&root, "dev-libs/schedcyca-1.0") < vdb_mtime(&root, "dev-libs/schedcycb-1.0"),
        "the dependency merges before its dependent"
    );
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&portage_tmpdir);
}

/// A package whose `required_by` names itself (it builds with its installed
/// version) must still be dispatched, not wait on itself forever.
#[test]
fn a_package_that_requires_itself_does_not_wait_on_itself() {
    let mut selfish = source_entry(
        "schedcyca",
        PretendOutcome::New {
            version: "1.0".into(),
        },
    );
    selfish.required_by = vec![("dev-libs".into(), "schedcyca".into())];
    let entries = vec![selfish];
    let config_root = fixtures_root();
    let repos = find_repos(&config_root).unwrap();
    let root = tempdir();
    let distdir = tempdir();
    let portage_tmpdir = tempdir();
    let options = ebuild_merge::MergeOptions {
        distdir: distdir.path().to_path_buf(),
        config_root: config_root.clone(),
        ..ebuild_merge::MergeOptions::default()
    };
    let display = scheduler_display(1);
    let policy = mrg_director::LoadAwarePolicy::new(1, None);
    run_build_scheduler(RunBuildSchedulerArgs {
        entries: &entries,
        repos: &repos,
        root: &root,
        portage_tmpdir: &portage_tmpdir,
        options: &options,
        keep_going: true,
        buildpkg: None,
        buildpkg_exclude: &[],
        policy: &policy,
        display: &display,
    })
    .expect("the entry merges");
    let _ = vdb_mtime(&root, "dev-libs/schedcyca-1.0");
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&portage_tmpdir);
}

/// The same self-requiring package next to a failing build under
/// `--keep-going`: the failure must not leave the toolchain row unstarted.
#[test]
fn a_self_requiring_package_still_merges_beside_a_failed_build() {
    let bad = source_entry(
        "schedbad",
        PretendOutcome::New {
            version: "1.0".into(),
        },
    );
    let mut selfish = source_entry(
        "schedcyca",
        PretendOutcome::New {
            version: "1.0".into(),
        },
    );
    selfish.required_by = vec![("dev-libs".into(), "schedcyca".into())];
    let entries = vec![bad, selfish];
    let config_root = fixtures_root();
    let repos = find_repos(&config_root).unwrap();
    let root = tempdir();
    let distdir = tempdir();
    let portage_tmpdir = tempdir();
    let options = ebuild_merge::MergeOptions {
        distdir: distdir.path().to_path_buf(),
        config_root: config_root.clone(),
        ..ebuild_merge::MergeOptions::default()
    };
    let display = scheduler_display(2);
    let policy = mrg_director::LoadAwarePolicy::new(1, None);
    let result = run_build_scheduler(RunBuildSchedulerArgs {
        entries: &entries,
        repos: &repos,
        root: &root,
        portage_tmpdir: &portage_tmpdir,
        options: &options,
        keep_going: true,
        buildpkg: None,
        buildpkg_exclude: &[],
        policy: &policy,
        display: &display,
    });
    assert!(
        result.is_err(),
        "schedbad's failure must be reported: {result:?}"
    );
    let _ = vdb_mtime(&root, "dev-libs/schedcyca-1.0");
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&portage_tmpdir);
}

/// Each package's pretend block replays whole, in merge-list order.
#[test]
fn pkg_pretend_replays_in_merge_list_order() {
    let config_root = fixtures_root();
    let repos = find_repos(&config_root).unwrap();
    let root = tempdir();
    let distdir = tempdir();
    let portage_tmpdir = tempdir();
    let new = |p: &str| {
        source_entry(
            p,
            PretendOutcome::New {
                version: "1.0".into(),
            },
        )
    };
    let entries = [new("schedppa"), new("schedppb")];
    let options = ebuild_merge::MergeOptions {
        distdir: distdir.path().to_path_buf(),
        config_root: config_root.clone(),
        ..ebuild_merge::MergeOptions::default()
    };
    let mut replay: Vec<u8> = Vec::new();
    let wrapped: Vec<SourcePretendEntry<'_>> = entries
        .iter()
        .map(|entry| SourcePretendEntry {
            entry,
            repos: &repos,
            root: &root,
            portage_tmpdir: &portage_tmpdir,
            options: &options,
        })
        .collect();
    let failures = run_pretend_pass(RunPretendPassArgs {
        entries: &wrapped,
        jobs: 2,
        replay: &mut replay,
    });
    assert!(failures.is_empty(), "{failures:?}");
    let text = String::from_utf8_lossy(&replay);
    let a = text
        .find("SCHED-PRETEND schedppa")
        .expect("ppa's block replays");
    let b = text
        .find("SCHED-PRETEND schedppb")
        .expect("ppb's block replays");
    assert!(a < b, "merge-list order, not finish order:\n{text}");
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&portage_tmpdir);
}

/// A dying `pkg_pretend` reports the run and never starts a build: the
/// slow entry's build log is never even opened.
#[test]
fn pkg_pretend_failure_aborts_before_anything_builds() {
    let config_root = fixtures_root();
    let repos = find_repos(&config_root).unwrap();
    let root = tempdir();
    let distdir = tempdir();
    let portage_tmpdir = tempdir();
    let new = |p: &str| {
        source_entry(
            p,
            PretendOutcome::New {
                version: "1.0".into(),
            },
        )
    };
    let entries = vec![new("schedppfail"), new("schedwait")];
    let options = ebuild_merge::MergeOptions {
        distdir: distdir.path().to_path_buf(),
        config_root: config_root.clone(),
        ..ebuild_merge::MergeOptions::default()
    };
    let display = scheduler_display(2);
    let policy = mrg_director::LoadAwarePolicy::new(2, None);
    let err = run_build_scheduler(RunBuildSchedulerArgs {
        entries: &entries,
        repos: &repos,
        root: &root,
        portage_tmpdir: &portage_tmpdir,
        options: &options,
        keep_going: false,
        buildpkg: None,
        buildpkg_exclude: &[],
        policy: &policy,
        display: &display,
    })
    .expect_err("a dying pretend fails the run");
    assert!(is_reported_failure(&err.message), "{err}");
    assert!(
        !root.join("var/db/pkg/dev-libs/schedppfail-1.0").exists(),
        "nothing merges after a pretend failure"
    );
    assert!(
        !root.join("var/db/pkg/dev-libs/schedwait-1.0").exists(),
        "the slow entry never builds"
    );
    assert!(
        !portage_tmpdir
            .join("portage/dev-libs/schedwait-1.0/temp/build.log")
            .exists(),
        "the slow entry's build never starts"
    );
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&portage_tmpdir);
}

/// Oracle: `07-system-closure.portage.*` — under `system`, a runtime-only
/// reachable package merges in parallel while the `@system` member waits.
#[test]
fn merge_wait_scope_system_holds_only_system_members() {
    let config_root = fixtures_root();
    let repos = find_repos(&config_root).unwrap();
    let root = tempdir();
    let portage_tmpdir = tempdir();
    let new = |p: &str| {
        source_entry(
            p,
            PretendOutcome::New {
                version: "1.0".into(),
            },
        )
    };
    // `schedsys` is the `@system` member here; `schedwait` is reachable
    // from nothing and only slows the run down.
    let entries = vec![new("schedsys"), new("schedwait")];
    let options = scope_options(
        &config_root,
        &["*dev-libs/schedsys"],
        crate::pretend::MergeWaitScope::System,
    );
    let display = scheduler_display(2);
    let policy = mrg_director::LoadAwarePolicy::new(2, None);
    run_build_scheduler(RunBuildSchedulerArgs {
        entries: &entries,
        repos: &repos,
        root: &root,
        portage_tmpdir: &portage_tmpdir,
        options: &options,
        keep_going: false,
        buildpkg: None,
        buildpkg_exclude: &[],
        policy: &policy,
        display: &display,
    })
    .expect("both entries merge");
    assert!(
        vdb_mtime(&root, "dev-libs/schedsys-1.0") > vdb_mtime(&root, "dev-libs/schedwait-1.0"),
        "the system merge lands after the slow build drains"
    );
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&portage_tmpdir);
}

/// Portage queues every finished gated merge and drains the queue in
/// build-finish order: `_build_exit` appends unconditionally
/// (`Scheduler.py:1833-1836`) and `_schedule_tasks` moves the whole queue
/// to the merge queue once no job and no merge runs
/// (`Scheduler.py:2245-2280`). Two gated entries where the slow one
/// finishes last must still land second: before the fix the last finisher
/// skipped the queue (`in_flight == 0`) and landed first.
#[test]
fn gated_merges_land_in_finish_order() {
    let config_root = fixtures_root();
    let repos = find_repos(&config_root).unwrap();
    let root = tempdir();
    let portage_tmpdir = tempdir();
    let new = |p: &str| {
        source_entry(
            p,
            PretendOutcome::New {
                version: "1.0".into(),
            },
        )
    };
    // Both gated through the deep-system set; `schedwait` sleeps 8 s so it
    // always finishes (and, before the fix, lands) last.
    let entries = vec![new("schedsys"), new("schedwait")];
    let options = scope_options(
        &config_root,
        &["*dev-libs/schedsys", "*dev-libs/schedwait"],
        crate::pretend::MergeWaitScope::Deep,
    );
    let display = scheduler_display(2);
    let policy = mrg_director::LoadAwarePolicy::new(2, None);
    run_build_scheduler(RunBuildSchedulerArgs {
        entries: &entries,
        repos: &repos,
        root: &root,
        portage_tmpdir: &portage_tmpdir,
        options: &options,
        keep_going: false,
        buildpkg: None,
        buildpkg_exclude: &[],
        policy: &policy,
        display: &display,
    })
    .expect("both entries merge");
    assert!(
        vdb_mtime(&root, "dev-libs/schedsys-1.0") < vdb_mtime(&root, "dev-libs/schedwait-1.0"),
        "finish order is land order, even for the last finisher"
    );
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&portage_tmpdir);
}

/// Portage moves the whole merge-wait queue to the merge queue in one pass
/// (`Scheduler.py:2255-2280`) and holds new builds until the moved merges
/// installed (`_merge_wait_scheduled`, `Scheduler.py:2471`): a build freed
/// by the first landed merge still waits for the rest of the queue. Three
/// gated entries (`schedwait` slowest, so it always finishes last) plus a
/// fourth depending on the first: before the fix the slow finisher skipped
/// the queue and landed ahead of the earlier two.
#[test]
fn queued_merges_land_before_a_freed_dependent_builds() {
    use portage_repo::{DepEdge, DepPriority};
    let config_root = fixtures_root();
    let repos = find_repos(&config_root).unwrap();
    let root = tempdir();
    let portage_tmpdir = tempdir();
    let new = |p: &str| {
        source_entry(
            p,
            PretendOutcome::New {
                version: "1.0".into(),
            },
        )
    };
    let edge = |package: &str| DepEdge {
        atom: format!("dev-libs/{package}"),
        evaluated: format!("dev-libs/{package}"),
        category: "dev-libs".into(),
        package: package.into(),
        priority: DepPriority {
            runtime: true,
            ..DepPriority::default()
        },
        disjunctive: false,
        alt: None,
        key: 0,
        walk_chosen: false,
    };
    let mut first = new("schedsys");
    first.required_by = vec![("dev-libs".into(), "schedleaf-a".into())];
    let mut leaf = new("schedleaf-a");
    leaf.deps = vec![edge("schedsys")];
    let entries = vec![first, new("schedok"), new("schedwait"), leaf];
    let options = scope_options(
        &config_root,
        &[
            "*dev-libs/schedsys",
            "*dev-libs/schedok",
            "*dev-libs/schedwait",
        ],
        crate::pretend::MergeWaitScope::Deep,
    );
    let display = scheduler_display(4);
    let policy = mrg_director::LoadAwarePolicy::new(3, None);
    run_build_scheduler(RunBuildSchedulerArgs {
        entries: &entries,
        repos: &repos,
        root: &root,
        portage_tmpdir: &portage_tmpdir,
        options: &options,
        keep_going: false,
        buildpkg: None,
        buildpkg_exclude: &[],
        policy: &policy,
        display: &display,
    })
    .expect("all entries merge");
    let slow = vdb_mtime(&root, "dev-libs/schedwait-1.0");
    assert!(
        vdb_mtime(&root, "dev-libs/schedsys-1.0") < slow,
        "the first finisher lands before the slow last finisher"
    );
    assert!(
        vdb_mtime(&root, "dev-libs/schedok-1.0") < slow,
        "the second finisher lands before the slow last finisher"
    );
    // Post-merge clean removes `${T}/build.log`, so the freed dependent's
    // start is pinned through its merge instead: it lands after the whole
    // queue it was freed by.
    let leaf = vdb_mtime(&root, "dev-libs/schedleaf-a-1.0");
    for cpv in [
        "dev-libs/schedsys-1.0",
        "dev-libs/schedok-1.0",
        "dev-libs/schedwait-1.0",
    ] {
        assert!(
            vdb_mtime(&root, cpv) < leaf,
            "the freed dependent merges only after the whole queue landed"
        );
    }
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&portage_tmpdir);
}

/// Portage holds unrelated builds while a system package waits on unmerged
/// runtime deps: the system merge start records the still-unmerged runtime
/// child, no new build starts while another runs, and the child's landing
/// reopens dispatch.
/// Portage: _emerge/Scheduler.py, _system_merge_started
#[test]
fn unrelated_build_waits_for_system_runtime_deps() {
    use portage_repo::{DepEdge, DepPriority};
    let runtime = |package: &str| DepEdge {
        atom: format!("dev-libs/{package}"),
        evaluated: format!("dev-libs/{package}"),
        category: "dev-libs".into(),
        package: package.into(),
        priority: DepPriority {
            runtime: true,
            ..DepPriority::default()
        },
        disjunctive: false,
        alt: None,
        key: 0,
        walk_chosen: false,
    };
    let runtime_post = |package: &str| DepEdge {
        atom: format!("dev-libs/{package}"),
        evaluated: format!("dev-libs/{package}"),
        category: "dev-libs".into(),
        package: package.into(),
        priority: DepPriority {
            runtime_post: true,
            ..DepPriority::default()
        },
        disjunctive: false,
        alt: None,
        key: 2,
        walk_chosen: false,
    };
    let new = |p: &str| {
        source_entry(
            p,
            PretendOutcome::New {
                version: "1.0".into(),
            },
        )
    };
    // S is the system package with an unmerged runtime child X (a cycle
    // broken the way the merge order breaks it: S's post-merge edge does not
    // gate its own build, X's runtime edge gates X's); U is unrelated.
    let mut s = new("schedsys");
    s.deps = vec![runtime_post("schedwait")];
    s.required_by = vec![
        ("dev-libs".into(), "schedwait".into()),
        ("dev-libs".into(), "schedok".into()),
    ];
    let mut x = new("schedwait");
    x.deps = vec![runtime("schedsys")];
    x.required_by = vec![("dev-libs".into(), "schedsys".into())];
    let mut u = new("schedok");
    u.deps = vec![runtime("schedsys")];
    let entries = vec![s, x, u];
    let (si, xi) = (0usize, 1usize);
    // The dispatch loop's own inversion: `d`'s `required_by` names the
    // entries depending on `d`.
    let deps: Vec<HashSet<usize>> = vec![
        [xi].into_iter().collect(),
        [si].into_iter().collect(),
        [si].into_iter().collect(),
    ];
    let slash = Path::new("/");
    // S landed on `/` with X still to merge: X is recorded, U is not.
    let merged: HashSet<usize> = [si].into_iter().collect();
    let held = unsatisfied_system_runtime_deps(UnsatisfiedSystemDepsArgs {
        entries: &entries,
        deps: &deps,
        system_idx: si,
        merged: &merged,
        root: slash,
        forced: false,
    });
    assert_eq!(held, [xi].into_iter().collect());
    // While a build runs, nothing new starts; the idle build keeps forward
    // progress, and an empty set never holds.
    assert!(system_deps_hold_new_builds(1, &held));
    assert!(!system_deps_hold_new_builds(0, &held));
    assert!(!system_deps_hold_new_builds(1, &BTreeSet::new()));
    // X landing drains the set and reopens dispatch.
    let merged: HashSet<usize> = [si, xi].into_iter().collect();
    let held = unsatisfied_system_runtime_deps(UnsatisfiedSystemDepsArgs {
        entries: &entries,
        deps: &deps,
        system_idx: si,
        merged: &merged,
        root: slash,
        forced: false,
    });
    assert!(held.is_empty());
    assert!(!system_deps_hold_new_builds(1, &held));
}

/// Off `/` the set stays empty, so a freed unrelated build starts at once.
/// Portage skips the whole registration there.
#[test]
fn system_deps_gate_skipped_off_root() {
    use portage_repo::{DepEdge, DepPriority};
    let runtime = |package: &str| DepEdge {
        atom: format!("dev-libs/{package}"),
        evaluated: format!("dev-libs/{package}"),
        category: "dev-libs".into(),
        package: package.into(),
        priority: DepPriority {
            runtime: true,
            ..DepPriority::default()
        },
        disjunctive: false,
        alt: None,
        key: 0,
        walk_chosen: false,
    };
    let runtime_post = |package: &str| DepEdge {
        atom: format!("dev-libs/{package}"),
        evaluated: format!("dev-libs/{package}"),
        category: "dev-libs".into(),
        package: package.into(),
        priority: DepPriority {
            runtime_post: true,
            ..DepPriority::default()
        },
        disjunctive: false,
        alt: None,
        key: 2,
        walk_chosen: false,
    };
    let new = |p: &str| {
        source_entry(
            p,
            PretendOutcome::New {
                version: "1.0".into(),
            },
        )
    };
    // S is the system package, X its slow runtime child, U an unrelated
    // build freed by S's landing. If the `/` check broke, U would wait
    // behind the slow X and land after it.
    let mut s = new("schedsys");
    s.deps = vec![runtime_post("schedwait")];
    s.required_by = vec![
        ("dev-libs".into(), "schedwait".into()),
        ("dev-libs".into(), "schedok".into()),
    ];
    let mut x = new("schedwait");
    x.deps = vec![runtime("schedsys")];
    x.required_by = vec![("dev-libs".into(), "schedsys".into())];
    let mut u = new("schedok");
    u.deps = vec![runtime("schedsys")];
    let entries = vec![s, x, u];
    let (si, xi) = (0usize, 1usize);
    let deps: Vec<HashSet<usize>> = vec![
        [xi].into_iter().collect(),
        [si].into_iter().collect(),
        [si].into_iter().collect(),
    ];
    let config_root = fixtures_root();
    let repos = find_repos(&config_root).unwrap();
    let root = tempdir();
    let portage_tmpdir = tempdir();
    // The same landing that records X on `/` records nothing here.
    let merged: HashSet<usize> = [si].into_iter().collect();
    let held = unsatisfied_system_runtime_deps(UnsatisfiedSystemDepsArgs {
        entries: &entries,
        deps: &deps,
        system_idx: si,
        merged: &merged,
        root: &root,
        forced: false,
    });
    assert!(held.is_empty(), "{held:?}");
    let options = scope_options(
        &config_root,
        &["*dev-libs/schedsys"],
        crate::pretend::MergeWaitScope::Deep,
    );
    let display = scheduler_display(2);
    let policy = mrg_director::LoadAwarePolicy::new(2, None);
    run_build_scheduler(RunBuildSchedulerArgs {
        entries: &entries,
        repos: &repos,
        root: &root,
        portage_tmpdir: &portage_tmpdir,
        options: &options,
        keep_going: false,
        buildpkg: None,
        buildpkg_exclude: &[],
        policy: &policy,
        display: &display,
    })
    .expect("all entries merge");
    assert!(
        vdb_mtime(&root, "dev-libs/schedok-1.0") < vdb_mtime(&root, "dev-libs/schedwait-1.0"),
        "U starts at once instead of waiting behind the slow X"
    );
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&portage_tmpdir);
}

/// A system package still goes to the merge-wait queue with merge-wait off:
/// S's merge lands only after the slow unrelated build drains, even though
/// no feature holds it.
/// Portage: _emerge/Scheduler.py, _build_exit
#[test]
fn system_package_waits_even_without_merge_wait() {
    use portage_repo::{DepEdge, DepPriority};
    let runtime = |package: &str| DepEdge {
        atom: format!("dev-libs/{package}"),
        evaluated: format!("dev-libs/{package}"),
        category: "dev-libs".into(),
        package: package.into(),
        priority: DepPriority {
            runtime: true,
            ..DepPriority::default()
        },
        disjunctive: false,
        alt: None,
        key: 0,
        walk_chosen: false,
    };
    let runtime_post = |package: &str| DepEdge {
        atom: format!("dev-libs/{package}"),
        evaluated: format!("dev-libs/{package}"),
        category: "dev-libs".into(),
        package: package.into(),
        priority: DepPriority {
            runtime_post: true,
            ..DepPriority::default()
        },
        disjunctive: false,
        alt: None,
        key: 2,
        walk_chosen: false,
    };
    let new = |p: &str| {
        source_entry(
            p,
            PretendOutcome::New {
                version: "1.0".into(),
            },
        )
    };
    // S is the `@system` member with an unmerged runtime child X; U is a
    // slow unrelated build. `scope_options` pins `FEATURES` without
    // merge-wait, so only the system bit can queue S.
    let mut s = new("schedsys");
    s.deps = vec![runtime_post("schedok")];
    s.required_by = vec![("dev-libs".into(), "schedok".into())];
    let mut x = new("schedok");
    x.deps = vec![runtime("schedsys")];
    x.required_by = vec![("dev-libs".into(), "schedsys".into())];
    let u = new("schedwait");
    let entries = vec![s, x, u];
    let config_root = fixtures_root();
    let repos = find_repos(&config_root).unwrap();
    let root = tempdir();
    let portage_tmpdir = tempdir();
    let options = scope_options(
        &config_root,
        &["*dev-libs/schedsys"],
        crate::pretend::MergeWaitScope::Deep,
    );
    let display = scheduler_display(2);
    let policy = mrg_director::LoadAwarePolicy::new(2, None);
    run_build_scheduler(RunBuildSchedulerArgs {
        entries: &entries,
        repos: &repos,
        root: &root,
        portage_tmpdir: &portage_tmpdir,
        options: &options,
        keep_going: false,
        buildpkg: None,
        buildpkg_exclude: &[],
        policy: &policy,
        display: &display,
    })
    .expect("all entries merge");
    assert!(
        vdb_mtime(&root, "dev-libs/schedsys-1.0") > vdb_mtime(&root, "dev-libs/schedwait-1.0"),
        "the system merge waits for the slow build to drain, without merge-wait"
    );
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&portage_tmpdir);
}

/// A `package.env` `FEATURES=merge-wait` holds one package's merge even
/// when the run-wide list (and the scope) would let it through.
/// Portage: `_build_exit`, `"merge-wait" in build.settings.features`.
#[test]
fn package_env_merge_wait_holds_one_packages_merge() {
    let config_root = fixtures_root();
    let repos = find_repos(&config_root).unwrap();
    let root = tempdir();
    let portage_tmpdir = tempdir();
    let new = |p: &str| {
        source_entry(
            p,
            PretendOutcome::New {
                version: "1.0".into(),
            },
        )
    };
    let entries = vec![new("schedsys"), new("schedwait")];
    let mut options = scope_options(&config_root, &[], crate::pretend::MergeWaitScope::None);
    options.package_env_vars = vec![(
        "dev-libs/schedsys".to_string(),
        vec![("FEATURES".to_string(), "merge-wait".to_string())],
    )];
    let display = scheduler_display(2);
    let policy = mrg_director::LoadAwarePolicy::new(2, None);
    run_build_scheduler(RunBuildSchedulerArgs {
        entries: &entries,
        repos: &repos,
        root: &root,
        portage_tmpdir: &portage_tmpdir,
        options: &options,
        keep_going: false,
        buildpkg: None,
        buildpkg_exclude: &[],
        policy: &policy,
        display: &display,
    })
    .expect("both entries merge");
    assert!(
        vdb_mtime(&root, "dev-libs/schedsys-1.0") > vdb_mtime(&root, "dev-libs/schedwait-1.0"),
        "the package.env merge-wait holds schedsys past the slow build"
    );
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&portage_tmpdir);
}

/// A pass entry that runs no ebuild: the runner's scheduling, logging
/// and replay are pinned without phases.
struct FakePretendEntry<'a> {
    entry: GraphEntry,
    log_dir: PathBuf,
    shared: &'a FakeShared,
    /// When set, the pretend fails unless the replay sink already holds
    /// this marker: pins live replay at one job (seen) and buffering
    /// above one job (never seen mid-run).
    need: Option<&'static str>,
    /// When set, the pretend writes its log and then fails: pins that a
    /// failing entry's output still replays before the failure records.
    fail: bool,
    /// How long the pretend waits for a second entry to be in flight.
    delay: std::time::Duration,
}

/// The knobs every fake entry of one pass shares: the event record, the
/// live-concurrency counters and the replay sink a later entry can read.
#[derive(Default)]
struct FakeShared {
    events: std::sync::Mutex<Vec<String>>,
    in_flight: std::sync::atomic::AtomicUsize,
    max_concurrent: std::sync::atomic::AtomicUsize,
    sink: FakeSink,
}

/// A replay sink a fake entry can read back mid-pass.
#[derive(Clone, Default)]
struct FakeSink(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

impl std::io::Write for FakeSink {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl PretendEntry for FakePretendEntry<'_> {
    fn entry(&self) -> &GraphEntry {
        &self.entry
    }
    fn needs_pretend(&self) -> bool {
        true
    }
    fn entry_tmpdir(&self) -> Result<PathBuf, String> {
        Ok(self.log_dir.clone())
    }
    fn run_pretend(&self) -> PretendRun {
        use std::sync::atomic::Ordering;
        let name = self.entry.package.clone();
        self.shared
            .events
            .lock()
            .unwrap()
            .push(format!("start-{name}"));
        let running = self.shared.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
        self.shared
            .max_concurrent
            .fetch_max(running, Ordering::SeqCst);
        if let Some(need) = self.need {
            let sink = self.shared.sink.0.lock().unwrap();
            let seen = String::from_utf8_lossy(&sink);
            if !seen.contains(need) {
                self.shared.in_flight.fetch_sub(1, Ordering::SeqCst);
                return PretendRun {
                    log: None,
                    result: Err(format!(
                        "{name}: started before the previous output replayed"
                    )),
                };
            }
        }
        // Wait (up to `delay`) until a second entry has been in flight. Every
        // entry waits, so the overlap shows up whichever thread the
        // scheduler runs first on a loaded machine.
        let deadline = std::time::Instant::now() + self.delay;
        while self.shared.max_concurrent.load(Ordering::SeqCst) < 2
            && std::time::Instant::now() < deadline
        {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let log = self.log_dir.join(format!("{name}.pretend.log"));
        fs::create_dir_all(&self.log_dir).unwrap();
        fs::write(
            &log,
            format!(">>> Running pre-merge checks for dev-libs/{name}-1.0\noutput-{name}\n"),
        )
        .unwrap();
        self.shared
            .events
            .lock()
            .unwrap()
            .push(format!("logged-{name}:{}", log.display()));
        self.shared
            .events
            .lock()
            .unwrap()
            .push(format!("finish-{name}"));
        self.shared.in_flight.fetch_sub(1, Ordering::SeqCst);
        // A failing pretend still hands back its log: the runner replays
        // the buffered output before recording the failure.
        if self.fail {
            return PretendRun {
                log: Some(log),
                result: Err(format!("{name}: pkg_pretend failed (1)")),
            };
        }
        PretendRun {
            log: Some(log),
            result: Ok(()),
        }
    }
}

fn fake_entries<'a>(
    names: &[&str],
    log_root: &Path,
    shared: &'a FakeShared,
    delay: std::time::Duration,
) -> Vec<FakePretendEntry<'a>> {
    names
        .iter()
        .map(|name| FakePretendEntry {
            entry: source_entry(
                name,
                PretendOutcome::New {
                    version: "1.0".into(),
                },
            ),
            // The `${T}` mirror the actual run composes into.
            log_dir: log_root.join(format!("portage/dev-libs/{name}-1.0/temp")),
            shared,
            need: None,
            fail: false,
            delay,
        })
        .collect()
}

/// Portage creates each buffered pretend log with `tempfile.mkstemp` in
/// the package's `${T}` (`Scheduler.py:1290`), never at a predictable
/// path: the old `$PORTAGE_TMPDIR/pretend-<pid>-<idx>.log` file (written
/// with a truncating, symlink-following `fs::write` as root in a
/// world-writable directory) let a planted symlink redirect the write.
/// After the pass the sentinel is unchanged, every log is a fresh file
/// under its entry's `${T}` with Portage's `.pretend.log` suffix, and no
/// regular file appears at an old predictable path.
#[test]
fn pretend_pass_ignores_a_planted_symlink_and_logs_o_excl_under_t() {
    let portage_tmpdir = tempdir();
    let sentinel = portage_tmpdir.join("sentinel.txt");
    fs::write(&sentinel, "untouched\n").unwrap();
    let pid = std::process::id();
    for idx in 0..2 {
        std::os::unix::fs::symlink(
            &sentinel,
            portage_tmpdir.join(format!("pretend-{pid}-{idx}.log")),
        )
        .unwrap();
    }
    let shared = FakeShared::default();
    let entries = fake_entries(
        &["ppfa", "ppfb"],
        &portage_tmpdir,
        &shared,
        std::time::Duration::ZERO,
    );
    let mut replay: Vec<u8> = Vec::new();
    let failures = run_pretend_pass(RunPretendPassArgs {
        entries: &entries,
        jobs: 2,
        replay: &mut replay,
    });
    assert!(failures.is_empty(), "{failures:?}");
    assert_eq!(
        fs::read_to_string(&sentinel).unwrap(),
        "untouched\n",
        "the planted link was never followed"
    );
    for idx in 0..2 {
        let link = portage_tmpdir.join(format!("pretend-{pid}-{idx}.log"));
        assert!(
            fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink(),
            "the old predictable path is still the planted link: {}",
            link.display()
        );
    }
    let events = shared.events.lock().unwrap();
    for name in ["ppfa", "ppfb"] {
        let logged = events
            .iter()
            .find_map(|e| e.strip_prefix(&format!("logged-{name}:")))
            .unwrap_or_else(|| panic!("{name} logged to a capture file"));
        let logged = PathBuf::from(logged);
        let t_dir = portage_tmpdir.join(format!("portage/dev-libs/{name}-1.0/temp"));
        assert!(
            logged.starts_with(&t_dir),
            "{name} logged under its ${{T}}: {}",
            logged.display()
        );
        assert!(
            logged
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.ends_with(".pretend.log")),
            "{name} log carries Portage's suffix: {}",
            logged.display()
        );
        assert!(
            logged.parent() != Some(portage_tmpdir.path()),
            "{name} log is not at the old predictable path: {}",
            logged.display()
        );
        assert!(!logged.exists(), "the replayed log is removed");
    }
    // Nothing but the two planted links matches the old name shape.
    for dir_entry in fs::read_dir(&portage_tmpdir).unwrap() {
        let dir_entry = dir_entry.unwrap();
        let file_name = dir_entry.file_name();
        let file_name = file_name.to_str().unwrap();
        if file_name.starts_with("pretend-") {
            assert!(
                dir_entry.file_type().unwrap().is_symlink(),
                "no new regular pretend log: {file_name}"
            );
        }
    }
    let text = String::from_utf8_lossy(&replay);
    let fa = text
        .find(">>> Running pre-merge checks for dev-libs/ppfa-1.0\noutput-ppfa\n")
        .expect("ppfa's block replays whole");
    let fb = text
        .find(">>> Running pre-merge checks for dev-libs/ppfb-1.0\noutput-ppfb\n")
        .expect("ppfb's block replays whole");
    assert!(fa < fb, "merge-list order, not finish order:\n{text}");
    let _removed = std::fs::remove_dir_all(&portage_tmpdir);
}

/// Portage creates the buffered pretend log with `tempfile.mkstemp` in
/// the package's `${T}` (`Scheduler.py:1290`): `O_EXCL` with Portage's
/// `.pretend.log` suffix, never the old predictable path. The per-entry
/// run composes exactly that file (status line first, then the staged
/// capture) and hands it back for the pass to replay and remove, so the
/// final text matches the always-buffered run byte for byte.
#[test]
fn pretend_log_is_created_o_excl_under_the_entry_t_dir() {
    let config_root = fixtures_root();
    let repos = find_repos(&config_root).unwrap();
    let root = tempdir();
    let distdir = tempdir();
    let portage_tmpdir = tempdir();
    let entry = source_entry(
        "schedppa",
        PretendOutcome::New {
            version: "1.0".into(),
        },
    );
    let options = ebuild_merge::MergeOptions {
        distdir: distdir.path().to_path_buf(),
        config_root: config_root.clone(),
        ..ebuild_merge::MergeOptions::default()
    };
    let wrapped = SourcePretendEntry {
        entry: &entry,
        repos: &repos,
        root: &root,
        portage_tmpdir: &portage_tmpdir,
        options: &options,
    };
    let run = wrapped.run_pretend();
    assert!(run.result.is_ok(), "{:?}", run.result);
    let log = run.log.expect("a source entry always logs");
    let t_dir = portage_tmpdir.join("portage/dev-libs/schedppa-1.0/temp");
    assert_eq!(
        log.parent(),
        Some(t_dir.as_path()),
        "the log lives in the entry's ${{T}}: {}",
        log.display()
    );
    assert!(
        log.file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.ends_with(".pretend.log")),
        "the log carries Portage's suffix: {}",
        log.display()
    );
    assert!(log.is_file(), "the log is a fresh file: {}", log.display());
    let text = fs::read_to_string(&log).unwrap();
    assert!(
        text.starts_with(">>> Running pre-merge checks for dev-libs/schedppa-1.0\n"),
        "the status line heads the block: {text}"
    );
    assert!(
        text.contains("SCHED-PRETEND schedppa"),
        "the capture follows: {text}"
    );
    let _removed = std::fs::remove_file(&log);
    let _removed = std::fs::remove_dir_all(&root);
    let _removed = std::fs::remove_dir_all(&portage_tmpdir);
}

/// Two entries of one `cat/pkg-version` (the same package for two roots)
/// share one build directory, so their pretends must not overlap even at
/// several jobs: each `clean` and `${T}` reset would wipe the other's
/// `${T}`, and the `__save_ebuild_env` of the slower one dies with
/// "No such file or directory". Portage takes the `EbuildBuildDir` lock
/// around each pretend (`_emerge/Scheduler.py` `_run_pkg_pretend_one`,
/// `_emerge/EbuildBuildDir.py` `async_lock`), so same-builddir entries
/// run one after the other while other entries still overlap.
#[test]
fn pretend_pass_serializes_entries_sharing_a_builddir() {
    let shared = FakeShared::default();
    let tmp_root = tempdir();
    let entries = fake_entries(
        &["pdupa", "pdupa"],
        &tmp_root,
        &shared,
        std::time::Duration::from_millis(300),
    );
    let mut replay: Vec<u8> = Vec::new();
    let failures = run_pretend_pass(RunPretendPassArgs {
        entries: &entries,
        jobs: 4,
        replay: &mut replay,
    });
    assert!(failures.is_empty(), "{failures:?}");
    assert_eq!(
        shared
            .max_concurrent
            .load(std::sync::atomic::Ordering::SeqCst),
        1,
        "one builddir is never pretended twice at once"
    );
}

/// Portage clamps the pass to `max(1, min(max_jobs, len))`
/// (`Scheduler.py:961-964`, where a bare `--jobs` counts as the entry
/// count), and one job runs strictly sequentially: no entry starts before
/// the previous one finishes. The buffered run still completes every
/// entry with merge-list-order replay.
#[test]
fn pretend_pass_is_sequential_at_one_job_and_clamps_max_jobs() {
    assert_eq!(pretend_max_jobs(3, 2), 2);
    assert_eq!(pretend_max_jobs(1, 5), 1);
    assert_eq!(pretend_max_jobs(usize::MAX, 4), 4);
    // One job: strict start/finish sequencing, never two at once.
    let shared = FakeShared::default();
    let tmp_root = tempdir();
    let entries = fake_entries(
        &["pseqa", "pseqb"],
        &tmp_root,
        &shared,
        std::time::Duration::ZERO,
    );
    let mut replay: Vec<u8> = Vec::new();
    let failures = run_pretend_pass(RunPretendPassArgs {
        entries: &entries,
        jobs: 1,
        replay: &mut replay,
    });
    assert!(failures.is_empty(), "{failures:?}");
    let events = shared.events.lock().unwrap();
    let pos = |marker: &str| {
        events
            .iter()
            .position(|e| e == marker)
            .unwrap_or_else(|| panic!("{marker} recorded: {events:?}"))
    };
    assert!(
        pos("start-pseqa") < pos("finish-pseqa") && pos("finish-pseqa") < pos("start-pseqb"),
        "at one job nothing interleaves: {events:?}"
    );
    assert!(
        events.iter().any(|e| e.starts_with("logged-pseqa:")),
        "the first entry logged: {events:?}"
    );
    assert_eq!(
        shared
            .max_concurrent
            .load(std::sync::atomic::Ordering::SeqCst),
        1,
        "one job never overlaps"
    );
    // Three jobs with two entries: both run at once, replayed in
    // merge-list order.
    let shared = FakeShared::default();
    let tmp_root = tempdir();
    let entries = fake_entries(
        &["pseqa", "pseqb"],
        &tmp_root,
        &shared,
        std::time::Duration::from_secs(30),
    );
    let mut replay: Vec<u8> = Vec::new();
    let failures = run_pretend_pass(RunPretendPassArgs {
        entries: &entries,
        jobs: 3,
        replay: &mut replay,
    });
    assert!(failures.is_empty(), "{failures:?}");
    assert_eq!(
        shared
            .max_concurrent
            .load(std::sync::atomic::Ordering::SeqCst),
        2,
        "two entries overlap at three jobs: {:?}",
        shared.events.lock().unwrap()
    );
    assert_eq!(
        String::from_utf8_lossy(&replay),
        ">>> Running pre-merge checks for dev-libs/pseqa-1.0\noutput-pseqa\n\
         >>> Running pre-merge checks for dev-libs/pseqb-1.0\noutput-pseqb\n",
        "buffered output replays whole, in merge-list order"
    );
    let _removed = std::fs::remove_dir_all(&tmp_root);
}

/// At one job each package's output is written before the next pretend
/// starts (Portage's unbuffered path: `buffered = max_jobs > 1`,
/// `Scheduler.py:974`). The second entry fails unless the shared sink
/// already holds the first entry's output; above one job the same entry
/// fails, pinning that buffering is preserved there. Either way the
/// final text is the same status line plus phase output per entry in
/// merge-list order, so the contract suite pins no new output shape here.
#[test]
fn pretend_pass_writes_each_output_before_the_next_starts_at_one_job() {
    let shared = FakeShared::default();
    let tmp_root = tempdir();
    let mut entries = fake_entries(
        &["psteama", "psteamb"],
        &tmp_root,
        &shared,
        std::time::Duration::ZERO,
    );
    entries[1].need = Some("output-psteama");
    let mut replay = shared.sink.clone();
    let failures = run_pretend_pass(RunPretendPassArgs {
        entries: &entries,
        jobs: 1,
        replay: &mut replay,
    });
    assert!(failures.is_empty(), "{failures:?}");
    let sink = shared.sink.0.lock().unwrap();
    assert_eq!(
        String::from_utf8_lossy(&sink),
        ">>> Running pre-merge checks for dev-libs/psteama-1.0\noutput-psteama\n\
         >>> Running pre-merge checks for dev-libs/psteamb-1.0\noutput-psteamb\n",
        "at one job each block replays before the next starts"
    );
    // Above one job the replay is still pending mid-run, so the same
    // entry fails: buffering is preserved.
    let shared = FakeShared::default();
    let tmp_root = tempdir();
    let mut entries = fake_entries(
        &["psteama", "psteamb"],
        &tmp_root,
        &shared,
        std::time::Duration::ZERO,
    );
    entries[1].need = Some("output-psteama");
    let mut replay = shared.sink.clone();
    let failures = run_pretend_pass(RunPretendPassArgs {
        entries: &entries,
        jobs: 2,
        replay: &mut replay,
    });
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert_eq!(failures[0].0, 1);
    assert!(
        failures[0]
            .1
            .contains("before the previous output replayed"),
        "{}",
        failures[0].1
    );
    let _removed = std::fs::remove_dir_all(&tmp_root);
}

/// Portage replays a failing entry's buffered output and then records
/// the failure (`Scheduler.py:1008`, `_emit_pkg_pretend_result`; the
/// capture is read whatever the return code, `Scheduler.py:1316-1325`).
/// The pass replays the failing block in merge-list order at one job
/// and above one job, and still reports the failure.
#[test]
fn pretend_pass_replays_a_failing_entry_output_before_recording_the_failure() {
    for jobs in [1, 2] {
        let shared = FakeShared::default();
        let tmp_root = tempdir();
        let mut entries = fake_entries(
            &["pfailok", "pfailbad"],
            &tmp_root,
            &shared,
            std::time::Duration::ZERO,
        );
        entries[1].fail = true;
        let mut replay: Vec<u8> = Vec::new();
        let failures = run_pretend_pass(RunPretendPassArgs {
            entries: &entries,
            jobs,
            replay: &mut replay,
        });
        assert_eq!(failures.len(), 1, "jobs={jobs}: {failures:?}");
        assert_eq!(failures[0].0, 1, "jobs={jobs}: {failures:?}");
        let text = String::from_utf8_lossy(&replay);
        let ok = text
            .find("output-pfailok")
            .unwrap_or_else(|| panic!("jobs={jobs}: the passing block replays:\n{text}"));
        let bad = text
            .find("output-pfailbad")
            .unwrap_or_else(|| panic!("jobs={jobs}: the failing block replays:\n{text}"));
        assert!(ok < bad, "jobs={jobs}: merge-list order:\n{text}");
        let _removed = std::fs::remove_dir_all(&tmp_root);
    }
}

/// The same pin through the actual phases: `schedppfail`'s `pkg_pretend`
/// dies after an `eerror`, and its staged capture still replays, after
/// the passing entry's block, in merge-list order, at one job and
/// above one job. Portage: `Scheduler.py:1008`
/// (`_emit_pkg_pretend_result`) and `Scheduler.py:1316-1325`.
#[test]
fn pretend_pass_replays_a_real_failing_pretend_output() {
    for jobs in [1, 2] {
        let config_root = fixtures_root();
        let repos = find_repos(&config_root).unwrap();
        let root = tempdir();
        let distdir = tempdir();
        let portage_tmpdir = tempdir();
        let new = |p: &str| {
            source_entry(
                p,
                PretendOutcome::New {
                    version: "1.0".into(),
                },
            )
        };
        let entries = [new("schedppseqa"), new("schedppfail")];
        let options = ebuild_merge::MergeOptions {
            distdir: distdir.path().to_path_buf(),
            config_root: config_root.clone(),
            ..ebuild_merge::MergeOptions::default()
        };
        let wrapped: Vec<SourcePretendEntry<'_>> = entries
            .iter()
            .map(|entry| SourcePretendEntry {
                entry,
                repos: &repos,
                root: &root,
                portage_tmpdir: &portage_tmpdir,
                options: &options,
            })
            .collect();
        let mut replay: Vec<u8> = Vec::new();
        let failures = run_pretend_pass(RunPretendPassArgs {
            entries: &wrapped,
            jobs,
            replay: &mut replay,
        });
        assert_eq!(failures.len(), 1, "jobs={jobs}: {failures:?}");
        assert_eq!(failures[0].0, 1, "jobs={jobs}: {failures:?}");
        assert!(
            failures[0].1.contains("pkg_pretend failed"),
            "jobs={jobs}: {}",
            failures[0].1
        );
        let text = String::from_utf8_lossy(&replay);
        let ok = text
            .find("SEQA-MARKER")
            .unwrap_or_else(|| panic!("jobs={jobs}: the passing block replays:\n{text}"));
        let bad = text
            .find("SCHED-PRETEND-FAIL schedppfail")
            .unwrap_or_else(|| panic!("jobs={jobs}: the failing block replays:\n{text}"));
        assert!(ok < bad, "jobs={jobs}: merge-list order:\n{text}");
        let _removed = std::fs::remove_dir_all(&root);
        let _removed = std::fs::remove_dir_all(&portage_tmpdir);
    }
}

/// A scratch thick repository for the pretend tree check: one package
/// whose `pkg_pretend` drops a marker in `${T}`, plus a Manifest the test
/// can leave stale. S0's capture shape, local to the test.
struct PretendTree {
    _dir: tempfile::TempDir,
    repo: PathBuf,
    portage_tmpdir: PathBuf,
    distdir: PathBuf,
    root: PathBuf,
    ebuild: PathBuf,
    manifest: PathBuf,
    cache: PathBuf,
}

/// The fixture `make.conf` feature list without `digest`: sandboxes off,
/// so the marker write needs no privileged sandbox exception.
const PRETEND_FEATURES: &str = "-news -binpkg-multi-instance -network-sandbox \
                                -ipc-sandbox -pid-sandbox -usersandbox -userpriv";

const PRETEND_EBUILD: &str = "EAPI=8\n\
DESCRIPTION=\"scratch: pkg_pretend marker for the tree check\"\n\
SLOT=\"0\"\n\
KEYWORDS=\"amd64\"\n\
S=\"${WORKDIR}\"\n\
\n\
pkg_pretend() {\n\
\tprintf 'PRETEND-RAN\\n' > \"${T}/pretend-marker\" || die \"cannot write the marker\"\n\
\teinfo \"PRETEND-RAN\"\n\
}\n\
\n\
src_install() {\n\
\tinsinto /usr/share/${PN}\n\
\t: > \"${T}/f\"\n\
\tdoins \"${T}/f\"\n\
}\n";

impl PretendTree {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("repo");
        fs::create_dir_all(repo.join("profiles")).unwrap();
        fs::create_dir_all(repo.join("metadata/md5-cache/dev-libs")).unwrap();
        fs::write(
            repo.join("metadata/layout.conf"),
            "profile-formats = portage-2\n",
        )
        .unwrap();
        fs::write(repo.join("profiles/repo_name"), "pretendsrcratch\n").unwrap();
        fs::write(repo.join("profiles/categories"), "dev-libs\n").unwrap();
        let pkg = repo.join("dev-libs/pretendprobe");
        fs::create_dir_all(pkg.join("files")).unwrap();
        let ebuild = pkg.join("pretendprobe-1.0.ebuild");
        fs::write(&ebuild, PRETEND_EBUILD).unwrap();
        let mut entries = ManifestEntries::default();
        let wanted = ["BLAKE2B".to_string(), "SHA512".to_string()];
        entries.map.insert(
            (EntryType::Ebuild, "pretendprobe-1.0.ebuild".to_string()),
            hash_file(&ebuild, &wanted).unwrap(),
        );
        let manifest = pkg.join("Manifest");
        fs::write(&manifest, entries.render()).unwrap();
        let cache = repo.join("metadata/md5-cache/dev-libs/pretendprobe-1.0");
        Self::write_cache(&ebuild, &cache);
        let portage_tmpdir = dir.path().join("tmpdir");
        let distdir = dir.path().join("distdir");
        let root = dir.path().join("root");
        fs::create_dir_all(&portage_tmpdir).unwrap();
        fs::create_dir_all(&distdir).unwrap();
        fs::create_dir_all(&root).unwrap();
        Self {
            _dir: dir,
            repo,
            portage_tmpdir,
            distdir,
            root,
            ebuild,
            manifest,
            cache,
        }
    }

    /// The md5-cache entry is valid for the bytes on disk, so the pretend
    /// gate reads it instead of regenerating metadata by running the
    /// ebuild.
    fn write_cache(ebuild: &Path, cache: &Path) {
        let md5 = hash_file(ebuild, &["MD5".to_string()]).unwrap();
        let value = md5.hashes.get("MD5").expect("MD5 is a Manifest hash");
        fs::write(
            cache,
            format!(
                "DEFINED_PHASES=install pretend\n\
                 DESCRIPTION=scratch pretend tree check\n\
                 EAPI=8\n\
                 KEYWORDS=amd64\n\
                 SLOT=0\n\
                 _md5_={value}\n"
            ),
        )
        .unwrap();
    }

    /// Appends a comment after the Manifest was written: size and hash
    /// both go stale.
    fn tamper(&self) {
        let mut text = fs::read_to_string(&self.ebuild).unwrap();
        text.push_str("# tampered after the Manifest was written\n");
        fs::write(&self.ebuild, text).unwrap();
        Self::write_cache(&self.ebuild, &self.cache);
    }

    /// The marker `pkg_pretend` leaves in `${T}`, if it ran.
    fn marker(&self) -> Option<PathBuf> {
        fn find(dir: &Path) -> Option<PathBuf> {
            for entry in std::fs::read_dir(dir).ok()?.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    if let Some(found) = find(&path) {
                        return Some(found);
                    }
                } else if entry.file_name() == "pretend-marker" {
                    return Some(path);
                }
            }
            None
        }
        find(&self.portage_tmpdir)
    }

    /// Runs the up-front pretend pass for this package, with the entry
    /// `build_env` and run-wide `features` shaped like the caller's.
    fn run_pretend(&self, build_env: &[(&str, &str)], features: &str) -> Result<(), String> {
        let mut repos = find_repos(&fixtures_root()).unwrap();
        repos.push(portage_repo::RepoConfig {
            name: "pretendsrcratch".to_string(),
            location: self.repo.clone(),
            priority: 100,
            is_main: false,
            masters: Vec::new(),
            eclass_overrides: Vec::new(),
            profile_formats: vec!["portage-2".to_string()],
            cache_formats: vec!["md5-dict".to_string()],
            aliases: Vec::new(),
            sync_type: None,
            sync_uri: None,
            volatile: true,
            module_specific_options: Vec::new(),
        });
        let options = ebuild_merge::MergeOptions {
            distdir: self.distdir.clone(),
            config_root: fixtures_root(),
            build_env: build_env
                .iter()
                .map(|(key, value)| (key.to_string(), value.to_string()))
                .collect(),
            features: features.to_string(),
            ..ebuild_merge::MergeOptions::default()
        };
        let entry = source_entry(
            "pretendprobe",
            PretendOutcome::New {
                version: "1.0".into(),
            },
        );
        let wrapped = [SourcePretendEntry {
            entry: &entry,
            repos: &repos,
            root: &self.root,
            portage_tmpdir: &self.portage_tmpdir,
            options: &options,
        }];
        let mut replay = Vec::new();
        let failures = run_pretend_pass(RunPretendPassArgs {
            entries: &wrapped,
            jobs: 1,
            replay: &mut replay,
        });
        match failures.into_iter().next() {
            None => Ok(()),
            Some((_, error)) => Err(error),
        }
    }
}

/// GLEP 74 refuses the package before `pkg_pretend` executes the
/// unverified ebuild, through the scheduler's pass and through the
/// `--buildpkgonly` pass (whose run-wide `FEATURES` travels in
/// `build_env`, leaving `options.features` empty).
#[test]
fn pretend_refuses_a_failing_tree_before_running_pkg_pretend() {
    let merge_tree = PretendTree::new();
    merge_tree.tamper();
    let merge_error = merge_tree
        .run_pretend(&[], PRETEND_FEATURES)
        .expect_err("the scheduler pass must refuse a failing tree");
    assert!(
        merge_tree.marker().is_none(),
        "pkg_pretend ran before the tree check: {merge_error}"
    );
    assert!(
        merge_error.contains("pretendprobe-1.0.ebuild"),
        "{merge_error}"
    );

    let buildonly_tree = PretendTree::new();
    buildonly_tree.tamper();
    let buildonly_error = buildonly_tree
        .run_pretend(&[("FEATURES", PRETEND_FEATURES)], "")
        .expect_err("--buildpkgonly must refuse a failing tree");
    assert!(
        buildonly_tree.marker().is_none(),
        "pkg_pretend ran before the tree check: {buildonly_error}"
    );
    assert!(
        buildonly_error.contains("pretendprobe-1.0.ebuild"),
        "{buildonly_error}"
    );
}

/// With `digest` in the entry's resolved `FEATURES` the pretend pass
/// leaves the tree alone: the build funnel refreshes it and checks again
/// later. The list arrives through `build_env`, not `options.features`,
/// so reading the wrong source fails here.
#[test]
fn pretend_leaves_a_digest_feature_package_to_the_build() {
    let tree = PretendTree::new();
    tree.tamper();
    let before = fs::read(&tree.manifest).unwrap();
    let features = format!("{PRETEND_FEATURES} digest");
    let result = tree.run_pretend(&[("FEATURES", features.as_str())], "");
    assert!(result.is_ok(), "{result:?}");
    assert!(tree.marker().is_some(), "the pretend must run under digest");
    assert_eq!(
        fs::read(&tree.manifest).unwrap(),
        before,
        "the pretend must not rewrite the Manifest"
    );
}

/// The green path: a matching thick tree still pretends.
#[test]
fn a_passing_tree_still_pretends() {
    let tree = PretendTree::new();
    let result = tree.run_pretend(&[], PRETEND_FEATURES);
    assert!(result.is_ok(), "{result:?}");
    assert!(tree.marker().is_some(), "the passing tree must pretend");
}

/// Runs the S/X/U graph with the system-deps gate forced on and returns
/// `(U's start marker, X's vdb entry)` modification times. S (`@system`)
/// has the slow X as a `PDEPEND` child; U (`schedmark`, which records
/// when its build starts) is freed by S's landing; two jobs, so only the
/// gate keeps U from starting beside X.
fn system_gate_run(
    system: &str,
    scope: crate::pretend::MergeWaitScope,
) -> (std::time::SystemTime, std::time::SystemTime) {
    use portage_repo::{DepEdge, DepPriority};
    let edge = |package: &str, priority: DepPriority, key: u8| DepEdge {
        atom: format!("dev-libs/{package}"),
        evaluated: format!("dev-libs/{package}"),
        category: "dev-libs".into(),
        package: package.into(),
        priority,
        disjunctive: false,
        alt: None,
        key,
        walk_chosen: false,
    };
    let runtime = DepPriority {
        runtime: true,
        ..DepPriority::default()
    };
    let runtime_post = DepPriority {
        runtime_post: true,
        ..DepPriority::default()
    };
    let new = |p: &str| {
        source_entry(
            p,
            PretendOutcome::New {
                version: "1.0".into(),
            },
        )
    };
    let mut s = new("schedsys");
    s.deps = vec![edge("schedwait", runtime_post, 2)];
    s.required_by = vec![
        ("dev-libs".into(), "schedwait".into()),
        ("dev-libs".into(), "schedmark".into()),
    ];
    let mut x = new("schedwait");
    x.deps = vec![edge("schedsys", runtime, 0)];
    x.required_by = vec![("dev-libs".into(), "schedsys".into())];
    let mut u = new("schedmark");
    u.deps = vec![edge("schedsys", runtime, 0)];
    let entries = vec![s, x, u];
    let config_root = fixtures_root();
    let repos = find_repos(&config_root).unwrap();
    let root = tempdir();
    let portage_tmpdir = tempdir();
    let mut options = scope_options(&config_root, &[system], scope);
    options.system_gate_forced = true;
    let display = scheduler_display(2);
    let policy = mrg_director::LoadAwarePolicy::new(2, None);
    run_build_scheduler(RunBuildSchedulerArgs {
        entries: &entries,
        repos: &repos,
        root: &root,
        portage_tmpdir: &portage_tmpdir,
        options: &options,
        keep_going: false,
        buildpkg: None,
        buildpkg_exclude: &[],
        policy: &policy,
        display: &display,
    })
    .expect("all entries merge");
    let started = std::fs::metadata(portage_tmpdir.join("schedmark-started"))
        .expect("U's build left its start marker")
        .modified()
        .unwrap();
    let landed = vdb_mtime(&root, "dev-libs/schedwait-1.0");
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&portage_tmpdir);
    (started, landed)
}

/// The gate through the real dispatch loop: with the system package in the
/// merge-wait set, an unrelated build starts only after the system
/// package's runtime child landed, never beside it on a half-merged
/// system. Portage: _emerge/Scheduler.py, _system_merge_started
#[test]
fn system_gate_holds_unrelated_build_until_runtime_child_lands() {
    for scope in [
        crate::pretend::MergeWaitScope::Deep,
        crate::pretend::MergeWaitScope::System,
    ] {
        let (started, landed) = system_gate_run("*dev-libs/schedsys", scope);
        assert!(started >= landed, "{scope:?}: U started before X landed");
    }
}

/// `--merge-wait-scope=none` and `toolchain` (the fixture system package
/// is no core-toolchain package) register no gate: U builds beside the
/// slow X.
#[test]
fn system_gate_is_off_for_scopes_that_do_not_cover_the_package() {
    for scope in [
        crate::pretend::MergeWaitScope::None,
        crate::pretend::MergeWaitScope::Toolchain,
    ] {
        let (started, landed) = system_gate_run("*dev-libs/schedsys", scope);
        assert!(started < landed, "{scope:?}: U waited for X");
    }
}

/// Installs a fake VDB entry: `deps` is its `DEPEND`, `built` its
/// `BUILD_TIME`, `file_mtime` the mtime of its one recorded file.
fn write_installed(root: &Path, pf: &str, deps: &str, built: i64, file_mtime: i64) {
    let dir = root.join("var/db/pkg/dev-libs").join(pf);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("SLOT"), "0\n").unwrap();
    fs::write(dir.join("DEPEND"), format!("{deps}\n")).unwrap();
    fs::write(dir.join("BUILD_TIME"), format!("{built}\n")).unwrap();
    fs::write(
        dir.join("CONTENTS"),
        format!("obj /usr/bin/{pf} d41d8cd98f00b204e9800998ecf8427e {file_mtime}\n"),
    )
    .unwrap();
}

/// `stalefail`'s build dies unless `stalepin` was rebuilt, and `stalepin` is
/// installed with files older than the `stalebase` it pins: the plan is
/// satisfied everywhere, the files are stale. The failed build rebuilds the
/// stale pin and tries once more, so the run ends with `stalefail` merged.
/// Evidence: `/Portuale/2026-12-11T02:00:04-00:00` (`openmp`, `lldb` and a
/// `clang` built against LLVM 23.1.6).
#[test]
fn a_failed_build_rebuilds_its_stale_pinned_dependency_and_retries() {
    let config_root = fixtures_root();
    let repos = find_repos(&config_root).unwrap();
    let root = tempdir();
    let portage_tmpdir = tempdir();
    write_installed(&root, "stalebase-1.0", "", 5000, 5000);
    write_installed(&root, "stalepin-1.0", "=dev-libs/stalebase-1.0", 5100, 10);
    let mut entry = source_entry(
        "stalefail",
        PretendOutcome::New {
            version: "1.0".into(),
        },
    );
    entry.dep_input = Some(std::sync::Arc::new(portage_repo::DepInput {
        metadata: std::sync::Arc::new(
            [("DEPEND".to_string(), "=dev-libs/stalepin-1.0".to_string())].into(),
        ),
        use_flags: Default::default(),
    }));
    let options = scope_options(&config_root, &[], crate::pretend::MergeWaitScope::None);
    let display = scheduler_display(1);
    let path = build_one_source_entry(BuildOneSourceEntryArgs {
        entry: &entry,
        repos: &repos,
        root: &root,
        portage_tmpdir: &portage_tmpdir,
        options: &options,
        buildpkg: None,
        capture_log: true,
        progress: mrg_director::MergeProgress { cur: 1, max: 1 },
        display: &display,
        skip_pretend: true,
    })
    .expect("the retry after the rebuild succeeds");
    assert!(path.ends_with("stalefail-1.0.ebuild"));
    assert!(
        root.join("var/db/pkg/dev-libs/stalepin-1.0").is_dir(),
        "the stale pin was rebuilt and merged"
    );
    assert!(root.join("usr/share/stalepin/rebuilt").is_file());
    assert!(
        !root.join("usr/share/stalebase").exists(),
        "the up-to-date base is left alone"
    );
    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&portage_tmpdir);
}

/// The same stale pin under the foreground serial path (`merge_one_source_entry`):
/// the failed build rebuilds the pin and the entry merges on the second try.
#[test]
fn a_foreground_failed_build_rebuilds_its_stale_pinned_dependency_and_retries() {
    let config_root = fixtures_root();
    let repos = find_repos(&config_root).unwrap();
    let root = tempdir();
    let portage_tmpdir = tempdir();
    write_installed(&root, "stalebase-1.0", "", 5000, 5000);
    write_installed(&root, "stalepin-1.0", "=dev-libs/stalebase-1.0", 5100, 10);
    let mut entry = source_entry(
        "stalefail",
        PretendOutcome::New {
            version: "1.0".into(),
        },
    );
    entry.dep_input = Some(std::sync::Arc::new(portage_repo::DepInput {
        metadata: std::sync::Arc::new(
            [("DEPEND".to_string(), "=dev-libs/stalepin-1.0".to_string())].into(),
        ),
        use_flags: Default::default(),
    }));
    let options = scope_options(&config_root, &[], crate::pretend::MergeWaitScope::None);
    let display = scheduler_display(1);
    merge_one_source_entry(MergeOneSourceEntryArgs {
        entry: &entry,
        repos: &repos,
        root: &root,
        portage_tmpdir: &portage_tmpdir,
        options: &options,
        buildpkg: None,
        progress: mrg_director::MergeProgress { cur: 1, max: 1 },
        display: &display,
        skip_pretend: true,
    })
    .expect("the retry after the rebuild succeeds");
    assert!(root.join("var/db/pkg/dev-libs/stalefail-1.0").is_dir());
    assert!(root.join("usr/share/stalepin/rebuilt").is_file());
    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&portage_tmpdir);
}

/// Before the plan starts, the stale pinned dependency of a source entry is
/// rebuilt, and the entry itself is left alone for the plan to build. A stale
/// package the plan itself builds is not rebuilt twice.
#[test]
fn the_plan_rebuilds_stale_pinned_dependencies_before_any_build() {
    let config_root = fixtures_root();
    let repos = find_repos(&config_root).unwrap();
    let root = tempdir();
    let portage_tmpdir = tempdir();
    write_installed(&root, "stalebase-1.0", "", 5000, 5000);
    write_installed(&root, "stalepin-1.0", "=dev-libs/stalebase-1.0", 5100, 10);
    let mut entry = source_entry(
        "stalefail",
        PretendOutcome::New {
            version: "1.0".into(),
        },
    );
    entry.dep_input = Some(std::sync::Arc::new(portage_repo::DepInput {
        metadata: std::sync::Arc::new(
            [("DEPEND".to_string(), "=dev-libs/stalepin-1.0".to_string())].into(),
        ),
        use_flags: Default::default(),
    }));
    let options = scope_options(&config_root, &[], crate::pretend::MergeWaitScope::None);
    let display = scheduler_display(1);
    let entries = vec![entry];
    let args = BuildOneSourceEntryArgs {
        entry: &entries[0],
        repos: &repos,
        root: &root,
        portage_tmpdir: &portage_tmpdir,
        options: &options,
        buildpkg: None,
        capture_log: false,
        progress: mrg_director::MergeProgress { cur: 1, max: 1 },
        display: &display,
        skip_pretend: false,
    };
    stale_heal::heal_stale_pins_before_plan(&args, &entries);
    assert!(
        root.join("usr/share/stalepin/rebuilt").is_file(),
        "the stale pin was rebuilt before the plan"
    );
    assert!(
        !root.join("var/db/pkg/dev-libs/stalefail-1.0").exists(),
        "the entry itself is left to the plan"
    );
    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&portage_tmpdir);
}

/// The control: with nothing stale the failure stays a failure, and nothing is
/// rebuilt (an unrelated build error is not retried into a loop).
#[test]
fn a_failed_build_with_no_stale_pin_is_not_retried() {
    let config_root = fixtures_root();
    let repos = find_repos(&config_root).unwrap();
    let root = tempdir();
    let portage_tmpdir = tempdir();
    write_installed(&root, "stalebase-1.0", "", 5000, 5000);
    // Built after `stalebase`: not stale.
    write_installed(&root, "stalepin-1.0", "=dev-libs/stalebase-1.0", 5100, 5050);
    let mut entry = source_entry(
        "stalefail",
        PretendOutcome::New {
            version: "1.0".into(),
        },
    );
    entry.dep_input = Some(std::sync::Arc::new(portage_repo::DepInput {
        metadata: std::sync::Arc::new(
            [("DEPEND".to_string(), "=dev-libs/stalepin-1.0".to_string())].into(),
        ),
        use_flags: Default::default(),
    }));
    let options = scope_options(&config_root, &[], crate::pretend::MergeWaitScope::None);
    let display = scheduler_display(1);
    let err = build_one_source_entry(BuildOneSourceEntryArgs {
        entry: &entry,
        repos: &repos,
        root: &root,
        portage_tmpdir: &portage_tmpdir,
        options: &options,
        buildpkg: None,
        capture_log: true,
        progress: mrg_director::MergeProgress { cur: 1, max: 1 },
        display: &display,
        skip_pretend: true,
    })
    .expect_err("nothing to heal, so the build failure stands");
    assert!(err.contains("build failed ("), "{err}");
    assert!(!root.join("usr/share/stalepin/rebuilt").exists());
    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&portage_tmpdir);
}

/// Two entries of one `cat/pkg-version` share a build directory, so the
/// second may not start while the first is between its start and its
/// landing, and an entry of another package is never held back. Portage
/// holds the `EbuildBuildDir` lock for the whole build and merge
/// (`_emerge/EbuildBuildDir.py` `async_lock`).
#[test]
fn builddir_is_free_waits_for_the_other_entry_of_the_same_directory() {
    let shared = Some(PathBuf::from("/t/portage/sys-apps/sed-4.10"));
    let keys = vec![
        shared.clone(),
        shared,
        Some(PathBuf::from("/t/portage/sys-apps/grep-3.0")),
        None,
    ];
    let first_running = |j: usize| j == 0;
    assert!(!builddir_is_free(&keys, 1, first_running));
    assert!(builddir_is_free(&keys, 2, first_running));
    assert!(builddir_is_free(&keys, 3, first_running));
    assert!(
        builddir_is_free(&keys, 1, |_| false),
        "it is free once landed"
    );
    assert!(
        builddir_is_free(&keys, 0, |j| j == 0),
        "an entry never waits for itself"
    );
}

/// One package at two roots has two rows, and a dependency's `required_by`
/// edge must reach both: the row at the running root is the one that builds,
/// and it needs the build dependency merged first.
#[test]
fn wait_edges_make_every_row_of_the_owner_wait_on_the_dependency() {
    let mut helper = source_entry(
        "schedhelper",
        PretendOutcome::New {
            version: "1".into(),
        },
    );
    helper.required_by = vec![("dev-libs".into(), "schedowner".into())];
    let mk = || {
        source_entry(
            "schedowner",
            PretendOutcome::New {
                version: "1".into(),
            },
        )
    };
    let entries = vec![helper, mk(), mk()];
    let mut cps: std::collections::HashMap<(String, String), Vec<usize>> =
        std::collections::HashMap::new();
    for (i, e) in entries.iter().enumerate() {
        cps.entry((e.category.clone(), e.package.clone()))
            .or_default()
            .push(i);
    }
    let deps = wait_edges(&entries, &cps);
    assert_eq!(deps[1], HashSet::from([0]), "the first row waits");
    assert_eq!(deps[2], HashSet::from([0]), "the last row waits");
    assert!(deps[0].is_empty());
}

/// A build dependency the resolver left out of `required_by` still gates the
/// dependent, and one that would close a cycle does not.
#[test]
fn build_dep_edges_wait_on_the_running_root_row_unless_they_close_a_cycle() {
    let edge = |package: &str| portage_repo::DepEdge {
        atom: format!("dev-libs/{package}"),
        evaluated: format!("dev-libs/{package}"),
        category: "dev-libs".into(),
        package: package.into(),
        priority: portage_repo::DepPriority {
            buildtime: true,
            ..portage_repo::DepPriority::default()
        },
        disjunctive: false,
        alt: None,
        key: 4,
        walk_chosen: false,
    };
    let new = |package: &str| {
        let mut e = source_entry(
            package,
            PretendOutcome::New {
                version: "1".into(),
            },
        );
        e.targets_running_root = true;
        e
    };
    let mut owner = new("schedowner");
    owner.deps = vec![edge("schedhelper")];
    let mut helper = new("schedhelper");
    helper.deps = vec![edge("schedowner")];
    let entries = vec![owner, helper];
    let mut cps: std::collections::HashMap<(String, String), Vec<usize>> =
        std::collections::HashMap::new();
    for (i, e) in entries.iter().enumerate() {
        cps.entry((e.category.clone(), e.package.clone()))
            .or_default()
            .push(i);
    }
    let mut deps = vec![HashSet::new(); entries.len()];
    add_build_dep_edges(&entries, &cps, &mut deps, false);
    assert_eq!(deps[0], HashSet::from([1]), "the owner waits on its helper");
    assert!(deps[1].is_empty(), "the back edge would close a cycle");
}

/// A build dependency whose row sits on a ring of waits and reaches the
/// dependent only through that ring is already ordered: no edge is added, and
/// the search for the path ends instead of circling the ring.
#[test]
fn build_dep_edges_end_the_path_search_when_the_dependency_is_on_a_ring() {
    let edge = |package: &str| portage_repo::DepEdge {
        atom: format!("dev-libs/{package}"),
        evaluated: format!("dev-libs/{package}"),
        category: "dev-libs".into(),
        package: package.into(),
        priority: portage_repo::DepPriority::default(),
        disjunctive: false,
        alt: None,
        key: 4,
        walk_chosen: false,
    };
    let new = |package: &str| {
        source_entry(
            package,
            PretendOutcome::New {
                version: "1".into(),
            },
        )
    };
    let mut owner = new("schedowner");
    owner.deps = vec![edge("schedring")];
    let entries = vec![owner, new("schedring"), new("schedother")];
    let mut cps: std::collections::HashMap<(String, String), Vec<usize>> =
        std::collections::HashMap::new();
    for (i, e) in entries.iter().enumerate() {
        cps.entry((e.category.clone(), e.package.clone()))
            .or_default()
            .push(i);
    }
    // Row 1 and row 2 wait on each other; row 2 also waits on the owner.
    let mut deps = vec![HashSet::new(), HashSet::from([2]), HashSet::from([1, 0])];
    add_build_dep_edges(&entries, &cps, &mut deps, false);
    assert!(deps[0].is_empty(), "the ring already orders the owner");
}

/// A bootstrap ring that a runtime-only wait on a later row closes: the wait
/// is cut and the build dependency gates, in a normal run as in a stage build.
#[test]
fn build_dep_edges_cut_a_forward_runtime_wait() {
    let edge = |package: &str, key: u8, build: bool| portage_repo::DepEdge {
        atom: format!("dev-libs/{package}"),
        evaluated: format!("dev-libs/{package}"),
        category: "dev-libs".into(),
        package: package.into(),
        priority: portage_repo::DepPriority {
            buildtime: build,
            runtime: !build,
            ..portage_repo::DepPriority::default()
        },
        disjunctive: false,
        alt: None,
        key,
        walk_chosen: false,
    };
    let new = |package: &str| {
        let mut e = source_entry(
            package,
            PretendOutcome::New {
                version: "1".into(),
            },
        );
        e.targets_running_root = true;
        e
    };
    // plan order: helper, owner, mid. owner needs helper to build; helper
    // needs mid at runtime; mid waits on owner.
    let mut helper = new("schedhelper");
    helper.deps = vec![edge("schedmid", 0, false)];
    let mut owner = new("schedowner");
    owner.deps = vec![edge("schedhelper", 4, true)];
    let mid = new("schedmid");
    let entries = vec![helper, owner, mid];
    let mut cps: std::collections::HashMap<(String, String), Vec<usize>> =
        std::collections::HashMap::new();
    for (i, e) in entries.iter().enumerate() {
        cps.entry((e.category.clone(), e.package.clone()))
            .or_default()
            .push(i);
    }
    let ring = || vec![HashSet::from([2]), HashSet::new(), HashSet::from([1])];
    let mut deps = ring();
    add_build_dep_edges(&entries, &cps, &mut deps, false);
    assert_eq!(deps[1], HashSet::from([0]), "a normal run cuts the wait");
    let mut deps = ring();
    add_build_dep_edges(&entries, &cps, &mut deps, true);
    assert_eq!(deps[1], HashSet::from([0]), "a stage build cuts the wait");
    assert!(forward_runtime(&entries, 0, 2));
    assert!(!forward_runtime(&entries, 2, 0), "only a later row");
}

/// A runtime-only wait on a later row is cut when it closes a ring and kept
/// when it leaves every ring alone.
#[test]
fn forward_runtime_waits_are_cut_only_inside_a_ring() {
    let edge = |package: &str, build: bool| portage_repo::DepEdge {
        atom: format!("dev-libs/{package}"),
        evaluated: format!("dev-libs/{package}"),
        category: "dev-libs".into(),
        package: package.into(),
        priority: portage_repo::DepPriority {
            buildtime: build,
            runtime: !build,
            ..portage_repo::DepPriority::default()
        },
        disjunctive: false,
        alt: None,
        key: if build { 4 } else { 0 },
        walk_chosen: false,
    };
    let new = |package: &str| {
        source_entry(
            package,
            PretendOutcome::New {
                version: "1".into(),
            },
        )
    };
    // plan order: a, b, c. a needs b and c at runtime; b needs a to build.
    // The ring is a <-> b; the wait of a on c leaves it.
    let mut a = new("ringa");
    a.deps = vec![edge("ringb", false), edge("ringc", false)];
    let mut b = new("ringb");
    b.deps = vec![edge("ringa", true)];
    let c = new("ringc");
    let entries = vec![a, b, c];
    let mut blocking = vec![HashSet::from([1, 2]), HashSet::from([0]), HashSet::new()];
    cut_forward_runtime_in_rings(
        &entries,
        &mut blocking,
        Path::new("/nonexistent"),
        &HashSet::new(),
    );
    assert_eq!(blocking[0], HashSet::from([2]), "only the ring wait is cut");
    assert_eq!(blocking[1], HashSet::from([0]), "the build wait stays");
}

/// glibc builds with the installed gcc while gcc builds against glibc: the
/// build wait of the earlier row on an installed later row is cut in a ring.
#[test]
fn forward_build_wait_on_an_installed_row_is_cut_in_a_ring() {
    let edge = |package: &str| portage_repo::DepEdge {
        atom: format!("dev-libs/{package}"),
        evaluated: format!("dev-libs/{package}"),
        category: "dev-libs".into(),
        package: package.into(),
        priority: portage_repo::DepPriority {
            buildtime: true,
            ..portage_repo::DepPriority::default()
        },
        disjunctive: false,
        alt: None,
        key: 4,
        walk_chosen: false,
    };
    let up = |package: &str| {
        source_entry(
            package,
            PretendOutcome::Upgrade {
                from: "1".into(),
                to: "2".into(),
            },
        )
    };
    let mut libc = up("ringlibc");
    libc.deps = vec![edge("ringcc")];
    let mut cc = up("ringcc");
    cc.deps = vec![edge("ringlibc")];
    let entries = vec![libc, cc];
    let mut blocking = vec![HashSet::from([1]), HashSet::from([0])];
    cut_forward_runtime_in_rings(
        &entries,
        &mut blocking,
        Path::new("/nonexistent"),
        &HashSet::new(),
    );
    assert!(blocking[0].is_empty(), "the earlier row no longer waits");
    assert_eq!(blocking[1], HashSet::from([0]), "the later row still waits");
}

/// The later row is a new slot of a compiler that is already installed in
/// another slot: the installed copy meets the atom, so the ring wait is cut.
/// Without an installed copy that meets it the wait stays.
#[test]
fn forward_build_wait_on_a_new_slot_is_cut_when_an_installed_slot_meets_it() {
    let edge = |package: &str| portage_repo::DepEdge {
        atom: format!(">=dev-libs/{package}-1"),
        evaluated: format!(">=dev-libs/{package}-1"),
        category: "dev-libs".into(),
        package: package.into(),
        priority: portage_repo::DepPriority {
            buildtime: true,
            ..portage_repo::DepPriority::default()
        },
        disjunctive: false,
        alt: None,
        key: 4,
        walk_chosen: false,
    };
    let mut libc = source_entry(
        "ringlibc",
        PretendOutcome::Upgrade {
            from: "1".into(),
            to: "2".into(),
        },
    );
    libc.deps = vec![edge("ringcc")];
    let mut cc = source_entry(
        "ringcc",
        PretendOutcome::New {
            version: "16".into(),
        },
    );
    cc.deps = vec![edge("ringlibc")];
    let entries = vec![libc, cc];
    let cut = |root: &Path| {
        let mut blocking = vec![HashSet::from([1]), HashSet::from([0])];
        cut_forward_runtime_in_rings(&entries, &mut blocking, root, &HashSet::new());
        blocking
    };

    let root = tempdir();
    assert_eq!(cut(&root)[0], HashSet::from([1]), "nothing installed yet");

    let vdb = root.join("var/db/pkg/dev-libs/ringcc-15");
    fs::create_dir_all(&vdb).unwrap();
    for (name, value) in [
        ("SLOT", "15"),
        ("repository", "testrepo"),
        ("USE", ""),
        ("IUSE", ""),
    ] {
        fs::write(vdb.join(name), value).unwrap();
    }
    let blocking = cut(&root);
    assert!(blocking[0].is_empty(), "the earlier row no longer waits");
    assert_eq!(blocking[1], HashSet::from([0]), "the later row still waits");
}

/// A stage build that reinstalls a library late in the plan: the rows before it
/// need only the installed copy, so their wait on the reinstall must not stop
/// a build dependency further down from waiting on its helper.
#[test]
fn stage_build_dep_wait_survives_a_forward_wait_on_a_reinstall() {
    let edge = |package: &str, key: u8| portage_repo::DepEdge {
        atom: format!("dev-libs/{package}"),
        evaluated: format!("dev-libs/{package}"),
        category: "dev-libs".into(),
        package: package.into(),
        priority: portage_repo::DepPriority {
            buildtime: true,
            ..portage_repo::DepPriority::default()
        },
        disjunctive: false,
        alt: None,
        key,
        walk_chosen: false,
    };
    let new = |package: &str| {
        let mut e = source_entry(
            package,
            PretendOutcome::New {
                version: "1".into(),
            },
        );
        e.targets_running_root = true;
        e
    };
    // plan order: mid, helper, owner, libc (a reinstall). helper builds on
    // mid, mid builds on libc, libc builds on owner, owner needs helper.
    let mid = new("schedmid");
    let helper = new("schedhelper");
    let mut owner = new("schedowner");
    owner.deps = vec![edge("schedhelper", 4)];
    let mut libc = source_entry(
        "schedlibc",
        PretendOutcome::Reinstall {
            version: "1".into(),
            changed_flags: Vec::new(),
            deps_changed: false,
            slot_changed: false,
            rebuilt_binary: false,
            new_repo: false,
            slot_operator_rebuild: false,
        },
    );
    libc.targets_running_root = true;
    let entries = vec![mid, helper, owner, libc];
    let mut cps: std::collections::HashMap<(String, String), Vec<usize>> =
        std::collections::HashMap::new();
    for (i, e) in entries.iter().enumerate() {
        cps.entry((e.category.clone(), e.package.clone()))
            .or_default()
            .push(i);
    }
    let ring = || {
        vec![
            HashSet::from([3]),
            HashSet::from([0]),
            HashSet::new(),
            HashSet::from([2]),
        ]
    };
    let mut deps = ring();
    add_build_dep_edges(&entries, &cps, &mut deps, false);
    assert!(deps[2].is_empty(), "a normal run keeps the ring open");
    let mut deps = ring();
    add_build_dep_edges(&entries, &cps, &mut deps, true);
    assert_eq!(deps[2], HashSet::from([1]), "the owner waits on its helper");
    assert!(deps[0].is_empty(), "mid builds on the installed libc");
}

/// A package that builds with a helper which depends back on it through a
/// virtual: the plan puts the package first, and the helper reinstalls later.
/// The package builds with the installed helper, and the helper still waits
/// for the package through the virtual.
#[test]
fn stage_build_keeps_the_virtual_wait_and_drops_the_build_wait_on_a_reinstall() {
    let edge = |package: &str, category: &str, key: u8, build: bool| portage_repo::DepEdge {
        atom: format!("{category}/{package}"),
        evaluated: format!("{category}/{package}"),
        category: category.into(),
        package: package.into(),
        priority: portage_repo::DepPriority {
            buildtime: build,
            runtime: !build,
            ..portage_repo::DepPriority::default()
        },
        disjunctive: false,
        alt: None,
        key,
        walk_chosen: false,
    };
    let reinstall = |category: &str, package: &str| {
        let mut e = source_entry(
            package,
            PretendOutcome::Reinstall {
                version: "1".into(),
                changed_flags: Vec::new(),
                deps_changed: false,
                slot_changed: false,
                rebuilt_binary: false,
                new_repo: false,
                slot_operator_rebuild: false,
            },
        );
        e.category = category.into();
        e
    };
    // plan order: virtual, owner, helper. The helper builds against the
    // virtual, which needs the owner at run time; the owner builds with the
    // helper.
    let mut virt = reinstall("virtual", "schedvirt");
    virt.deps = vec![edge("schedowner", "dev-libs", 0, false)];
    let mut owner = source_entry(
        "schedowner",
        PretendOutcome::New {
            version: "1".into(),
        },
    );
    owner.deps = vec![edge("schedhelper", "dev-libs", 4, true)];
    let mut helper = reinstall("dev-libs", "schedhelper");
    helper.deps = vec![edge("schedvirt", "virtual", 3, true)];
    let entries = vec![virt, owner, helper];
    let mut cps: std::collections::HashMap<(String, String), Vec<usize>> =
        std::collections::HashMap::new();
    for (i, e) in entries.iter().enumerate() {
        cps.entry((e.category.clone(), e.package.clone()))
            .or_default()
            .push(i);
    }
    let mut deps = vec![HashSet::from([1]), HashSet::new(), HashSet::from([0])];
    add_build_dep_edges(&entries, &cps, &mut deps, true);
    assert!(
        deps[1].is_empty(),
        "the owner builds with the installed helper"
    );
    assert_eq!(
        deps[0],
        HashSet::from([1]),
        "the virtual waits for the owner"
    );
    assert_eq!(
        deps[2],
        HashSet::from([0]),
        "the helper waits for the virtual"
    );
}

/// A build dependency is met at the running root: the copy of it that builds
/// for `ROOT` is not what the owner needs.
#[test]
fn a_build_dependency_does_not_wait_on_the_root_instance() {
    let edge = |key: u8| portage_repo::DepEdge {
        atom: "dev-libs/schedhelper".into(),
        evaluated: "dev-libs/schedhelper".into(),
        category: "dev-libs".into(),
        package: "schedhelper".into(),
        priority: portage_repo::DepPriority::default(),
        disjunctive: false,
        alt: None,
        key,
        walk_chosen: false,
    };
    let mut owner = source_entry(
        "schedowner",
        PretendOutcome::New {
            version: "1".into(),
        },
    );
    let helper = source_entry(
        "schedhelper",
        PretendOutcome::New {
            version: "1".into(),
        },
    );
    // A plan with a row at the running root is a cross-root plan.
    let mut running = source_entry(
        "schedrunning",
        PretendOutcome::New {
            version: "1".into(),
        },
    );
    running.targets_running_root = true;
    owner.deps = vec![edge(4)];
    let entries = vec![owner.clone(), helper.clone(), running.clone()];
    assert!(build_dep_on_other_root(&entries, 0, 1));
    owner.deps = vec![edge(4), edge(3)];
    let entries = vec![owner.clone(), helper.clone(), running];
    assert!(
        !build_dep_on_other_root(&entries, 0, 1),
        "DEPEND still waits"
    );
    // One root: every row builds at the running root, so the wait stays.
    owner.deps = vec![edge(4)];
    let entries = vec![owner, helper];
    assert!(!build_dep_on_other_root(&entries, 0, 1));
    let mut cps: std::collections::HashMap<(String, String), Vec<usize>> =
        std::collections::HashMap::new();
    for (i, e) in entries.iter().enumerate() {
        cps.entry((e.category.clone(), e.package.clone()))
            .or_default()
            .push(i);
    }
    let mut deps = vec![HashSet::new(); entries.len()];
    add_build_dep_edges(&entries, &cps, &mut deps, true);
    assert_eq!(deps[0], HashSet::from([1]), "the owner waits on its helper");
}

/// A package whose post dependency needs it at run time does not wait for that
/// dependency in a stage build: the post dependency merges after it.
#[test]
fn stage_build_does_not_wait_on_a_post_dependency_that_needs_it_back() {
    let edge = |package: &str, runtime: bool, post: bool| portage_repo::DepEdge {
        atom: format!("dev-libs/{package}"),
        evaluated: format!("dev-libs/{package}"),
        category: "dev-libs".into(),
        package: package.into(),
        priority: portage_repo::DepPriority {
            runtime,
            runtime_post: post,
            ..portage_repo::DepPriority::default()
        },
        disjunctive: false,
        alt: None,
        key: 1,
        walk_chosen: false,
    };
    let new = |package: &str| {
        source_entry(
            package,
            PretendOutcome::New {
                version: "1".into(),
            },
        )
    };
    // plan order: base, post. base has post as PDEPEND; post needs base.
    let mut base = new("schedbase");
    base.deps = vec![edge("schedpost", false, true)];
    let mut post = new("schedpost");
    post.deps = vec![edge("schedbase", true, false)];
    let entries = vec![base, post];
    let mut cps: std::collections::HashMap<(String, String), Vec<usize>> =
        std::collections::HashMap::new();
    for (i, e) in entries.iter().enumerate() {
        cps.entry((e.category.clone(), e.package.clone()))
            .or_default()
            .push(i);
    }
    let mut deps = vec![HashSet::from([1]), HashSet::from([0])];
    add_build_dep_edges(&entries, &cps, &mut deps, false);
    assert_eq!(deps[0], HashSet::from([1]), "a normal run keeps the wait");
    add_build_dep_edges(&entries, &cps, &mut deps, true);
    assert!(
        deps[0].is_empty(),
        "the base does not wait for its post dep"
    );
    assert_eq!(
        deps[1],
        HashSet::from([0]),
        "the post dep waits for the base"
    );
}
