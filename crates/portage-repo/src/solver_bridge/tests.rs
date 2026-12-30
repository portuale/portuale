use super::super::{SolverKind, active_resolver_for};
use portage_util::TempDir;

/// The closure of `seeds` and `shallow` over the default pool, seeds first.
fn lazy_closure(
    req: &super::ResolveRequest,
    repos: Vec<super::RepoConfig>,
    seeds: &[String],
    shallow: &[String],
) -> super::LazyRepo {
    super::LazyRepo::build_relaxed(req, repos, (seeds, shallow), &super::PoolOpts::default())
        .expect("closure builds")
}

#[test]
fn solver_kind_parses_the_two_accepted_values() {
    assert_eq!(SolverKind::parse("portage"), Some(SolverKind::Portage));
    assert_eq!(SolverKind::parse("pubgrub"), Some(SolverKind::PubGrub));
    assert_eq!(SolverKind::parse("resolvo"), None);
    assert_eq!(SolverKind::parse(""), None);
    assert_eq!(SolverKind::parse("PORTAGE"), None);
    assert_eq!(SolverKind::parse("sat"), None);
}

#[test]
fn solver_kind_round_trips_through_display() {
    assert_eq!(SolverKind::Portage.as_str(), "portage");
    assert_eq!(SolverKind::PubGrub.as_str(), "pubgrub");
    assert_eq!(format!("{}", SolverKind::PubGrub), "pubgrub");
    assert_eq!(SolverKind::default(), SolverKind::Portage);
}

#[test]
fn active_resolver_for_selects_both_backends() {
    // Every kind yields a resolver; behaviour is pinned elsewhere.
    let _portage = active_resolver_for(SolverKind::Portage);
    let _pubgrub = active_resolver_for(SolverKind::PubGrub);
}

/// A pubgrub resolve wired to the run's counters reports the work the
/// bridge did, and never exceeds the engine's own restart budget.
#[test]
fn pubgrub_bumps_nodes_and_deps() {
    let mut req = fixture_request(&["dev-libs/pg34-app"]);
    req.solver = super::super::SolverKind::PubGrub;
    req.with_bdeps = true;
    let progress = std::sync::Arc::new(portage_util::ProgressCounters::new(20));
    req.progress = Some(std::sync::Arc::clone(&progress));
    active_resolver_for(super::super::SolverKind::PubGrub)
        .resolve(&req)
        .expect("pg34-app resolves");
    let snapshot = progress.snapshot();
    assert!(
        snapshot.nodes > 0,
        "no versions_for call was counted: {snapshot:?}"
    );
    assert!(snapshot.deps > 0, "no dependency was counted: {snapshot:?}");
    assert!(
        snapshot.restarts <= snapshot.max_restarts,
        "the engine's restarts exceeded its budget: {snapshot:?}"
    );
}

fn fixture_request(atoms: &[&str]) -> super::super::ResolveRequest {
    use super::super::{Deep, ResolveRequest, SolverKind};
    use std::collections::HashMap;
    use std::path::PathBuf;
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures")
            .canonicalize()
            .expect("fixtures/ does not resolve: it is a symlink to ../pmtest/fixtures, so the sibling pmtest repo has to be checked out next to this one");
    // Same keyword set a Portage resolve sees.
    let mut config = portage_profile::Config::default();
    config.accept_keywords.insert("amd64".to_string());
    ResolveRequest {
        config_root: root.to_path_buf(),
        root,
        atoms: atoms.iter().map(|s| s.to_string()).collect(),
        argument_sets: HashMap::new(),
        config,
        newuse: false,
        changed_use: false,
        nodeps: false,
        fetchonly: false,
        fetch_all_uri: false,
        // The parked engines do not implement `--onlydeps` root filtering.
        onlydeps: false,
        onlydeps_with_rdeps: true,
        onlydeps_with_ideps: false,
        update: false,
        deep: Deep::NotRequested,
        excluded: Vec::new(),
        with_bdeps: false,
        changed_deps: false,
        changed_slot: false,
        with_test_deps: false,
        changed_deps_report: false,
        selective: false,
        autounmask_suggest_keywords: false,
        autounmask_suggest_use: false,
        autounmask_suggest_license: false,
        autounmask_suggest_masks: false,
        cycle_break: false,
        cycle_break_explicit: false,
        usepkg: false,
        usepkgonly: false,
        binpkg_respect_use: false,
        binpkg_respect_user_patches_explicit: false,
        verbose: false,
        binpkg_respect_user_patches: true,
        usepkg_exclude: Vec::new(),
        usepkg_include: Vec::new(),
        buildpkg_proactive: None,
        rebuilt_binaries: false,
        rebuilt_binaries_timestamp: None,
        newrepo: false,
        buildpkgonly: false,
        root_deps_running_root: None,
        running_config: None,
        distdir: PathBuf::from("/tmp"),
        empty: false,
        getbinpkg: false,
        ignore_built_slot_operator_deps: false,
        backtrack_max: 10,
        reinstall_atoms: Vec::new(),
        rebuild_if_new_slot: false,
        complete_if_new_use: true,
        complete_if_new_ver: true,
        rebuild_if_unbuilt: false,
        rebuild_if_new_rev: false,
        rebuild_if_new_ver: false,
        rebuild_exclude: Vec::new(),
        rebuild_ignore: Vec::new(),
        dynamic_deps: false,
        implicit_system_deps: true,
        complete: false,
        complete_reuse: HashMap::new(),
        seed_masks: crate::SettledMasks::default(),
        set_args: std::collections::HashSet::new(),
        categories: None,
        tree_sim_memo: None,
        progress: None,
        solver: SolverKind::Portage,
    }
}

