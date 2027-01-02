//! The post-install merge driver and same-slot unmerge.

use crate::ebuild_merge::*;

pub(crate) fn merge_after_install(
    ebuild_path: &Path,
    root: &Path,
    portage_tmpdir: &Path,
    env: &ebuild_phases::Environment,
    options: &MergeOptions,
) -> Result<MergeOutcome, String> {
    // `treewalk()` starts with the `instprep` phase.
    // Portage: vartree.py, dblink.treewalk
    let instprep_status = ebuild_phases::run_instprep(ebuild_phases::RunInstprepArgs {
        ebuild_path,
        saved_env_bz2: None,
        seed: false,
        root,
        portage_tmpdir,
        build_env: &options.build_env,
        debug: options.debug,
        config_root: &options.config_root,
        shell: options.shell,
        log_file: ebuild_phases::PhaseLog::capture(options.log_file.as_deref()),
        // The source `build_env` already carries `PORTAGE_REPO_NAME`
        // (`entry_identity_env`); the saved-env-only push below is a no-op.
        repo_name: None,
    })?;
    if instprep_status != 0 {
        eprintln!("!!! instprep failed");
        return Ok(MergeOutcome {
            status: 1,
            postinst_failed: false,
            world_lines: Vec::new(),
        });
    }

    // Held until the replaced instance is gone, as Portage's `_MergeProcess`
    // does: no other merge or unmerge sees the state in between.
    let _vdb = portage_vdb::VdbLock::acquire(&portage_vdb::vdb_dir_path(root))
        .map_err(|e| e.to_string())?;

    let PreinstInfo {
        full_slot,
        repository,
        installed_instance_pf,
        replacing_versions,
        preinst_env,
    } = match prepare_merge_preinst(env, root, options)? {
        MergePreinst::Stop(outcome) => return Ok(outcome),
        MergePreinst::Ready(info) => info,
    };
    let main_slot = full_slot.split('/').next().unwrap_or("0");

    // The install mask runs before the collision check and before any
    // file is copied; masked paths never reach `${ROOT}` nor `CONTENTS`.
    apply_install_mask(&env.d(), &env.build_info(), options)?;

    // A path with a line ending cannot round-trip through `CONTENTS`: refuse
    // the package before anything is copied.
    // Portage: vartree.py, dblink.treewalk (`paths_with_newlines`)
    let line_ending_paths = image_paths_with_line_endings(&env.d())?;
    if !line_ending_paths.is_empty() {
        let cpv = format!("{}/{}", env.category, env.split.pf);
        let lines = refusal_lines(&cpv, &line_ending_paths);
        if options.direct {
            MergeListing::new(true).eerror(&lines);
            return Ok(MergeOutcome {
                status: 1,
                postinst_failed: false,
                world_lines: Vec::new(),
            });
        }
        return Err(lines.join("\n"));
    }

    // An empty package over an installed same-slot package with files aborts
    // when `PORTAGE_PACKAGE_EMPTY_ABORT="1"`, before the collision check.
    // Portage: vartree.py, dblink.treewalk
    if let Some(message) = package_empty_abort_message(PackageEmptyAbortArgs {
        root,
        category: &env.category,
        package: &env.split.pn,
        new_pf: &env.split.pf,
        main_slot,
        image: &env.d(),
        options,
    })? {
        return Err(message);
    }

    let MergeTreeCheck {
        mut listing,
        plib_registry,
        plib_collisions,
    } = check_merge_tree(env, root, options, main_slot, &repository)?;

    // `>>> Merging` runs after the collision phase and before `preinst`.
    // Portage: vartree.py, dblink.treewalk
    listing.merging(&format!("{}/{}", env.category, env.split.pf), root);

    // The `-MERGING-<pf>` temporary is created before `pkg_preinst`,
    // populated after it, and renamed into place only after every
    // replaced same-slot version is unmerged; `pkg_postinst` runs last.
    // `run_single_phase` since neither hook is in the `install` chain.
    create_vdb_tmp(root, &env.category, &env.split.pf)?;
    let merge = crate::events::MergeBracket::start(&format!("{}/{}", env.category, env.split.pf));
    let preinst_status = ebuild_phases::run_merge_hook_phase(ebuild_phases::RunSinglePhaseArgs {
        ebuild_path,
        phase: "preinst",
        root,
        portage_tmpdir,
        debug: options.debug,
        config_root: &options.config_root,
        shell: options.shell,
        build_env: &preinst_env,
        log_file: ebuild_phases::PhaseLog::capture(options.log_file.as_deref()),
    })?;
    if preinst_status != 0 {
        return Ok(MergeOutcome {
            status: preinst_status,
            postinst_failed: false,
            world_lines: Vec::new(),
        });
    }
    populate_vdb_tmp(PopulateVdbTmpArgs {
        root,
        category: &env.category,
        pf: &env.split.pf,
        build_info_dir: &env.build_info(),
        slot: &full_slot,
        repository: &repository,
    })?;

    // A signal waits for the copy and the published VDB entry.
    let section = ebuild_phases::merge_critical_section();
    let config_memory = fs_lock_group(root)?;
    let mut cfgfiledict = read_cfgfiledict(root);
    let mut contents = merge_tree(MergeTreeArgs {
        d: &env.d(),
        root,
        category: &env.category,
        installed_instance_pf: installed_instance_pf.as_deref(),
        protect_if_modified: options.protect_if_modified,
        config_protect: &options.config_protect,
        config_protect_mask: &options.config_protect_mask,
        noconfmem: options.noconfmem,
        cfgfiledict: &mut cfgfiledict,
        xattrs: &options.xattr_policy(),
        listing: &mut listing,
    })?;
    // Pre-replace-loop preserve-libs: the replaced instance's
    // still-needed libraries are selected now (the new entry still sits
    // in its temporary) and carried into the new `CONTENTS`; the record
    // lands after the replace loop.
    let new_image_paths: BTreeSet<String> = portage_vdb::paths(&contents)
        .map(|(_, path)| path.to_string())
        .collect();
    let mut preserve_paths = BTreeSet::new();
    if let Some((paths, old_contents_text)) =
        find_preserve_paths_for_merge(FindPreservePathsForMergeArgs {
            root,
            category: &env.category,
            package: &env.split.pn,
            new_pf: &env.split.pf,
            main_slot,
            new_image_paths: &new_image_paths,
            preserve_libs: preserve_libs_for_merge(PreserveLibsForMergeArgs {
                features_enabled: options.preserve_libs,
                root,
                category: &env.category,
                package: &env.split.pn,
                new_pf: &env.split.pf,
                main_slot,
            }),
        })?
    {
        let (injected, surviving) =
            inject_preserved_libs_into_contents(&old_contents_text, &paths, &new_image_paths);
        contents.push_str(&injected);
        preserve_paths = surviving;
    }
    write_cfgfiledict(root, &cfgfiledict)?;
    drop(config_memory);
    write_vdb_tmp_contents(root, &env.category, &env.split.pf, &contents)?;

    if !plib_collisions.is_empty() {
        let cpv = format!("{}/{}", env.category, env.split.pf);
        unregister_preserved_libs(root, &cpv, plib_registry, &plib_collisions)?;
    }

    // Replace loop: unmerge every same-slot version while the new entry
    // still sits in its temporary. The just-preserved set travels with
    // the loop into the post-unmerge prune.
    let replacement_preserved: BTreeMap<String, Vec<String>> = if preserve_paths.is_empty() {
        BTreeMap::new()
    } else {
        BTreeMap::from([(
            format!("{}/{}", env.category, env.split.pf),
            preserve_paths.iter().cloned().collect(),
        )])
    };
    let replaced = unmerge_replaced_same_slot(UnmergeReplacedSameSlotArgs {
        root,
        category: &env.category,
        package: &env.split.pn,
        new_pf: &env.split.pf,
        main_slot,
        scratch_dir: &env.portage_builddir().join("unmerge-src"),
        portage_tmpdir,
        options,
        replacement_preserved: &replacement_preserved,
    })?;

    // Post-replace-loop registration: the one `cp:slot` record is
    // replaced by the merging package's own entry. Publish, deletion of
    // replaced entries and registration commit together on a database
    // backend.
    publish_merged_entry(PublishMergedEntryArgs {
        root,
        category: &env.category,
        pn: &env.split.pn,
        pf: &env.split.pf,
        main_slot,
        preserve_paths: &preserve_paths,
        replaced: &replaced,
    })?;
    merge.finish();
    // The world record lands before the section drops, so a signal that
    // arrives as the section closes cannot win the exit ahead of it.
    let world_added = options.record_merged_world(&env.category, &env.split.pn, Some(main_slot));
    drop(section);

    // `postinst` runs, but its exit never gates what follows. `A` is
    // re-supplied (the filtered `${T}/environment` drops it); the target
    // is the live entry's own file, or a scratch copy on a database
    // backend stored back after the phase.
    // Portage: vartree.py, treewalk; doebuild.py, doebuild_environment
    let outcome = merge_after_install_finish(MergeAfterInstallFinishArgs {
        root,
        options,
        ebuild_path,
        portage_tmpdir,
        contents: &contents,
        replaced: &replaced,
        env,
        replacing_versions,
        listing: &mut listing,
        world_added,
    })?;
    Ok(outcome)
}