/// The gated trace names each installed package (`PORTUALE_PG_TRACE=1`;
/// silent without it).
#[test]
fn pg_trace_emits_the_installed_line() {
    use std::io::Write as _;
    let dir = TempDir::new("portage-bridge-pgtrace");
    let _ = std::fs::remove_dir_all(&dir);
    let d = dir.join("var/db/pkg/dev-libs/pgtrecord-1.0");
    std::fs::create_dir_all(&d).unwrap();
    for (file, content) in [
        ("CATEGORY", "dev-libs\n"),
        ("SLOT", "0\n"),
        ("repository", "testrepo\n"),
    ] {
        let mut f = std::fs::File::create(d.join(file)).unwrap();
        f.write_all(content.as_bytes()).unwrap();
    }
    let mut req = fixture_request(&["dev-libs/newpkg"]);
    req.root = dir.to_path_buf();
    let installed = super::super::all_installed_packages(&req.root);
    assert_eq!(
        installed.len(),
        1,
        "expected one vdb package: {installed:?}"
    );
    // `unsafe`: single-threaded test contract, no other test reads this var.
    unsafe {
        std::env::set_var("PORTUALE_PG_TRACE", "1");
    }
    let mut buf = Vec::new();
    for inst in installed.iter() {
        super::pg_trace(
            &mut buf,
            format_args!(
                "{}",
                super::pg_installed_line(inst, portage_atom_pubgrub::InstalledPolicy::Favor)
            ),
        );
    }
    unsafe {
        std::env::remove_var("PORTUALE_PG_TRACE");
    }
    let text = String::from_utf8(buf).expect("trace is utf-8");
    assert!(
        text.contains("pg-installed dev-libs/pgtrecord-1.0 slot=0 policy=Favor"),
        "unexpected trace: {text}"
    );
    // Silent without the env var.
    let mut buf = Vec::new();
    for inst in installed.iter() {
        super::pg_trace(
            &mut buf,
            format_args!(
                "{}",
                super::pg_installed_line(inst, portage_atom_pubgrub::InstalledPolicy::Favor)
            ),
        );
    }
    assert!(buf.is_empty(), "trace leaked without PORTUALE_PG_TRACE=1");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The closure covers only the requested reachability: md5 reads, dep parses
/// and USE runs scale with the request, never the tree.
#[test]
fn closure_covers_only_the_requested_reachability() {
    use super::super::find_repos;
    let req = fixture_request(&["dev-libs/newpkg"]);
    let repos = find_repos(&req.config_root).expect("fixture repos.conf must resolve");
    let (seeds, shallow) = super::closure_seeds(&req).expect("seeds parse");
    assert!(seeds.contains(&"dev-libs/newpkg".to_string()));
    let lazy = lazy_closure(&req, repos, &seeds, &shallow);
    let closure: std::collections::HashSet<String> = lazy
        .closure_cpns()
        .into_iter()
        .map(|cpn| format!("{cpn}"))
        .collect();
    assert!(closure.contains("dev-libs/newpkg"));
    // No other fixture package is reachable from newpkg.
    assert!(
        !closure.contains("dev-libs/diamond"),
        "closure leaked: {closure:?}"
    );
    // The diamond target pulls its whole over-approximated cone.
    let req = fixture_request(&["dev-libs/diamond"]);
    let repos = find_repos(&req.config_root).expect("fixture repos.conf must resolve");
    let (seeds, shallow) = super::closure_seeds(&req).expect("seeds parse");
    let lazy = lazy_closure(&req, repos, &seeds, &shallow);
    let closure: std::collections::HashSet<String> = lazy
        .closure_cpns()
        .into_iter()
        .map(|cpn| format!("{cpn}"))
        .collect();
    for expected in [
        "dev-libs/diamond",
        "dev-libs/shared-a",
        "dev-libs/shared-b",
        "dev-libs/common",
    ] {
        assert!(
            closure.contains(expected),
            "missing {expected}: {closure:?}"
        );
    }
    assert!(
        !closure.contains("dev-libs/newpkg"),
        "closure leaked: {closure:?}"
    );
}

/// The pool is visibility-filtered: `~amd64`-only offers nothing while `amd64`
/// keeps its version.
#[test]
fn load_versions_filters_invisible_candidates() {
    use super::super::find_repos;
    let req = fixture_request(&["dev-libs/maskedpkg"]);
    let repos = find_repos(&req.config_root).expect("fixture repos.conf must resolve");
    let (seeds, shallow) = super::closure_seeds(&req).expect("seeds parse");
    let lazy = lazy_closure(&req, repos, &seeds, &shallow);
    assert!(
        lazy.load_versions("dev-libs/maskedpkg")
            .expect("loads maskedpkg")
            .is_empty(),
        "the ~amd64-only version must be filtered out of the pool"
    );
    let newpkg = lazy.load_versions("dev-libs/newpkg").expect("loads newpkg");
    assert_eq!(newpkg.len(), 1);
    assert_eq!(newpkg[0].version, "1.0");
}

/// With `--usepkg` a visible binary joins the pool and replaces the
/// ebuild of its version, keeping the USE it was built with; without the flag
/// the pool is ebuilds only.
#[test]
fn load_versions_offers_a_binary_that_replaces_its_ebuild_under_usepkg() {
    use super::super::find_repos;
    let binary = std::collections::HashMap::from([
        ("CPV".to_string(), "dev-libs/newpkg-1.0".to_string()),
        ("SLOT".to_string(), "0".to_string()),
        ("KEYWORDS".to_string(), "amd64".to_string()),
        ("EAPI".to_string(), "8".to_string()),
        ("USE".to_string(), "bakedflag".to_string()),
        ("BUILD_ID".to_string(), "1".to_string()),
    ]);
    let pool_of = |usepkg: bool| {
        let mut req = fixture_request(&["dev-libs/newpkg"]);
        req.config.scanned_binpkgs = Some(vec![binary.clone()]);
        req.usepkg = usepkg;
        let repos = find_repos(&req.config_root).expect("fixture repos.conf must resolve");
        let (seeds, shallow) = super::closure_seeds(&req).expect("seeds parse");
        let lazy = lazy_closure(&req, repos, &seeds, &shallow);
        lazy.load_versions("dev-libs/newpkg").expect("loads newpkg")
    };
    let ebuilds = pool_of(false);
    assert_eq!(ebuilds.len(), 1);
    assert!(ebuilds[0].binary.is_none(), "no binary without --usepkg");
    let pool = pool_of(true);
    assert_eq!(pool.len(), 1, "the binary replaces the ebuild of 1.0");
    let built = pool[0]
        .binary
        .as_ref()
        .expect("the 1.0 record is the binary");
    assert!(built.use_set.contains("bakedflag"));
    assert_eq!(built.build_id.as_deref(), Some("1"));
}

/// `--usepkgonly` drops the ebuild pool, so a cp with an ebuild but
/// no binary offers nothing, and one with a binary offers only the binary.
#[test]
fn usepkgonly_offers_binaries_and_no_ebuilds() {
    use super::super::find_repos;
    let binary = std::collections::HashMap::from([
        ("CPV".to_string(), "dev-libs/newpkg-1.0".to_string()),
        ("SLOT".to_string(), "0".to_string()),
        ("KEYWORDS".to_string(), "amd64".to_string()),
        ("EAPI".to_string(), "8".to_string()),
    ]);
    let pool_of = |binaries: Vec<std::collections::HashMap<String, String>>| {
        let mut req = fixture_request(&["dev-libs/newpkg"]);
        req.config.scanned_binpkgs = Some(binaries);
        req.usepkgonly = true;
        let repos = find_repos(&req.config_root).expect("fixture repos.conf must resolve");
        let (seeds, shallow) = super::closure_seeds(&req).expect("seeds parse");
        let lazy = lazy_closure(&req, repos, &seeds, &shallow);
        lazy.load_versions("dev-libs/newpkg").expect("loads newpkg")
    };
    assert!(
        pool_of(Vec::new()).is_empty(),
        "the ebuild of newpkg-1.0 must not be offered"
    );
    let pool = pool_of(vec![binary]);
    assert_eq!(pool.len(), 1);
    assert!(pool[0].binary.is_some());
}

/// A binary's recorded DEPEND/BDEPEND are dropped (parsed and raw)
/// unless bdeps is on; its RDEPEND stays either way.
#[test]
fn a_binary_record_drops_build_time_deps_unless_bdeps_is_on() {
    use super::super::find_repos;
    let binary = std::collections::HashMap::from([
        ("CPV".to_string(), "dev-libs/newpkg-1.0".to_string()),
        ("SLOT".to_string(), "0".to_string()),
        ("KEYWORDS".to_string(), "amd64".to_string()),
        ("EAPI".to_string(), "8".to_string()),
        ("DEPEND".to_string(), "dev-libs/builddep".to_string()),
        ("BDEPEND".to_string(), "dev-libs/buildtool".to_string()),
        ("RDEPEND".to_string(), "dev-libs/rundep".to_string()),
    ]);
    let record_with = |with_bdeps: bool| {
        let mut req = fixture_request(&["dev-libs/newpkg"]);
        req.config.scanned_binpkgs = Some(vec![binary.clone()]);
        // `--usepkgonly` keeps the changed-deps filter off, so the binary's own
        // recorded deps may differ from the ebuild's.
        req.usepkgonly = true;
        req.with_bdeps = with_bdeps;
        let repos = find_repos(&req.config_root).expect("fixture repos.conf must resolve");
        let (seeds, shallow) = super::closure_seeds(&req).expect("seeds parse");
        let lazy = lazy_closure(&req, repos, &seeds, &shallow);
        lazy.load_versions("dev-libs/newpkg")
            .expect("loads newpkg")
            .iter()
            .find(|v| v.binary.is_some())
            .cloned()
            .expect("the binary record")
    };
    let off = record_with(false);
    assert!(off.raw_deps[0].is_empty() && off.raw_deps[2].is_empty());
    assert!(off.deps[0].is_empty() && off.deps[2].is_empty());
    assert_eq!(off.raw_deps[1], "dev-libs/rundep");
    let on = record_with(true);
    assert_eq!(on.raw_deps[0], "dev-libs/builddep");
    assert_eq!(on.raw_deps[2], "dev-libs/buildtool");
}

/// A binary's optional build-time deps keep only the satisfiable atoms; an
/// absent atom, a blocker, and an empty group disappear.
#[test]
fn binary_build_time_deps_keep_only_satisfiable_atoms() {
    use super::super::find_repos;
    let req = fixture_request(&["dev-libs/newpkg"]);
    let repos = find_repos(&req.config_root).expect("fixture repos.conf must resolve");
    let (seeds, shallow) = super::closure_seeds(&req).expect("seeds parse");
    let lazy = lazy_closure(&req, repos, &seeds, &shallow);
    let parse = |s: &str| portage_solver::DepEntry::parse(s).expect("dep parses");
    let classes = [
        parse("dev-libs/newpkg !dev-libs/samepkg dev-libs/absent"),
        Vec::new(),
        parse("|| ( dev-libs/absent dev-libs/newpkg )"),
        Vec::new(),
        Vec::new(),
    ];
    let kept = super::without_unsatisfied_binary_build_deps(&lazy, &[], &classes);
    assert_eq!(kept[0], parse("dev-libs/newpkg"));
    assert_eq!(kept[2], parse("|| ( dev-libs/newpkg )"));
}

/// Bridge entries report matched blockers through the shared walk-path helper,
/// in the walk's own shapes.
#[test]
fn bridge_entries_report_matched_blockers() {
    use super::super::active_resolver_for;
    let mut req = fixture_request(&["dev-libs/graphblockerparent"]);
    req.solver = super::super::SolverKind::PubGrub;
    let result = active_resolver_for(super::super::SolverKind::PubGrub)
        .resolve(&req)
        .expect("graphblockerparent solves");
    let weak = result
        .entries
        .iter()
        .find(|e| e.package == "weakblockerpkg")
        .expect("weakblockerpkg entry");
    assert_eq!(
        weak.blockers,
        vec![super::super::BlockerConflict {
            atom_str: "!dev-libs/blockerpartnerpkg".to_string(),
            strong: false,
            matched_category: "dev-libs".to_string(),
            matched_package: "blockerpartnerpkg".to_string(),
            matched_version: "1.0".to_string(),
            // Merge-bound match with a merging parent: unresolved.
            unsolvable: true,
            satisfied_by: None,
            tree_scheduled_uninstall: false,
        }]
    );

    let kind = super::super::SolverKind::PubGrub;
    let mut req = fixture_request(&["dev-libs/blockerpkg"]);
    req.solver = kind;
    let result = active_resolver_for(kind)
        .resolve(&req)
        .expect("blockerpkg solves");
    let entry = result
        .entries
        .iter()
        .find(|e| e.package == "blockerpkg")
        .expect("blockerpkg entry");
    assert_eq!(
        entry.blockers,
        vec![super::super::BlockerConflict {
            atom_str: "!!dev-libs/samepkg".to_string(),
            strong: true,
            matched_category: "dev-libs".to_string(),
            matched_package: "samepkg".to_string(),
            matched_version: "1.0".to_string(),
            // Not walked graph nodes, so Portage uninstalls the match.
            unsolvable: false,
            satisfied_by: Some(super::super::BlockerSatisfiedBy::Uninstall {
                cpv: "dev-libs/samepkg-1.0".to_string(),
                anchor: ("dev-libs".to_string(), "blockerpkg".to_string()),
            }),
            tree_scheduled_uninstall: false,
        }]
    );
}

/// Plans moving a slot's sub-slot reinstall stale `:=` consumers via the
/// walk's fixpoint, recording the `(provider, consumer)` pair.
#[test]
fn bridge_plans_schedule_stale_equals_consumer_reinstalls() {
    use std::io::Write as _;
    let dir = TempDir::new("portage-bridge-slotop");
    let _ = std::fs::remove_dir_all(&dir);
    let mk = |name: &str, files: &[(&str, &str)]| {
        let d = dir.join("var/db/pkg/dev-libs").join(name);
        std::fs::create_dir_all(&d).unwrap();
        for (file, content) in files {
            let mut f = std::fs::File::create(d.join(file)).unwrap();
            f.write_all(content.as_bytes()).unwrap();
        }
    };
    mk(
        "slotbindtarget-1.0",
        &[
            ("CATEGORY", "dev-libs\n"),
            ("SLOT", "2\n"),
            ("repository", "testrepo\n"),
        ],
    );
    mk(
        "slotbindconsumer-1.0",
        &[
            ("CATEGORY", "dev-libs\n"),
            ("SLOT", "0\n"),
            ("repository", "testrepo\n"),
            ("RDEPEND", "dev-libs/slotbindtarget:2/2=\n"),
        ],
    );
    mk(
        "slotbindfresh-1.0",
        &[
            ("CATEGORY", "dev-libs\n"),
            ("SLOT", "0\n"),
            ("repository", "testrepo\n"),
            ("RDEPEND", "dev-libs/slotbindtarget:2/9=\n"),
        ],
    );
    let mut req = fixture_request(&["dev-libs/slotbindtarget"]);
    req.root = dir.to_path_buf();
    req.solver = super::super::SolverKind::PubGrub;
    req.rebuild_if_new_slot = true;
    req.config.complete_seed_atoms = vec![
        "dev-libs/slotbindconsumer".to_string(),
        "dev-libs/slotbindfresh".to_string(),
    ];
    let result = super::super::active_resolver_for(super::super::SolverKind::PubGrub)
        .resolve(&req)
        .expect("slotbindtarget resolves");
    let by_pkg = |p: &str| {
        result
            .entries
            .iter()
            .find(|e| e.package == p)
            .unwrap_or_else(|| {
                panic!(
                    "no {p} entry in {:?}",
                    result
                        .entries
                        .iter()
                        .map(|e| format!("{}/{}", e.category, e.package))
                        .collect::<Vec<_>>()
                )
            })
    };
    // Only the stale consumer reinstalls as a slot-operator rebuild.
    assert!(matches!(
        by_pkg("slotbindtarget").outcome,
        super::super::PretendOutcome::Upgrade { .. }
    ));
    let consumer = by_pkg("slotbindconsumer");
    assert!(
        matches!(
            consumer.outcome,
            super::super::PretendOutcome::Reinstall {
                slot_operator_rebuild: true,
                ..
            }
        ),
        "unexpected outcome: {:?}",
        consumer.outcome
    );
    assert!(!result.abi_rebuilds.is_empty());
    assert!(
        result.entries.iter().all(|e| e.package != "slotbindfresh"),
        "the fresh :2/9= consumer is already bound correctly -- never rebuilt"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// Bridge entries carry walk-derived `deps` edges, so the shared sort -- not
/// engine install order -- decides the display order.
#[test]
fn bridge_entries_carry_merge_order_dep_edges() {
    let kind = super::super::SolverKind::PubGrub;
    let mut req = fixture_request(&["dev-libs/diamond"]);
    req.solver = kind;
    let result = active_resolver_for(kind)
        .resolve(&req)
        .expect("diamond resolves");
    assert_eq!(result.entries.len(), 4);
    let diamond = result
        .entries
        .iter()
        .find(|e| e.package == "diamond")
        .expect("diamond entry");
    let mut dep_pkgs: Vec<&str> = diamond.deps.iter().map(|d| d.package.as_str()).collect();
    dep_pkgs.sort();
    dep_pkgs.dedup();
    assert_eq!(dep_pkgs, vec!["shared-a", "shared-b"]);
}

/// The pubgrub bridge renders the walk's forced/masked `( )` wraps (same fixture
/// package the walk-path contract pins).
#[test]
fn bridge_use_display_wraps_forced_and_masked_flags() {
    let kind = super::super::SolverKind::PubGrub;
    let mut req = fixture_request(&["dev-libs/pkgusemaskforcepkg"]);
    req.solver = kind;
    // One synthetic repo level forcing `forceflag` and masking `maskflag`.
    req.config.use_mask_force_levels = vec![portage_profile::UseMaskForceLevel {
        package_use_force: vec![(
            "dev-libs/pkgusemaskforcepkg".to_string(),
            vec!["forceflag".to_string()],
        )],
        package_use_mask: vec![(
            "dev-libs/pkgusemaskforcepkg".to_string(),
            vec!["maskflag".to_string()],
        )],
        ..Default::default()
    }];
    let result = active_resolver_for(kind)
        .resolve(&req)
        .expect("pkgusemaskforcepkg resolves");
    assert_eq!(result.entries.len(), 1);
    let body: String = result.entries[0]
        .use_expand_display
        .iter()
        .map(|(_, text)| text.clone())
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        body.contains("(forceflag)"),
        "forced flag unwrapped ({kind:?}): {body}"
    );
    assert!(
        body.contains("(-maskflag)"),
        "masked flag unwrapped ({kind:?}): {body}"
    );
}

/// An upgrade row is diffed against the installed package it replaces, like the
/// default solver's: `-change*`, `added%*`, `(-drop%)`, a plain `keep`.
#[test]
fn p714_upgrade_row_is_compared_with_the_installed_package() {
    let mut req = fixture_request(&["dev-libs/upgradeusepkg"]);
    req.solver = super::super::SolverKind::PubGrub;
    req.update = true;
    let result = active_resolver_for(super::super::SolverKind::PubGrub)
        .resolve(&req)
        .expect("upgradeusepkg resolves");
    let body: String = result.entries[0]
        .use_expand_display
        .iter()
        .map(|(_, text)| text.clone())
        .collect::<Vec<_>>()
        .join(" ");
    assert_eq!(body, "added%* keep -change* (-drop%)");
}

/// A merge-bound pubgrub entry carries what `--json` needs to check the plan on
/// its own: the dependency strings, `IUSE` and the USE they were evaluated against.
#[test]
fn p716_merge_bound_entry_carries_its_dep_input() {
    let mut req = fixture_request(&["dev-libs/upgradeusepkg"]);
    req.solver = super::super::SolverKind::PubGrub;
    req.update = true;
    let result = active_resolver_for(super::super::SolverKind::PubGrub)
        .resolve(&req)
        .expect("upgradeusepkg resolves");
    let input = result.entries[0]
        .dep_input
        .as_ref()
        .expect("the entry has a dep input");
    assert_eq!(input.metadata["IUSE"], "+keep -change +added");
    assert!(input.use_flags.contains("added") && !input.use_flags.contains("change"));
}

/// The bridge reports the unbreakable build-time cycle through the walk's own
/// map.
#[test]
fn bridge_plan_reports_the_unbreakable_build_time_cycle() {
    let mut req = fixture_request(&["dev-libs/hardcyclea"]);
    req.solver = super::super::SolverKind::PubGrub;
    let result = active_resolver_for(super::super::SolverKind::PubGrub)
        .resolve(&req)
        .expect("hardcyclea solves under pubgrub");
    assert_eq!(result.circular_deps.len(), 1);
    let cycle = &result.circular_deps[0];
    assert!(
        cycle.contains(&"dev-libs/hardcyclea-1.0".to_string())
            && cycle.contains(&"dev-libs/hardcycleb-1.0".to_string()),
        "unexpected cycle: {cycle:?}"
    );
}

/// Merge-bound `cpv:slot` strings, sorted, for the pubgrub S1 pins.
fn pg34_plan(result: &super::super::GraphResult) -> Vec<String> {
    let mut planned: Vec<String> = result
        .entries
        .iter()
        .filter_map(|e| {
            super::super::merge_bound_cpv(e)
                .map(|cpv| format!("{cpv}:{}", e.slot.clone().unwrap_or_default()))
        })
        .collect();
    planned.sort();
    planned
}

/// #34 S1: a bare multi-slot target plans only its best visible slot
/// (Portage `_greedy_slots`); the bridge still plans slot 1 as well.
#[test]
fn pg34_sib_pubgrub_plans_best_slot_only() {
    let mut req = fixture_request(&["dev-libs/pg34-sib"]);
    req.solver = super::super::SolverKind::PubGrub;
    // `-pv`: not selective, no update, build deps on.
    req.selective = false;
    req.with_bdeps = true;
    let result = active_resolver_for(super::super::SolverKind::PubGrub)
        .resolve(&req)
        .expect("pg34-sib resolves");
    assert_eq!(pg34_plan(&result), ["dev-libs/pg34-sib-2:2"]);
}

/// #34 S1: without `--update` no installed slot joins the plan
/// (Portage `_greedy_slots`); the bridge still upgrades slot 1.
#[test]
fn pg34_gs_pubgrub_pv_plans_new_slot_only() {
    let mut req = fixture_request(&["dev-libs/pg34-gs"]);
    req.solver = super::super::SolverKind::PubGrub;
    // `-pv`: not selective, no update, build deps on.
    req.selective = false;
    req.with_bdeps = true;
    let result = active_resolver_for(super::super::SolverKind::PubGrub)
        .resolve(&req)
        .expect("pg34-gs resolves");
    assert_eq!(pg34_plan(&result), ["dev-libs/pg34-gs-2:2"]);
}

/// #34 S1: with `--update` the installed slot upgrades in place.
#[test]
fn pg34_gs_pubgrub_pvu_upgrades_installed_slot() {
    let mut req = fixture_request(&["dev-libs/pg34-gs"]);
    req.solver = super::super::SolverKind::PubGrub;
    // `-pvu`: selective through `--update`, build deps on.
    req.selective = true;
    req.update = true;
    req.with_bdeps = true;
    let result = active_resolver_for(super::super::SolverKind::PubGrub)
        .resolve(&req)
        .expect("pg34-gs resolves");
    assert_eq!(
        pg34_plan(&result),
        ["dev-libs/pg34-gs-1.1:1", "dev-libs/pg34-gs-2:2"]
    );
}

/// A set member selects no extra slot: Portage expands slots only for
/// atoms written on the command line.
// Portage: depgraph.py, select_files (`isinstance(arg, AtomArg)`)
#[test]
fn pg34_gs_pubgrub_set_member_upgrades_no_lower_slot() {
    let mut req = fixture_request(&["dev-libs/pg34-gs"]);
    req.solver = super::super::SolverKind::PubGrub;
    req.set_args = req.atoms.iter().cloned().collect();
    req.selective = true;
    req.update = true;
    req.with_bdeps = true;
    let result = active_resolver_for(super::super::SolverKind::PubGrub)
        .resolve(&req)
        .expect("pg34-gs resolves");
    assert_eq!(pg34_plan(&result), ["dev-libs/pg34-gs-2:2"]);
}

/// #34 S2: request + closure + installed set for the pg34 arg/app fixtures.
/// `with_bdeps` on (like `-pv`); each test sets `selective`/`update`/`empty`
/// explicitly before resolving or computing `KeptInstalled::of`, mirroring
/// the CLI fold (`resolve_plan.rs`: selective = update||newuse||…||noreplace
/// ||newrepo; `-pve` keeps request-level selective, the walk clears it).
/// `fixture_request` defaults `selective` and `with_bdeps` to `false`.
fn pg34_s2_parts(
    atoms: &[&str],
) -> (
    super::super::ResolveRequest,
    super::LazyRepo,
    std::sync::Arc<Vec<super::super::InstalledPackage>>,
) {
    use super::super::{SolverKind, find_repos};
    let mut req = fixture_request(atoms);
    req.solver = SolverKind::PubGrub;
    // Build deps on in every mode; selective/update/empty per test.
    req.with_bdeps = true;
    let repos = find_repos(&req.config_root).expect("fixture repos.conf must resolve");
    let (seeds, shallow) = super::closure_seeds(&req).expect("seeds parse");
    let lazy = lazy_closure(&req, repos, &seeds, &shallow);
    let installed = super::super::all_installed_packages(&req.root);
    (req, lazy, installed)
}

/// #34 S2: the kept/rebuild cpv set. Non-selective `-pv` rebuilds the
/// installed best accepted version of the root target; selective `-pvn`
/// rebuilds nothing; `-pve` rebuilds every installed cpv.
#[test]
fn pg34_arg_kept_rebuild_set_follows_selectivity() {
    let (mut req, lazy, installed) = pg34_s2_parts(&["dev-libs/pg34-arg"]);
    // `-pv`: not selective, no update.
    req.selective = false;
    let kept = super::KeptInstalled::of(&req, &lazy, &installed);
    assert!(
        kept.installed.contains("dev-libs/pg34-arg-1"),
        "the vdb cpv is kept"
    );
    assert_eq!(
        kept.rebuild,
        std::collections::HashSet::from(["dev-libs/pg34-arg-1".to_string()]),
        "only the named installed target rebuilds under -pv"
    );
    assert!(!kept.deep, "no --deep under -pv");

    // `-pvn`: selective through `--noreplace`.
    req.selective = true;
    let kept = super::KeptInstalled::of(&req, &lazy, &installed);
    assert!(
        kept.rebuild.is_empty(),
        "selective -pvn rebuilds nothing: {:?}",
        kept.rebuild
    );

    // `-pve`: the request level keeps selective (the walk clears it);
    // `empty` alone drives the rebuild set.
    req.empty = true;
    let kept = super::KeptInstalled::of(&req, &lazy, &installed);
    assert!(
        kept.rebuild.contains("dev-libs/pg34-arg-1")
            && kept.rebuild.contains("dev-libs/pg34-lib-1"),
        "emptytree rebuilds every installed cpv"
    );
    assert!(kept.deep, "--emptytree counts as deep");
}

/// #34 S2: the named installed target registers `InstalledPolicy::Rebuild`
/// (a selective resolve keeps `Favor`); an installed non-target stays `Favor`.
#[test]
fn pg34_arg_installed_policy_rebuild_for_named_target_only() {
    use portage_atom_pubgrub::InstalledPolicy;
    let (mut req, lazy, installed) = pg34_s2_parts(&["dev-libs/pg34-arg"]);
    // `-pv`: not selective, no update.
    req.selective = false;
    let kept = super::KeptInstalled::of(&req, &lazy, &installed);
    let (seeds, shallow) = super::closure_seeds(&req).expect("seeds parse");
    let seed_cpns: Vec<portage_solver::Cpn> = seeds
        .iter()
        .chain(shallow.iter())
        .filter_map(|cp| portage_solver::Cpn::parse(cp).ok())
        .collect();
    let provider = super::pubgrub_provider(
        &req,
        &lazy,
        &kept,
        &installed,
        &seed_cpns,
        &super::OrChoiceOverrides::new(),
    );
    let slotted = |cp: &str, slot: &str| {
        portage_atom_pubgrub::PortagePackage::slotted(
            portage_solver::Cpn::parse(cp).expect("cp parses"),
            super::interned(slot),
        )
    };
    assert_eq!(
        provider.installed_policy(&slotted("dev-libs/pg34-arg", "0")),
        Some(InstalledPolicy::Rebuild)
    );
    assert_eq!(
        provider.installed_policy(&slotted("dev-libs/pg34-lib", "0")),
        Some(InstalledPolicy::Favor),
        "an installed non-target is kept, not rebuilt"
    );

    // `-pvn`: selective through `--noreplace`.
    req.selective = true;
    let kept = super::KeptInstalled::of(&req, &lazy, &installed);
    let provider = super::pubgrub_provider(
        &req,
        &lazy,
        &kept,
        &installed,
        &seed_cpns,
        &super::OrChoiceOverrides::new(),
    );
    assert_eq!(
        provider.installed_policy(&slotted("dev-libs/pg34-arg", "0")),
        Some(InstalledPolicy::Favor),
        "selective -pvn keeps Favor"
    );
}

/// #34 S2: `-pv` on the installed named argument plans `N pg34-new` +
/// a bare, reasonless `R pg34-arg` (Portage `depgraph.py` named-argument
/// reinstall); the rebuilt target's RDEPEND expands, so pg34-new appears.
#[test]
fn pg34_arg_pubgrub_pv_reinstalls_named_argument() {
    let (mut req, _, _) = pg34_s2_parts(&["dev-libs/pg34-arg"]);
    // `-pv`: not selective, no update, build deps on.
    req.selective = false;
    let result = active_resolver_for(super::super::SolverKind::PubGrub)
        .resolve(&req)
        .expect("pg34-arg resolves");
    assert_eq!(
        pg34_plan(&result),
        ["dev-libs/pg34-arg-1:0", "dev-libs/pg34-new-1:0"]
    );
    let new = result
        .entries
        .iter()
        .find(|e| e.package == "pg34-new")
        .expect("pg34-new entry");
    assert!(
        matches!(new.outcome, super::super::PretendOutcome::New { .. }),
        "unexpected outcome: {:?}",
        new.outcome
    );
    let arg = result
        .entries
        .iter()
        .find(|e| e.package == "pg34-arg")
        .expect("pg34-arg entry");
    match &arg.outcome {
        super::super::PretendOutcome::Reinstall {
            version,
            changed_flags,
            deps_changed,
            slot_changed,
            rebuilt_binary,
            new_repo,
            slot_operator_rebuild,
        } => {
            assert_eq!(version, "1");
            assert!(changed_flags.is_empty());
            assert!(
                !deps_changed
                    && !slot_changed
                    && !rebuilt_binary
                    && !new_repo
                    && !slot_operator_rebuild,
                "bare reinstall carries no reason"
            );
        }
        other => panic!("expected bare Reinstall, got {other:?}"),
    }
}

/// #34 S2: selective `-pvn` on the up-to-date named argument plans nothing:
/// the kept target is a leaf, so its not-installed dep never enters the plan.
#[test]
fn pg34_arg_pubgrub_pvn_selective_stays_empty() {
    // `-pvn`: selective through `--noreplace`, build deps on.
    let (mut req, _, _) = pg34_s2_parts(&["dev-libs/pg34-arg"]);
    // `-pvn`: selective through `--noreplace`, build deps on.
    req.selective = true;
    let result = active_resolver_for(super::super::SolverKind::PubGrub)
        .resolve(&req)
        .expect("pg34-arg resolves");
    assert!(
        result.entries.iter().all(|e| matches!(
            e.outcome,
            super::super::PretendOutcome::AlreadyInstalled { .. }
        )),
        "nothing merges under -pvn: {:?}",
        result
            .entries
            .iter()
            .map(|e| format!("{}/{} {:?}", e.category, e.package, e.outcome))
            .collect::<Vec<_>>()
    );
}

/// #34 S2: `-pvu` on the up-to-date named argument plans nothing either.
#[test]
fn pg34_arg_pubgrub_pvu_update_stays_empty() {
    // `-pvu`: selective through `--update`, build deps on.
    let (mut req, _, _) = pg34_s2_parts(&["dev-libs/pg34-arg"]);
    // `-pvu`: selective through `--update`, build deps on.
    req.selective = true;
    req.update = true;
    let result = active_resolver_for(super::super::SolverKind::PubGrub)
        .resolve(&req)
        .expect("pg34-arg resolves");
    assert!(
        result.entries.iter().all(|e| matches!(
            e.outcome,
            super::super::PretendOutcome::AlreadyInstalled { .. }
        )),
        "nothing merges under -pvu: {:?}",
        result
            .entries
            .iter()
            .map(|e| format!("{}/{} {:?}", e.category, e.package, e.outcome))
            .collect::<Vec<_>>()
    );
}

/// #34 S2: `-pve` rebuilds the named argument and its new dep.
#[test]
fn pg34_arg_pubgrub_pve_emptytree_reinstalls() {
    // `-pve`: the request level keeps selective (the walk clears it);
    // `empty` alone drives the rebuild set.
    let (mut req, _, _) = pg34_s2_parts(&["dev-libs/pg34-arg"]);
    // `-pve`: `empty` alone drives the rebuild set.
    req.empty = true;
    let result = active_resolver_for(super::super::SolverKind::PubGrub)
        .resolve(&req)
        .expect("pg34-arg resolves");
    assert_eq!(
        pg34_plan(&result),
        ["dev-libs/pg34-arg-1:0", "dev-libs/pg34-new-1:0"]
    );
    let arg = result
        .entries
        .iter()
        .find(|e| e.package == "pg34-arg")
        .expect("pg34-arg entry");
    assert!(
        matches!(arg.outcome, super::super::PretendOutcome::Reinstall { .. }),
        "unexpected outcome: {:?}",
        arg.outcome
    );
}

/// #34 S2: `-pv` on pg34-app plans only the new target. The installed dep
/// pg34-lib is a kept leaf, so transitive pg34-extra never enters the plan
/// (non-regression pin: this cell already matches Portage).
#[test]
fn pg34_app_pubgrub_pv_keeps_installed_dep_a_leaf() {
    // `-pv`: not selective, no update, build deps on.
    let (mut req, _, _) = pg34_s2_parts(&["dev-libs/pg34-app"]);
    // `-pv`: not selective, no update, build deps on.
    req.selective = false;
    let result = active_resolver_for(super::super::SolverKind::PubGrub)
        .resolve(&req)
        .expect("pg34-app resolves");
    assert_eq!(pg34_plan(&result), ["dev-libs/pg34-app-1:0"]);
}

/// #34 S2: `-pvu` on pg34-app plans only the new target (non-regression pin).
#[test]
fn pg34_app_pubgrub_pvu_keeps_installed_dep_a_leaf() {
    // `-pvu`: selective through `--update`, build deps on.
    let (mut req, _, _) = pg34_s2_parts(&["dev-libs/pg34-app"]);
    // `-pvu`: selective through `--update`, build deps on.
    req.selective = true;
    req.update = true;
    let result = active_resolver_for(super::super::SolverKind::PubGrub)
        .resolve(&req)
        .expect("pg34-app resolves");
    assert_eq!(pg34_plan(&result), ["dev-libs/pg34-app-1:0"]);
}

/// #34 S3: request for the `-pvuD` cells. `selective`/`update`/`deep` set
/// explicitly like the S2 helper; `dynamic_deps` on like the CLI default;
/// the fixture `package.use` line (`dev-libs/pg34-ulib x`) the container
/// captures were taken with (`fixture_request` builds a bare config, so
/// without it the config USE and the vdb USE agree and the test is vacuous).
fn pg34_s3_request(atoms: &[&str]) -> super::super::ResolveRequest {
    use super::super::{Deep, SolverKind};
    let mut req = fixture_request(atoms);
    req.solver = SolverKind::PubGrub;
    // `-pvuD`: selective through `--update`, unlimited deep, build deps on.
    req.selective = true;
    req.update = true;
    req.deep = Deep::Unlimited;
    req.with_bdeps = true;
    req.dynamic_deps = true;
    req.config
        .package_use
        .push(("dev-libs/pg34-ulib".to_string(), vec!["x".to_string()]));
    req
}

/// #34 S3: under deep, an installed cpv answers the vdb USE, not the
/// config USE. `pg34-ulib` is installed with `USE=""` while the config
/// enables `x` (`package.use`); without the vdb answer its `x?` dep on
/// `pg34-uextra` wrongly enters the `-pvuD` plan.
#[test]
fn pg34_uapp_desired_use_is_vdb_use_under_deep() {
    use portage_atom_pubgrub::PackageRepository;
    let req = pg34_s3_request(&["dev-libs/pg34-uapp"]);
    let repos =
        super::super::find_repos(&req.config_root).expect("fixture repos.conf must resolve");
    let (seeds, shallow) = super::closure_seeds(&req).expect("seeds parse");
    let lazy = lazy_closure(&req, repos, &seeds, &shallow);
    let installed = super::super::all_installed_packages(&req.root);
    let kept = super::KeptInstalled::of(&req, &lazy, &installed);
    assert!(kept.deep, "the S3 request counts as deep");
    let bridge = super::BridgeRepo {
        lazy,
        kept,
        installed: installed.to_vec(),
        or_overrides: super::OrChoiceOverrides::new(),
        progress: None,
    };
    let cpv = portage_solver::Cpv::parse("dev-libs/pg34-ulib-1").expect("cpv parses");
    let use_config = bridge.desired_use(&cpv);
    assert!(
        !use_config.enabled_flags().contains(&super::interned("x")),
        "installed pg34-ulib was built with USE=\"\": x must stay off"
    );
}

/// #34 S3: without deep the config USE still answers (the S2 leaf rule
/// empties the deps, so the flag value is unobservable there; this pins
/// the reader choice itself).
#[test]
fn pg34_uapp_desired_use_is_config_use_without_deep() {
    use portage_atom_pubgrub::PackageRepository;
    let mut req = pg34_s3_request(&["dev-libs/pg34-uapp"]);
    req.deep = super::super::Deep::NotRequested;
    let repos =
        super::super::find_repos(&req.config_root).expect("fixture repos.conf must resolve");
    let (seeds, shallow) = super::closure_seeds(&req).expect("seeds parse");
    let lazy = lazy_closure(&req, repos, &seeds, &shallow);
    let installed = super::super::all_installed_packages(&req.root);
    let kept = super::KeptInstalled::of(&req, &lazy, &installed);
    assert!(!kept.deep, "no --deep in this request");
    let bridge = super::BridgeRepo {
        lazy,
        kept,
        installed: installed.to_vec(),
        or_overrides: super::OrChoiceOverrides::new(),
        progress: None,
    };
    let cpv = portage_solver::Cpv::parse("dev-libs/pg34-ulib-1").expect("cpv parses");
    let use_config = bridge.desired_use(&cpv);
    assert!(
        use_config.enabled_flags().contains(&super::interned("x")),
        "without deep the package.use x flag answers"
    );
}

/// #34 S3: `versions_for` offers an installed version absent from the repo
/// with its vdb deps (`pg34-gone` → `pg34-gextra`), instead of leaving the
/// crate's empty-deps stub in place.
#[test]
fn pg34_gone_versions_for_offers_vdb_deps() {
    use portage_atom_pubgrub::PackageRepository;
    let req = pg34_s3_request(&["dev-libs/pg34-gapp"]);
    let repos =
        super::super::find_repos(&req.config_root).expect("fixture repos.conf must resolve");
    let (seeds, shallow) = super::closure_seeds(&req).expect("seeds parse");
    let lazy = lazy_closure(&req, repos, &seeds, &shallow);
    let installed = super::super::all_installed_packages(&req.root);
    let kept = super::KeptInstalled::of(&req, &lazy, &installed);
    let bridge = super::BridgeRepo {
        lazy,
        kept,
        installed: installed.to_vec(),
        or_overrides: super::OrChoiceOverrides::new(),
        progress: None,
    };
    let cpn = portage_solver::Cpn::parse("dev-libs/pg34-gone").expect("cpn parses");
    let rows = bridge.versions_for(&cpn);
    assert_eq!(rows.len(), 1, "the installed-only version is offered");
    assert_eq!(format!("{}", rows[0].0), "dev-libs/pg34-gone-1");
    assert_eq!(rows[0].1.slot, Some(super::interned("0")));
    let mut refs = Vec::new();
    super::referenced_cpns(&rows[0].1.deps.rdepend, &mut refs);
    assert_eq!(refs, ["dev-libs/pg34-gextra"]);
}

/// #34 S3: `-pvuD` on pg34-uapp plans only the new target. The installed
/// dep keeps its vdb `USE=""`, so the `x?` dep on pg34-uextra stays off
/// (Portage `N pg34-uapp` only; pubgrub used to add `N pg34-uextra` from
/// the config USE).
#[test]
fn pg34_uapp_pubgrub_pvud_uses_vdb_use() {
    let req = pg34_s3_request(&["dev-libs/pg34-uapp"]);
    let result = active_resolver_for(super::super::SolverKind::PubGrub)
        .resolve(&req)
        .expect("pg34-uapp resolves");
    assert_eq!(pg34_plan(&result), ["dev-libs/pg34-uapp-1:0"]);
}

/// #34 S3: `-pvuD` on pg34-gapp plans the installed-only dep's own dep.
/// `pg34-gone` is installed but not in the repo; Portage expands it from
/// the vdb (`N pg34-gextra + N pg34-gapp`), pubgrub used to plan only
/// `N pg34-gapp`.
#[test]
fn pg34_gapp_pubgrub_pvud_expands_installed_only() {
    let req = pg34_s3_request(&["dev-libs/pg34-gapp"]);
    let result = active_resolver_for(super::super::SolverKind::PubGrub)
        .resolve(&req)
        .expect("pg34-gapp resolves");
    assert_eq!(
        pg34_plan(&result),
        ["dev-libs/pg34-gapp-1:0", "dev-libs/pg34-gextra-1:0"]
    );
}

/// #34 S3 non-regression: `-pvuD` on pg34-app still plans the fresh dep
/// (`N pg34-extra + N pg34-app`, like Portage): S2's leaf rule stays off
/// under deep and the vdb reader agrees with the repo for pg34-lib.
#[test]
fn pg34_app_pubgrub_pvud_expands_fresh_dep() {
    let req = pg34_s3_request(&["dev-libs/pg34-app"]);
    let result = active_resolver_for(super::super::SolverKind::PubGrub)
        .resolve(&req)
        .expect("pg34-app resolves");
    assert_eq!(
        pg34_plan(&result),
        ["dev-libs/pg34-app-1:0", "dev-libs/pg34-extra-1:0"]
    );
}

/// `-pvuD` on pg34-blib plans `U pg34-btool-2` under pubgrub: an
/// installed, already-built parent's BDEPEND is traversed when bdeps is
/// on (Portage `_add_pkg_deps`; captures
/// `361-blib-pvuD-noflags.txt`/`361-blib-pvuD-bdy.txt` plan
/// `U pg34-btool-2`, `Total: 1 package (1 upgrade)`).
#[test]
fn pg34_blib_pubgrub_pvud_plans_nothing() {
    let req = pg34_s3_request(&["dev-libs/pg34-blib"]);
    let result = active_resolver_for(super::super::SolverKind::PubGrub)
        .resolve(&req)
        .expect("pg34-blib resolves");
    assert_eq!(pg34_plan(&result), ["dev-libs/pg34-btool-2:0"]);
}

/// #34 S3 non-regression: `-pvuD --with-bdeps=n` on pg34-blib plans
/// nothing either (Portage agrees; the ebuild DESCRIPTIONs record the
/// corrected guard).
#[test]
fn pg34_blib_pubgrub_pvud_nobdeps_plans_nothing() {
    let mut req = pg34_s3_request(&["dev-libs/pg34-blib"]);
    req.with_bdeps = false;
    let result = active_resolver_for(super::super::SolverKind::PubGrub)
        .resolve(&req)
        .expect("pg34-blib resolves");
    assert_eq!(pg34_plan(&result), Vec::<String>::new());
}

/// `-pvu --deep=1` on dev-libs/deeppkg plans nothing.
/// deeppkg (installed, depth 0) recurses since 0 < 1, discovering
/// installed deeppkg2 at depth 1 -- but deeppkg2 itself does NOT
/// recurse (1 < 1 is false), so newpkg is never reached, exactly like
/// the default solver (Portage `_too_deep`, `depgraph.py:7359-7375`;
/// pmtest `test_deep_bounded_depth_stops_short_of_the_full_chain`).
#[test]
fn pg432_deep_bounded_one_plans_nothing() {
    let mut req = pg34_s3_request(&["dev-libs/deeppkg"]);
    req.deep = super::super::Deep::Bounded(1);
    let result = active_resolver_for(super::super::SolverKind::PubGrub)
        .resolve(&req)
        .expect("deeppkg resolves");
    assert_eq!(pg34_plan(&result), Vec::<String>::new());
}

/// `-pvu --deep=2` on dev-libs/deeppkg plans newpkg.
/// deeppkg2 at depth 1 recurses since 1 < 2, reaching newpkg (New) --
/// the same plan the default solver prints, and the same as unlimited
/// `--deep`.
#[test]
fn pg432_deep_bounded_two_plans_newpkg() {
    let mut req = pg34_s3_request(&["dev-libs/deeppkg"]);
    req.deep = super::super::Deep::Bounded(2);
    let result = active_resolver_for(super::super::SolverKind::PubGrub)
        .resolve(&req)
        .expect("deeppkg resolves");
    assert_eq!(pg34_plan(&result), ["dev-libs/newpkg-1.0:0"]);
}

/// #34 S4 request: like the S3 `-pvuD` folds, plus the S4 engine-switch
/// inputs (`newuse`, `empty`, `nodeps`) set explicitly per test, mirroring
/// the CLI fold (`resolve_plan.rs`: selective = update||newuse||…; the
/// walk clears selective for `-e`; `-O` sets `nodeps`).
/// `fixture_request` defaults every one of these to `false`/`NotRequested`.
fn pg34_s4_request(atoms: &[&str]) -> super::super::ResolveRequest {
    let mut req = pg34_s3_request(atoms);
    req.newuse = false;
    req.empty = false;
    req.nodeps = false;
    req
}

/// #34 S4: `-pvuD` upgrades an installed dep in its slot
/// (`set_prefer_update(update && deep && !empty)`). `pg34-dlib-1` is
/// installed with `-2` in the repo; Portage plans `U pg34-dlib-2 +
/// N pg34-dtop`, pubgrub used to plan only `N pg34-dtop`.
#[test]
fn pg34_dtop_pubgrub_pvud_upgrades_installed_dep() {
    // `-pvuD`: selective through `--update`, unlimited deep, build deps on.
    let req = pg34_s4_request(&["dev-libs/pg34-dtop"]);
    let result = active_resolver_for(super::super::SolverKind::PubGrub)
        .resolve(&req)
        .expect("pg34-dtop resolves");
    assert_eq!(
        pg34_plan(&result),
        ["dev-libs/pg34-dlib-2:0", "dev-libs/pg34-dtop-1:0"]
    );
    let dlib = result
        .entries
        .iter()
        .find(|e| e.package == "pg34-dlib")
        .expect("pg34-dlib entry");
    assert!(
        matches!(dlib.outcome, super::super::PretendOutcome::Upgrade { .. }),
        "unexpected outcome: {:?}",
        dlib.outcome
    );
}

/// #34 S4: `-pvu` without `-D` updates a named target but not its
/// installed dep. `pg34-dtop` is new (plans `N`), its installed dep
/// `pg34-dlib-1` stays (`prefer_update` needs deep); naming
/// `pg34-dlib` directly still upgrades it to `-2` (a root target is
/// never favored).
#[test]
fn pg34_dtop_pubgrub_pvu_updates_named_target_not_installed_dep() {
    // `-pvu`: selective through `--update`, no deep, build deps on.
    let mut req = pg34_s4_request(&["dev-libs/pg34-dtop"]);
    req.deep = super::super::Deep::NotRequested;
    let result = active_resolver_for(super::super::SolverKind::PubGrub)
        .resolve(&req)
        .expect("pg34-dtop resolves");
    assert_eq!(pg34_plan(&result), ["dev-libs/pg34-dtop-1:0"]);

    let mut req = pg34_s4_request(&["dev-libs/pg34-dlib"]);
    req.deep = super::super::Deep::NotRequested;
    let result = active_resolver_for(super::super::SolverKind::PubGrub)
        .resolve(&req)
        .expect("pg34-dlib resolves");
    assert_eq!(pg34_plan(&result), ["dev-libs/pg34-dlib-2:0"]);
}

/// `-pvuD` on the new parent takes the newest slot. Expected from
/// Portage 3.0.82.2 (`LLM/evidence/2026-10-15-367-s0/cap-top-pvuD-portage.txt`
/// plans `NS s-2 + N top`), never from portuale output.
#[test]
fn pg367_top_pubgrub_pvud_takes_the_newest_slot() {
    // `-pvuD`: selective through `--update`, unlimited deep, build deps on.
    let req = pg34_s4_request(&["dev-libs/pg367-top"]);
    let result = active_resolver_for(super::super::SolverKind::PubGrub)
        .resolve(&req)
        .expect("pg367-top resolves");
    assert_eq!(
        pg34_plan(&result),
        ["dev-libs/pg367-s-2:2", "dev-libs/pg367-top-1:0"]
    );
    let slot = result
        .entries
        .iter()
        .find(|e| e.package == "pg367-s")
        .expect("pg367-s entry");
    assert!(
        matches!(slot.outcome, super::super::PretendOutcome::New { .. }) && slot.new_slot,
        "NS renders New in a new slot: {:?} new_slot={}",
        slot.outcome,
        slot.new_slot
    );
}

/// `-pvD` (deep without update) keeps the installed slot. Expected
/// from Portage 3.0.82.2 (`LLM/evidence/2026-10-15-367-s0/cap-top-pvD-portage.txt`
/// plans `N top` only), never from portuale output.
#[test]
fn pg367_top_pubgrub_pvd_keeps_the_installed_slot() {
    // `-pvD`: deep without update is not selective.
    let mut req = pg34_s4_request(&["dev-libs/pg367-top"]);
    req.selective = false;
    req.update = false;
    req.deep = super::super::Deep::Unlimited;
    let result = active_resolver_for(super::super::SolverKind::PubGrub)
        .resolve(&req)
        .expect("pg367-top resolves");
    assert_eq!(pg34_plan(&result), ["dev-libs/pg367-top-1:0"]);
}

/// `-pvu` without deep keeps the installed slot. Expected from
/// Portage 3.0.82.2 (`LLM/evidence/2026-10-15-367-s0/cap-top-pvu-portage.txt`
/// plans `N top` only), never from portuale output.
#[test]
fn pg367_top_pubgrub_pvu_keeps_the_installed_slot() {
    // `-pvu`: selective through `--update`, no deep, build deps on.
    let mut req = pg34_s4_request(&["dev-libs/pg367-top"]);
    req.deep = super::super::Deep::NotRequested;
    let result = active_resolver_for(super::super::SolverKind::PubGrub)
        .resolve(&req)
        .expect("pg367-top resolves");
    assert_eq!(pg34_plan(&result), ["dev-libs/pg367-top-1:0"]);
}

/// `-pve` takes the newest slot. Expected from Portage 3.0.82.2
/// (`LLM/evidence/2026-10-15-367-s0/cap-top-pve-portage.txt` plans
/// `NS s-2 + N top`), never from portuale output.
#[test]
fn pg367_top_pubgrub_pve_takes_the_newest_slot() {
    // `-pve`: the request level keeps selective unset; `empty` drives it.
    let mut req = pg34_s4_request(&["dev-libs/pg367-top"]);
    req.selective = false;
    req.update = false;
    req.deep = super::super::Deep::NotRequested;
    req.empty = true;
    let result = active_resolver_for(super::super::SolverKind::PubGrub)
        .resolve(&req)
        .expect("pg367-top resolves");
    assert_eq!(
        pg34_plan(&result),
        ["dev-libs/pg367-s-2:2", "dev-libs/pg367-top-1:0"]
    );
}

/// #34 S4: the USE-drift kept/rebuild set. Under `--newuse` the installed
/// `pg34-ulib-1` (vdb `USE=""`, config `x`) joins `rebuild` with its
/// changed flags; without `--newuse`/`--changed-use` it stays kept.
#[test]
fn pg34_ulib_kept_rebuild_set_gains_use_drift() {
    let (mut req, lazy, installed) = pg34_s2_parts(&["dev-libs/pg34-uapp"]);
    // `-pvuDN`: selective through `--update`, unlimited deep, newuse.
    req.selective = true;
    req.update = true;
    req.deep = super::super::Deep::Unlimited;
    req.newuse = true;
    req.dynamic_deps = true;
    req.config
        .package_use
        .push(("dev-libs/pg34-ulib".to_string(), vec!["x".to_string()]));
    let kept = super::KeptInstalled::of(&req, &lazy, &installed);
    assert_eq!(
        kept.use_drift.get("dev-libs/pg34-ulib-1"),
        Some(&vec!["x".to_string()]),
        "USE drift flags: {:?}",
        kept.use_drift
    );
    assert!(
        kept.rebuild.contains("dev-libs/pg34-ulib-1"),
        "drifted cpv rebuilds: {:?}",
        kept.rebuild
    );

    // Same request without `--newuse`: no drift, no rebuild.
    req.newuse = false;
    let kept = super::KeptInstalled::of(&req, &lazy, &installed);
    assert!(
        !kept.rebuild.contains("dev-libs/pg34-ulib-1"),
        "no drift without --newuse: {:?}",
        kept.rebuild
    );
    assert!(kept.use_drift.is_empty());
}

/// `FEATURES=buildpkg-proactive` under `--update --deep`: installed cpvs
/// with no binary package join `rebuild`; without the feature, or without
/// `--update`, none does.
#[test]
fn buildpkg_proactive_kept_rebuild_set() {
    let (mut req, lazy, installed) = pg34_s2_parts(&["dev-libs/pg34-uapp"]);
    req.selective = true;
    req.update = true;
    req.deep = super::super::Deep::Unlimited;
    let kept = super::KeptInstalled::of(&req, &lazy, &installed);
    assert!(kept.rebuild.is_empty(), "feature off: {:?}", kept.rebuild);

    req.buildpkg_proactive = Some(super::super::BuildpkgProactive {
        buildpkg: true,
        buildpkg_live: true,
        ..Default::default()
    });
    let kept = super::KeptInstalled::of(&req, &lazy, &installed);
    assert!(
        kept.rebuild.contains("dev-libs/pg34-ulib-1"),
        "feature on: {:?}",
        kept.rebuild
    );

    req.update = false;
    let kept = super::KeptInstalled::of(&req, &lazy, &installed);
    assert!(kept.rebuild.is_empty(), "no --update: {:?}", kept.rebuild);
}

/// #34 S4: `-pvuDN` on pg34-uapp plans `N uextra + R ulib + N uapp`. The
/// drifted dep rebuilds with the config USE, so its `x?` dep switches on
/// (Portage `USE="x*"`); pubgrub used to plan only `N uapp` (S3's xfail).
#[test]
fn pg34_uapp_pubgrub_pvudn_rebuilds_use_drift() {
    // `-pvuDN`: the S4 request plus `--newuse`.
    let mut req = pg34_s4_request(&["dev-libs/pg34-uapp"]);
    req.newuse = true;
    let result = active_resolver_for(super::super::SolverKind::PubGrub)
        .resolve(&req)
        .expect("pg34-uapp resolves");
    assert_eq!(
        pg34_plan(&result),
        [
            "dev-libs/pg34-uapp-1:0",
            "dev-libs/pg34-uextra-1:0",
            "dev-libs/pg34-ulib-1:0"
        ]
    );
    let ulib = result
        .entries
        .iter()
        .find(|e| e.package == "pg34-ulib")
        .expect("pg34-ulib entry");
    match &ulib.outcome {
        super::super::PretendOutcome::Reinstall { changed_flags, .. } => {
            assert_eq!(changed_flags, &["x".to_string()]);
        }
        other => panic!("expected USE-drift Reinstall, got {other:?}"),
    }
}

/// #34 S4: `-pvN` on the installed named target plans `N uextra +
/// R ulib` (Portage; pubgrub used to plan nothing). `selective_no_update`
/// without `--update` keeps the satisfied target at its installed
/// version instead of upgrading, and the drift rebuild carries the flags.
#[test]
fn pg34_ulib_pubgrub_pvn_newuse_rebuilds_named_target() {
    // `-pvN`: selective through `--newuse`, no update, no deep.
    let mut req = pg34_s4_request(&["dev-libs/pg34-ulib"]);
    req.selective = true;
    req.update = false;
    req.deep = super::super::Deep::NotRequested;
    req.newuse = true;
    let result = active_resolver_for(super::super::SolverKind::PubGrub)
        .resolve(&req)
        .expect("pg34-ulib resolves");
    assert_eq!(
        pg34_plan(&result),
        ["dev-libs/pg34-uextra-1:0", "dev-libs/pg34-ulib-1:0"]
    );
    let ulib = result
        .entries
        .iter()
        .find(|e| e.package == "pg34-ulib")
        .expect("pg34-ulib entry");
    match &ulib.outcome {
        super::super::PretendOutcome::Reinstall { changed_flags, .. } => {
            assert_eq!(changed_flags, &["x".to_string()]);
        }
        other => panic!("expected USE-drift Reinstall, got {other:?}"),
    }
}

/// #34 S4: `-pve` on pg34-uapp plans `N uextra + R ulib + N uapp`
/// (Portage; pubgrub used to plan `R ulib + N uapp` with no `uextra`).
/// Under emptytree every installed cpv rebuilds with the config USE.
#[test]
fn pg34_uapp_pubgrub_pve_rebuilds_with_config_use() {
    // `-pve`: the request level keeps selective unset (the CLI fold sets
    // it only through update/newuse/…); `empty` alone drives the set.
    let mut req = pg34_s4_request(&["dev-libs/pg34-uapp"]);
    req.selective = false;
    req.update = false;
    req.deep = super::super::Deep::NotRequested;
    req.empty = true;
    let result = active_resolver_for(super::super::SolverKind::PubGrub)
        .resolve(&req)
        .expect("pg34-uapp resolves");
    assert_eq!(
        pg34_plan(&result),
        [
            "dev-libs/pg34-uapp-1:0",
            "dev-libs/pg34-uextra-1:0",
            "dev-libs/pg34-ulib-1:0"
        ]
    );
    let ulib = result
        .entries
        .iter()
        .find(|e| e.package == "pg34-ulib")
        .expect("pg34-ulib entry");
    assert!(
        matches!(ulib.outcome, super::super::PretendOutcome::Reinstall { .. }),
        "unexpected outcome: {:?}",
        ulib.outcome
    );
}

/// #34 S4: `-pvO` (`--nodeps`) plans the target only. Both cells already
/// matched Portage; the switch (`set_nodeps`) pins them against
/// dependency expansion.
#[test]
fn pg34_nodeps_pubgrub_pvo_plans_target_only() {
    for atom in ["dev-libs/pg34-dtop", "dev-libs/pg34-app"] {
        // `-pvO`: not selective, no update, no deep, nodeps.
        let mut req = pg34_s4_request(&[atom]);
        req.selective = false;
        req.update = false;
        req.deep = super::super::Deep::NotRequested;
        req.nodeps = true;
        let result = active_resolver_for(super::super::SolverKind::PubGrub)
            .resolve(&req)
            .expect("target resolves");
        let package = atom.split('/').nth(1).expect("cat/pkg");
        assert_eq!(pg34_plan(&result), [format!("dev-libs/{package}-1:0")]);
    }
}

/// #34 S4 non-regression: `-pvuDN` on pg34-gs still plans
/// `NS gs-2 + U gs-1.1` like Portage (this cell already matched; the new
/// switches must not move it).
#[test]
fn pg34_gs_pubgrub_pvudn_stays_equal() {
    // `-pvuDN`: the S4 request plus `--newuse`.
    let mut req = pg34_s4_request(&["dev-libs/pg34-gs"]);
    req.newuse = true;
    let result = active_resolver_for(super::super::SolverKind::PubGrub)
        .resolve(&req)
        .expect("pg34-gs resolves");
    assert_eq!(
        pg34_plan(&result),
        ["dev-libs/pg34-gs-1.1:1", "dev-libs/pg34-gs-2:2"]
    );
}

/// #34 S5 G1: the installed version is keyword-masked, so no visible
/// version is `>=` it and Portage re-selects the best visible one
/// (`_downgrade_probe`, `depgraph.py:2946-2957`, gated on `want_update`,
/// `:3805-3809`). `pg34-downer-2` is installed and `~amd64`-only while
/// `-1` is stable; every `-pv`/`-pvu`/`-pvuD`/`-pvuDN`/`-pve` cell on the
/// named target plans `UD downer-1 + N dep-1` (container captures in
/// `LLM/evidence/2026-10-15-34-s5/g1/`). Pubgrub keeps the installed
/// version instead (omitted, or `R -2` with stub deps under `-e`).
fn pg34_downer_downgrade_outcome(result: &super::super::GraphResult) {
    let downer = result
        .entries
        .iter()
        .find(|e| e.package == "pg34-downer")
        .expect("pg34-downer entry");
    match &downer.outcome {
        super::super::PretendOutcome::Downgrade { from, to } => {
            assert_eq!(from, "2");
            assert_eq!(to, "1");
        }
        other => panic!("expected Downgrade 2 -> 1, got {other:?}"),
    }
}

/// #34 S5 G1: the downgrade-probe set follows Portage's `want_update`
/// gate. `pg34-downer-2` is installed with only stable `-1` visible
/// (nothing `>=` it); `pg34-dlib-1` is installed with `-2` visible
/// (never a downgrade).
#[test]
fn pg34_downer_downgrade_set_follows_update_walk() {
    // Named target without update or deep: a re-select (`arg_atoms`).
    let (mut req, lazy, installed) = pg34_s2_parts(&["dev-libs/pg34-downer"]);
    req.selective = false;
    let kept = super::KeptInstalled::of(&req, &lazy, &installed);
    assert!(
        kept.downgrade.contains("dev-libs/pg34-downer-2"),
        "named masked-installed target downgrades: {:?}",
        kept.downgrade
    );
    assert!(
        !kept.downgrade.contains("dev-libs/pg34-dlib-1"),
        "a version with a visible upgrade never downgrades: {:?}",
        kept.downgrade
    );

    // Unrelated target, no update, no deep: Portage keeps the instance.
    let (mut req, lazy, installed) = pg34_s2_parts(&["dev-libs/pg34-app"]);
    req.selective = false;
    let kept = super::KeptInstalled::of(&req, &lazy, &installed);
    assert!(
        kept.downgrade.is_empty(),
        "nothing downgrades without a walk: {:?}",
        kept.downgrade
    );

    // Update without deep still keeps an installed dep (`_too_deep`).
    let (mut req, lazy, installed) = pg34_s2_parts(&["dev-libs/pg34-app"]);
    req.selective = true;
    req.update = true;
    let kept = super::KeptInstalled::of(&req, &lazy, &installed);
    assert!(
        kept.downgrade.is_empty(),
        "no downgrade without deep: {:?}",
        kept.downgrade
    );

    // Update with deep reaches the masked dep (`want_update` true).
    let (mut req, lazy, installed) = pg34_s2_parts(&["dev-libs/pg34-app"]);
    req.selective = true;
    req.update = true;
    req.deep = super::super::Deep::Unlimited;
    let kept = super::KeptInstalled::of(&req, &lazy, &installed);
    assert!(
        kept.downgrade.contains("dev-libs/pg34-downer-2"),
        "deep update downgrades the masked dep: {:?}",
        kept.downgrade
    );

    // Emptytree re-resolves everything from the repo.
    let (mut req, lazy, installed) = pg34_s2_parts(&["dev-libs/pg34-app"]);
    req.empty = true;
    let kept = super::KeptInstalled::of(&req, &lazy, &installed);
    assert!(
        kept.downgrade.contains("dev-libs/pg34-downer-2"),
        "emptytree downgrades the masked dep: {:?}",
        kept.downgrade
    );
}

/// #34 S5 G1: `-pv` on the named masked-installed target downgrades to
/// the best visible version (Portage `UD downer-1 + N dep-1`; pubgrub
/// used to plan nothing).
#[test]
fn pg34_downer_pubgrub_pv_downgrades_masked_installed() {
    // `-pv`: not selective, no update, no deep, build deps on.
    let mut req = pg34_s4_request(&["dev-libs/pg34-downer"]);
    req.selective = false;
    req.update = false;
    req.deep = super::super::Deep::NotRequested;
    let result = active_resolver_for(super::super::SolverKind::PubGrub)
        .resolve(&req)
        .expect("pg34-downer resolves");
    assert_eq!(
        pg34_plan(&result),
        ["dev-libs/pg34-dep-1:0", "dev-libs/pg34-downer-1:0"]
    );
    pg34_downer_downgrade_outcome(&result);
}

/// #34 S5 G1: `-pvuD` on the named masked-installed target downgrades
/// (Portage `UD downer-1 + N dep-1`; pubgrub used to plan only `N dep-1`
/// while the installed `-2` stayed hidden).
#[test]
fn pg34_downer_pubgrub_pvud_downgrades_masked_installed() {
    // `-pvuD`: selective through `--update`, unlimited deep, build deps on.
    let req = pg34_s4_request(&["dev-libs/pg34-downer"]);
    let result = active_resolver_for(super::super::SolverKind::PubGrub)
        .resolve(&req)
        .expect("pg34-downer resolves");
    assert_eq!(
        pg34_plan(&result),
        ["dev-libs/pg34-dep-1:0", "dev-libs/pg34-downer-1:0"]
    );
    pg34_downer_downgrade_outcome(&result);
}

/// #34 S5 G1: `-pve` on the named masked-installed target downgrades and
/// expands the re-selected version's deps (Portage `UD downer-1 +
/// N dep-1`; pubgrub used to plan `R downer-2` with stub deps + `N dep-1`).
#[test]
fn pg34_downer_pubgrub_pve_downgrades_masked_installed() {
    // `-pve`: the request level keeps selective unset (the CLI fold sets
    // it only through update/newuse/…); `empty` alone drives the set.
    let mut req = pg34_s4_request(&["dev-libs/pg34-downer"]);
    req.selective = false;
    req.update = false;
    req.deep = super::super::Deep::NotRequested;
    req.empty = true;
    let result = active_resolver_for(super::super::SolverKind::PubGrub)
        .resolve(&req)
        .expect("pg34-downer resolves");
    assert_eq!(
        pg34_plan(&result),
        ["dev-libs/pg34-dep-1:0", "dev-libs/pg34-downer-1:0"]
    );
    pg34_downer_downgrade_outcome(&result);
}

/// Round-2 helper: a [`super::SolvedPlan`] from `(cp, version)` members
/// and `(parent cp, child cp)` taken edges.
fn pg34_solved_plan(members: &[(&str, &str)], taken: &[(&str, &str)]) -> super::SolvedPlan {
    super::SolvedPlan {
        members: members
            .iter()
            .map(|(cp, version)| (cp.to_string(), version.to_string()))
            .collect(),
        taken: taken
            .iter()
            .map(|(parent, child)| (parent.to_string(), child.to_string()))
            .collect(),
    }
}

/// #34 S5 G2 (round 2): the parent-USE reinstall pass over an explicit
/// solution-member set. `pg34-capp-1` (not installed) requires
/// `dev-libs/pg34-clib[f]` while the installed `pg34-clib-1` was built
/// with `USE=""` and the repo ebuild carries `IUSE="+f"`
/// (default-on): Portage re-selects the repo ebuild (`R` with the
/// changed flag) and expands `f? ( pg34-cdep )` even without `--deep`
/// (`depgraph.py:6030-6110` region; triage G2). Pubgrub kept the
/// installed child as a hidden S2 leaf instead, dropping the `R` row
/// and the subtree.
///
/// Round 1 evaluated every reachable cp's strings pre-solve, so a USE
/// atom from a package the solve never selects (an untaken `||`
/// branch, an unselected version) rebuilt the installed child anyway
/// (`dev-qt/qtwebengine` rebuilding `dev-libs/libxml2` for an
/// `app-editors/vim` probe: bed delta +1208 extras in `-pv`). The pass
/// now only reads solution members' strings: the out-of-plan arm below
/// pins that a non-member parent contributes nothing.
#[test]
fn pg34_capp_kept_parent_use_atom_reinstalls_child() {
    // `-pv`: not selective, no update, no deep. The base set knows no
    // G2 rebuilds; the pass with the merged parent as a member
    // evaluates its `clib[f]` atom against the installed instance.
    let (mut req, lazy, installed) = pg34_s2_parts(&["dev-libs/pg34-capp"]);
    req.selective = false;
    let mut kept = super::KeptInstalled::of(&req, &lazy, &installed);
    assert!(
        !kept.rebuild.contains("dev-libs/pg34-clib-1"),
        "base set carries no parent-USE rebuilds: {:?}",
        kept.rebuild
    );
    let plan = pg34_solved_plan(&[("dev-libs/pg34-capp", "1")], &[]);
    kept.apply_parent_use_reinstalls(&req, &lazy, &installed, &plan);
    assert!(
        kept.rebuild.contains("dev-libs/pg34-clib-1"),
        "parent-required clib[f] rebuilds the flag-less installed child: {:?}",
        kept.rebuild
    );
    assert_eq!(
        kept.use_drift.get("dev-libs/pg34-clib-1"),
        Some(&vec!["f".to_string()]),
        "the R row carries the changed flag: {:?}",
        kept.use_drift
    );

    // Round-2 regression pin: the same pass with the parent NOT a
    // solution member (an untaken branch, an unselected version, a
    // reachable-but-unmerged cp) contributes nothing, even though the
    // `clib[f]` atom sits in the reachable cone.
    let (mut req, lazy, installed) = pg34_s2_parts(&["dev-libs/pg34-capp"]);
    req.selective = false;
    let mut kept = super::KeptInstalled::of(&req, &lazy, &installed);
    let plan = pg34_solved_plan(&[], &[]);
    kept.apply_parent_use_reinstalls(&req, &lazy, &installed, &plan);
    assert!(
        !kept.rebuild.contains("dev-libs/pg34-clib-1"),
        "an out-of-plan parent's USE atom must not reinstall the child: {:?}",
        kept.rebuild
    );

    // `-pvu` (selective through `--update`, no deep): Portage
    // re-evaluates the merged parent's dep the same way (container
    // capture `cap-pg34-capp-pvu-portage.txt` shows the same R row).
    let (mut req, lazy, installed) = pg34_s2_parts(&["dev-libs/pg34-capp"]);
    req.selective = true;
    req.update = true;
    let mut kept = super::KeptInstalled::of(&req, &lazy, &installed);
    let plan = pg34_solved_plan(&[("dev-libs/pg34-capp", "1")], &[]);
    kept.apply_parent_use_reinstalls(&req, &lazy, &installed, &plan);
    assert!(
        kept.rebuild.contains("dev-libs/pg34-clib-1"),
        "selective -pvu still rebuilds the USE-pressured child: {:?}",
        kept.rebuild
    );

    // `-pvO` (`--nodeps`): deps never expand, so no parent USE
    // pressure exists and nothing rebuilds.
    let (mut req, lazy, installed) = pg34_s2_parts(&["dev-libs/pg34-capp"]);
    req.selective = false;
    req.nodeps = true;
    let mut kept = super::KeptInstalled::of(&req, &lazy, &installed);
    let plan = pg34_solved_plan(&[("dev-libs/pg34-capp", "1")], &[]);
    kept.apply_parent_use_reinstalls(&req, &lazy, &installed, &plan);
    assert!(
        !kept.rebuild.contains("dev-libs/pg34-clib-1"),
        "nodeps plans the target only: {:?}",
        kept.rebuild
    );

    // Config-change variant: `pg34-nlib` carries `IUSE="f"`
    // (default-off) and the config does not enable it, so the repo
    // ebuild cannot satisfy `nlib[f]` under the current config --
    // Portage stops at the autounmask gate (rc 1, G4a) instead of a
    // plain R. No G2 rebuild (capture only, no fix).
    let (mut req, lazy, installed) = pg34_s2_parts(&["dev-libs/pg34-napp"]);
    req.selective = false;
    let mut kept = super::KeptInstalled::of(&req, &lazy, &installed);
    let plan = pg34_solved_plan(&[("dev-libs/pg34-napp", "1")], &[]);
    kept.apply_parent_use_reinstalls(&req, &lazy, &installed, &plan);
    assert!(
        !kept.rebuild.contains("dev-libs/pg34-nlib-1"),
        "an unsatisfiable-under-config USE atom is not a G2 rebuild: {:?}",
        kept.rebuild
    );
}

/// #34 S5 G2: `-pv` on pg34-capp plans `N cdep + R clib + N capp`
/// (Portage `cap-pg34-capp-pv-portage.txt`; pubgrub used to plan only
/// `N capp`).
#[test]
fn pg34_capp_pubgrub_pv_reinstalls_use_atom_child() {
    // `-pv`: not selective, no update, no deep, build deps on.
    let mut req = pg34_s4_request(&["dev-libs/pg34-capp"]);
    req.selective = false;
    req.update = false;
    req.deep = super::super::Deep::NotRequested;
    let result = active_resolver_for(super::super::SolverKind::PubGrub)
        .resolve(&req)
        .expect("pg34-capp resolves");
    assert_eq!(
        pg34_plan(&result),
        [
            "dev-libs/pg34-capp-1:0",
            "dev-libs/pg34-cdep-1:0",
            "dev-libs/pg34-clib-1:0"
        ]
    );
    let clib = result
        .entries
        .iter()
        .find(|e| e.package == "pg34-clib")
        .expect("pg34-clib entry");
    match &clib.outcome {
        super::super::PretendOutcome::Reinstall { changed_flags, .. } => {
            assert_eq!(changed_flags, &["f".to_string()]);
        }
        other => panic!("expected Reinstall with changed flag f, got {other:?}"),
    }
}

/// #34 S5 G2: `-pvu` on pg34-capp plans the same `N cdep + R clib +
/// N capp` (Portage `cap-pg34-capp-pvu-portage.txt`; pubgrub used to
/// plan only `N capp`).
#[test]
fn pg34_capp_pubgrub_pvu_reinstalls_use_atom_child() {
    // `-pvu`: selective through `--update`, no deep, build deps on.
    let mut req = pg34_s4_request(&["dev-libs/pg34-capp"]);
    req.deep = super::super::Deep::NotRequested;
    let result = active_resolver_for(super::super::SolverKind::PubGrub)
        .resolve(&req)
        .expect("pg34-capp resolves");
    assert_eq!(
        pg34_plan(&result),
        [
            "dev-libs/pg34-capp-1:0",
            "dev-libs/pg34-cdep-1:0",
            "dev-libs/pg34-clib-1:0"
        ]
    );
}

/// #34 S5 G2: `-pvuD` on pg34-capp plans the same `N cdep + R clib +
/// N capp` (Portage `cap-pg34-capp-pvuD-portage.txt`; pubgrub used to
/// plan only `N capp`).
#[test]
fn pg34_capp_pubgrub_pvud_reinstalls_use_atom_child() {
    // `-pvuD`: selective through `--update`, unlimited deep, build deps on.
    let req = pg34_s4_request(&["dev-libs/pg34-capp"]);
    let result = active_resolver_for(super::super::SolverKind::PubGrub)
        .resolve(&req)
        .expect("pg34-capp resolves");
    assert_eq!(
        pg34_plan(&result),
        [
            "dev-libs/pg34-capp-1:0",
            "dev-libs/pg34-cdep-1:0",
            "dev-libs/pg34-clib-1:0"
        ]
    );
}

/// #34 S5 G2 control: `-pvuDN` already plans the triple through S4's
/// USE-drift arm (Portage `cap-pg34-capp-pvuDN-portage.txt`); the G2
/// arm must union its flags, not overwrite them.
#[test]
fn pg34_capp_pubgrub_pvudn_keeps_use_drift_triple() {
    // `-pvuDN`: the S3 folds plus `--newuse`.
    let mut req = pg34_s4_request(&["dev-libs/pg34-capp"]);
    req.newuse = true;
    let result = active_resolver_for(super::super::SolverKind::PubGrub)
        .resolve(&req)
        .expect("pg34-capp resolves");
    assert_eq!(
        pg34_plan(&result),
        [
            "dev-libs/pg34-capp-1:0",
            "dev-libs/pg34-cdep-1:0",
            "dev-libs/pg34-clib-1:0"
        ]
    );
    let clib = result
        .entries
        .iter()
        .find(|e| e.package == "pg34-clib")
        .expect("pg34-clib entry");
    match &clib.outcome {
        super::super::PretendOutcome::Reinstall { changed_flags, .. } => {
            assert_eq!(changed_flags, &["f".to_string()]);
        }
        other => panic!("expected Reinstall with changed flag f, got {other:?}"),
    }
}

/// #34 S5 G3: `-pv` on pg34-self avoids the direct self-cycle in the
/// `||` (the go/go-bootstrap shape) and picks the bootstrap sibling
/// (Portage `depgraph.py:778-793`); the bridge resolves the `||` to
/// itself and fails with a circular self-dependency instead.
#[test]
fn pg34_self_pubgrub_pv_picks_the_bootstrap_sibling() {
    let mut req = fixture_request(&["dev-libs/pg34-self"]);
    req.solver = super::super::SolverKind::PubGrub;
    // `-pv`: not selective, no update, build deps on.
    req.selective = false;
    req.with_bdeps = true;
    let result = active_resolver_for(super::super::SolverKind::PubGrub)
        .resolve(&req)
        .expect("pg34-self resolves");
    assert_eq!(
        pg34_plan(&result),
        ["dev-libs/pg34-self-1:0", "dev-libs/pg34-selfboot-1:0"]
    );
}

/// #34 S5 G3: `-pvuD` on pg34-self plans the same pair (deep changes
/// nothing with nothing installed; Portage plans both in every mode).
#[test]
fn pg34_self_pubgrub_pvud_picks_the_bootstrap_sibling() {
    use super::super::Deep;
    let mut req = fixture_request(&["dev-libs/pg34-self"]);
    req.solver = super::super::SolverKind::PubGrub;
    // `-pvuD`: selective through `--update`, unlimited deep, build deps on.
    req.selective = true;
    req.update = true;
    req.deep = Deep::Unlimited;
    req.with_bdeps = true;
    let result = active_resolver_for(super::super::SolverKind::PubGrub)
        .resolve(&req)
        .expect("pg34-self resolves");
    assert_eq!(
        pg34_plan(&result),
        ["dev-libs/pg34-self-1:0", "dev-libs/pg34-selfboot-1:0"]
    );
}

/// #34 S5 G5: `-pv` on pg34-svt prefers the in-graph `||`
/// alternative. `pg34-sv-1` first-lists `pg34-sva` (nothing installed,
/// so the engine's installed-preference cannot decide and its final
/// fallback takes the first-listed branch), but the target also pulls
/// `pg34-svb` into the graph, so Portage resolves the group to `svb`
/// (`depgraph.py:778-793`; the `virtual/secret-service` shape from
/// bed `-pv kde-apps/kdecore-meta`). Portage plans `N svb + N sv +
/// N svt` (container capture
/// `LLM/evidence/2026-10-15-34-s5/g5/cap-pg34-svt-pv-portage.txt`);
/// pre-fix pubgrub additionally merges first-listed `sva` and its
/// `svx` subtree.
#[test]
fn pg34_svt_pubgrub_pv_prefers_in_graph_alternative() {
    let mut req = fixture_request(&["dev-libs/pg34-svt"]);
    req.solver = super::super::SolverKind::PubGrub;
    // `-pv`: not selective, no update, build deps on.
    req.selective = false;
    req.with_bdeps = true;
    let result = active_resolver_for(super::super::SolverKind::PubGrub)
        .resolve(&req)
        .expect("pg34-svt resolves");
    assert_eq!(
        pg34_plan(&result),
        [
            "dev-libs/pg34-sv-1:0",
            "dev-libs/pg34-svb-1:0",
            "dev-libs/pg34-svt-1:0"
        ]
    );
}

/// #34 S5 G5/G6c: `-pve` on pg34-tt prefers the in-graph target over
/// the installed first-listed `||` branch. `pg34-tx-1` carries
/// `|| ( pg34-info pg34-tt )` (the texinfo
/// `|| ( info-manual emacs )` shape from bed `-pve
/// app-editors/emacs`); `pg34-info-1` is installed, `pg34-tt` is the
/// probe target itself. Portage prefers the already-in-graph
/// alternative even over an installed one (`dep_check.py`
/// `dep_zapdeps` in-graph promotion) and prints no info row
/// (container capture
/// `LLM/evidence/2026-10-15-34-s5/g5/cap-pg34-stt-pve-portage.txt`,
/// single-root set: the staged-ROOT capture's `N info` row merges to
/// the host root, which lacks the installed instance); pre-fix
/// pubgrub's installed-preference takes `info` (`R info-1`).
#[test]
fn pg34_stt_pubgrub_pve_prefers_target_over_installed_branch() {
    // `-pve`: the request level keeps selective (the walk clears it);
    // `empty` alone drives the rebuild set.
    let (mut req, _, _) = pg34_s2_parts(&["dev-libs/pg34-tt"]);
    req.empty = true;
    let result = active_resolver_for(super::super::SolverKind::PubGrub)
        .resolve(&req)
        .expect("pg34-tt resolves");
    assert_eq!(
        pg34_plan(&result),
        ["dev-libs/pg34-tt-1:0", "dev-libs/pg34-tx-1:0"]
    );
    assert!(
        result.entries.iter().all(|e| e.package != "pg34-info"),
        "no info-manual row: {:?}",
        pg34_plan(&result)
    );
}

/// #34 S5 G5/G6c: `-pv` on pg34-tt already agrees with Portage (the
/// installed `pg34-info-1` stays a hidden kept leaf, so the wrong
/// branch choice prints no row). Non-regression pin: the fix must not
/// add rows here (container capture
/// `LLM/evidence/2026-10-15-34-s5/g5/cap-pg34-stt-pv-portage.txt`,
/// single-root set).
#[test]
fn pg34_stt_pubgrub_pv_ignores_installed_alternative() {
    let mut req = fixture_request(&["dev-libs/pg34-tt"]);
    req.solver = super::super::SolverKind::PubGrub;
    // `-pv`: not selective, no update, build deps on.
    req.selective = false;
    req.with_bdeps = true;
    let result = active_resolver_for(super::super::SolverKind::PubGrub)
        .resolve(&req)
        .expect("pg34-tt resolves");
    assert_eq!(
        pg34_plan(&result),
        ["dev-libs/pg34-tt-1:0", "dev-libs/pg34-tx-1:0"]
    );
}

/// #34 S5 G7: `-pv` on pg34-snew keeps the installed soft-block
/// unresolved: `N snew` plus an unsatisfied `[blocks B]` row, no
/// `[uninstall]` (Portage's "pulled in by installed pg34-smid" parent
/// keeps the block; the bridge invents the removal instead).
#[test]
fn pg34_snew_pubgrub_pv_keeps_soft_block_unresolved() {
    let mut req = fixture_request(&["dev-libs/pg34-snew"]);
    req.solver = super::super::SolverKind::PubGrub;
    // `-pv`: not selective, no update, build deps on.
    req.selective = false;
    req.with_bdeps = true;
    let result = active_resolver_for(super::super::SolverKind::PubGrub)
        .resolve(&req)
        .expect("pg34-snew resolves");
    assert_eq!(pg34_plan(&result), ["dev-libs/pg34-snew-1:0"]);
    assert!(
        result
            .entries
            .iter()
            .all(|e| !matches!(e.outcome, super::super::PretendOutcome::Uninstall { .. })),
        "no package is scheduled for unmerge"
    );
    let snew = result
        .entries
        .iter()
        .find(|e| e.package == "pg34-snew")
        .expect("pg34-snew entry");
    assert_eq!(snew.blockers.len(), 1, "the soft block is still reported");
    assert!(
        snew.blockers[0].unsolvable && snew.blockers[0].satisfied_by.is_none(),
        "the block stays unresolved, like Portage's [blocks B]"
    );
}

/// #34 S5 G7: `-pvuD` on pg34-snew already agrees (deep expands installed
/// pg34-smid into the solution, parenting pg34-sblk); non-regression pin.
#[test]
fn pg34_snew_pubgrub_pvud_keeps_soft_block_unresolved() {
    use super::super::Deep;
    let mut req = fixture_request(&["dev-libs/pg34-snew"]);
    req.solver = super::super::SolverKind::PubGrub;
    // `-pvuD`: selective through `--update`, unlimited deep, build deps on.
    req.selective = true;
    req.update = true;
    req.deep = Deep::Unlimited;
    req.with_bdeps = true;
    let result = active_resolver_for(super::super::SolverKind::PubGrub)
        .resolve(&req)
        .expect("pg34-snew resolves");
    assert_eq!(pg34_plan(&result), ["dev-libs/pg34-snew-1:0"]);
    assert!(
        result
            .entries
            .iter()
            .all(|e| !matches!(e.outcome, super::super::PretendOutcome::Uninstall { .. })),
        "no package is scheduled for unmerge"
    );
}

/// The replaced build-time self dep is dropped only when an installed
/// same-slot instance satisfies it, and only in DEPEND/BDEPEND.
#[test]
fn replaced_build_self_dep_is_dropped_for_a_satisfying_same_slot_installed() {
    use super::super::InstalledPackage;
    let parse = |text: &str| portage_solver::DepEntry::parse(text).expect("fixture dep parses");
    let installed = vec![InstalledPackage {
        category: "dev-libs".to_string(),
        package: "pg1243self".to_string(),
        version: "1".to_string(),
        slot: "0".to_string(),
    }];
    let classes = [
        parse("<dev-libs/pg1243self-2"),
        parse("<dev-libs/pg1243self-2"),
        parse("<dev-libs/pg1243self-2"),
        Vec::new(),
        Vec::new(),
    ];
    let kept = super::without_replaced_build_self_deps(
        "dev-libs/pg1243self",
        "0",
        &installed,
        classes.clone(),
    );
    assert!(kept[0].is_empty(), "DEPEND self dep dropped");
    assert!(kept[2].is_empty(), "BDEPEND self dep dropped");
    assert_eq!(kept[1].len(), 1, "RDEPEND self dep kept");
    let other_slot = vec![InstalledPackage {
        category: "dev-libs".to_string(),
        package: "pg1243self".to_string(),
        version: "1".to_string(),
        slot: "1".to_string(),
    }];
    let kept = super::without_replaced_build_self_deps(
        "dev-libs/pg1243self",
        "0",
        &other_slot,
        classes.clone(),
    );
    assert_eq!(
        kept[0].len(),
        1,
        "other-slot installed does not satisfy the build dep"
    );
    let wrong_version = vec![InstalledPackage {
        category: "dev-libs".to_string(),
        package: "pg1243self".to_string(),
        version: "2".to_string(),
        slot: "0".to_string(),
    }];
    let kept = super::without_replaced_build_self_deps(
        "dev-libs/pg1243self",
        "0",
        &wrong_version,
        classes,
    );
    assert_eq!(
        kept[0].len(),
        1,
        "version outside the atom does not satisfy it"
    );
}

/// #34 S5 G3: the `||` self-cycle rule keeps what it must: a bare self
/// atom outside any group, a `^^` self branch, and an all-self `||`
/// (emptying the group would invent a worse failure); an installed
/// instance satisfying the branch keeps it too (Portage builds against
/// the installed self, no cycle).
#[test]
fn pg34_self_cycle_rule_keeps_non_choice_self_edges() {
    use super::super::InstalledPackage;
    let no_installed: Vec<InstalledPackage> = Vec::new();
    let parse = |text: &str| portage_solver::DepEntry::parse(text).expect("fixture dep parses");
    let render = |entries: &[portage_solver::DepEntry]| {
        entries
            .iter()
            .map(|e| format!("{e:?}"))
            .collect::<Vec<_>>()
            .join(" ")
    };

    // Bare self outside `||` stays (a real cycle the engine must report).
    let bare = parse("dev-libs/pg34-self");
    let kept = super::without_self_alternatives(
        "dev-libs/pg34-self",
        "0",
        &no_installed,
        [bare.clone(), Vec::new(), Vec::new(), Vec::new(), Vec::new()],
    );
    assert_eq!(render(&kept[0]), render(&bare));

    // `^^` is not `||`: untouched even with an uninstalled self inside.
    let exactly_one = parse("^^ ( dev-libs/pg34-self dev-libs/pg34-selfboot )");
    let kept = super::without_self_alternatives(
        "dev-libs/pg34-self",
        "0",
        &no_installed,
        [
            exactly_one.clone(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        ],
    );
    assert_eq!(render(&kept[0]), render(&exactly_one));

    // An all-self `||` keeps its form (nothing else to take).
    let all_self = parse("|| ( dev-libs/pg34-self )");
    let kept = super::without_self_alternatives(
        "dev-libs/pg34-self",
        "0",
        &no_installed,
        [
            all_self.clone(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        ],
    );
    assert_eq!(render(&kept[0]), render(&all_self));

    // The choice itself drops the self branch, keeping the sibling.
    let choice = parse("|| ( dev-libs/pg34-self dev-libs/pg34-selfboot )");
    let kept = super::without_self_alternatives(
        "dev-libs/pg34-self",
        "0",
        &no_installed,
        [
            choice.clone(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        ],
    );
    assert_eq!(kept[0].len(), 1);
    let portage_solver::DepEntry::AnyOf(survivors) = &kept[0][0] else {
        panic!("the || group survives with one branch");
    };
    assert!(matches!(
        &survivors[..],
        [portage_solver::DepEntry::Atom(dep)] if format!("{}", dep.cpn) == "dev-libs/pg34-selfboot"
    ));

    // An installed self keeps the branch (no cycle to avoid).
    let installed = vec![InstalledPackage {
        category: "dev-libs".to_string(),
        package: "pg34-self".to_string(),
        version: "1".to_string(),
        slot: "0".to_string(),
    }];
    let kept = super::without_self_alternatives(
        "dev-libs/pg34-self",
        "0",
        &installed,
        [
            choice.clone(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        ],
    );
    assert_eq!(render(&kept[0]), render(&choice));

    // A self branch pinned to another slot is not this candidate.
    let other_slot = parse("|| ( dev-libs/pg34-self:1 dev-libs/pg34-selfboot )");
    let kept = super::without_self_alternatives(
        "dev-libs/pg34-self",
        "0",
        &no_installed,
        [
            other_slot.clone(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        ],
    );
    assert_eq!(render(&kept[0]), render(&other_slot));
}

/// #34 S5 G2 control: `-pvO` (`--nodeps`) on pg34-capp plans only
/// `N capp` (Portage behaviour for nodeps; the G2 arm stays quiet).
#[test]
fn pg34_capp_pubgrub_pvo_plans_target_only() {
    // `-pvO`: the S4 request with `nodeps` on, no deep.
    let mut req = pg34_s4_request(&["dev-libs/pg34-capp"]);
    req.selective = false;
    req.update = false;
    req.deep = super::super::Deep::NotRequested;
    req.nodeps = true;
    let result = active_resolver_for(super::super::SolverKind::PubGrub)
        .resolve(&req)
        .expect("pg34-capp resolves");
    assert_eq!(pg34_plan(&result), ["dev-libs/pg34-capp-1:0"]);
}

// --- #34 S6 mutation kills -------------------------------------------
//
// Each test below pins one pubgrub-path behaviour that `cargo mutants`
// showed the suite did not cover (baseline 2026-10-15: 115 missed of
// 413). Behavioural references stay Portage-side per the plan; the
// assertions pin the bridge's own reading of Portage's rules.

/// `newest_installed` orders by `vercmp`: the greatest version wins no
/// matter where it sits in the list (Portage picks the best installed
/// instance, not the first or last one seen).
#[test]
fn s6_newest_installed_prefers_the_greatest_version() {
    assert_eq!(super::newest_installed(&["3.0".to_string()]), "3.0");
    assert_eq!(
        super::newest_installed(&["3.0".to_string(), "1.0".to_string(), "2.0".to_string()]),
        "3.0",
        "the greatest version wins even when it is not last"
    );
    assert_eq!(
        super::newest_installed(&["1.0".to_string(), "3.0".to_string(), "2.0".to_string()]),
        "3.0",
        "the greatest version wins even when it is not first"
    );
}

/// `RESTRICT=fetch` marks the pick, a USE-conditional token follows the pick's
/// USE, and a binary is never restricted.
#[test]
fn s735_fetch_restriction_follows_restrict_and_use() {
    let mut record = super::LoadedVersion {
        category: "dev-libs".to_string(),
        package: "p735".to_string(),
        version: "1".to_string(),
        slot: "0".to_string(),
        sub_slot: "0".to_string(),
        repo_name: "testrepo".to_string(),
        iuse: String::new(),
        keywords: vec!["amd64".to_string()],
        required_use: String::new(),
        deps: Default::default(),
        raw_deps: Default::default(),
        binary: None,
        src_uri: String::new(),
        repo_location: std::path::PathBuf::new(),
        restrict: "mirror cond? ( fetch )".to_string(),
        properties: String::new(),

        eapi: "8".to_string(),
        masked_use: String::new(),
    };
    let dist = std::path::Path::new("/nonexistent");
    let off = std::collections::HashSet::new();
    let on: std::collections::HashSet<String> = ["cond".to_string()].into();
    assert_eq!(
        super::bridge_fetch_restriction(&record, &off, dist),
        (false, false)
    );
    // Empty `SRC_URI`: nothing to fetch by hand, so the restriction is satisfied.
    assert_eq!(
        super::bridge_fetch_restriction(&record, &on, dist),
        (true, true)
    );
    record.src_uri = "http://x/y.tar".to_string();
    assert_eq!(
        super::bridge_fetch_restriction(&record, &on, dist),
        (true, false)
    );
}

/// `version_row` leaves the sub-slot empty for a shared slot/sub-slot
/// (the walk's own call renders no `/sub` then) and records a distinct
/// one.
#[test]
fn s6_version_row_marks_a_shared_sub_slot_as_absent() {
    let record = super::LoadedVersion {
        category: "dev-libs".to_string(),
        package: "pg34-x".to_string(),
        version: "1".to_string(),
        slot: "0".to_string(),
        sub_slot: "0".to_string(),
        repo_name: "testrepo".to_string(),
        iuse: String::new(),
        keywords: vec!["amd64".to_string()],
        required_use: String::new(),
        deps: [Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new()],
        raw_deps: Default::default(),
        binary: None,
        src_uri: String::new(),
        repo_location: std::path::PathBuf::new(),
        restrict: String::new(),
        properties: String::new(),

        eapi: "8".to_string(),
        masked_use: String::new(),
    };
    let (_, versions) = super::version_row(&record, Default::default()).expect("row builds");
    assert!(
        versions.subslot.is_none(),
        "a sub-slot equal to the slot stays absent"
    );
    let distinct = super::LoadedVersion {
        sub_slot: "0/1".to_string(),
        ..record.clone()
    };
    let (_, versions) = super::version_row(&distinct, Default::default()).expect("row builds");
    assert!(
        versions.subslot.is_some(),
        "a distinct sub-slot is recorded"
    );
}

/// `bridge_outcome_for` maps one pick against the installed db: a
/// rebuild member reinstalls, a lower pick downgrades (even across a
/// `vercmp`-equal boundary like `1.0-r0` vs `1.0`), and a new slot
/// lists every installed instance as `oldbest`.
#[test]
fn s6_bridge_outcome_for_sorts_same_slot_versions() {
    use super::super::InstalledRef;
    use std::collections::{HashMap, HashSet};
    let record = super::LoadedVersion {
        category: "dev-libs".to_string(),
        package: "pg34-x".to_string(),
        version: "1.0-r0".to_string(),
        slot: "0".to_string(),
        sub_slot: "0".to_string(),
        repo_name: "testrepo".to_string(),
        iuse: String::new(),
        keywords: Vec::new(),
        required_use: String::new(),
        deps: [Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new()],
        raw_deps: Default::default(),
        binary: None,
        src_uri: String::new(),
        repo_location: std::path::PathBuf::new(),
        restrict: String::new(),
        properties: String::new(),

        eapi: "8".to_string(),
        masked_use: String::new(),
    };
    let installed = super::InstalledView {
        by_slot: HashMap::from([(
            (
                "dev-libs".to_string(),
                "pg34-x".to_string(),
                "0".to_string(),
            ),
            vec!["1.0".to_string()],
        )]),
        occupied: HashSet::from([("dev-libs".to_string(), "pg34-x".to_string())]),
    };
    // A `vercmp`-equal pick is a downgrade, not an upgrade: `Equal`
    // does not satisfy `> 0` (Portage `vercmp` revision default).
    // No vdb behind these versions, so sub_slot/repo read empty.
    let vdb = portage_util::TempDir::new("portage-bridge-outcome");
    let (outcome, _, _) =
        super::bridge_outcome_for("dev-libs/pg34-x", &record, "1.0-r0", &installed, None, &vdb);
    assert!(
        matches!(outcome, super::super::PretendOutcome::Downgrade { .. }),
        "a vercmp-equal pick downgrades: {outcome:?}"
    );
    // A new slot collects every installed instance, same category and
    // package only, slot-sorted.
    let installed = super::InstalledView {
        by_slot: HashMap::from([
            (
                (
                    "dev-libs".to_string(),
                    "pg34-x".to_string(),
                    "1".to_string(),
                ),
                vec!["1".to_string()],
            ),
            (
                (
                    "dev-libs".to_string(),
                    "pg34-x".to_string(),
                    "2".to_string(),
                ),
                vec!["2".to_string()],
            ),
            (
                ("other".to_string(), "pg34-x".to_string(), "1".to_string()),
                vec!["9".to_string()],
            ),
        ]),
        occupied: HashSet::from([("dev-libs".to_string(), "pg34-x".to_string())]),
    };
    let record = super::LoadedVersion {
        version: "3".to_string(),
        slot: "3".to_string(),
        ..record
    };
    let (outcome, oldbest, new_slot) =
        super::bridge_outcome_for("dev-libs/pg34-x", &record, "3", &installed, None, &vdb);
    assert!(
        matches!(outcome, super::super::PretendOutcome::New { .. }),
        "an uninstalled slot is New: {outcome:?}"
    );
    assert_eq!(
        oldbest,
        vec![
            InstalledRef {
                version: "1".to_string(),
                slot: "1".to_string(),
                // No vdb behind these versions: `split_slot("")` is
                // ("0", "0") and the repo is "__unknown__" -- exactly
                // what the default solver's `installed_refs` reads for
                // the same absent data.
                sub_slot: "0".to_string(),
                repo: "__unknown__".to_string(),
            },
            InstalledRef {
                version: "2".to_string(),
                slot: "2".to_string(),
                sub_slot: "0".to_string(),
                repo: "__unknown__".to_string(),
            },
        ],
        "oldbest holds the same-cp instances only, slot-sorted"
    );
    assert!(new_slot, "another slot is already installed");
}

/// A new-slot `oldbest` carries the installed instance's
/// sub-slot and repo from the vdb, like the default solver's
/// `installed_refs` -- not empty strings that render `[1.0:1/::]`.
/// Oracle: `emerge --solver=pubgrub -pvu dev-libs/pg359-gsblk` on the
/// fixture tree (installed `pg359-gsblk-1.0`, `SLOT=1`,
/// `repository=testrepo`) prints `[1.0:1::testrepo]` under the default
/// solver; the bridge printed `[1.0:1/::]`.
#[test]
fn s6_bridge_outcome_for_new_slot_reads_sub_slot_and_repo_from_vdb() {
    use super::super::InstalledRef;
    use std::collections::{HashMap, HashSet};
    let vdb = TempDir::new("portage-bridge-446");
    let _ = std::fs::remove_dir_all(&vdb);
    s6_mk_vdb(&vdb, "pg359-gsblk-1.0", "1", "", "", "");
    let installed = super::InstalledView {
        by_slot: HashMap::from([(
            (
                "dev-libs".to_string(),
                "pg359-gsblk".to_string(),
                "1".to_string(),
            ),
            vec!["1.0".to_string()],
        )]),
        occupied: HashSet::from([("dev-libs".to_string(), "pg359-gsblk".to_string())]),
    };
    let record = super::LoadedVersion {
        category: "dev-libs".to_string(),
        package: "pg359-gsblk".to_string(),
        version: "2".to_string(),
        slot: "2".to_string(),
        sub_slot: "2".to_string(),
        repo_name: "testrepo".to_string(),
        iuse: String::new(),
        keywords: Vec::new(),
        required_use: String::new(),
        deps: [Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new()],
        raw_deps: Default::default(),
        binary: None,
        src_uri: String::new(),
        repo_location: std::path::PathBuf::new(),
        restrict: String::new(),
        properties: String::new(),

        eapi: "8".to_string(),
        masked_use: String::new(),
    };
    let (outcome, oldbest, new_slot) =
        super::bridge_outcome_for("dev-libs/pg359-gsblk", &record, "2", &installed, None, &vdb);
    assert!(
        matches!(outcome, super::super::PretendOutcome::New { .. }),
        "an uninstalled slot is New: {outcome:?}"
    );
    assert_eq!(
        oldbest,
        vec![InstalledRef {
            version: "1.0".to_string(),
            slot: "1".to_string(),
            sub_slot: "1".to_string(),
            repo: "testrepo".to_string(),
        }],
        "new-slot oldbest carries the vdb sub-slot and repo"
    );
    assert!(new_slot, "another slot is already installed");
}

/// `bridge_use_columns` diffs an `R` row against the vdb USE like the
/// walk's own display, so a drifted flag renders `x*` (S4).
#[test]
fn s6_bridge_use_columns_paints_reinstall_drift() {
    let req = fixture_request(&["dev-libs/pg34-ulib"]);
    // Installed `USE=""` against `IUSE="x"` in the fixture vdb.
    let record = super::LoadedVersion {
        category: "dev-libs".to_string(),
        package: "pg34-ulib".to_string(),
        version: "1".to_string(),
        slot: "0".to_string(),
        sub_slot: "0".to_string(),
        repo_name: "testrepo".to_string(),
        iuse: "x".to_string(),
        keywords: vec!["amd64".to_string()],
        required_use: String::new(),
        deps: [Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new()],
        raw_deps: Default::default(),
        binary: None,
        src_uri: String::new(),
        repo_location: std::path::PathBuf::new(),
        restrict: String::new(),
        properties: String::new(),

        eapi: "8".to_string(),
        masked_use: String::new(),
    };
    let outcome = super::super::PretendOutcome::Reinstall {
        version: "1".to_string(),
        changed_flags: vec!["x".to_string()],
        deps_changed: false,
        slot_changed: false,
        rebuilt_binary: false,
        new_repo: false,
        slot_operator_rebuild: false,
    };
    let use_set = ["x".to_string()].into_iter().collect();
    let (_, expand, _) =
        super::bridge_use_columns(&req, "dev-libs/pg34-ulib", &record, "1", &use_set, &outcome);
    let body = expand
        .iter()
        .map(|(_, text)| text.clone())
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        body.contains("x*"),
        "a drifted flag carries the reinstall marker: {body}"
    );
}

/// `collect_bridge_blockers_selected` recovers buildtime provenance from the
/// key order: `DEPEND`/`BDEPEND` blockers are buildtime, `RDEPEND`
/// ones are not (Portage `blocker.priority.buildtime`).
#[test]
fn s6_collect_bridge_blockers_marks_buildtime_keys() {
    let raw_deps: [String; 5] = [
        "!!dev-libs/pg34-blka".to_string(),
        "!dev-libs/pg34-blkb".to_string(),
        "!!dev-libs/pg34-blkc".to_string(),
        String::new(),
        String::new(),
    ];
    let deps = std::array::from_fn(|i| {
        portage_solver::DepEntry::parse(&raw_deps[i]).expect("blocker dep parses")
    });
    let record = super::LoadedVersion {
        category: "dev-libs".to_string(),
        package: "pg34-x".to_string(),
        version: "1".to_string(),
        slot: "0".to_string(),
        sub_slot: "0".to_string(),
        repo_name: "testrepo".to_string(),
        iuse: String::new(),
        keywords: Vec::new(),
        required_use: String::new(),
        deps,
        raw_deps,
        binary: None,
        src_uri: String::new(),
        repo_location: std::path::PathBuf::new(),
        restrict: String::new(),
        properties: String::new(),
        eapi: "8".to_string(),
        masked_use: String::new(),
    };
    let (_, lazy, _) = pg34_s2_parts(&["dev-libs/pg34-arg"]);
    let use_set = std::collections::HashSet::new();
    let mut pending = Vec::new();
    let mut seen = std::collections::HashSet::new();
    super::collect_bridge_blockers_selected(
        &lazy,
        "dev-libs/pg34-x",
        &record,
        &use_set,
        super::BlockerSink {
            version: "1",
            pending: &mut pending,
            seen: &mut seen,
        },
    );
    let mut buildtime: Vec<(&str, bool)> = pending
        .iter()
        .map(|blocker| (blocker.target_package.as_str(), blocker.buildtime))
        .collect();
    buildtime.sort();
    assert_eq!(
        buildtime,
        vec![
            ("pg34-blka", true),
            ("pg34-blkb", false),
            ("pg34-blkc", true),
        ],
        "DEPEND/BDEPEND block, RDEPEND does not"
    );
}

/// `target_slot` reads only a named `:slot` pin: `=`/`*` operators
/// and bare atoms select no slot (Portage `_greedy_slots`).
#[test]
fn s6_target_slot_reads_only_named_slots() {
    let named = portage_solver::Dep::parse("dev-libs/pg34-multi:1").expect("parses");
    assert_eq!(super::target_slot(&named), Some("1".to_string()));
    let bare = portage_solver::Dep::parse("dev-libs/pg34-multi").expect("parses");
    assert_eq!(super::target_slot(&bare), None);
    let equals = portage_solver::Dep::parse("dev-libs/pg34-multi:=").expect("parses");
    assert_eq!(super::target_slot(&equals), None);
    let any = portage_solver::Dep::parse("dev-libs/pg34-multi:*").expect("parses");
    assert_eq!(super::target_slot(&any), None);
}

/// `strip_self_from_entries` reaches through plain and USE-conditional
/// groups: a direct self-cycle `||` alternative is dropped wherever it
/// nests (Portage `depgraph.py:778-793` circular handling).
#[test]
fn s6_strip_self_reaches_into_plain_and_conditional_groups() {
    use portage_solver::DepEntry;
    let parse = |text: &str| DepEntry::parse(text).expect("parses");
    let atom_cpn = |entry: &DepEntry| match entry {
        DepEntry::Atom(dep) => format!("{}", dep.cpn),
        other => panic!("expected an atom, got {other:?}"),
    };
    // A self alternative nested in a plain group is dropped.
    let group_ab = |texts: &[&str]| {
        texts
            .iter()
            .map(|text| {
                DepEntry::parse(text)
                    .expect("parses")
                    .into_iter()
                    .next()
                    .expect("one atom")
            })
            .collect::<Vec<_>>()
    };
    let entries = vec![DepEntry::AllOf(vec![DepEntry::AnyOf(group_ab(&[
        "dev-libs/pg34-self",
        "dev-libs/pg34-other",
    ]))])];
    let strip = |entries| {
        super::without_self_alternatives(
            "dev-libs/pg34-self",
            "0",
            &[],
            [entries, Vec::new(), Vec::new(), Vec::new(), Vec::new()],
        )
        .into_iter()
        .next()
        .unwrap_or_default()
    };
    let stripped = strip(entries);
    let group = match &stripped[..] {
        [DepEntry::AllOf(children)] => match &children[..] {
            [DepEntry::AnyOf(branches)] => branches,
            other => panic!("the nested || survives: {other:?}"),
        },
        other => panic!("the plain group survives: {other:?}"),
    };
    assert_eq!(group.len(), 1, "the self branch is dropped");
    assert_eq!(atom_cpn(&group[0]), "dev-libs/pg34-other");
    // Behind a USE conditional the same rule applies.
    let entries = parse("f? ( || ( dev-libs/pg34-self dev-libs/pg34-other ) )");
    let stripped = strip(entries);
    let conditional = match &stripped[..] {
        [DepEntry::UseConditional { children, .. }] => children,
        other => panic!("the conditional survives: {other:?}"),
    };
    let group = match &conditional[..] {
        [DepEntry::AnyOf(children)] => children,
        other => panic!("the nested || survives: {other:?}"),
    };
    assert_eq!(group.len(), 1, "the gated self branch is dropped");
    assert_eq!(atom_cpn(&group[0]), "dev-libs/pg34-other");
}

/// `installed_satisfies_self` gates the self-cycle drop on slot and
/// version: an unpinned self is satisfied by any instance, a slot pin
/// must match, and an unmet version floor drops the branch.
#[test]
fn s6_installed_satisfies_self_checks_slot_and_version() {
    use super::super::InstalledPackage;
    let installed = vec![InstalledPackage {
        category: "dev-libs".to_string(),
        package: "pg34-self".to_string(),
        version: "1.0".to_string(),
        slot: "1".to_string(),
    }];
    // Unpinned: any installed instance satisfies.
    let dep = portage_solver::Dep::parse("dev-libs/pg34-self").expect("parses");
    assert!(
        super::installed_satisfies_self(&dep, "dev-libs/pg34-self", &installed),
        "an unpinned self builds against the installed instance"
    );
    assert!(
        !super::installed_satisfies_self(&dep, "dev-libs/pg34-self", &[]),
        "nothing installed satisfies nothing"
    );
    // A slot pin naming another slot does not satisfy.
    let pinned = portage_solver::Dep::parse("dev-libs/pg34-self:1").expect("parses");
    assert!(
        super::installed_satisfies_self(&pinned, "dev-libs/pg34-self", &installed),
        "a matching slot pin satisfies"
    );
    let other_slot = portage_solver::Dep::parse("dev-libs/pg34-self:2").expect("parses");
    assert!(
        !super::installed_satisfies_self(&other_slot, "dev-libs/pg34-self", &installed),
        "another slot's pin does not satisfy"
    );
    // An unmet version floor does not satisfy.
    let floored = portage_solver::Dep::parse(">=dev-libs/pg34-self-2.0").expect("parses");
    assert!(
        !super::installed_satisfies_self(&floored, "dev-libs/pg34-self", &installed),
        "an installed 1.0 does not satisfy >=2.0"
    );
}

/// `use_deps_satisfied` follows the PMS USE-dependency table, including
/// the `(+/-)` fallback for flags absent from IUSE and the `[!flag?]`
/// reading (Portage `dep_check.py`, engine `validate.rs`).
#[test]
fn s6_use_deps_satisfied_follows_the_pms_table() {
    let uds_of = |atom: &str| {
        let dep = portage_solver::Dep::parse(atom).expect("parses");
        dep.use_deps.clone().expect("USE deps parse")
    };
    let set = |flags: &[&str]| {
        flags
            .iter()
            .map(|flag| flag.to_string())
            .collect::<std::collections::HashSet<_>>()
    };
    // `[a]`: the target flag decides.
    let enabled = uds_of("dev-libs/pg34-x[a]");
    assert!(super::use_deps_satisfied(
        &enabled,
        &set(&[]),
        &set(&["a"]),
        &set(&["a"])
    ));
    assert!(!super::use_deps_satisfied(
        &enabled,
        &set(&[]),
        &set(&["a"]),
        &set(&[])
    ));
    // `(+/-)` fallback: a flag absent from IUSE reads its default.
    let defaulted = uds_of("dev-libs/pg34-x[a(+)]");
    assert!(super::use_deps_satisfied(
        &defaulted,
        &set(&[]),
        &set(&[]),
        &set(&[])
    ));
    let default_off = uds_of("dev-libs/pg34-x[a(-)]");
    assert!(!super::use_deps_satisfied(
        &default_off,
        &set(&[]),
        &set(&[]),
        &set(&[])
    ));
    // `[!a]`: the target flag must be off.
    let disabled = uds_of("dev-libs/pg34-x[-a]");
    assert!(super::use_deps_satisfied(
        &disabled,
        &set(&[]),
        &set(&["a"]),
        &set(&[])
    ));
    assert!(!super::use_deps_satisfied(
        &disabled,
        &set(&[]),
        &set(&["a"]),
        &set(&["a"])
    ));
    // `[a?]`: parent on implies target on.
    let conditional = uds_of("dev-libs/pg34-x[a?]");
    assert!(super::use_deps_satisfied(
        &conditional,
        &set(&["a"]),
        &set(&["a"]),
        &set(&["a"])
    ));
    assert!(!super::use_deps_satisfied(
        &conditional,
        &set(&["a"]),
        &set(&["a"]),
        &set(&[])
    ));
    assert!(super::use_deps_satisfied(
        &conditional,
        &set(&[]),
        &set(&["a"]),
        &set(&[])
    ));
    // `[!a?]`: parent off implies target off.
    let inverse = uds_of("dev-libs/pg34-x[!a?]");
    assert!(super::use_deps_satisfied(
        &inverse,
        &set(&[]),
        &set(&["a"]),
        &set(&[])
    ));
    assert!(!super::use_deps_satisfied(
        &inverse,
        &set(&[]),
        &set(&["a"]),
        &set(&["a"])
    ));
    assert!(super::use_deps_satisfied(
        &inverse,
        &set(&["a"]),
        &set(&["a"]),
        &set(&["a"])
    ));
    // `[a=]` / `[!a=]`: target and parent agree / disagree.
    let equal = uds_of("dev-libs/pg34-x[a=]");
    assert!(super::use_deps_satisfied(
        &equal,
        &set(&["a"]),
        &set(&["a"]),
        &set(&["a"])
    ));
    assert!(!super::use_deps_satisfied(
        &equal,
        &set(&[]),
        &set(&["a"]),
        &set(&["a"])
    ));
    let equal_inverse = uds_of("dev-libs/pg34-x[!a=]");
    assert!(super::use_deps_satisfied(
        &equal_inverse,
        &set(&[]),
        &set(&["a"]),
        &set(&["a"])
    ));
    assert!(!super::use_deps_satisfied(
        &equal_inverse,
        &set(&["a"]),
        &set(&["a"]),
        &set(&["a"])
    ));
}

/// `changed_use_dep_flags` reports exactly the required flags that flip
/// between the installed USE and the ebuild's effective USE, per kind.
#[test]
fn s6_changed_use_dep_flags_reports_only_flips() {
    let uds_of = |atom: &str| {
        let dep = portage_solver::Dep::parse(atom).expect("parses");
        dep.use_deps.clone().expect("USE deps parse")
    };
    let set = |flags: &[&str]| {
        flags
            .iter()
            .map(|flag| flag.to_string())
            .collect::<std::collections::HashSet<_>>()
    };
    let flags = |atom: &str, parent: &[&str], vdb: &[&str], eff: &[&str]| {
        super::changed_use_dep_flags(&uds_of(atom), &set(parent), &set(vdb), &set(eff))
    };
    // Enabled: off in the vdb, on in the ebuild.
    assert_eq!(
        flags("dev-libs/pg34-x[a]", &[], &[], &["a"]),
        vec!["a".to_string()]
    );
    assert!(flags("dev-libs/pg34-x[a]", &[], &["a"], &["a"]).is_empty());
    assert!(flags("dev-libs/pg34-x[a]", &[], &[], &[]).is_empty());
    // Disabled: on in the vdb, off in the ebuild.
    assert_eq!(
        flags("dev-libs/pg34-x[-a]", &[], &["a"], &[]),
        vec!["a".to_string()]
    );
    assert!(flags("dev-libs/pg34-x[-a]", &[], &[], &[]).is_empty());
    // Conditional: parent on, vdb off, ebuild on.
    assert_eq!(
        flags("dev-libs/pg34-x[a?]", &["a"], &[], &["a"]),
        vec!["a".to_string()]
    );
    assert!(flags("dev-libs/pg34-x[a?]", &[], &[], &["a"]).is_empty());
    assert!(flags("dev-libs/pg34-x[a?]", &["a"], &["a"], &["a"]).is_empty());
    // Conditional-inverse: parent off, vdb on, ebuild off.
    assert_eq!(
        flags("dev-libs/pg34-x[!a?]", &[], &["a"], &[]),
        vec!["a".to_string()]
    );
    assert!(flags("dev-libs/pg34-x[!a?]", &["a"], &["a"], &[]).is_empty());
    assert!(flags("dev-libs/pg34-x[!a?]", &[], &["a"], &["a"]).is_empty());
    // Equal: drifted and landing on the parent state.
    assert_eq!(
        flags("dev-libs/pg34-x[a=]", &["a"], &[], &["a"]),
        vec!["a".to_string()]
    );
    assert!(flags("dev-libs/pg34-x[a=]", &["a"], &["a"], &["a"]).is_empty());
    assert!(flags("dev-libs/pg34-x[a=]", &[], &[], &[]).is_empty());
    // Equal-inverse: drifted and landing away from the parent state.
    assert_eq!(
        flags("dev-libs/pg34-x[!a=]", &["a"], &["a"], &[]),
        vec!["a".to_string()]
    );
    assert!(flags("dev-libs/pg34-x[!a=]", &["a"], &[], &[]).is_empty());
    assert!(flags("dev-libs/pg34-x[!a=]", &[], &[], &[]).is_empty());
}

/// `or_branch_key` separates a versioned branch from a bare one, so an
/// override addresses the branch it was computed from (S5 fingerprint).
#[test]
fn s6_or_branch_key_separates_versioned_branches() {
    use portage_solver::DepEntry;
    let branch = |text: &str| {
        DepEntry::parse(text)
            .expect("parses")
            .into_iter()
            .next()
            .expect("one branch")
    };
    let bare = branch("dev-libs/pg34-a");
    let floored = branch(">=dev-libs/pg34-a-1.0");
    assert_ne!(
        super::or_branch_key(&bare),
        super::or_branch_key(&floored),
        "a version floor keys differently from the bare atom"
    );
    assert_eq!(
        super::or_branch_key(&bare),
        super::or_branch_key(&branch("dev-libs/pg34-a"))
    );
}

/// `or_subtree_has_blocker` spots blockers behind plain groups, so a
/// group carrying one is never reordered or trimmed.
#[test]
fn s6_or_subtree_has_blocker_spots_nested_blockers() {
    use portage_solver::DepEntry;
    let entries = DepEntry::parse("|| ( dev-libs/pg34-a dev-libs/pg34-b )").expect("parses");
    assert!(!super::or_subtree_has_blocker(&entries));
    let entries = DepEntry::parse("|| ( dev-libs/pg34-a !!dev-libs/pg34-b )").expect("parses");
    assert!(super::or_subtree_has_blocker(&entries));
    let entries = DepEntry::parse("f? ( !dev-libs/pg34-a )").expect("parses");
    assert!(super::or_subtree_has_blocker(&entries));
}

/// `visit_or_groups` numbers `||` nodes in pre-order, reaches through
/// plain, conditional and choice groups, and gates activity on the
/// member USE (the analysis pass shares this traversal with apply).
#[test]
fn s6_visit_or_groups_numbers_and_gates_groups() {
    use portage_solver::DepEntry;
    let visit = |text: &str, use_flags: &[&str]| {
        let entries = DepEntry::parse(text).expect("parses");
        let member_use = use_flags
            .iter()
            .map(|flag| flag.to_string())
            .collect::<std::collections::HashSet<_>>();
        let mut next_index = 0;
        let mut found = Vec::new();
        super::visit_or_groups(&entries, &member_use, true, &mut next_index, &mut found);
        found
    };
    // Two sibling groups take successive indices.
    let found = visit(
        "|| ( dev-libs/pg34-a dev-libs/pg34-b ) || ( dev-libs/pg34-c dev-libs/pg34-d )",
        &[],
    );
    let indices: Vec<usize> = found.iter().map(|(index, _, _)| *index).collect();
    assert_eq!(indices, vec![0, 1], "a stuck counter numbers every group 0");
    // A group behind a plain group is still visited.
    let nested_a = vec![DepEntry::AllOf(
        DepEntry::parse("|| ( dev-libs/pg34-a dev-libs/pg34-b )").expect("parses"),
    )];
    let mut next_index = 0;
    let mut found = Vec::new();
    super::visit_or_groups(
        &nested_a,
        &std::collections::HashSet::new(),
        true,
        &mut next_index,
        &mut found,
    );
    assert_eq!(found.len(), 1, "the nested || is visited: {found:?}");
    assert_eq!(found[0].0, 0);
    // A group behind an unsatisfied conditional is visited but inactive;
    // behind a satisfied one it is active.
    let off = visit("f? ( || ( dev-libs/pg34-a dev-libs/pg34-b ) )", &[]);
    assert_eq!(off.len(), 1);
    assert!(!off[0].2, "an unsatisfied gate deactivates the group");
    let on = visit("f? ( || ( dev-libs/pg34-a dev-libs/pg34-b ) )", &["f"]);
    assert_eq!(on.len(), 1);
    assert!(on[0].2, "a satisfied gate keeps the group active");
    // A group inside `^^` is traversed (it still takes its own
    // override) although never collected itself.
    let atoms = |texts: &[&str]| {
        texts
            .iter()
            .map(|text| {
                DepEntry::parse(text)
                    .expect("parses")
                    .into_iter()
                    .next()
                    .expect("one atom")
            })
            .collect::<Vec<_>>()
    };
    let entries = vec![DepEntry::ExactlyOneOf(vec![DepEntry::AnyOf(atoms(&[
        "dev-libs/pg34-a",
        "dev-libs/pg34-b",
    ]))])];
    let mut next_index = 0;
    let mut found = Vec::new();
    super::visit_or_groups(
        &entries,
        &std::collections::HashSet::new(),
        true,
        &mut next_index,
        &mut found,
    );
    assert_eq!(found.len(), 1, "the || inside ^^ is visited");
    assert_eq!(found[0].0, 0);
}

/// `walk_plain_children` collects only active, non-blocker plain
/// atoms in written order: inactive atoms never enter, blockers add
/// no package, `||` branches wait for resolution time, and the USE
/// gate follows `member_use` (negated for `!flag?`). Internal, no
/// oracle: this pins the walk input filter, not an emerge row.
#[test]
fn s6_walk_plain_children_collects_only_active_plain_atoms() {
    use portage_solver::DepEntry;
    let collect = |text: &str, use_flags: &[&str], active: bool| {
        let parsed = DepEntry::parse(text).expect("parses");
        let member_use = use_flags
            .iter()
            .map(|flag| flag.to_string())
            .collect::<std::collections::HashSet<_>>();
        let mut out = Vec::new();
        super::walk_plain_children(&parsed, &member_use, active, &mut out);
        out
    };
    // Active plain atoms, in written order; the `||` branch waits
    // for resolution and the blocker adds no package.
    assert_eq!(
        collect(
            "dev-libs/pg34-a || ( dev-libs/pg34-b ) !dev-libs/pg34-c",
            &[],
            true
        ),
        vec!["dev-libs/pg34-a".to_string()],
        "only the active plain atom enters"
    );
    // An inactive atom never enters, even without a blocker.
    assert!(
        collect("dev-libs/pg34-a", &[], false).is_empty(),
        "an inactive atom is skipped"
    );
    // The USE gate follows the member USE ...
    assert_eq!(
        collect("f? ( dev-libs/pg34-a )", &["f"], true),
        vec!["dev-libs/pg34-a".to_string()],
        "a satisfied gate collects"
    );
    assert!(
        collect("f? ( dev-libs/pg34-a )", &[], true).is_empty(),
        "an unsatisfied gate drops"
    );
    // ... negated for `!flag?`.
    assert_eq!(
        collect("!f? ( dev-libs/pg34-a )", &[], true),
        vec!["dev-libs/pg34-a".to_string()],
        "a satisfied negated gate collects"
    );
    assert!(
        collect("!f? ( dev-libs/pg34-a )", &["f"], true).is_empty(),
        "an unsatisfied negated gate drops"
    );
}

/// `simulate_walk_order` seeds roots first, then resolves one frame
/// per member and class in LIFO order: every group takes its own
/// step, taken children enter after their frame's groups, and an
/// inactive group leaves no resolution behind. Internal, no oracle:
/// this pins the simulated step counts, not an emerge row.
#[test]
fn s6_simulate_walk_order_steps_roots_then_frames() {
    use portage_solver::DepEntry;
    let order = [
        ("dev-libs/wa-m".to_string(), "1".to_string()),
        ("dev-libs/wa-a".to_string(), "1".to_string()),
        ("dev-libs/wa-b".to_string(), "1".to_string()),
    ];
    let parents = [
        (
            "dev-libs/wa-a-1".to_string(),
            vec![("dev-libs".to_string(), "wa-m".to_string())],
        ),
        (
            "dev-libs/wa-b-1".to_string(),
            vec![("dev-libs".to_string(), "wa-m".to_string())],
        ),
    ]
    .into_iter()
    .collect::<std::collections::HashMap<_, _>>();
    let mut classes: [Vec<DepEntry>; 5] = std::array::from_fn(|_| Vec::new());
    classes[1] = DepEntry::parse("z? ( || ( dev-libs/wa-a ) ) || ( dev-libs/wa-a dev-libs/wa-b )")
        .expect("parses");
    let views = [(
        "dev-libs/wa-m-1".to_string(),
        (classes, std::collections::HashSet::new()),
    )]
    .into_iter()
    .collect::<std::collections::HashMap<_, _>>();
    let walk = super::simulate_walk_order(&order, &parents, &["dev-libs/wa-m".to_string()], &views);
    // The root seeds step 0; the inactive `z?` group (index 0)
    // resolves nothing, so the live group takes step 1 and the taken
    // children follow it.
    let added = [
        ("dev-libs/wa-m".to_string(), 0),
        ("dev-libs/wa-a".to_string(), 2),
        ("dev-libs/wa-b".to_string(), 3),
    ]
    .into_iter()
    .collect::<std::collections::HashMap<_, _>>();
    assert_eq!(walk.added, added, "adds follow the frame: {:?}", walk.added);
    let resolved = [(("dev-libs/wa-m-1".to_string(), 1, 1), 1)]
        .into_iter()
        .collect::<std::collections::HashMap<_, _>>();
    assert_eq!(
        walk.resolved, resolved,
        "only the live group resolves: {:?}",
        walk.resolved
    );
}

// --- #34 S6 throwaway-vdb scaffolding --------------------------------
//
// `parent_use_reinstalls` and the `||` analysis read installed deps
// from the vdb, so G2-shape tests stage their own `var/db/pkg` next
// to the fixture repo (pmtest owns `fixtures/`; these live in a
// `TempDir`, like the slotbind test's).

/// Write `(name, content)` files into `dir`.
fn s6_write_files(dir: &std::path::Path, files: &[(&str, &str)]) {
    use std::io::Write as _;
    for (name, content) in files {
        let mut file = std::fs::File::create(dir.join(name)).expect("file creates");
        file.write_all(content.as_bytes()).expect("file writes");
    }
}

/// One vdb package dir with the metadata files the bridge readers
/// need (`CATEGORY`, `SLOT`, `repository`, `IUSE`, `USE`, `RDEPEND`).
#[allow(clippy::too_many_arguments)]
fn s6_mk_vdb(
    root: &std::path::Path,
    name: &str,
    slot: &str,
    iuse: &str,
    use_flags: &str,
    rdepend: &str,
) {
    let dir = root.join("var/db/pkg/dev-libs").join(name);
    std::fs::create_dir_all(&dir).expect("vdb dir creates");
    s6_write_files(
        &dir,
        &[
            ("CATEGORY", "dev-libs\n"),
            ("SLOT", &format!("{slot}\n")),
            ("repository", "testrepo\n"),
            ("IUSE", &format!("{iuse}\n")),
            ("USE", &format!("{use_flags}\n")),
            ("RDEPEND", &format!("{rdepend}\n")),
        ],
    );
}

/// A throwaway vdb root holding every S6 G2-shape package: repo-backed
/// members (`capp-1`, `capp-99` resolve against the fixture repo) and
/// the installed children they pressure. Tests select their actors
/// through the member plan and the kept set.
fn s6_temp_vdb() -> TempDir {
    let dir = portage_util::TempDir::new("portage-bridge-s6");
    let _ = std::fs::remove_dir_all(&dir);
    s6_mk_vdb(&dir, "pg34-capp-1", "0", "", "", "");
    s6_mk_vdb(&dir, "pg34-capp-99", "0", "", "", "");
    s6_mk_vdb(&dir, "pg34-clib-1", "0", "f", "", "");
    s6_mk_vdb(&dir, "pg34-ulib-1", "0", "x", "", "dev-libs/pg34-cdep");
    s6_mk_vdb(&dir, "pg34-ulib-2", "0", "x", "", "dev-libs/pg34-clib[f]");
    s6_mk_vdb(&dir, "pg34-ulib-99", "0", "x", "", "");
    s6_mk_vdb(&dir, "pg34-cdep-1", "0", "", "", "");
    s6_mk_vdb(&dir, "pg34-g2p-1", "0", "", "", "dev-libs/pg34-ulib[x]");
    s6_mk_vdb(&dir, "pg34-g2p2-1", "0", "", "", "!!dev-libs/pg34-clib[f]");
    s6_mk_vdb(
        &dir,
        "pg34-g2p3-1",
        "0",
        "",
        "",
        "y? ( dev-libs/pg34-clib[f] )",
    );
    s6_mk_vdb(&dir, "pg34-g2p5-1", "0", "", "", "!dev-libs/pg34-cdep");
    s6_mk_vdb(
        &dir,
        "pg34-g2phant-1",
        "0",
        "",
        "",
        "dev-libs/pg34-nosuchpkg",
    );
    dir
}

/// A hand-built kept set: the members the test selects, nothing else.
fn s6_kept(installed: &[&str], rebuild: &[&str], deep: bool) -> super::KeptInstalled {
    super::KeptInstalled {
        installed: installed.iter().map(|cpv| cpv.to_string()).collect(),
        rebuild: rebuild.iter().map(|cpv| cpv.to_string()).collect(),
        downgrade: std::collections::HashSet::new(),
        use_drift: std::collections::HashMap::new(),
        tree_drift: std::collections::HashMap::new(),
        autounmask_use: std::collections::HashMap::new(),
        deep,
        offers_installed_only: deep,
        deep_allowed: None,
        update_allowed: None,
        with_bdeps: false,
    }
}

/// `LazyRepo::build_relaxed` never admits a vdb-referenced cp without a repo
/// dir: the push gate needs both novelty and resolvability, so a
/// removed package cannot enter `closure` (and the pop dedups the
/// rest).
#[test]
fn s6_closure_ignores_vdb_refs_without_a_repo_dir() {
    use super::super::{Deep, find_repos};
    let root = s6_temp_vdb();
    let mut req = fixture_request(&["dev-libs/newpkg"]);
    req.root = root.path().to_path_buf();
    req.deep = Deep::Unlimited;
    let repos = find_repos(&req.config_root).expect("fixture repos.conf must resolve");
    let (seeds, shallow) = super::closure_seeds(&req).expect("seeds parse");
    assert!(shallow.contains(&"dev-libs/pg34-g2phant".to_string()));
    let lazy = lazy_closure(&req, repos, &seeds, &shallow);
    let closure: std::collections::HashSet<String> = lazy
        .closure_cpns()
        .into_iter()
        .map(|cpn| format!("{cpn}"))
        .collect();
    assert!(
        !closure.contains("dev-libs/pg34-nosuchpkg"),
        "a vdb-only reference never enters the closure: {closure:?}"
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// `root_target_slots` matches installed instances by cp: only slots
/// of the requested package join the update set (Portage
/// `_greedy_slots`).
#[test]
fn s6_root_target_slots_matches_installed_cps() {
    use super::super::InstalledPackage;
    let (mut req, lazy, _) = pg34_s2_parts(&["dev-libs/pg34-multi"]);
    req.update = true;
    let installed = vec![
        InstalledPackage {
            category: "dev-libs".to_string(),
            package: "pg34-multi".to_string(),
            version: "1".to_string(),
            slot: "1".to_string(),
        },
        InstalledPackage {
            category: "dev-libs".to_string(),
            package: "pg34-unrelated".to_string(),
            version: "1".to_string(),
            slot: "9".to_string(),
        },
    ];
    let dep = portage_solver::Dep::parse("dev-libs/pg34-multi").expect("parses");
    let slots = super::root_target_slots(
        &req,
        &lazy,
        &installed,
        ("dev-libs/pg34-multi", &dep),
        &portage_atom_pubgrub::PortageVersionSet::any(),
    );
    assert_eq!(
        slots,
        vec!["2".to_string(), "1".to_string()],
        "the best slot plus the installed lower slot, never the decoy"
    );
}

/// `or_member_view` hides kept leaves: without deep a kept
/// non-rebuild member contributes no edges, so none of its `||`
/// groups is evaluated (the S2 leaf rule, mirrored for analysis).
#[test]
fn s6_or_member_view_hides_kept_leaves() {
    let (mut req, lazy, installed) = pg34_s2_parts(&["dev-libs/pg34-arg"]);
    // Selective: the named target stays kept, never rebuilt.
    req.selective = true;
    let kept = super::KeptInstalled::of(&req, &lazy, &installed);
    assert!(!kept.deep);
    assert!(kept.installed.contains("dev-libs/pg34-arg-1"));
    assert!(!kept.rebuild.contains("dev-libs/pg34-arg-1"));
    assert!(
        super::or_member_view(
            &lazy,
            &kept,
            &installed,
            "dev-libs/pg34-arg",
            "1",
            &super::OrChoiceOverrides::new(),
        )
        .is_none(),
        "a kept leaf has no engine-visible edges"
    );
}

/// A version-pinned root atom resolves the pinned version and rebuilds
/// it in place when installed (Portage selects the pinned instance,
/// then reinstalls the named argument).
#[test]
fn s6_pinned_root_versions_rebuild_in_place() {
    let (mut req, lazy, installed) = pg34_s2_parts(&["=dev-libs/pg34-dlib-1"]);
    req.selective = false;
    let kept = super::KeptInstalled::of(&req, &lazy, &installed);
    assert!(
        kept.rebuild.contains("dev-libs/pg34-dlib-1"),
        "the pinned installed version rebuilds: {:?}",
        kept.rebuild
    );
    let result = active_resolver_for(super::super::SolverKind::PubGrub)
        .resolve(&req)
        .expect("pg34-dlib resolves");
    assert_eq!(pg34_plan(&result), ["dev-libs/pg34-dlib-1:0"]);
    let dlib = result
        .entries
        .iter()
        .find(|entry| entry.package == "pg34-dlib")
        .expect("pg34-dlib entry");
    assert!(
        matches!(dlib.outcome, super::super::PretendOutcome::Reinstall { .. }),
        "the pinned target reinstalls instead of upgrading: {:?}",
        dlib.outcome
    );
}

/// A version-pinned root atom constrains the solve targets: with
/// nothing installed, `=pg34-sib-1` plans slot 1 even though slot 2
/// holds the newer version (the target list carries the pin, not
/// `any`).
#[test]
fn s6_pinned_root_versions_constrain_solve_targets() {
    let (mut req, _, _) = pg34_s2_parts(&["=dev-libs/pg34-sib-1"]);
    req.selective = false;
    let result = active_resolver_for(super::super::SolverKind::PubGrub)
        .resolve(&req)
        .expect("pg34-sib resolves");
    assert_eq!(pg34_plan(&result), ["dev-libs/pg34-sib-1:1"]);
}

/// `set_selective_no_update` keeps a satisfied root target at its
/// installed version when `--update` is off (S4 engine switch,
/// ported from portage-cli): `-pvN` on `pg34-dlib` plans nothing.
#[test]
fn s6_selective_no_update_keeps_satisfied_roots() {
    let (mut req, _, _) = pg34_s2_parts(&["dev-libs/pg34-dlib"]);
    // Selective through `--noreplace`, no update, no deep.
    req.selective = true;
    req.update = false;
    let result = active_resolver_for(super::super::SolverKind::PubGrub)
        .resolve(&req)
        .expect("pg34-dlib resolves");
    assert!(
        pg34_plan(&result).is_empty(),
        "a satisfied root stays put without --update: {:?}",
        pg34_plan(&result)
    );
}

/// `versions_for` offers each installed version once: an installed
/// version already in the repo is skipped by the installed-only arm
/// instead of doubling the row (S3 offer rule).
#[test]
fn s6_versions_for_offers_no_duplicate_installed_rows() {
    use portage_atom_pubgrub::PackageRepository;
    let req = pg34_s3_request(&["dev-libs/pg34-arg"]);
    let repos =
        super::super::find_repos(&req.config_root).expect("fixture repos.conf must resolve");
    let (seeds, shallow) = super::closure_seeds(&req).expect("seeds parse");
    let lazy = lazy_closure(&req, repos, &seeds, &shallow);
    let installed = super::super::all_installed_packages(&req.root);
    let kept = super::KeptInstalled::of(&req, &lazy, &installed);
    assert!(kept.deep, "the S3 request counts as deep");
    let bridge = super::BridgeRepo {
        lazy,
        kept,
        installed: installed.to_vec(),
        or_overrides: super::OrChoiceOverrides::new(),
        progress: None,
    };
    let cpn = portage_solver::Cpn::parse("dev-libs/pg34-arg").expect("cpn parses");
    let rows = bridge.versions_for(&cpn);
    let mut cpvs: Vec<String> = rows.iter().map(|(cpv, _)| format!("{cpv}")).collect();
    cpvs.sort();
    let mut deduped = cpvs.clone();
    deduped.dedup();
    assert_eq!(
        cpvs, deduped,
        "no installed version is offered twice: {cpvs:?}"
    );
    assert_eq!(cpvs.len(), 1, "the one repo version stands alone: {cpvs:?}");
}

/// `or_branch_standing` accepts the branch Portage would take: every
/// package independently selected, the atom matching the planned
/// version, the USE deps holding under the member USE.
#[test]
fn s6_or_branch_standing_accepts_a_matched_in_graph_branch() {
    use portage_solver::DepEntry;
    // `package.use` enables `x`, like the S3 request below.
    let req = pg34_s3_request(&["dev-libs/pg34-uapp"]);
    let repos =
        super::super::find_repos(&req.config_root).expect("fixture repos.conf must resolve");
    let (seeds, shallow) = super::closure_seeds(&req).expect("seeds parse");
    let lazy = lazy_closure(&req, repos, &seeds, &shallow);
    let installed = super::super::all_installed_packages(&req.root);
    let branch = DepEntry::parse("dev-libs/pg34-ulib[x]")
        .expect("parses")
        .into_iter()
        .next()
        .expect("one branch");
    let member_use = ["x".to_string()].into_iter().collect();
    let plan_ver = [("dev-libs/pg34-ulib".to_string(), "1".to_string())]
        .into_iter()
        .collect();
    // The probe target itself requires `ulib`: in-graph trivially.
    let root_cps = ["dev-libs/pg34-ulib".to_string()].into_iter().collect();
    // Walk positions: the alternative is added (step 0, a seeded
    // root) before the member's group resolves (step 1).
    let walk = super::WalkOrder {
        added: [("dev-libs/pg34-ulib".to_string(), 0)]
            .into_iter()
            .collect(),
        resolved: [(("dev-libs/pg34-uapp-1".to_string(), 1, 0), 1)]
            .into_iter()
            .collect(),
    };
    let standing = super::or_branch_standing(
        &lazy,
        &installed,
        &branch,
        "dev-libs/pg34-uapp",
        "dev-libs/pg34-uapp-1",
        1,
        0,
        &walk,
        &member_use,
        &plan_ver,
        &std::collections::HashSet::new(),
        &root_cps,
    );
    assert!(
        standing.qualifies,
        "the matched in-graph branch with holding USE deps qualifies"
    );
}

/// `or_branch_standing` weighs the taken edges, not just the roots: a
/// branch edged only from the member itself is merged solely through
/// this group and does not qualify, while one edged from another
/// parent qualifies even with an empty walk (no walk information
/// keeps the old order-blind answer). Portage prefers the
/// already-in-graph alternative (`depgraph.py:778-793`); the expected
/// standings mirror that rule, never portuale's own output.
#[test]
fn s6_or_branch_standing_weighs_taken_edges_and_unreached_members() {
    use portage_solver::DepEntry;
    // Same member, branch and USE as the accepts test above.
    let req = pg34_s3_request(&["dev-libs/pg34-uapp"]);
    let repos =
        super::super::find_repos(&req.config_root).expect("fixture repos.conf must resolve");
    let (seeds, shallow) = super::closure_seeds(&req).expect("seeds parse");
    let lazy = lazy_closure(&req, repos, &seeds, &shallow);
    let installed = super::super::all_installed_packages(&req.root);
    let branch = DepEntry::parse("dev-libs/pg34-ulib[x]")
        .expect("parses")
        .into_iter()
        .next()
        .expect("one branch");
    let member_use = ["x".to_string()].into_iter().collect();
    let plan_ver = [("dev-libs/pg34-ulib".to_string(), "1".to_string())]
        .into_iter()
        .collect();
    // No roots, no walk entries: the fallback arm answers.
    let root_cps: std::collections::HashSet<String> = std::collections::HashSet::new();
    let walk = super::WalkOrder {
        added: std::collections::HashMap::new(),
        resolved: std::collections::HashMap::new(),
    };
    let standing_for = |taken: std::collections::HashSet<(String, String)>| {
        super::or_branch_standing(
            &lazy,
            &installed,
            &branch,
            "dev-libs/pg34-uapp",
            "dev-libs/pg34-uapp-1",
            1,
            0,
            &walk,
            &member_use,
            &plan_ver,
            &taken,
            &root_cps,
        )
    };
    // Edged only from the member itself: merged solely through this
    // group, so it does not qualify.
    let self_edged = [(
        "dev-libs/pg34-uapp".to_string(),
        "dev-libs/pg34-ulib".to_string(),
    )]
    .into_iter()
    .collect();
    assert!(
        !standing_for(self_edged).qualifies,
        "a self-edged branch is not independently selected"
    );
    // Edged from another parent: independently selected, and the
    // empty walk keeps the order-blind answer.
    let other_edged = [(
        "dev-libs/pg34-other".to_string(),
        "dev-libs/pg34-ulib".to_string(),
    )]
    .into_iter()
    .collect();
    assert!(
        standing_for(other_edged).qualifies,
        "an other-parent edge with no walk history still qualifies"
    );
}

/// `or_member_view` reads a deep installed member's classes from the
/// vdb reader, not the repo md5-cache (S3 installed expansion).
#[test]
fn s6_or_member_view_reads_vdb_strings_under_deep() {
    let root = s6_temp_vdb();
    let mut req = fixture_request(&["dev-libs/pg34-ulib"]);
    req.root = root.path().to_path_buf();
    let repos =
        super::super::find_repos(&req.config_root).expect("fixture repos.conf must resolve");
    let (seeds, shallow) = super::closure_seeds(&req).expect("seeds parse");
    let lazy = lazy_closure(&req, repos, &seeds, &shallow);
    let installed = super::super::all_installed_packages(&req.root);
    // Deep, kept, never rebuilt: the vdb supplies the classes.
    let kept = s6_kept(&["dev-libs/pg34-ulib-1"], &[], true);
    let (classes, _) = super::or_member_view(
        &lazy,
        &kept,
        &installed,
        "dev-libs/pg34-ulib",
        "1",
        &super::OrChoiceOverrides::new(),
    )
    .expect("a deep kept member has a view");
    // The staged vdb points at `pg34-cdep`; the repo ebuild gates
    // `pg34-uextra` behind `x?`. The view follows the vdb.
    let rdepend = &classes[1];
    assert!(
        rdepend
            .iter()
            .all(|entry| !matches!(entry, portage_solver::DepEntry::UseConditional { .. })),
        "the vdb classes carry no USE gate: {rdepend:?}"
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// `or_member_view` shows the `||` group the engine solves: the arm
/// whose only version is masked is gone, as in `versions_for`.
#[test]
fn or_member_view_drops_the_all_masked_arm() {
    let req = fixture_request(&["dev-libs/p853top"]);
    let repos =
        super::super::find_repos(&req.config_root).expect("fixture repos.conf must resolve");
    let (seeds, shallow) = super::closure_seeds(&req).expect("seeds parse");
    let lazy = lazy_closure(&req, repos, &seeds, &shallow);
    let installed = super::super::all_installed_packages(&req.root);
    let kept = s6_kept(&[], &[], false);
    let (classes, _) = super::or_member_view(
        &lazy,
        &kept,
        &installed,
        "dev-libs/p853top",
        "1",
        &super::OrChoiceOverrides::new(),
    )
    .expect("a not-installed member has a view");
    let [portage_solver::DepEntry::AnyOf(arms)] = classes[1].as_slice() else {
        panic!("one || group expected: {:?}", classes[1]);
    };
    assert_eq!(arms.len(), 1, "only the visible arm stays: {arms:?}");
}

/// `or_member_view` answers a rebuild member's USE from the config,
/// not the vdb: a package Portage rebuilds resolves its conditionals
/// with the current flags (S4 `desired_use` exemption).
#[test]
fn s6_or_member_view_answers_config_use_for_rebuilds() {
    // `--newuse` rebuilds drifted `pg34-ulib` (S4 USE-drift arm).
    let mut req = pg34_s4_request(&["dev-libs/pg34-uapp"]);
    req.newuse = true;
    let repos =
        super::super::find_repos(&req.config_root).expect("fixture repos.conf must resolve");
    let (seeds, shallow) = super::closure_seeds(&req).expect("seeds parse");
    let lazy = lazy_closure(&req, repos, &seeds, &shallow);
    let installed = super::super::all_installed_packages(&req.root);
    let kept = super::KeptInstalled::of(&req, &lazy, &installed);
    assert!(
        kept.rebuild.contains("dev-libs/pg34-ulib-1"),
        "newuse rebuilds the drifted member: {:?}",
        kept.rebuild
    );
    let (_, use_set) = super::or_member_view(
        &lazy,
        &kept,
        &installed,
        "dev-libs/pg34-ulib",
        "1",
        &super::OrChoiceOverrides::new(),
    )
    .expect("a rebuild member has a view");
    assert!(
        use_set.contains("x"),
        "a rebuild resolves conditionals with the config USE: {use_set:?}"
    );
}

/// One synthetic merge entry outside any resolve, for the mapping
/// helpers below (`discovery` stamps input order).
fn s6_test_entry(
    category: &str,
    package: &str,
    _version: &str,
    outcome: super::super::PretendOutcome,
    deps: Vec<super::super::DepEdge>,
) -> super::super::GraphEntry {
    super::super::GraphEntry {
        bootstrap: None,
        discovery: 0,
        dep_input: None,
        category: category.to_string(),
        package: package.to_string(),
        outcome,
        blockers: Vec::new(),
        slot: Some("0".to_string()),
        sub_slot: Some("0".to_string()),
        repo_name: Some("testrepo".to_string()),
        oldbest: Vec::new(),
        use_flags_display: Vec::new(),
        use_expand_display: Vec::new(),
        use_expand_display_p: Vec::new(),
        keyword_mask: None,
        new_slot: false,
        interactive: false,
        fetch_restrict: false,
        fetch_restrict_satisfied: false,
        download_files: Vec::new(),
        required_by: Vec::new(),
        source: super::super::CandidateSource::Ebuild,
        provenance: super::super::VisibilityProvenance::default(),
        keyword_suggestion: None,
        use_suggestion: None,
        parent_use_suggestion: None,
        targets_running_root: false,
        remote_binary: false,
        build_id: None,
        build_time: None,
        deps,
        cycle_use_changes: None,
        cycle_targets: Vec::new(),
    }
}

/// One synthetic dep edge onto `child`, with its buildtime bit.
fn s6_test_edge(
    child_category: &str,
    child_package: &str,
    atom: &str,
    buildtime: bool,
    key: u8,
) -> super::super::DepEdge {
    super::super::DepEdge {
        atom: atom.to_string(),
        evaluated: atom.to_string(),
        category: child_category.to_string(),
        package: child_package.to_string(),
        priority: super::super::DepPriority {
            buildtime,
            runtime: !buildtime,
            runtime_post: false,
            buildtime_slot_op: false,
            runtime_slot_op: false,
            optional: false,
            cross: false,
            satisfied: false,
        },
        disjunctive: false,
        alt: None,
        key,
        walk_chosen: false,
    }
}

/// The G2 pass with a deep request expands an installed member from
/// its vdb strings: `pg34-g2p-1` requires `pg34-ulib[x]` while the
/// installed `pg34-ulib-1` was built without it, and the config
/// enables it — the installed child reinstalls with the changed
/// flag (Portage `_select_atoms` re-evaluation).
#[test]
fn s6_parent_use_reinstalls_deep_expands_installed_strings() {
    let root = s6_temp_vdb();
    let mut req = fixture_request(&["dev-libs/pg34-ulib"]);
    req.root = root.path().to_path_buf();
    req.deep = super::super::Deep::Unlimited;
    req.config
        .package_use
        .push(("dev-libs/pg34-ulib".to_string(), vec!["x".to_string()]));
    let repos =
        super::super::find_repos(&req.config_root).expect("fixture repos.conf must resolve");
    let (seeds, shallow) = super::closure_seeds(&req).expect("seeds parse");
    let lazy = lazy_closure(&req, repos, &seeds, &shallow);
    let installed = super::super::all_installed_packages(&req.root);
    let mut kept = s6_kept(
        &["dev-libs/pg34-g2p-1", "dev-libs/pg34-ulib-1"],
        &["dev-libs/pg34-g2p-1"],
        true,
    );
    let plan = pg34_solved_plan(&[("dev-libs/pg34-g2p", "1")], &[]);
    kept.apply_parent_use_reinstalls(&req, &lazy, &installed, &plan);
    assert!(
        kept.rebuild.contains("dev-libs/pg34-ulib-1"),
        "the USE-pressured installed child rebuilds: {:?}",
        kept.rebuild
    );
    assert_eq!(
        kept.use_drift.get("dev-libs/pg34-ulib-1"),
        Some(&vec!["x".to_string()]),
        "the R row carries the changed flag: {:?}",
        kept.use_drift
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// Without deep a kept leaf contributes nothing, while a rebuild
/// member still expands the repo strings (Portage `_ignored_deps`
/// vs. the reinstalled ebuild node).
#[test]
fn s6_parent_use_reinstalls_leaf_members_stay_silent_without_deep() {
    let root = s6_temp_vdb();
    let mut req = fixture_request(&["dev-libs/pg34-capp"]);
    req.root = root.path().to_path_buf();
    req.config
        .package_use
        .push(("dev-libs/pg34-clib".to_string(), vec!["f".to_string()]));
    let repos =
        super::super::find_repos(&req.config_root).expect("fixture repos.conf must resolve");
    let (seeds, shallow) = super::closure_seeds(&req).expect("seeds parse");
    let lazy = lazy_closure(&req, repos, &seeds, &shallow);
    let installed = super::super::all_installed_packages(&req.root);
    let plan = pg34_solved_plan(&[("dev-libs/pg34-capp", "1")], &[]);
    // Rebuild member: the repo `clib[f]` atom pressures the
    // flag-less installed child.
    let mut kept = s6_kept(
        &["dev-libs/pg34-capp-1", "dev-libs/pg34-clib-1"],
        &["dev-libs/pg34-capp-1"],
        false,
    );
    kept.apply_parent_use_reinstalls(&req, &lazy, &installed, &plan);
    assert!(
        kept.rebuild.contains("dev-libs/pg34-clib-1"),
        "a rebuild member still exerts USE pressure: {:?}",
        kept.rebuild
    );
    // Kept leaf: `_ignored_deps` means no pressure at all.
    let mut kept = s6_kept(
        &["dev-libs/pg34-capp-1", "dev-libs/pg34-clib-1"],
        &[],
        false,
    );
    kept.apply_parent_use_reinstalls(&req, &lazy, &installed, &plan);
    assert!(
        !kept.rebuild.contains("dev-libs/pg34-clib-1"),
        "a kept leaf exerts no USE pressure: {:?}",
        kept.rebuild
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// The installed-member expansion follows the solved version's repo
/// record: a member with no record (an unoffered version) expands
/// nothing, while the exact record expands the repo strings.
#[test]
fn s6_parent_use_reinstalls_repo_record_selects_the_expansion_source() {
    let root = s6_temp_vdb();
    let mut req = fixture_request(&["dev-libs/pg34-capp"]);
    req.root = root.path().to_path_buf();
    req.config
        .package_use
        .push(("dev-libs/pg34-clib".to_string(), vec!["f".to_string()]));
    let repos =
        super::super::find_repos(&req.config_root).expect("fixture repos.conf must resolve");
    let (seeds, shallow) = super::closure_seeds(&req).expect("seeds parse");
    let lazy = lazy_closure(&req, repos, &seeds, &shallow);
    let installed = super::super::all_installed_packages(&req.root);
    // `capp-99` has no repo record: nothing expands from it.
    let plan = pg34_solved_plan(&[("dev-libs/pg34-capp", "99")], &[]);
    let mut kept = s6_kept(
        &["dev-libs/pg34-capp-99", "dev-libs/pg34-clib-1"],
        &["dev-libs/pg34-capp-99"],
        false,
    );
    kept.apply_parent_use_reinstalls(&req, &lazy, &installed, &plan);
    assert!(
        !kept.rebuild.contains("dev-libs/pg34-clib-1"),
        "a record-less member exerts no USE pressure: {:?}",
        kept.rebuild
    );
    // `capp-1` matches its record: the repo `clib[f]` atom applies.
    let plan = pg34_solved_plan(&[("dev-libs/pg34-capp", "1")], &[]);
    let mut kept = s6_kept(
        &["dev-libs/pg34-capp-1", "dev-libs/pg34-clib-1"],
        &["dev-libs/pg34-capp-1"],
        false,
    );
    kept.apply_parent_use_reinstalls(&req, &lazy, &installed, &plan);
    assert!(
        kept.rebuild.contains("dev-libs/pg34-clib-1"),
        "the recorded member pressures its child: {:?}",
        kept.rebuild
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// A member version that merely resembles an installed one is still a
/// fresh member: only the solved version's own installed instance
/// expands from the vdb (a re-selected downgrade scans through the
/// fresh branch instead).
#[test]
fn s6_parent_use_reinstalls_unmatched_installed_versions_do_not_expand() {
    let root = s6_temp_vdb();
    let mut req = fixture_request(&["dev-libs/pg34-ulib"]);
    req.root = root.path().to_path_buf();
    req.deep = super::super::Deep::Unlimited;
    req.config
        .package_use
        .push(("dev-libs/pg34-clib".to_string(), vec!["f".to_string()]));
    let repos =
        super::super::find_repos(&req.config_root).expect("fixture repos.conf must resolve");
    let (seeds, shallow) = super::closure_seeds(&req).expect("seeds parse");
    let lazy = lazy_closure(&req, repos, &seeds, &shallow);
    let installed = super::super::all_installed_packages(&req.root);
    // Solved `1` matches `ulib-1`, whose staged vdb strings point at
    // `pg34-cdep` (no USE deps): nothing is pressured even though a
    // `ulib-2` with a `clib[f]` requirement is installed too.
    let plan = pg34_solved_plan(&[("dev-libs/pg34-ulib", "1")], &[]);
    let mut kept = s6_kept(
        &[
            "dev-libs/pg34-ulib-1",
            "dev-libs/pg34-ulib-2",
            "dev-libs/pg34-clib-1",
        ],
        &["dev-libs/pg34-ulib-1", "dev-libs/pg34-ulib-2"],
        true,
    );
    kept.apply_parent_use_reinstalls(&req, &lazy, &installed, &plan);
    assert!(
        !kept.rebuild.contains("dev-libs/pg34-clib-1"),
        "only the solved version's strings exert pressure: {:?}",
        kept.rebuild
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// A re-selected member version scans through the fresh branch: a
/// solved version with no installed instance expands the solved
/// version's own repo strings, never a same-cp installed sibling's
/// (the G1-downgrade shape).
#[test]
fn s6_parent_use_reinstalls_fresh_versions_scan_their_own_strings() {
    let root = s6_temp_vdb();
    s6_mk_vdb(&root, "pg34-g2multi-1", "0", "", "", "");
    let mut req = fixture_request(&["dev-libs/pg34-g2multi"]);
    req.root = root.path().to_path_buf();
    req.config
        .package_use
        .push(("dev-libs/pg34-clib".to_string(), vec!["f".to_string()]));
    let mut repos =
        super::super::find_repos(&req.config_root).expect("fixture repos.conf must resolve");
    let (_dir, extra) = s6_temp_repo(&repos);
    let dir = extra.location.parent().expect("repo parent").to_path_buf();
    repos.push(extra);
    let (seeds, shallow) = super::closure_seeds(&req).expect("seeds parse");
    let lazy = lazy_closure(&req, repos, &seeds, &shallow);
    let installed = super::super::all_installed_packages(&req.root);
    // Solved `2` is not installed (only `1` is): the pass reads the
    // `2` strings, whose `clib[f]` atom pressures the flag-less
    // installed child.
    let plan = pg34_solved_plan(&[("dev-libs/pg34-g2multi", "2")], &[]);
    let mut kept = s6_kept(
        &["dev-libs/pg34-g2multi-1", "dev-libs/pg34-clib-1"],
        &["dev-libs/pg34-g2multi-1"],
        false,
    );
    kept.apply_parent_use_reinstalls(&req, &lazy, &installed, &plan);
    assert!(
        kept.rebuild.contains("dev-libs/pg34-clib-1"),
        "the fresh member pressures its child: {:?}",
        kept.rebuild
    );
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Blocker atoms never exert USE pressure: a `!!` branch with USE
/// deps is not a build edge (Portage diverts blockers away from the
/// graph).
#[test]
fn s6_parent_use_reinstalls_blocker_atoms_exert_no_use_pressure() {
    let root = s6_temp_vdb();
    let mut req = fixture_request(&["dev-libs/pg34-g2p2"]);
    req.root = root.path().to_path_buf();
    req.deep = super::super::Deep::Unlimited;
    req.config
        .package_use
        .push(("dev-libs/pg34-clib".to_string(), vec!["f".to_string()]));
    let repos =
        super::super::find_repos(&req.config_root).expect("fixture repos.conf must resolve");
    let (seeds, shallow) = super::closure_seeds(&req).expect("seeds parse");
    let lazy = lazy_closure(&req, repos, &seeds, &shallow);
    let installed = super::super::all_installed_packages(&req.root);
    let plan = pg34_solved_plan(&[("dev-libs/pg34-g2p2", "1")], &[]);
    let mut kept = s6_kept(
        &["dev-libs/pg34-g2p2-1", "dev-libs/pg34-clib-1"],
        &["dev-libs/pg34-g2p2-1"],
        true,
    );
    kept.apply_parent_use_reinstalls(&req, &lazy, &installed, &plan);
    assert!(
        !kept.rebuild.contains("dev-libs/pg34-clib-1"),
        "a blocker with USE deps still exerts no pressure: {:?}",
        kept.rebuild
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// A `flag?` gate the parent USE does not satisfy contributes
/// nothing: untaken conditionals never pressure a child.
#[test]
fn s6_parent_use_reinstalls_unsatisfied_conditionals_contribute_nothing() {
    let root = s6_temp_vdb();
    let mut req = fixture_request(&["dev-libs/pg34-g2p3"]);
    req.root = root.path().to_path_buf();
    req.deep = super::super::Deep::Unlimited;
    req.config
        .package_use
        .push(("dev-libs/pg34-clib".to_string(), vec!["f".to_string()]));
    let repos =
        super::super::find_repos(&req.config_root).expect("fixture repos.conf must resolve");
    let (seeds, shallow) = super::closure_seeds(&req).expect("seeds parse");
    let lazy = lazy_closure(&req, repos, &seeds, &shallow);
    let installed = super::super::all_installed_packages(&req.root);
    let plan = pg34_solved_plan(&[("dev-libs/pg34-g2p3", "1")], &[]);
    let mut kept = s6_kept(
        &["dev-libs/pg34-g2p3-1", "dev-libs/pg34-clib-1"],
        &["dev-libs/pg34-g2p3-1"],
        true,
    );
    kept.apply_parent_use_reinstalls(&req, &lazy, &installed, &plan);
    assert!(
        !kept.rebuild.contains("dev-libs/pg34-clib-1"),
        "the untaken gate contributes nothing: {:?}",
        kept.rebuild
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// Children already rebuilding (or downgrading) are never
/// re-pressured: the pass only adds new rebuilds.
#[test]
fn s6_parent_use_reinstalls_rebuilt_children_are_not_repressured() {
    let root = s6_temp_vdb();
    let mut req = fixture_request(&["dev-libs/pg34-capp"]);
    req.root = root.path().to_path_buf();
    req.config
        .package_use
        .push(("dev-libs/pg34-clib".to_string(), vec!["f".to_string()]));
    let repos =
        super::super::find_repos(&req.config_root).expect("fixture repos.conf must resolve");
    let (seeds, shallow) = super::closure_seeds(&req).expect("seeds parse");
    let lazy = lazy_closure(&req, repos, &seeds, &shallow);
    let installed = super::super::all_installed_packages(&req.root);
    let plan = pg34_solved_plan(&[("dev-libs/pg34-capp", "1")], &[]);
    let mut kept = s6_kept(
        &["dev-libs/pg34-capp-1", "dev-libs/pg34-clib-1"],
        &["dev-libs/pg34-capp-1", "dev-libs/pg34-clib-1"],
        false,
    );
    kept.apply_parent_use_reinstalls(&req, &lazy, &installed, &plan);
    assert_eq!(
        kept.use_drift.get("dev-libs/pg34-clib-1"),
        None,
        "a rebuilding child gains no new flags: {:?}",
        kept.use_drift
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// The same-version repo record must also match the slot: an
/// installed `ulib-99` (slot 0, no `99` record) is an upgrade
/// question, not a parent-USE reinstall.
#[test]
fn s6_parent_use_reinstalls_same_slot_wrong_version_records_do_not_satisfy() {
    let root = s6_temp_vdb();
    let mut req = fixture_request(&["dev-libs/pg34-ulib"]);
    req.root = root.path().to_path_buf();
    req.deep = super::super::Deep::Unlimited;
    req.config
        .package_use
        .push(("dev-libs/pg34-ulib".to_string(), vec!["x".to_string()]));
    let repos =
        super::super::find_repos(&req.config_root).expect("fixture repos.conf must resolve");
    let (seeds, shallow) = super::closure_seeds(&req).expect("seeds parse");
    let lazy = lazy_closure(&req, repos, &seeds, &shallow);
    let installed = super::super::all_installed_packages(&req.root);
    let plan = pg34_solved_plan(&[("dev-libs/pg34-g2p", "1")], &[]);
    let mut kept = s6_kept(
        &["dev-libs/pg34-g2p-1", "dev-libs/pg34-ulib-99"],
        &["dev-libs/pg34-g2p-1"],
        true,
    );
    kept.apply_parent_use_reinstalls(&req, &lazy, &installed, &plan);
    assert!(
        !kept.rebuild.contains("dev-libs/pg34-ulib-99"),
        "a version without a same-version record never reinstalls: {:?}",
        kept.rebuild
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// `apply_or_overrides_to_entries` numbers `||` groups in visit
/// order: an override addresses its own index, never its neighbour's.
#[test]
fn s6_apply_or_overrides_counts_groups_in_order() {
    use portage_solver::DepEntry;
    let group = |text: &str| {
        DepEntry::parse(text)
            .expect("parses")
            .into_iter()
            .next()
            .expect("one group")
    };
    let key = |entry: &DepEntry| super::or_branch_key(entry);
    let entries = vec![
        group("|| ( dev-libs/pg34-a dev-libs/pg34-b )"),
        group("|| ( dev-libs/pg34-c dev-libs/pg34-d )"),
    ];
    let live_first: Vec<String> = match &entries[0] {
        DepEntry::AnyOf(children) => children.iter().map(key).collect(),
        other => panic!("expected a || group: {other:?}"),
    };
    let live: Vec<String> = match &entries[1] {
        DepEntry::AnyOf(children) => children.iter().map(key).collect(),
        other => panic!("expected a || group: {other:?}"),
    };
    let mut fingerprint = live.clone();
    fingerprint.sort();
    let mut ordered = live.clone();
    ordered.reverse();
    let overrides = super::OrChoiceOverrides {
        groups: [(
            super::OrGroupKey {
                cpv: "dev-libs/pg34-t-1".to_string(),
                class: 1,
                index: 1,
            },
            super::OrGroupOrder {
                fingerprint,
                order: ordered.clone(),
            },
        )]
        .into_iter()
        .collect(),
    };
    let mut next_index = 0;
    let out = super::apply_or_overrides_to_entries(
        entries.clone(),
        ("dev-libs/pg34-t-1", 1),
        &overrides,
        &mut next_index,
    );
    // The first group keeps its order; only the second is reordered.
    let order_of = |entry: &DepEntry| match entry {
        DepEntry::AnyOf(children) => children.iter().map(key).collect::<Vec<_>>(),
        other => panic!("expected a || group: {other:?}"),
    };
    assert_eq!(
        order_of(&out[0]),
        live_first,
        "the unaddressed group keeps its order"
    );
    assert_eq!(
        order_of(&out[1]),
        ordered,
        "the addressed group is reordered"
    );
}

/// `apply_or_overrides_to_entries` reaches a `||` nested in a plain,
/// conditional or choice group, while `^^`/`??` groups themselves
/// keep their kind (S5 task rule).
#[test]
fn s6_apply_or_overrides_reaches_nested_groups() {
    use portage_solver::DepEntry;
    let atom = |text: &str| {
        DepEntry::parse(text)
            .expect("parses")
            .into_iter()
            .next()
            .expect("one atom")
    };
    let key = |entry: &DepEntry| super::or_branch_key(entry);
    let reorder_second = |live: Vec<String>| {
        let mut fingerprint = live.clone();
        fingerprint.sort();
        let mut order = live;
        order.reverse();
        super::OrChoiceOverrides {
            groups: [(
                super::OrGroupKey {
                    cpv: "dev-libs/pg34-t-1".to_string(),
                    class: 1,
                    index: 0,
                },
                super::OrGroupOrder { fingerprint, order },
            )]
            .into_iter()
            .collect(),
        }
    };
    let nested_order = |entry: &DepEntry| match entry {
        DepEntry::AnyOf(children) => children.iter().map(key).collect::<Vec<_>>(),
        other => panic!("expected the nested ||: {other:?}"),
    };
    let live = vec![key(&atom("dev-libs/pg34-a")), key(&atom("dev-libs/pg34-b"))];
    let overrides = reorder_second(live.clone());
    let mut expected = live.clone();
    expected.reverse();
    // Through a plain group.
    let entries = vec![DepEntry::AllOf(vec![DepEntry::AnyOf(vec![
        atom("dev-libs/pg34-a"),
        atom("dev-libs/pg34-b"),
    ])])];
    let mut next_index = 0;
    let out = super::apply_or_overrides_to_entries(
        entries.clone(),
        ("dev-libs/pg34-t-1", 1),
        &overrides,
        &mut next_index,
    );
    let inner = match &out[..] {
        [DepEntry::AllOf(children)] => children,
        other => panic!("the plain group survives: {other:?}"),
    };
    assert_eq!(nested_order(&inner[0]), expected);
    // Through a USE conditional.
    let entries = DepEntry::parse("f? ( || ( dev-libs/pg34-a dev-libs/pg34-b ) )").expect("parses");
    let mut next_index = 0;
    let out = super::apply_or_overrides_to_entries(
        entries.clone(),
        ("dev-libs/pg34-t-1", 1),
        &overrides,
        &mut next_index,
    );
    let inner = match &out[..] {
        [DepEntry::UseConditional { children, .. }] => children,
        other => panic!("the conditional survives: {other:?}"),
    };
    assert_eq!(nested_order(&inner[0]), expected);
    // Through a choice group (traversed, never reordered itself).
    let entries = vec![DepEntry::ExactlyOneOf(vec![DepEntry::AnyOf(vec![
        atom("dev-libs/pg34-a"),
        atom("dev-libs/pg34-b"),
    ])])];
    let mut next_index = 0;
    let out = super::apply_or_overrides_to_entries(
        entries.clone(),
        ("dev-libs/pg34-t-1", 1),
        &overrides,
        &mut next_index,
    );
    let inner = match &out[..] {
        [DepEntry::ExactlyOneOf(children)] => children,
        other => panic!("the choice group survives: {other:?}"),
    };
    assert_eq!(nested_order(&inner[0]), expected);
}

/// `apply_or_overrides_to_entries` never changes a `^^` group into a
/// `??` one: choice groups keep their kind while nested `||` nodes
/// take overrides.
#[test]
fn s6_apply_or_overrides_preserves_choice_group_kinds() {
    use portage_solver::DepEntry;
    let atom = DepEntry::parse("dev-libs/pg34-a")
        .expect("parses")
        .into_iter()
        .next()
        .expect("one atom");
    for entry in [
        DepEntry::ExactlyOneOf(vec![atom.clone()]),
        DepEntry::AtMostOneOf(vec![atom.clone()]),
    ] {
        let mut next_index = 0;
        let out = super::apply_or_overrides_to_entries(
            vec![entry.clone()],
            ("dev-libs/pg34-t-1", 1),
            &super::OrChoiceOverrides::new(),
            &mut next_index,
        );
        match (&entry, &out[..]) {
            (DepEntry::ExactlyOneOf(_), [DepEntry::ExactlyOneOf(_)]) => {}
            (DepEntry::AtMostOneOf(_), [DepEntry::AtMostOneOf(_)]) => {}
            _ => panic!("a choice group changed kind: {out:?}"),
        }
    }
}

/// Every installed `cat/pkg` of `root`: the "nothing left the graph" live set.
fn s6_all_installed_cps(root: &std::path::Path) -> std::collections::HashSet<(String, String)> {
    super::super::all_installed_packages(root)
        .iter()
        .map(|p| (p.category.clone(), p.package.clone()))
        .collect()
}

fn s6_scope<'a>(
    root: &'a std::path::Path,
    repo: &'a super::LazyRepo,
    entries: &'a [super::super::GraphEntry],
    with_bdeps: bool,
    live: &'a std::collections::HashSet<(String, String)>,
) -> super::InstalledParentScope<'a> {
    super::InstalledParentScope {
        root,
        repo,
        entries,
        live,
        with_bdeps,
    }
}

/// An installed parent the run replaced (not in `live`) or that only
/// build-depends on the target (no `--with-bdeps`) does not veto the
/// uninstall: Portage's graph holds neither edge.
/// Oracle: depgraph.py `_add_pkg_deps` (built pkgs drop DEPEND/BDEPEND
/// without `--with-bdeps`) and `_validate_blockers` (parents are graph nodes).
#[test]
fn has_installed_parent_needs_a_live_runtime_parent() {
    let root = s6_temp_vdb();
    let mut req = fixture_request(&["dev-libs/pg34-ulib"]);
    let repos =
        super::super::find_repos(&req.config_root).expect("fixture repos.conf must resolve");
    let (seeds, shallow) = super::closure_seeds(&req).expect("seeds parse");
    req.root = root.path().to_path_buf();
    let lazy = lazy_closure(&req, repos, &seeds, &shallow);
    let all = s6_all_installed_cps(&root);
    let has = |with_bdeps, live: &std::collections::HashSet<(String, String)>| {
        super::has_installed_parent(
            &s6_scope(&root, &lazy, &[], with_bdeps, live),
            "dev-libs",
            "pg34-cdep",
            "1",
        )
    };
    assert!(has(true, &all), "ulib-1's RDEPEND parents cdep");
    assert!(
        !has(true, &std::collections::HashSet::new()),
        "a parent that left the graph"
    );
    let dir = root.join("var/db/pkg/dev-libs/pg34-ulib-1");
    std::fs::write(dir.join("DEPEND"), "dev-libs/pg34-cdep\n").expect("DEPEND writes");
    std::fs::write(dir.join("RDEPEND"), "\n").expect("RDEPEND writes");
    assert!(has(true, &all), "a DEPEND edge counts with --with-bdeps");
    assert!(!has(false, &all), "a DEPEND edge is dropped without it");
    let _ = std::fs::remove_dir_all(&root);
}

/// `has_installed_parent` reads vdb edges only: blocker atoms are not
/// parents, so a block the solution bypasses stays satisfied.
#[test]
fn s6_has_installed_parent_ignores_blocker_atoms() {
    let root = s6_temp_vdb();
    let req = fixture_request(&["dev-libs/pg34-g2p5"]);
    let repos =
        super::super::find_repos(&req.config_root).expect("fixture repos.conf must resolve");
    let (seeds, shallow) = super::closure_seeds(&req).expect("seeds parse");
    let mut req = req;
    req.root = root.path().to_path_buf();
    let lazy = lazy_closure(&req, repos, &seeds, &shallow);
    // The only edge onto `pg34-cdep` is the `!` block: no parent.
    assert!(
        !super::has_installed_parent(
            &s6_scope(&root, &lazy, &[], true, &s6_all_installed_cps(&root)),
            "dev-libs",
            "pg34-cdep",
            "1"
        ),
        "a blocker atom never parents the blocked package"
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// `unsolvable_with_installed_parent` keeps a satisfied uninstall for
/// an entry the run merges: a merge-bound entry for the same cp
/// replaces rather than removes, so that row already stands.
#[test]
fn s6_unsolvable_skips_a_merge_bound_owner() {
    let req = fixture_request(&["dev-libs/pg34-snew"]);
    let repos =
        super::super::find_repos(&req.config_root).expect("fixture repos.conf must resolve");
    let (seeds, shallow) = super::closure_seeds(&req).expect("seeds parse");
    let lazy = lazy_closure(&req, repos, &seeds, &shallow);
    // Same package, another category, merged: the replacement row stands.
    let entries = vec![s6_test_entry(
        "sys-libs",
        "pg34-smid",
        "1",
        super::super::PretendOutcome::New {
            version: "1".to_string(),
        },
        Vec::new(),
    )];
    let mut conflicts = vec![super::super::FiledBlocker {
        owner: ("dev-libs".to_string(), "pg34-snew".to_string()),
        owner_version: "1".to_string(),
        conflict: super::super::BlockerConflict {
            atom_str: "!dev-libs/pg34-smid".to_string(),
            strong: false,
            matched_category: "dev-libs".to_string(),
            matched_package: "pg34-smid".to_string(),
            matched_version: "1".to_string(),
            unsolvable: false,
            satisfied_by: Some(super::super::BlockerSatisfiedBy::Uninstall {
                cpv: "dev-libs/pg34-smid-1".to_string(),
                anchor: ("dev-libs".to_string(), "pg34-snew".to_string()),
            }),
            tree_scheduled_uninstall: false,
        },
    }];
    let live = s6_all_installed_cps(&req.root);
    super::unsolvable_with_installed_parent(
        &s6_scope(&req.root, &lazy, &entries, true, &live),
        &mut conflicts,
    );
    assert!(
        conflicts[0].conflict.unsolvable && conflicts[0].conflict.satisfied_by.is_none(),
        "the installed parent keeps the block unresolved: {:?}",
        conflicts[0].conflict.satisfied_by
    );
}

/// `bridge_slot_operator_rebuilds` honours the ignore gate: with
/// `ignore_built_slot_operator_deps` no stale `:=` consumer
/// reinstalls, even over entries that rebuild without it.
#[test]
fn s6_bridge_slot_operator_rebuilds_honours_the_ignore_gate() {
    let dir = portage_util::TempDir::new("portage-bridge-s6slotop");
    let _ = std::fs::remove_dir_all(&dir);
    let mk = |name: &str, files: &[(&str, &str)]| {
        let d = dir.join("var/db/pkg/dev-libs").join(name);
        std::fs::create_dir_all(&d).unwrap();
        s6_write_files(&d, files);
    };
    mk(
        "slotbindtarget-1.0",
        &[
            ("CATEGORY", "dev-libs\n"),
            ("SLOT", "2\n"),
            ("repository", "testrepo\n"),
        ],
    );
    mk(
        "slotbindconsumer-1.0",
        &[
            ("CATEGORY", "dev-libs\n"),
            ("SLOT", "0\n"),
            ("repository", "testrepo\n"),
            ("RDEPEND", "dev-libs/slotbindtarget:2/2=\n"),
        ],
    );
    let mut req = fixture_request(&["dev-libs/slotbindtarget"]);
    req.root = dir.to_path_buf();
    req.solver = super::super::SolverKind::PubGrub;
    req.rebuild_if_new_slot = true;
    req.ignore_built_slot_operator_deps = true;
    req.config.complete_seed_atoms = vec!["dev-libs/slotbindconsumer".to_string()];
    let result = super::super::active_resolver_for(super::super::SolverKind::PubGrub)
        .resolve(&req)
        .expect("slotbindtarget resolves");
    assert!(
        result
            .entries
            .iter()
            .all(|e| e.package != "slotbindconsumer"),
        "the stale consumer never rebuilds under the ignore gate: {:?}",
        pg34_plan(&result)
    );
    assert!(
        result.abi_rebuilds.is_empty(),
        "no ABI rebuilds under the ignore gate: {:?}",
        result.abi_rebuilds
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// The bridge returns the stale-pin refusal its slot-operator scan makes: the
/// plan upgrades `p569prov` past the recorded `=dev-libs/p569prov-5.42*` of the unreached
/// `p569virt-1`, so the result names it; a request that moves no provider reports none.
#[test]
fn pg765_bridge_result_carries_the_stale_pin_refusal() {
    let dir = portage_util::TempDir::new("portage-bridge-pg765");
    let _ = std::fs::remove_dir_all(&dir);
    let mk = |name: &str, files: &[(&str, &str)]| {
        let d = dir.join("var/db/pkg/dev-libs").join(name);
        std::fs::create_dir_all(&d).unwrap();
        s6_write_files(&d, files);
    };
    mk(
        "p569prov-5.42",
        &[
            ("CATEGORY", "dev-libs\n"),
            ("EAPI", "8\n"),
            ("SLOT", "0/5.42\n"),
            ("repository", "testrepo\n"),
        ],
    );
    mk(
        "p569virt-1",
        &[
            ("CATEGORY", "dev-libs\n"),
            ("EAPI", "8\n"),
            ("SLOT", "0\n"),
            ("repository", "testrepo\n"),
            (
                "RDEPEND",
                "|| ( =dev-libs/p569prov-5.42* =dev-libs/p569prov-5.40* ) dev-libs/p569prov:0/5.42=\n",
            ),
        ],
    );
    let solve = |atom: &str| {
        let mut req = fixture_request(&[atom]);
        req.root = dir.to_path_buf();
        req.solver = super::super::SolverKind::PubGrub;
        req.rebuild_if_new_slot = true;
        req.update = true;
        super::super::active_resolver_for(super::super::SolverKind::PubGrub)
            .resolve(&req)
            .expect("resolves")
    };
    let result = solve("dev-libs/p569prov");
    assert_eq!(
        result.stale_pin_refusals,
        vec![super::super::StalePinRefusal {
            consumer: "dev-libs/p569virt-1".to_string(),
            atom: "=dev-libs/p569prov-5.42*".to_string(),
            provider: "dev-libs/p569prov-5.44".to_string(),
            no_ebuild: false,
            tree_pin: false,
        }],
        "{:?}",
        pg34_plan(&result)
    );
    let none = solve("dev-libs/newpkg");
    assert!(
        none.stale_pin_refusals.is_empty(),
        "{:?}",
        none.stale_pin_refusals
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A scratch root with the root-`pull` shape: `p569prov-5.42` installed and
/// `p569virt-1` installed with `recorded` as its RDEPEND.
fn pg770_root(name: &str, recorded: &str) -> portage_util::TempDir {
    let dir = portage_util::TempDir::new(name);
    let _ = std::fs::remove_dir_all(&dir);
    let mk = |pf: &str, files: &[(&str, &str)]| {
        let d = dir.join("var/db/pkg/dev-libs").join(pf);
        std::fs::create_dir_all(&d).unwrap();
        s6_write_files(&d, files);
    };
    let base = [
        ("CATEGORY", "dev-libs\n"),
        ("EAPI", "8\n"),
        ("repository", "testrepo\n"),
    ];
    mk(
        "p569prov-5.42",
        &[base[0], base[1], base[2], ("SLOT", "0/5.42\n")],
    );
    mk(
        "p569virt-1",
        &[
            base[0],
            base[1],
            base[2],
            ("SLOT", "0\n"),
            ("RDEPEND", recorded),
        ],
    );
    dir
}

/// The pubgrub result for `dev-libs/p569pull` on `root`, seeded like the
/// command line seeds a world update (here the one world atom).
fn pg770_solve(root: &std::path::Path, update: bool) -> super::super::GraphResult {
    let mut req = fixture_request(&["dev-libs/p569pull"]);
    req.root = root.to_path_buf();
    req.solver = super::super::SolverKind::PubGrub;
    req.rebuild_if_new_slot = true;
    req.update = update;
    req.deep = super::super::Deep::Unlimited;
    req.config.complete_seed_atoms = vec!["dev-libs/p569pull".to_string()];
    super::super::active_resolver_for(super::super::SolverKind::PubGrub)
        .resolve(&req)
        .expect("resolves")
}

fn pg770_reinstalls(result: &super::super::GraphResult, package: &str) -> bool {
    result.entries.iter().any(|e| {
        e.package == package && matches!(e.outcome, super::super::PretendOutcome::Reinstall { .. })
    })
}

/// PMS `sec:slot-dep`, charter property 1: the plan merges `p569pull-2`,
/// which moves `p569prov` to 5.44; the installed `p569virt-1` the solve
/// walked below it recorded `:0/5.42=`, so the bridge schedules its rebuild.
#[test]
fn pg770_bridge_rebuilds_the_walked_installed_consumer() {
    let root = pg770_root("portage-bridge-pg770-a", "dev-libs/p569prov:0/5.42=\n");
    let result = pg770_solve(&root, true);
    assert!(
        pg770_reinstalls(&result, "p569virt"),
        "{:?}",
        pg34_plan(&result)
    );
    assert!(
        result
            .abi_rebuilds
            .iter()
            .any(|(p, c)| p.contains("p569prov-5.44") && c.contains("p569virt-1")),
        "{:?}",
        result.abi_rebuilds
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// Charter property 1 (a rebuilt package's dependencies hold): under
/// `--deep=1` the installed `p569virt-1` is a kept leaf, so only the scan
/// finds its rebuild. Its tree `||` leaves `~p569core-1.0` once `p569prov`
/// is 5.44, so the plan must merge `p569core` and keep the display pair.
#[test]
fn pg811_bridge_solves_the_dependencies_of_a_scanned_rebuild() {
    // The vdb carries the tree's own text, as the fixture root's installed copy does.
    let root = pg770_root(
        "portage-bridge-pg811-a",
        "|| ( =dev-libs/p569prov-5.42* =dev-libs/p569prov-5.40* =dev-libs/p569prov-5.38* \
             ~dev-libs/p569core-1.0 ) dev-libs/p569prov:0/5.42=\n",
    );
    let mut req = fixture_request(&["dev-libs/p569pull"]);
    req.root = root.to_path_buf();
    req.solver = super::super::SolverKind::PubGrub;
    req.rebuild_if_new_slot = true;
    req.update = true;
    req.deep = super::super::Deep::Bounded(1);
    req.config.complete_seed_atoms = vec!["dev-libs/p569pull".to_string()];
    let result = super::super::active_resolver_for(super::super::SolverKind::PubGrub)
        .resolve(&req)
        .expect("resolves");
    let plan = pg34_plan(&result);
    assert!(pg770_reinstalls(&result, "p569virt"), "{plan:?}");
    assert!(
        result.entries.iter().any(|e| e.package == "p569core"),
        "{plan:?}"
    );
    assert_eq!(result.abi_rebuilds.len(), 1, "{:?}", result.abi_rebuilds);
    let _ = std::fs::remove_dir_all(&root);
}

/// Control: a recorded binding that is not stale schedules nothing.
#[test]
fn pg770_bridge_leaves_a_consumer_without_a_stale_binding() {
    let root = pg770_root("portage-bridge-pg770-b", "dev-libs/p569prov\n");
    let result = pg770_solve(&root, true);
    assert!(
        !pg770_reinstalls(&result, "p569virt"),
        "{:?}",
        pg34_plan(&result)
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// Without `--update` the walked consumer is rebuilt too.
#[test]
fn pg770_bridge_rebuilds_the_walked_consumer_without_update() {
    let root = pg770_root("portage-bridge-pg770-c", "dev-libs/p569prov:0/5.42=\n");
    let result = pg770_solve(&root, false);
    assert!(
        pg770_reinstalls(&result, "p569virt"),
        "{:?}",
        pg34_plan(&result)
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// The pubgrub result for `dev-libs/p569prov` on a scratch root holding
/// `p569prov-5.42` and the installed `consumer`, which recorded `rdepend`.
fn pg773_solve(
    name: &str,
    consumer: &str,
    rdepend: &str,
) -> (portage_util::TempDir, super::super::GraphResult) {
    let dir = portage_util::TempDir::new(name);
    let _ = std::fs::remove_dir_all(&dir);
    let mk = |pf: &str, slot: &str, rdepend: &str| {
        let d = dir.join("var/db/pkg/dev-libs").join(pf);
        std::fs::create_dir_all(&d).unwrap();
        s6_write_files(
            &d,
            &[
                ("CATEGORY", "dev-libs\n"),
                ("EAPI", "8\n"),
                ("SLOT", slot),
                ("repository", "testrepo\n"),
                ("RDEPEND", rdepend),
            ],
        );
    };
    mk("p569prov-5.42", "0/5.42\n", "\n");
    mk(consumer, "0\n", rdepend);
    let mut req = fixture_request(&["dev-libs/p569prov"]);
    req.root = dir.to_path_buf();
    req.solver = super::super::SolverKind::PubGrub;
    req.rebuild_if_new_slot = true;
    req.update = true;
    let result = super::super::active_resolver_for(super::super::SolverKind::PubGrub)
        .resolve(&req)
        .expect("resolves");
    (dir, result)
}

/// Charter property 1 (a kept package's dependencies hold): the installed
/// `p573virt-1` recorded `:0/5.42=` and its tree ebuild needs
/// `=dev-libs/p569prov-5.42*`, so a rebuild cannot follow an upgrade of
/// `p569prov` to 5.44 and nothing else requires it. The bridge keeps the
/// provider at 5.42 and names the consumer.
#[test]
fn pg791_bridge_holds_the_provider_a_pinned_consumer_cannot_follow() {
    let (dir, result) = pg773_solve(
        "portage-bridge-pg791-a",
        "p573virt-1",
        "dev-libs/p569prov:0/5.42=\n",
    );
    assert!(
        !result.entries.iter().any(|e| e.package == "p569prov"
            && matches!(e.outcome, super::super::PretendOutcome::Upgrade { .. })),
        "{:?}",
        pg34_plan(&result)
    );
    assert!(
        !pg770_reinstalls(&result, "p573virt"),
        "{:?}",
        pg34_plan(&result)
    );
    let [held] = &result.held_back_no_route[..] else {
        panic!("{:?}", result.held_back_no_route);
    };
    assert_eq!(
        (held.package.as_str(), held.skipped_version.as_str()),
        ("p569prov", "5.44")
    );
    assert_eq!(
        held.holders,
        vec![(
            "dev-libs/p573virt".to_string(),
            "1".to_string(),
            "=dev-libs/p569prov-5.42*".to_string()
        )]
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// Charter property 1: the installed `p573virt-1` recorded its tree's own
/// text, `=dev-libs/p569prov-5.42* dev-libs/p569prov:0/5.42=`, so neither a
/// rebuild nor any visible version can follow `p569prov` to 5.44 and nothing
/// else requires it. The recorded pin refuses first, and the bridge still
/// keeps the provider at 5.42 and names the consumer, as for an unpinned record.
#[test]
fn pg823_bridge_holds_the_provider_a_recorded_and_tree_pinned_consumer_cannot_follow() {
    let (dir, result) = pg773_solve(
        "portage-bridge-pg823-a",
        "p573virt-1",
        "=dev-libs/p569prov-5.42* dev-libs/p569prov:0/5.42=\n",
    );
    assert!(
        !result.entries.iter().any(|e| e.package == "p569prov"
            && matches!(e.outcome, super::super::PretendOutcome::Upgrade { .. })),
        "{:?}",
        pg34_plan(&result)
    );
    let [held] = &result.held_back_no_route[..] else {
        panic!("{:?}", result.held_back_no_route);
    };
    assert_eq!(
        held.holders,
        vec![(
            "dev-libs/p573virt".to_string(),
            "1".to_string(),
            "=dev-libs/p569prov-5.42*".to_string()
        )]
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// Guard for the rule above, charter property 3 and the owner's ruling on
/// unreached holders with a route: the installed `p698upg-1` recorded the
/// same pin, but `p698upg-2` accepts `p569prov-5.44`, so the consumer is not
/// stuck. The provider still moves and no hold is named.
#[test]
fn pg823_bridge_does_not_hold_for_a_recorded_pin_a_newer_version_accepts() {
    let (dir, result) = pg773_solve(
        "portage-bridge-pg823-b",
        "p698upg-1",
        "=dev-libs/p569prov-5.42* dev-libs/p569prov:0/5.42=\n",
    );
    assert!(
        result.entries.iter().any(|e| e.package == "p569prov"
            && matches!(e.outcome, super::super::PretendOutcome::Upgrade { .. })),
        "{:?}",
        pg34_plan(&result)
    );
    assert!(
        result.held_back_no_route.is_empty(),
        "{:?}",
        result.held_back_no_route
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// Charter property 1: the tree of `p808virt-1` accepts the new provider
/// through the `||` arm naming `p808other`, which the plan does not merge
/// on its own. The bridge asks for that arm, so the plan merges it and
/// rebuilds the consumer instead of refusing.
#[test]
fn pg808_bridge_asks_for_the_arm_that_accepts_the_new_provider() {
    let (dir, result) = pg773_solve(
        "portage-bridge-pg808-a",
        "p808virt-1",
        "dev-libs/p569prov:0/5.42=\n",
    );
    let plan = pg34_plan(&result);
    assert!(
        result.entries.iter().any(|e| e.package == "p569prov"
            && matches!(e.outcome, super::super::PretendOutcome::Upgrade { .. })),
        "{plan:?}"
    );
    assert!(
        result.entries.iter().any(|e| e.package == "p808other"),
        "{plan:?}"
    );
    assert!(pg770_reinstalls(&result, "p808virt"), "{plan:?}");
    assert!(
        result.stale_pin_refusals.is_empty() && result.held_back_no_route.is_empty(),
        "{:?}",
        result.stale_pin_refusals
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// Charter property 5 (the plan says what causes a rebuild): the holder
/// `p808virt-1` is rebuilt because `p569prov` moves to 5.44, so the plan files
/// the `(provider, holder)` pair the default solver files, with no deep walk.
#[test]
fn pg780_bridge_files_the_display_pair_of_a_holder_rebuild() {
    let (dir, result) = pg773_solve(
        "portage-bridge-pg780-a",
        "p808virt-1",
        "dev-libs/p569prov:0/5.42=\n",
    );
    assert_eq!(
        result.abi_rebuilds,
        vec![(
            "dev-libs/p569prov-5.44".to_string(),
            "dev-libs/p808virt-1".to_string()
        )],
        "{:?}",
        pg34_plan(&result)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// Charter property 5 (a message that is true, no abort): the `||` arm of
/// `p809virt-1` that would accept the new provider names `p809missing`,
/// which has no version. The arm cannot be merged, so the consumer is as
/// pinned as `p573virt-1`: the provider stays and the consumer is named.
#[test]
fn pg809_bridge_treats_an_unmergeable_arm_as_a_pin() {
    let (dir, result) = pg773_solve(
        "portage-bridge-pg809-a",
        "p809virt-1",
        "dev-libs/p569prov:0/5.42=\n",
    );
    assert!(
        !result.entries.iter().any(|e| e.package == "p569prov"
            && matches!(e.outcome, super::super::PretendOutcome::Upgrade { .. })),
        "{:?}",
        pg34_plan(&result)
    );
    assert_eq!(result.held_back_no_route.len(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Control: the same root with a consumer whose tree ebuild carries no
/// versioned pin is still rebuilt and not named.
#[test]
fn pg773_bridge_still_rebuilds_when_the_tree_accepts() {
    let (dir, result) = pg773_solve(
        "portage-bridge-pg773-b",
        "p698rebuild-1",
        "dev-libs/p569prov:0/5.42=\n",
    );
    assert!(
        pg770_reinstalls(&result, "p698rebuild"),
        "{:?}",
        pg34_plan(&result)
    );
    assert!(
        result.stale_pin_refusals.is_empty(),
        "{:?}",
        result.stale_pin_refusals
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// `bridge_circular_display` only hardens build-time edges nothing
/// installed satisfies: a runtime edge back into the cycle is soft,
/// so no notice fires (Portage `circular_dependency.py`).
#[test]
fn s6_bridge_circular_display_ignores_a_satisfied_runtime_edge() {
    let req = fixture_request(&["dev-libs/newpkg"]);
    // `g2a` build-depends on `g2b`; `g2b` only runtime-depends on
    // `g2a`: the loop breaks at the soft edge.
    let entries = vec![
        s6_test_entry(
            "dev-libs",
            "pg34-g2a",
            "1",
            super::super::PretendOutcome::New {
                version: "1".to_string(),
            },
            vec![s6_test_edge(
                "dev-libs",
                "pg34-g2b",
                "dev-libs/pg34-g2b",
                true,
                0,
            )],
        ),
        s6_test_entry(
            "dev-libs",
            "pg34-g2b",
            "1",
            super::super::PretendOutcome::New {
                version: "1".to_string(),
            },
            vec![s6_test_edge(
                "dev-libs",
                "pg34-g2a",
                "dev-libs/pg34-g2a",
                false,
                1,
            )],
        ),
    ];
    let (circular_deps, large_cycle_count, _, _) = super::bridge_circular_display(&req, &entries);
    assert!(
        circular_deps.is_empty(),
        "a runtime back edge breaks the hard cycle: {circular_deps:?}"
    );
    assert!(!large_cycle_count);
}

// --- #34 S6 throwaway-repo scaffolding --------------------------------
//
// Slot ties and `||` shapes no fixture pins get a synthetic repo next
// to the fixture one (same `TempDir` pattern as the vdb above): a
// couple of ebuilds plus real md5-cache entries, so `load_versions`
// serves them through the shared readers.

/// One synthetic ebuild plus its md5-cache entry (`_md5_` over the
/// exact ebuild bytes, like `egencache` writes).
#[allow(clippy::too_many_arguments)]
fn s6_repo_pkg(
    repo: &std::path::Path,
    package: &str,
    version: &str,
    slot: &str,
    iuse: &str,
    rdepend: &str,
) {
    use std::io::Write as _;
    let dir = repo.join("dev-libs").join(package);
    std::fs::create_dir_all(&dir).expect("pkg dir creates");
    let mut ebuild =
        format!("EAPI=8\nDESCRIPTION=\"s6 fixture\"\nSLOT=\"{slot}\"\nKEYWORDS=\"amd64\"\n");
    if !iuse.is_empty() {
        ebuild.push_str(&format!("IUSE=\"{iuse}\"\n"));
    }
    if !rdepend.is_empty() {
        ebuild.push_str(&format!("RDEPEND=\"{rdepend}\"\n"));
    }
    let pf = format!("{package}-{version}");
    let mut file = std::fs::File::create(dir.join(format!("{pf}.ebuild"))).expect("ebuild creates");
    file.write_all(ebuild.as_bytes()).expect("ebuild writes");
    use md5::Digest as _;
    let digest = portage_util::hex_lower(&md5::Md5::digest(ebuild.as_bytes()));
    let mut cache = format!("DESCRIPTION=s6 fixture\nEAPI=8\nKEYWORDS=amd64\nSLOT={slot}\n");
    if !iuse.is_empty() {
        cache.push_str(&format!("IUSE={iuse}\n"));
    }
    if !rdepend.is_empty() {
        cache.push_str(&format!("RDEPEND={rdepend}\n"));
    }
    cache.push_str(&format!("_md5_={digest}\n"));
    let cache_dir = repo.join("metadata/md5-cache/dev-libs");
    std::fs::create_dir_all(&cache_dir).expect("cache dir creates");
    let mut file = std::fs::File::create(cache_dir.join(&pf)).expect("cache creates");
    file.write_all(cache.as_bytes()).expect("cache writes");
}

/// A throwaway repo with the S6 slot/`||` shapes, appended after the
/// fixture repos. Returns the directory (for cleanup) and the extra
/// `RepoConfig` cloned off the fixture main repo.
fn s6_temp_repo(repos: &[super::super::RepoConfig]) -> (TempDir, super::super::RepoConfig) {
    let dir = portage_util::TempDir::new("portage-bridge-s6repo");
    let _ = std::fs::remove_dir_all(&dir);
    let repo = dir.join("repo");
    // Two slots racing at the top: slot 1 holds 1.0 and 2.0, slot 2
    // holds 1.5 (per-slot maximum decides the target slot).
    s6_repo_pkg(&repo, "pg34-g2max", "1.0", "1", "", "");
    s6_repo_pkg(&repo, "pg34-g2max", "2.0", "1", "", "");
    s6_repo_pkg(&repo, "pg34-g2max", "1.5", "2", "", "");
    // A `vercmp` tie across slots: `1.0-r0` equals `1.0`.
    s6_repo_pkg(&repo, "pg34-g2tie", "1.0", "1", "", "");
    s6_repo_pkg(&repo, "pg34-g2tie", "1.0-r0", "2", "", "");
    // Two versions with USE pressure only on the second.
    s6_repo_pkg(&repo, "pg34-g2multi", "1", "0", "", "");
    s6_repo_pkg(&repo, "pg34-g2multi", "2", "0", "", "dev-libs/pg34-clib[f]");
    // An in-graph-vs-installed `||` alternative (S5 G5 shape).
    s6_repo_pkg(
        &repo,
        "pg34-g2or",
        "1",
        "0",
        "",
        "|| ( dev-libs/pg34-ulib dev-libs/pg34-clib )",
    );
    // A USE-gated `||` (inactive without `y`).
    s6_repo_pkg(
        &repo,
        "pg34-g2cond",
        "1",
        "0",
        "y",
        "y? ( || ( dev-libs/pg34-ga dev-libs/pg34-gb ) )",
    );
    // Walk-order shapes (synthetic, no pmtest fixture): `a`
    // first-lists `x`, but `x` pulls `b` which pulls `y` — Portage
    // resolves the group with only `{r, a}` in the graph and takes
    // `x`, while a plan-order-blind test takes the later `y`.
    s6_repo_pkg(&repo, "pg366o-r", "1", "0", "", "dev-libs/pg366o-a");
    s6_repo_pkg(
        &repo,
        "pg366o-a",
        "1",
        "0",
        "",
        "|| ( dev-libs/pg366o-x dev-libs/pg366o-y )",
    );
    s6_repo_pkg(&repo, "pg366o-x", "1", "0", "", "dev-libs/pg366o-b");
    s6_repo_pkg(&repo, "pg366o-b", "1", "0", "", "dev-libs/pg366o-y");
    s6_repo_pkg(&repo, "pg366o-y", "1", "0", "", "");
    // Shape (a): the root pulls `b` (hence `y`) alongside `a`,
    // so `y` is in the graph when `a`'s disjunction resolves.
    s6_repo_pkg(
        &repo,
        "pg366o-t",
        "1",
        "0",
        "",
        "dev-libs/pg366o-a dev-libs/pg366o-b",
    );
    // Shape (b): `b` listed first; the disjunction still
    // resolves after `b` is walked, so `y` wins here too.
    s6_repo_pkg(
        &repo,
        "pg366o-tb",
        "1",
        "0",
        "",
        "dev-libs/pg366o-b dev-libs/pg366o-a",
    );
    let mut extra = repos[0].clone();
    extra.name = "s6test".to_string();
    extra.location = repo;
    (dir, extra)
}

/// `target_slots` breaks a cross-slot `vercmp` tie by slot: with
/// `1.0-r0` equalling `1.0`, only the lower slot is the target, and an
/// installed equal slot never rejoins under `--update` (Portage
/// `_greedy_slots` keeps slots whose best is *lower* than the best).
#[test]
fn s6_target_slots_breaks_version_ties_by_slot() {
    let req = fixture_request(&["dev-libs/pg34-g2tie"]);
    let mut repos =
        super::super::find_repos(&req.config_root).expect("fixture repos.conf must resolve");
    let (_dir, extra) = s6_temp_repo(&repos);
    let dir = extra.location.parent().expect("repo parent").to_path_buf();
    repos.push(extra);
    let (seeds, shallow) = super::closure_seeds(&req).expect("seeds parse");
    let lazy = lazy_closure(&req, repos, &seeds, &shallow);
    let slots = super::target_slots(
        &lazy,
        "dev-libs/pg34-g2tie",
        &portage_atom_pubgrub::PortageVersionSet::any(),
        &["2".to_string()],
        true,
    );
    assert_eq!(
        slots,
        vec!["1".to_string()],
        "the tied installed slot never rejoins: {slots:?}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// The blocker lookahead drops the installed slot whose best package is
/// blocked by the overall best: `gsblk-2` blocks `:1`, so only `:2` is
/// selected under `--update` (Portage `_greedy_slots`, second pass).
#[test]
fn target_slots_drops_a_greedy_slot_the_best_blocks() {
    let req = fixture_request(&["dev-libs/pg359-gsblk"]);
    let repos =
        super::super::find_repos(&req.config_root).expect("fixture repos.conf must resolve");
    let (seeds, shallow) = super::closure_seeds(&req).expect("seeds parse");
    let lazy = lazy_closure(&req, repos, &seeds, &shallow);
    let slots = super::target_slots(
        &lazy,
        "dev-libs/pg359-gsblk",
        &portage_atom_pubgrub::PortageVersionSet::any(),
        &["1".to_string()],
        true,
    );
    assert_eq!(slots, vec!["2".to_string()], "{slots:?}");
}

/// `target_slots` takes each slot's own maximum: with slot 1 peaking
/// at 2.0 over slot 2's 1.5, the bare target selects slot 1 alone.
#[test]
fn s6_target_slots_picks_the_greatest_per_slot_version() {
    let req = fixture_request(&["dev-libs/pg34-g2max"]);
    let mut repos =
        super::super::find_repos(&req.config_root).expect("fixture repos.conf must resolve");
    let (_dir, extra) = s6_temp_repo(&repos);
    let dir = extra.location.parent().expect("repo parent").to_path_buf();
    repos.push(extra);
    let (seeds, shallow) = super::closure_seeds(&req).expect("seeds parse");
    let lazy = lazy_closure(&req, repos, &seeds, &shallow);
    let slots = super::target_slots(
        &lazy,
        "dev-libs/pg34-g2max",
        &portage_atom_pubgrub::PortageVersionSet::any(),
        &[],
        false,
    );
    assert_eq!(
        slots,
        vec!["1".to_string()],
        "slot 1 peaks at 2.0: {slots:?}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// `KeptInstalled::of` keeps each slot's own maximum: the installed
/// `g2max-1.0` is not the best accepted version of its slot (2.0
/// is), so it never joins the rebuild set.
#[test]
fn s6_kept_of_picks_the_greatest_same_slot_version() {
    let root = s6_temp_vdb();
    s6_mk_vdb(&root, "pg34-g2max-1.0", "1", "", "", "");
    let mut req = fixture_request(&["dev-libs/pg34-g2max"]);
    req.root = root.path().to_path_buf();
    req.selective = false;
    let mut repos =
        super::super::find_repos(&req.config_root).expect("fixture repos.conf must resolve");
    let (_dir, extra) = s6_temp_repo(&repos);
    let dir = extra.location.parent().expect("repo parent").to_path_buf();
    repos.push(extra);
    let (seeds, shallow) = super::closure_seeds(&req).expect("seeds parse");
    let lazy = lazy_closure(&req, repos, &seeds, &shallow);
    let installed = super::super::all_installed_packages(&req.root);
    let kept = super::KeptInstalled::of(&req, &lazy, &installed);
    assert!(
        !kept.rebuild.contains("dev-libs/pg34-g2max-1.0"),
        "a shadowed installed version never rebuilds: {:?}",
        kept.rebuild
    );
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&dir);
}

/// `compute_or_overrides` moves the branch Portage's walk already holds
/// first: the root pulls `b` (hence `y`) alongside `a`, so `y` is in
/// the graph when `a`'s disjunction resolves (shape (a)). The
/// engine's final fallback is the first-listed alternative, and
/// nothing here is installed.
#[test]
fn s6_compute_or_overrides_moves_the_desired_branch_first() {
    use portage_solver::DepEntry;
    let req = fixture_request(&["dev-libs/pg366o-t"]);
    let mut repos =
        super::super::find_repos(&req.config_root).expect("fixture repos.conf must resolve");
    let (_dir, extra) = s6_temp_repo(&repos);
    let dir = extra.location.parent().expect("repo parent").to_path_buf();
    repos.push(extra);
    let (seeds, shallow) = super::closure_seeds(&req).expect("seeds parse");
    let lazy = lazy_closure(&req, repos, &seeds, &shallow);
    let kept = s6_kept(&[], &[], false);
    // Round 1: the engine takes first-listed `x`; `y` rides in via `b`.
    let order = vec![
        ("dev-libs/pg366o-t".to_string(), "1".to_string()),
        ("dev-libs/pg366o-a".to_string(), "1".to_string()),
        ("dev-libs/pg366o-x".to_string(), "1".to_string()),
        ("dev-libs/pg366o-b".to_string(), "1".to_string()),
        ("dev-libs/pg366o-y".to_string(), "1".to_string()),
    ];
    let parents = [
        (
            "dev-libs/pg366o-a-1".to_string(),
            vec![("dev-libs".to_string(), "pg366o-t".to_string())],
        ),
        (
            "dev-libs/pg366o-b-1".to_string(),
            vec![("dev-libs".to_string(), "pg366o-t".to_string())],
        ),
        (
            "dev-libs/pg366o-x-1".to_string(),
            vec![("dev-libs".to_string(), "pg366o-a".to_string())],
        ),
        (
            "dev-libs/pg366o-y-1".to_string(),
            vec![("dev-libs".to_string(), "pg366o-b".to_string())],
        ),
    ]
    .into_iter()
    .collect();
    let root_cps = ["dev-libs/pg366o-t".to_string()].into_iter().collect();
    let overrides = super::compute_or_overrides(
        &req,
        &lazy,
        &kept,
        &[],
        &order,
        &parents,
        &root_cps,
        &super::OrChoiceOverrides::new(),
    );
    let group = overrides
        .groups
        .get(&super::OrGroupKey {
            cpv: "dev-libs/pg366o-a-1".to_string(),
            class: 1,
            index: 0,
        })
        .expect("the member || group is addressed");
    // `y` is in the graph before the group resolves; it moves ahead
    // of first-listed `x` while every branch survives.
    let branch = |text: &str| {
        DepEntry::parse(text)
            .expect("parses")
            .into_iter()
            .next()
            .expect("one branch")
    };
    assert_eq!(
        group.order,
        vec![
            super::or_branch_key(&branch("dev-libs/pg366o-y")),
            super::or_branch_key(&branch("dev-libs/pg366o-x")),
        ],
        "the in-graph branch moves first, nothing is dropped"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// `compute_or_overrides` keeps the written order when the other
/// parent joins the graph only later: `x` pulls `b` which pulls `y`,
/// so Portage resolves `a`'s group with only `{r, a}` present and
/// takes first-listed `x`. A plan-order-blind
/// "selected anywhere" test moves `y` first instead.
#[test]
fn s6_compute_or_overrides_ignores_an_alternative_pulled_later() {
    use portage_solver::DepEntry;
    let req = fixture_request(&["dev-libs/pg366o-r"]);
    let mut repos =
        super::super::find_repos(&req.config_root).expect("fixture repos.conf must resolve");
    let (_dir, extra) = s6_temp_repo(&repos);
    let dir = extra.location.parent().expect("repo parent").to_path_buf();
    repos.push(extra);
    let (seeds, shallow) = super::closure_seeds(&req).expect("seeds parse");
    let lazy = lazy_closure(&req, repos, &seeds, &shallow);
    let kept = s6_kept(&[], &[], false);
    // Round 1: the engine takes first-listed `x`; `y` arrives three
    // edges later through `x` itself.
    let order = vec![
        ("dev-libs/pg366o-r".to_string(), "1".to_string()),
        ("dev-libs/pg366o-a".to_string(), "1".to_string()),
        ("dev-libs/pg366o-x".to_string(), "1".to_string()),
        ("dev-libs/pg366o-b".to_string(), "1".to_string()),
        ("dev-libs/pg366o-y".to_string(), "1".to_string()),
    ];
    let parents = [
        (
            "dev-libs/pg366o-a-1".to_string(),
            vec![("dev-libs".to_string(), "pg366o-r".to_string())],
        ),
        (
            "dev-libs/pg366o-x-1".to_string(),
            vec![("dev-libs".to_string(), "pg366o-a".to_string())],
        ),
        (
            "dev-libs/pg366o-b-1".to_string(),
            vec![("dev-libs".to_string(), "pg366o-x".to_string())],
        ),
        (
            "dev-libs/pg366o-y-1".to_string(),
            vec![("dev-libs".to_string(), "pg366o-b".to_string())],
        ),
    ]
    .into_iter()
    .collect();
    let root_cps = ["dev-libs/pg366o-r".to_string()].into_iter().collect();
    let overrides = super::compute_or_overrides(
        &req,
        &lazy,
        &kept,
        &[],
        &order,
        &parents,
        &root_cps,
        &super::OrChoiceOverrides::new(),
    );
    let group = overrides
        .groups
        .get(&super::OrGroupKey {
            cpv: "dev-libs/pg366o-a-1".to_string(),
            class: 1,
            index: 0,
        })
        .expect("the member || group is addressed");
    // Neither branch is in the graph at resolution: `x` is only the
    // group's own pick, `y` arrives later — the written order stands.
    let branch = |text: &str| {
        DepEntry::parse(text)
            .expect("parses")
            .into_iter()
            .next()
            .expect("one branch")
    };
    assert_eq!(
        group.order,
        vec![
            super::or_branch_key(&branch("dev-libs/pg366o-x")),
            super::or_branch_key(&branch("dev-libs/pg366o-y")),
        ],
        "a later-pulled alternative never moves first"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// `compute_or_overrides` resolves shape (b) like shape (a): with `b`
/// listed first, `a`'s disjunction still waits for the plain stack to
/// drain, so `y` is in the graph at resolution.
#[test]
fn s6_compute_or_overrides_moves_the_desired_branch_first_reversed() {
    use portage_solver::DepEntry;
    let req = fixture_request(&["dev-libs/pg366o-tb"]);
    let mut repos =
        super::super::find_repos(&req.config_root).expect("fixture repos.conf must resolve");
    let (_dir, extra) = s6_temp_repo(&repos);
    let dir = extra.location.parent().expect("repo parent").to_path_buf();
    repos.push(extra);
    let (seeds, shallow) = super::closure_seeds(&req).expect("seeds parse");
    let lazy = lazy_closure(&req, repos, &seeds, &shallow);
    let kept = s6_kept(&[], &[], false);
    let order = vec![
        ("dev-libs/pg366o-tb".to_string(), "1".to_string()),
        ("dev-libs/pg366o-a".to_string(), "1".to_string()),
        ("dev-libs/pg366o-x".to_string(), "1".to_string()),
        ("dev-libs/pg366o-b".to_string(), "1".to_string()),
        ("dev-libs/pg366o-y".to_string(), "1".to_string()),
    ];
    let parents = [
        (
            "dev-libs/pg366o-a-1".to_string(),
            vec![("dev-libs".to_string(), "pg366o-tb".to_string())],
        ),
        (
            "dev-libs/pg366o-b-1".to_string(),
            vec![("dev-libs".to_string(), "pg366o-tb".to_string())],
        ),
        (
            "dev-libs/pg366o-x-1".to_string(),
            vec![("dev-libs".to_string(), "pg366o-a".to_string())],
        ),
        (
            "dev-libs/pg366o-y-1".to_string(),
            vec![("dev-libs".to_string(), "pg366o-b".to_string())],
        ),
    ]
    .into_iter()
    .collect();
    let root_cps = ["dev-libs/pg366o-tb".to_string()].into_iter().collect();
    let overrides = super::compute_or_overrides(
        &req,
        &lazy,
        &kept,
        &[],
        &order,
        &parents,
        &root_cps,
        &super::OrChoiceOverrides::new(),
    );
    let group = overrides
        .groups
        .get(&super::OrGroupKey {
            cpv: "dev-libs/pg366o-a-1".to_string(),
            class: 1,
            index: 0,
        })
        .expect("the member || group is addressed");
    let branch = |text: &str| {
        DepEntry::parse(text)
            .expect("parses")
            .into_iter()
            .next()
            .expect("one branch")
    };
    assert_eq!(
        group.order,
        vec![
            super::or_branch_key(&branch("dev-libs/pg366o-y")),
            super::or_branch_key(&branch("dev-libs/pg366o-x")),
        ],
        "dep order never decides the winner: the in-graph branch moves first"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// `compute_or_overrides` keeps a group with no independently-selected
/// branch verbatim: without a desired pick the engine and Portage
/// already agree, and dropping the installed branch would force the
/// untaken alternative instead (S5 G5 `xapp` guard).
#[test]
fn s6_compute_or_overrides_keeps_groups_without_a_desired_pick() {
    use portage_solver::DepEntry;
    let req = fixture_request(&["dev-libs/pg34-g2or"]);
    let mut repos =
        super::super::find_repos(&req.config_root).expect("fixture repos.conf must resolve");
    let (_dir, extra) = s6_temp_repo(&repos);
    let dir = extra.location.parent().expect("repo parent").to_path_buf();
    repos.push(extra);
    let (seeds, shallow) = super::closure_seeds(&req).expect("seeds parse");
    let lazy = lazy_closure(&req, repos, &seeds, &shallow);
    let installed = super::super::all_installed_packages(&req.root);
    let kept = s6_kept(&[], &[], false);
    // Neither branch is selected anywhere: no desired pick, while the
    // installed `clib-1` satisfies its branch (installed-blocking).
    let order = vec![("dev-libs/pg34-g2or".to_string(), "1".to_string())];
    let parents = std::collections::HashMap::new();
    let root_cps = std::collections::HashSet::new();
    let overrides = super::compute_or_overrides(
        &req,
        &lazy,
        &kept,
        &installed,
        &order,
        &parents,
        &root_cps,
        &super::OrChoiceOverrides::new(),
    );
    let group = overrides
        .groups
        .get(&super::OrGroupKey {
            cpv: "dev-libs/pg34-g2or-1".to_string(),
            class: 1,
            index: 0,
        })
        .expect("the member || group is addressed");
    let branch = |text: &str| {
        DepEntry::parse(text)
            .expect("parses")
            .into_iter()
            .next()
            .expect("one branch")
    };
    assert_eq!(
        group.order,
        vec![
            super::or_branch_key(&branch("dev-libs/pg34-ulib")),
            super::or_branch_key(&branch("dev-libs/pg34-clib")),
        ],
        "without a desired pick every branch survives in place"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// `compute_or_overrides` skips groups behind an unsatisfied USE
/// gate: an inactive group emits no facts, so later passes cannot
/// chase a branch Portage never evaluates.
#[test]
fn s6_compute_or_overrides_skips_inactive_groups() {
    let req = fixture_request(&["dev-libs/pg34-g2cond"]);
    let mut repos =
        super::super::find_repos(&req.config_root).expect("fixture repos.conf must resolve");
    let (_dir, extra) = s6_temp_repo(&repos);
    let dir = extra.location.parent().expect("repo parent").to_path_buf();
    repos.push(extra);
    let (seeds, shallow) = super::closure_seeds(&req).expect("seeds parse");
    let lazy = lazy_closure(&req, repos, &seeds, &shallow);
    let kept = s6_kept(&[], &[], false);
    let order = vec![("dev-libs/pg34-g2cond".to_string(), "1".to_string())];
    let parents = std::collections::HashMap::new();
    let root_cps = std::collections::HashSet::new();
    let overrides = super::compute_or_overrides(
        &req,
        &lazy,
        &kept,
        &[],
        &order,
        &parents,
        &root_cps,
        &super::OrChoiceOverrides::new(),
    );
    assert!(
        overrides.groups.is_empty(),
        "the gated group emits no facts: {:?}",
        overrides.groups
    );
    let _ = std::fs::remove_dir_all(&dir);
}