/// The preinst identity and environment resolved for a merge.
struct PreinstInfo {
    full_slot: String,
    repository: String,
    installed_instance_pf: Option<String>,
    replacing_versions: String,
    preinst_env: Vec<(String, String)>,
}

/// Whether the merge can continue or must stop with an outcome.
enum MergePreinst {
    Stop(MergeOutcome),
    Ready(PreinstInfo),
}

/// Resolves SLOT, CHOST/SLOT notices, the installed instance and preinst env.
fn prepare_merge_preinst(
    env: &ebuild_phases::Environment,
    root: &Path,
    options: &MergeOptions,
) -> Result<MergePreinst, String> {
    // The evaluated slot comes from `build-info/SLOT` (written by
    // `__dyn_install`, so a computed `SLOT` is already evaluated),
    // falling back to the resolved settings value and back into the
    // inforoot; still empty aborts. A known settings `CHOST` or `SLOT`
    // differing from the inforoot value gets a QA Notice; an empty
    // `build_env` (standalone merges) stays quiet.
    // Portage: vartree.py, treewalk
    let settings = |var: &str| {
        options
            .build_env
            .iter()
            .rev()
            .find(|(name, _)| name == var)
            .map_or("", |(_, value)| value.as_str())
    };
    let built = |var: &str| {
        std::fs::read_to_string(env.build_info().join(var))
            .ok()
            .and_then(|text| text.lines().next().map(|line| line.trim().to_string()))
            .unwrap_or_default()
    };
    let check_built = |var: &str, actual: &str| {
        let expected = settings(var);
        if expected.is_empty() || actual == expected {
            return;
        }
        crate::ebuild_phases::PhaseNotes {
            t_dir: &env.t(),
            phase: "preinst",
            log: match options.log_file.as_deref() {
                Some(path) => crate::ebuild_phases::PhaseLog::Capture(path),
                None => crate::ebuild_phases::PhaseLog::Inherit,
            },
        }
        .qa(&[format!(
            "QA Notice: Expected {var}='{expected}', got '{actual}'"
        )]);
    };
    check_built("CHOST", &built("CHOST"));
    let info_root_slot = built("SLOT");
    let full_slot = if info_root_slot.is_empty() {
        let settings_slot = settings("SLOT").to_string();
        if settings_slot.is_empty() {
            eprintln!("!!! SLOT is undefined");
            return Ok(MergePreinst::Stop(MergeOutcome {
                status: 1,
                postinst_failed: false,
                world_lines: Vec::new(),
            }));
        }
        let _ = std::fs::write(env.build_info().join("SLOT"), format!("{settings_slot}\n"));
        settings_slot
    } else {
        check_built("SLOT", &info_root_slot);
        info_root_slot
    };
    let repository = repository_name_for(&env.pkg_dir).unwrap_or_else(|| "__unknown__".to_string());

    // The installed instance is computed before the vdb write touches
    // this category/pf's `CONTENTS`.
    // The slot comparisons below use the main slot (`"0"` for `"0/6"`);
    // the vdb write records the full `slot/sub_slot`. Passing the full
    // slot here orphaned every sub-slotted package's files.
    let main_slot = full_slot.split('/').next().unwrap_or("0");
    let installed_instance_pf = installed_instance_pf(InstalledInstancePfArgs {
        root,
        category: &env.category,
        package: &env.split.pn,
        new_pf: &env.split.pf,
        slot: main_slot,
    });
    // `REPLACING_VERSIONS` is set for `pkg_preinst` (and `postinst`),
    // always threaded (empty on a fresh install), like `vartree.py`
    // `treewalk` sets it unconditionally: the replace-var phase gate
    // lives centrally in `apply_eapi_phase_env`.
    // Portage: vartree.py, treewalk; doebuild.py, doebuild_environment
    let replacing_versions =
        replacing_versions(&env.split.pn, installed_instance_pf.as_deref()).unwrap_or_default();
    let mut preinst_env = options.build_env.clone();
    preinst_env.push(("REPLACING_VERSIONS".to_string(), replacing_versions.clone()));
    // `A` is re-supplied (the filtered `${T}/environment` drops it),
    // like `postinst` below.
    // Portage: vartree.py, treewalk; doebuild.py, doebuild_environment
    if let Some(a) = source_distfiles(env, &preinst_env) {
        preinst_env.push(("A".to_string(), a));
    }
    Ok(MergePreinst::Ready(PreinstInfo {
        full_slot,
        repository,
        installed_instance_pf,
        replacing_versions,
        preinst_env,
    }))
}

/// What the pre-merge collision check hands back to the merge.
struct MergeTreeCheck {
    listing: MergeListing,
    plib_registry: PlibRegistry,
    plib_collisions: BTreeMap<String, BTreeSet<String>>,
}

/// Runs the collision checks and returns the listing and preserved-lib data.
fn check_merge_tree(
    env: &ebuild_phases::Environment,
    root: &Path,
    options: &MergeOptions,
    main_slot: &str,
    repository: &str,
) -> Result<MergeTreeCheck, String> {
    // The collision abort runs before `pkg_preinst`, and the
    // preserve-libs registry is consulted unconditionally.
    let plib_registry = read_plib_registry(root);
    let plib_inodes = plib_inode_map(root, &plib_registry.preserved_libs());
    // `mypkglist = others_in_slot + blockers`; standalone `ebuild
    // <file> merge` has no depgraph, so blockers resolve self-contained.
    let blocked =
        blocked_installed_packages(root, &options.config_root, env, main_slot, repository);
    let (
        collisions,
        symlink_collisions,
        plib_collisions,
        image_files,
        image_symlinks,
        internal_collisions,
    ) = find_collisions(FindCollisionsArgs {
        d: &env.d(),
        root,
        category: &env.category,
        package: &env.split.pn,
        new_pf: &env.split.pf,
        slot: main_slot,
        config_protect: &options.config_protect,
        config_protect_mask: &options.config_protect_mask,
        plib_inodes: &plib_inodes,
        blocked: &blocked,
        collision_ignore: &options.collision_ignore,
    })?;
    // Abort condition: a symlink-over-directory violation always aborts;
    // otherwise `collision_protect` aborts on any collision while
    // `protect_owned` aborts only when an owner was identified.
    // `find_owners` runs only when `protect_owned` might need it.
    // Portage: vartree.py, dblink.merge
    //
    // The listing opens here, before the abort: Portage's
    // `_collision_protect` prints the line first thing, even when the
    // merge then aborts. A disabled listing is a no-op (the emerge path).
    // Portage: vartree.py, dblink._collision_protect
    let mut listing = MergeListing::new(options.direct);
    listing.collision_line(image_files + image_symlinks);
    let cpv = format!("{}/{}", env.category, env.split.pf);
    if !internal_collisions.is_empty() {
        return Err(internal_collision_message(InternalCollisionMessageArgs {
            cpv: &cpv,
            root,
            internal: &internal_collisions,
        }));
    }
    let protect_owned_abort = options.protect_owned
        && !collisions.is_empty()
        && !find_owners(root, &collisions).is_empty();
    if !symlink_collisions.is_empty()
        || (options.collision_protect && !collisions.is_empty())
        || protect_owned_abort
    {
        return Err(collision_message(
            root,
            &cpv,
            &collisions,
            &symlink_collisions,
            true,
        ));
    }
    // Collisions that do not abort are still reported, naming every path
    // about to be overwritten, like Portage's "merged despite file
    // collisions" warning.
    // Portage: vartree.py, dblink.treewalk
    if !collisions.is_empty() {
        eprintln!(
            "{}",
            collision_message(root, &cpv, &collisions, &symlink_collisions, false)
        );
    }
    Ok(MergeTreeCheck {
        listing,
        plib_registry,
        plib_collisions,
    })
}

/// The values [`merge_after_install_finish`] reads from its caller.
pub(crate) struct MergeAfterInstallFinishArgs<'a> {
    pub(crate) root: &'a Path,
    pub(crate) options: &'a MergeOptions,
    pub(crate) ebuild_path: &'a Path,
    pub(crate) portage_tmpdir: &'a Path,
    pub(crate) contents: &'a str,
    pub(crate) replaced: &'a [String],
    pub(crate) env: &'a ebuild_phases::Environment,
    pub(crate) replacing_versions: String,
    pub(crate) listing: &'a mut MergeListing,
    /// The world atoms recorded inside the critical section.
    pub(crate) world_added: Vec<String>,
}

pub(crate) fn merge_after_install_finish(
    args: MergeAfterInstallFinishArgs<'_>,
) -> Result<MergeOutcome, String> {
    let MergeAfterInstallFinishArgs {
        root,
        options,
        ebuild_path,
        portage_tmpdir,
        contents,
        replaced,
        env,
        replacing_versions,
        listing,
        world_added,
    } = args;
    let update_env = update_env_target(
        root,
        &env.category,
        &env.split.pf,
        &env.portage_builddir().join("vdb-update-env"),
    )?;
    let mut postinst_env = options.build_env.clone();
    postinst_env.push(("REPLACING_VERSIONS".to_string(), replacing_versions));
    postinst_env.push((
        "PORTAGE_UPDATE_ENV".to_string(),
        update_env.path.display().to_string(),
    ));
    if let Some(a) = source_distfiles(env, &postinst_env) {
        postinst_env.push(("A".to_string(), a));
    }
    let postinst_status = ebuild_phases::run_merge_hook_phase(ebuild_phases::RunSinglePhaseArgs {
        ebuild_path,
        phase: "postinst",
        root,
        portage_tmpdir,
        debug: options.debug,
        config_root: &options.config_root,
        shell: options.shell,
        build_env: &postinst_env,
        log_file: ebuild_phases::PhaseLog::capture(options.log_file.as_deref()),
    })?;
    // `>>> <cpv> merged.`, right after a successful `postinst` and
    // before `env_update` — a failed `postinst` prints nothing.
    // Portage: vartree.py, dblink.treewalk
    if postinst_status == 0 {
        listing.merged(&format!("{}/{}", env.category, env.split.pf));
    }
    // A failed `postinst` still merges (the `_postinst_failure` rule):
    // elog it like `vartree._elog("eerror", "postinst", ...)` so the
    // saved elog, the `Messages` summary and the build log all carry
    // the `FAILED postinst` line Portage prints after the die block.
    // Portage: vartree.py, dblink.treewalk
    if postinst_status != 0 {
        record_postinst_failure(
            &env.t(),
            options.log_file.as_deref(),
            postinst_status,
            false,
        )?;
    }
    absorb_update_env(root, &env.category, &env.split.pf, &update_env)?;

    if !contents.is_empty() || !replaced.is_empty() {
        env_update::run_env_update(root)?;
        if !contents.is_empty() {
            // Prune preserved libs orphaned by this merge (no include feed:
            // the new entry is already renamed into place).
            // Portage: vartree.py, _prune_plib_registry
            prune_unused_preserved_libs(PruneUnusedPreservedLibsArgs {
                root,
                unmerge_no_replacement: false,
                being_unmerged: &|_| false,
                exclude_cpvs: &[],
                replacement_preserved: &BTreeMap::new(),
                replacement_needed: &[],
            })?;
        }
    }

    // `success_hooks` runs after the merge body (and even when postinst
    // failed: treewalk still returns EX_OK) and before `elog_process`.
    // Portage: vartree.py, dblink.merge (`success_hooks`)
    if let Err(e) = ebuild_phases::run_success_hooks(ebuild_phases::RunSuccessHooksArgs {
        env,
        root,
        debug: options.debug,
        config_root: &options.config_root,
        shell: options.shell,
        build_env: &options.build_env,
        log_file: ebuild_phases::PhaseLog::capture(options.log_file.as_deref()),
    }) {
        eprintln!("{e}");
    }

    // `elog_process` runs here, after the merge body and before the
    // clean removes `${T}`; it must not be deferred to a batch after
    // the whole `emerge` returns. Skipped after a postinst failure:
    // the end-of-run `Messages` flush prints it once, after the
    // `Failed to install` block and the die-log replay (a mid-merge
    // flush would print it twice, and before the failure block).
    // Portage: vartree.py, dblink.treewalk (`_elog_process`)
    if postinst_status == 0 {
        process_merge_elog(env, root, options);
    }

    // A failed `postinst` drops the atoms recorded inside the section, so
    // the world file reads as if the record never happened.
    let world_lines = if postinst_status == 0 {
        world_added
            .iter()
            .map(|atom| crate::pretend::recording_line(atom))
            .collect()
    } else {
        if let Err(e) = crate::pretend::remove_world_atoms(root, &world_added) {
            eprintln!("emerge: {e}");
        }
        Vec::new()
    };
    Ok(MergeOutcome {
        status: postinst_status,
        postinst_failed: postinst_status != 0,
        world_lines,
    })
}

/// The `FAILED postinst` elog of the merge finish: appends
/// `ERROR FAILED postinst: <status>` to `${T}/logging/postinst` (the saved
/// elog the end-of-run `Messages` summary reads) and to the build log, and
/// prints it on the terminal when the phase ran in the foreground (a
/// background run's output lives in the log only, until the lone-failure
/// dump replays it).
// Portage: vartree.py, dblink.treewalk (`_postinst_failure`); Scheduler.py,
/// `SchedulerInterface.output` (terminal in the foreground, log always)
pub(crate) fn record_postinst_failure(
    t_dir: &Path,
    log_file: Option<&Path>,
    postinst_status: i32,
    echo: bool,
) -> Result<(), String> {
    use std::io::Write;
    let line = format!("FAILED postinst: {postinst_status}");
    let logging = t_dir.join("logging");
    std::fs::create_dir_all(&logging).map_err(|e| format!("{}: {e}", logging.display()))?;
    // The line heads the phase file: Portage merges the python-side elog
    // (this line) before the shell-side one (the die block), so the
    // end-of-run `Messages` summary shows `FAILED postinst` first.
    // (The build log instead appends it after the die block, below.)
    // Portage: elog/__init__.py, elog_process (`_merge_logentries`)
    let path = logging.join("postinst");
    let prior = std::fs::read_to_string(&path).unwrap_or_default();
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(&path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    write!(f, "ERROR {line}\n{prior}").map_err(|e| format!("logging/postinst: {e}"))?;
    // The terminal rendering is `EOutput.eerror`'s: a red ` * ` prefix.
    // Forced on (like the shell's own die rendering) because Portage
    // renders phase output with `havecolor` set, pipe or not.
    // Portage: output.py, EOutput.eerror; _emerge/EbuildPhase.py, _elog
    let rendered = format!(
        "{}{line}",
        crate::color::Colorizer::new(crate::color::wanted_by_env()).c("ERR", " * ")
    );
    if let Some(path) = log_file {
        let mut log = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        writeln!(log, "{rendered}").map_err(|e| format!("{}: {e}", path.display()))?;
    }
    // `echo`: a foreground run whose log is written here (the hooks teed
    // theirs) still shows the line on the terminal.
    if log_file.is_none() || echo {
        println!("{rendered}");
    }
    Ok(())
}

/// Arguments of [`unmerge_replaced_same_slot`].
pub(crate) struct UnmergeReplacedSameSlotArgs<'a> {
    pub(crate) root: &'a Path,
    pub(crate) category: &'a str,
    pub(crate) package: &'a str,
    pub(crate) new_pf: &'a str,
    pub(crate) main_slot: &'a str,
    pub(crate) scratch_dir: &'a Path,
    pub(crate) portage_tmpdir: &'a Path,
    pub(crate) options: &'a MergeOptions,
    pub(crate) replacement_preserved: &'a BTreeMap<String, Vec<String>>,
}

/// The replace loop: while the new version's vdb entry still sits in
/// its `-MERGING-<pf>` temporary, every already-installed same-slot
/// version of the same cp is removed (`pkg_prerm` -> delete files ->
/// `pkg_postrm`, then drop the vdb entry) — including a same-`pf`
/// instance on a reinstall. Each hook runs from that
/// version's own vdb-stored `environment.bz2` + `<pf>.ebuild`, gated on
/// what the saved environment and hook files define; a version without
/// them skips that phase. Only files the new version does not itself own are deleted; the
/// new version's ownership is read from its temporary entry, also on a
/// same-`pf` reinstall where the live entry is the copy being replaced.
/// A phase failure is logged, never fatal.
///
/// A different-slot version is left untouched. `scratch_dir` holds the
/// ebuild extracted from the vdb for its phase run and is removed after the
/// loop. Returns every
/// replaced `PF` for the caller's `env_update` gate. Shared by
/// `merge_after_install` and `merge_binpkg`.
/// Portage: vartree.py, dblink.treewalk, dblink.unmerge
pub(crate) fn unmerge_replaced_same_slot(
    args: UnmergeReplacedSameSlotArgs<'_>,
) -> Result<Vec<String>, String> {
    let UnmergeReplacedSameSlotArgs {
        root,
        category,
        package,
        new_pf,
        main_slot,
        scratch_dir,
        portage_tmpdir,
        options,
        replacement_preserved,
    } = args;
    // Merge-then-unmerge: `<package>-<digit...>` vdb-dir names. A
    // `-MERGING-<pf>` temporary can never match, but would be skipped
    // explicitly anyway. The live entry carrying the new `pf` itself is
    // NOT skipped: on a same-version reinstall it is the replaced
    // instance, and Portage unmerges it too (`others_in_slot` holds a
    // dblink for the same cpv; only the merging `self` is skipped, by
    // identity). Skipping it dropped the old `pkg_prerm`/`pkg_postrm`.
    // Portage: vartree.py, dblink.treewalk
    let mut replaced: Vec<String> = Vec::new();
    if let Ok(names) = portage_vdb::for_root(root).category_entries(category) {
        for name in names {
            let is_this_cp = name.starts_with(&format!("{package}-"))
                && name[package.len() + 1..].starts_with(|c: char| c.is_ascii_digit());
            if !is_this_cp {
                continue;
            }
            let version = &name[package.len() + 1..];
            if is_replaced_instance(
                &name,
                read_installed_slot(root, category, package, version).as_deref(),
                new_pf,
                main_slot,
            ) {
                replaced.push(name);
            }
        }
    }
    if replaced.is_empty() {
        return Ok(replaced);
    }

    let keep = [new_pf.to_string()];
    // The replacing package's `NEEDED.ELF.2` lines travel with the loop
    // into the post-unmerge prune (the new entry still sits in its
    // temporary and enumeration skips it).
    let replacement_needed = replacement_needed_entries(root, category, new_pf);
    // On a database backend the replaced entries are deleted by the
    // publishing commit, not here; later iterations still treat already
    // unmerged instances as gone.
    let defer_delete = portage_vdb::for_root(root).replace_in_publish();
    // The version doing the replacing: every replaced same-slot hook
    // sees it as `REPLACED_BY_VERSION` (Portage: `dblink.treewalk`).
    let new_version = new_pf
        .strip_prefix(&format!("{package}-"))
        .unwrap_or(new_pf);
    // The replace loop's frame lines, once per replaced same-slot
    // instance: `>>> Safely unmerging …` before its unmerge (which runs
    // `pkg_prerm`, removes the files and runs `pkg_postrm`), then
    // `>>> Original …` after its vdb entry is deleted. A disabled
    // listing is a no-op (the emerge path).
    // Portage: vartree.py, dblink.treewalk
    let mut replace_listing = MergeListing::new(options.direct);
    for (i, old_pf) in replaced.iter().enumerate() {
        replace_listing.safely_unmerging();
        unmerge_one_installed(UnmergeOneInstalledArgs {
            root,
            category,
            package,
            pf: old_pf,
            also_keep: &keep,
            scratch_dir,
            portage_tmpdir,
            options,
            backup: None,
            is_replacement: true,
            replaced_by_version: Some(new_version),
            replacement_preserved,
            replacement_needed: &replacement_needed,
            deferred_delete: defer_delete.then(|| &replaced[..i]),
        })?;
        replace_listing.original_unmerged();
    }

    // A leftover here stops the `clean` phase from removing the build directory.
    match std::fs::remove_dir_all(scratch_dir) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => eprintln!("!!! {}: {e}", scratch_dir.display()),
    }

    Ok(replaced)
}

/// Arguments of [`unmerge_one_installed`].
pub(crate) struct UnmergeOneInstalledArgs<'a> {
    pub(crate) root: &'a Path,
    pub(crate) category: &'a str,
    pub(crate) package: &'a str,
    pub(crate) pf: &'a str,
    pub(crate) also_keep: &'a [String],
    pub(crate) scratch_dir: &'a Path,
    pub(crate) portage_tmpdir: &'a Path,
    pub(crate) options: &'a MergeOptions,
    pub(crate) backup: Option<&'a crate::ebuild_package::PackageOptions>,
    pub(crate) is_replacement: bool,
    /// The replacing version for a replace-loop unmerge (`Some`): its
    /// hooks see `REPLACED_BY_VERSION`. `None` for a standalone unmerge.
    /// Portage: vartree.py, `dblink.treewalk` (sets it) vs `dblink.unmerge`.
    pub(crate) replaced_by_version: Option<&'a str>,
    pub(crate) replacement_preserved: &'a BTreeMap<String, Vec<String>>,
    pub(crate) replacement_needed: &'a [(String, Vec<crate::needed_elf::NeededEntry>)],
    pub(crate) deferred_delete: Option<&'a [String]>,
}

/// Remove ONE already-installed version: `pkg_prerm`, delete its files,
/// `pkg_postrm`, then drop the vdb entry. Both hooks run from that
/// version's own vdb-stored `environment.bz2` + `<pf>.ebuild` only when
/// the saved environment or a hook file can run something for the phase;
/// a version without either skips that phase. A phase failure is logged,
/// never fatal.
///
/// `also_keep` folds into `others_in_slot` (`[new_pf]` for the replace
/// loop, empty for standalone `emerge -C`). `is_replacement` is
/// `unmerge_with_replacement`. `scratch_dir` holds the ebuild extracted
/// from the vdb for its phase run. Shared by `unmerge_replaced_same_slot`
/// and `pretend.rs`'s `emerge -C`.
///
/// `backup` is `Some` only for standalone removals with
/// `FEATURES=unmerge-backup`: a `quickpkg` of the still-installed package
/// into `$PKGDIR` before anything is touched; a quickpkg failure aborts
/// this unmerge. The replace loop passes `None`.
///
/// `replacement_preserved` is `preserve_paths` (owner -> just-preserved
/// paths); `replacement_needed` is `include_file` (the replacing
/// package's `NEEDED.ELF.2` lines). Both empty on the standalone path.
///
/// `deferred_delete` is `None` except in the replace loop on a database
/// backend: the entry is not deleted here (the publishing commit deletes
/// it), and the slice names already-unmerged instances that must not
/// count as `others_in_slot`.
/// Portage: vartree.py, dblink.unmerge, dblink.treewalk
pub(crate) fn unmerge_one_installed(args: UnmergeOneInstalledArgs<'_>) -> Result<(), String> {
    let cpv = format!("{}/{}", args.category, args.pf);
    crate::emerge_build::unmerge_started(&cpv, args.is_replacement);
    let result = unmerge_one_installed_impl(args);
    crate::emerge_build::unmerge_finished(&cpv, result.is_ok());
    result
}

fn unmerge_one_installed_impl(args: UnmergeOneInstalledArgs<'_>) -> Result<(), String> {
    let UnmergeOneInstalledArgs {
        root,
        category,
        package,
        pf,
        also_keep,
        scratch_dir,
        portage_tmpdir,
        options,
        backup,
        is_replacement,
        replaced_by_version,
        replacement_preserved,
        replacement_needed,
        deferred_delete,
    } = args;
    let _vdb = portage_vdb::VdbLock::acquire(&portage_vdb::vdb_dir_path(root))
        .map_err(|e| e.to_string())?;
    // Before the per-root lock below: the unmerge directory comes first.
    let _unmerge_dir =
        crate::portage_lock::BuildDirLock::acquire_unmerge(portage_tmpdir, category, pf)?;
    // A database backend defers its preserved-libs/config-memory writes to
    // the retire commit; hold the per-root lock across them so parallel
    // unmerges cannot overwrite each other's registry snapshot.
    let db_lock = (!is_replacement
        && deferred_delete.is_none()
        && portage_vdb::for_root(root).replace_in_publish())
    .then(|| root_unmerge_lock(root));
    let _db_guard = db_lock
        .as_ref()
        .map(|lock| lock.lock().unwrap_or_else(|p| p.into_inner()));

    let unmerge_options = crate::ebuild_unmerge::UnmergeOptions {
        debug: options.debug,
        shell: options.shell,
        config_protect: options.config_protect.clone(),
        config_protect_mask: options.config_protect_mask.clone(),
        unmerge_orphans: options.unmerge_orphans,
        preserve_libs: options.preserve_libs,
        uninstall_ignore: options.uninstall_ignore.clone(),
        config_root: options.config_root.clone(),
        already_unmerged: deferred_delete.map(<[String]>::to_vec).unwrap_or_default(),
        direct: options.direct,
    };

    if let Some(pkg_options) = backup {
        match crate::ebuild_package::quickpkg_from_vdb(crate::ebuild_package::QuickpkgFromVdbArgs {
            root,
            category,
            package,
            pf,
            scratch_ebuild_dir: scratch_dir,
            portage_tmpdir,
            options: pkg_options,
            config_protect: &options.config_protect,
            config_protect_mask: &options.config_protect_mask,
        }) {
            Ok(Some(path)) => {
                println!(">>> Building backup package for {category}/{pf}");
                println!(">>> Wrote {}", path.display());
            }
            Ok(None) => {}
            Err(e) => return Err(format!("!!! FAILED prerm: quickpkg: {e}")),
        }
    }

    let has_ebuild = entry_file_is_regular(root, category, pf, &format!("{pf}.ebuild"));
    let run_phases: BTreeSet<String> = if has_ebuild {
        unmerge_phases_to_run(root, category, pf, options)
    } else {
        BTreeSet::new()
    };
    let run_hook = |phase: &str| -> Result<i32, String> {
        if !run_phases.contains(phase) {
            return Ok(0);
        }
        run_vdb_saved_env_phase(RunVdbSavedEnvPhaseArgs {
            root,
            category,
            package,
            pf,
            phase,
            scratch_dir,
            portage_tmpdir,
            options,
            replaced_by_version,
        })
    };

    let merge = (deferred_delete.is_none() && !is_replacement)
        .then(|| crate::events::MergeBracket::start(&format!("{category}/{pf}")));
    let prerm_status = run_hook("prerm")?;
    if prerm_status != 0 {
        eprintln!("{category}/{pf}: FAILED prerm ({prerm_status}) -- unmerge continues");
    }
    // A standalone unmerge on a database backend batches its writes
    // with the row's deletion.
    let mut retire = (deferred_delete.is_none() && !is_replacement)
        .then(|| RetireWrites::for_root(root))
        .flatten();
    let mut unmerge_listing = MergeListing::new(unmerge_options.direct);
    let has_contents =
        read_entry_text(root, category, pf, "CONTENTS").is_some_and(|text| !text.trim().is_empty());
    let elog_lines = crate::ebuild_unmerge::unmerge_pkgfiles_into(
        crate::ebuild_unmerge::UnmergePkgfilesIntoArgs {
            root,
            category,
            pn: package,
            pf,
            also_keep,
            options: &unmerge_options,
            is_replacement,
            replacement_preserved,
            replacement_needed,
            retire: retire.as_mut(),
            listing: &mut unmerge_listing,
        },
    )?;
    crate::ebuild_unmerge::emit_unmerge_elog(root, category, pf, &elog_lines);
    if !run_phases.contains("prerm") && run_phases.contains("postrm") {
        // Under FEATURES=keeptemp, ${T} may hold an environment from an
        // earlier run, which postrm would use instead of extracting
        // environment.bz2.
        // Portage: dbapi/vartree.py, dblink.unmerge
        let t_env = ebuild_phases::unmerge_build_prefix(portage_tmpdir)
            .join(category)
            .join(pf)
            .join("temp")
            .join("environment");
        remove_temp_environment(&t_env)?;
    }
    let postrm_status = run_hook("postrm")?;
    if postrm_status != 0 {
        eprintln!("{category}/{pf}: FAILED postrm ({postrm_status}) -- unmerge continues");
    }
    // Hand this package's `prerm`/`postrm` elog to the modules before
    // `cleanrm` runs the clean step and removes `${T}/logging`.
    // Portage: dbapi/vartree.py, dblink.unmerge (`_elog_process` then `cleanrm`)
    crate::elog::process_batch(crate::elog::ProcessBatchArgs {
        logdir: &crate::elog::logdir(root),
        root_display: &root.display().to_string(),
        items: &[crate::elog::ElogTarget::new(
            format!("{category}/{pf}"),
            ebuild_phases::unmerge_build_prefix(portage_tmpdir)
                .join(category)
                .join(pf)
                .join("temp"),
            Some(installed_cpv_slot(root, category, pf)),
        )],
        phases: Some(&["prerm", "postrm"]),
        split_elog: feature_enabled(options, "split-elog"),
    });
    // `cleanrm` runs after a successful unmerge while the entry's ebuild
    // is still present; its `EBUILD_PHASE` sources the hook files without
    // loading the saved environment or the ebuild.
    // Portage: dbapi/vartree.py, dblink.unmerge (`cleanrm`)
    if has_ebuild && postrm_status == 0 {
        match run_vdb_saved_env_phase(RunVdbSavedEnvPhaseArgs {
            root,
            category,
            package,
            pf,
            phase: "cleanrm",
            scratch_dir,
            portage_tmpdir,
            options,
            replaced_by_version,
        }) {
            Ok(0) => {}
            Ok(code) => {
                eprintln!("{category}/{pf}: FAILED cleanrm ({code}) -- unmerge continues");
            }
            Err(e) => {
                eprintln!("{category}/{pf}: FAILED cleanrm: {e} -- unmerge continues");
            }
        }
    }
    if deferred_delete.is_none() {
        crate::ebuild_unmerge::retire_entry(root, category, pf, retire)?;
    }
    if let Some(merge) = merge {
        merge.finish();
    }
    if has_contents && !is_replacement {
        env_update::run_env_update(root)?;
    }
    Ok(())
}

/// Remove `${T}/environment`, ignoring a file that is already absent.
pub(crate) fn remove_temp_environment(dest_env: &Path) -> Result<(), String> {
    match std::fs::remove_file(dest_env) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("{}: {e}", dest_env.display())),
    }
}

/// Arguments of [`run_vdb_saved_env_phase`].
pub(crate) struct RunVdbSavedEnvPhaseArgs<'a> {
    pub(crate) root: &'a Path,
    pub(crate) category: &'a str,
    pub(crate) package: &'a str,
    pub(crate) pf: &'a str,
    pub(crate) phase: &'a str,
    pub(crate) scratch_dir: &'a Path,
    pub(crate) portage_tmpdir: &'a Path,
    pub(crate) options: &'a MergeOptions,
    /// The replacing version for a replace-loop unmerge (`Some`): the
    /// hook sees `REPLACED_BY_VERSION`. `None` for a standalone unmerge
    /// (and for `pkg_config`, which is not a replacement either).
    pub(crate) replaced_by_version: Option<&'a str>,
}

/// Run one phase for an already-installed `<category>/<pf>` from its own
/// vdb-stored `environment.bz2` + `<pf>.ebuild`, copied into `scratch_dir`
/// as `<cat>/<pn>/<pf>.ebuild` for the path parse. Unmerge hooks fall back
/// to sourcing the ebuild when the saved environment is missing; other
/// phases require it. Shared by `unmerge_one_installed`'s
/// `pkg_prerm`/`pkg_postrm` and `pretend.rs::run_config_action`'s
/// `pkg_config`.
/// Portage: dbapi/vartree.py, dblink.unmerge; _emerge/EbuildPhase.py, _async_start_exit
pub(crate) fn run_vdb_saved_env_phase(args: RunVdbSavedEnvPhaseArgs<'_>) -> Result<i32, String> {
    let RunVdbSavedEnvPhaseArgs {
        root,
        category,
        package,
        pf,
        phase,
        scratch_dir,
        portage_tmpdir,
        options,
        replaced_by_version,
    } = args;
    // The entry's own directory on `files`; on a database backend a
    // scratch copy under `scratch_dir` (nothing stored back).
    let vdb_dir = crate::ebuild_unmerge::entry_path_for_message(root, category, pf);
    let ebuild_name = format!("{pf}.ebuild");
    let saved_env_exists = entry_file_is_regular(root, category, pf, "environment.bz2");
    if !entry_file_is_regular(root, category, pf, &ebuild_name)
        || (!saved_env_exists && !matches!(phase, "prerm" | "postrm" | "cleanrm"))
    {
        return Err(format!(
            "{}: no saved build environment (installed before portuale kept one?)",
            vdb_dir.display()
        ));
    }
    let db = portage_vdb::for_root(root);
    let key = portage_vdb::EntryKey::new(category, pf);
    let vdb_dir = if db.entry_path(&key).is_some() {
        vdb_dir
    } else {
        let dir = scratch_dir.join("vdb-entry").join(category).join(pf);
        portage_vdb::materialize_files(
            db.as_ref(),
            &key,
            &["environment.bz2", ebuild_name.as_str()],
            &dir,
        )
        .map_err(|e| e.to_string())?;
        dir
    };
    let env = vdb_dir.join("environment.bz2");
    let ebuild = vdb_dir.join(&ebuild_name);
    let src_dir = scratch_dir.join(category).join(package);
    std::fs::create_dir_all(&src_dir).map_err(|e| format!("{}: {e}", src_dir.display()))?;
    let dst = src_dir.join(format!("{pf}.ebuild"));
    std::fs::copy(&ebuild, &dst).map_err(|e| format!("{}: {e}", ebuild.display()))?;
    let build_prefix = if ebuild_phases::phase_uses_unmerge_builddir(phase) {
        ebuild_phases::unmerge_build_prefix(portage_tmpdir)
    } else {
        portage_tmpdir.join("portage")
    };
    let dest_env = build_prefix
        .join(category)
        .join(pf)
        .join("temp")
        .join("environment");
    if !saved_env_exists && phase == "prerm" {
        // Without a saved environment the hook must source the vdb ebuild,
        // not a leftover ${T}/environment from an earlier run.
        // Portage: package/ebuild/prepare_build_dirs.py, prepare_build_dirs
        remove_temp_environment(&dest_env)?;
    }
    // PMS requires postrm to see what pkg_prerm set, so a postrm only
    // extracts the saved environment when prerm left no ${T}/environment.
    // `cleanrm` never reads the saved environment or the ebuild.
    // Portage: bin/ebuild.sh
    let seed = saved_env_exists && phase != "cleanrm" && !(phase == "postrm" && dest_env.exists());
    // A saved environment the decompressor rejects skips an unmerge hook
    // rather than failing the removal; Portage logs the failed phase and
    // still finishes the unmerge.
    if seed && matches!(phase, "prerm" | "postrm") {
        let bytes = std::fs::read(&env).unwrap_or_default();
        if bytes.is_empty() || decode_saved_environment(&bytes).is_none() {
            return Ok(2);
        }
    }
    let repo_name = installed_repo_name(root, category, pf);
    let log_file = match options.log_file.as_deref() {
        Some(path) => ebuild_phases::PhaseLog::Capture(path),
        None => ebuild_phases::PhaseLog::Foreground,
    };
    crate::ebuild_phases::run_phase_from_saved_env(crate::ebuild_phases::RunPhaseFromSavedEnvArgs {
        ebuild_path: &dst,
        saved_env_bz2: &env,
        seed,
        phase,
        root,
        portage_tmpdir,
        debug: options.debug,
        config_root: &options.config_root,
        shell: options.shell,
        log_file,
        update_env: None,
        refresh_features: None,
        replacing_versions: None,
        // No `MERGE_TYPE`/`EMERGE_FROM` on an unmerge hook either: both
        // stay unset and `ebuild.sh` re-creates them readonly-empty.
        merge_type: None,
        replaced_by_version,
        repo_name: repo_name.as_deref(),
        build_env: &[],
    })
}
