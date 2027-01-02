//! Merging a binary package.

use crate::ebuild_merge::*;
use crate::portage_lock::BuildDirLock;

/// Merge an already-downloaded binary package (`.tbz2` xpak or
/// `.gpkg.tar`) into `root`'s vdb: extract the image, copy it into
/// `${ROOT}` exactly as `merge_tree` does (CONFIG_PROTECT included),
/// write the vdb entry from the binpkg's metadata plus fresh `CONTENTS`,
/// and run `env_update()`/`ldconfig`.
///
/// All four install/remove `pkg_*` hooks run, each from a saved bash
/// environment and only when `DEFINED_PHASES` names it, so a binpkg that
/// defines none spawns no shell:
///   - `pkg_setup` -> `pkg_preinst` from the new binpkg's own
///     `environment.bz2` + `<pf>.ebuild`, before a single file is copied.
///   - per replaced same-slot version: `pkg_prerm`, remove files,
///     `pkg_postrm`, drop the vdb entry; a phase failure is logged, not
///     fatal.
///   - `pkg_postinst` from the new binpkg, after the vdb entry is live
///     and every replaced version is gone, before `env_update()`.
///
/// `collision-protect` / `protect-owned`, blocker exclusion (reading the
/// binpkg's already-USE-reduced `*DEPEND` files) and preserve-libs
/// handling all run, identical to `merge_after_install`.
///
/// Cuts, all deliberate: a binpkg (or replaced version) with no
/// `environment.bz2` / `<pf>.ebuild` gets no hooks; a different-slot
/// version is left untouched, skipping the preserve-libs /
/// reverse-dependency check.
/// What the binpkg hook closures read from `merge_binpkg`.
pub(crate) struct HookCtx<'a> {
    pub(crate) extracted_ebuild: &'a Option<PathBuf>,
    pub(crate) defined_phases: &'a str,
    pub(crate) saved_env: &'a Path,
    pub(crate) seeded: &'a std::cell::Cell<bool>,
    pub(crate) root: &'a Path,
    pub(crate) portage_tmpdir: &'a Path,
    pub(crate) options: &'a MergeOptions,
    pub(crate) replacing_versions: &'a String,
    /// The binary merge's repo for the hook env (`PORTAGE_REPO_NAME`),
    /// `None` when the binpkg carries no usable repo record.
    /// Portage: doebuild.py, `doebuild_environment`.
    pub(crate) repo_name: Option<&'a str>,
    /// The whitelisted config environment with the binpkg's own
    /// `USE_EXPAND` values, see [`binary_hook_env`].
    pub(crate) build_env: &'a [(String, String)],
}

impl HookCtx<'_> {
    fn phase_defined(&self, p: &str) -> bool {
        let HookCtx { defined_phases, .. } = self;
        defined_phases.split_whitespace().any(|d| d == p)
    }

    /// `always`: run even when the ebuild does not define the phase.
    pub(crate) fn run_hook_ex(
        &self,
        phase: &str,
        always: bool,
        update_env: Option<&Path>,
    ) -> Result<i32, String> {
        let &HookCtx {
            extracted_ebuild,
            saved_env,
            seeded,
            root,
            portage_tmpdir,
            options,
            replacing_versions,
            repo_name,
            build_env,
            ..
        } = self;
        match &extracted_ebuild {
            Some(ebuild) if always || self.phase_defined(phase) => {
                let seed = !seeded.replace(true);
                crate::ebuild_phases::run_phase_from_saved_env(
                    crate::ebuild_phases::RunPhaseFromSavedEnvArgs {
                        ebuild_path: ebuild,
                        saved_env_bz2: saved_env,
                        seed,
                        phase,
                        root,
                        portage_tmpdir,
                        debug: options.debug,
                        config_root: &options.config_root,
                        shell: options.shell,
                        log_file: binary_hook_log(options),
                        update_env,
                        refresh_features: update_env.map(|_| options.features.as_str()),
                        replacing_versions: Some(replacing_versions.as_str()),
                        merge_type: Some("binary"),
                        replaced_by_version: None,
                        repo_name,
                        build_env,
                    },
                )
            }
            _ => Ok(0),
        }
    }

    pub(crate) fn run_hook(&self, phase: &str) -> Result<i32, String> {
        self.run_hook_ex(phase, false, None)
    }
}

/// The calling environment a binary-merge hook sees: the merge's whitelisted
/// `build_env`, with every `USE_EXPAND` variable recomputed from the binpkg's
/// own `IUSE`/`USE` (empty when off), so `QEMU_SOFTMMU_TARGETS` is `""` for a
/// package built without `qemu_softmmu_targets_*` and not the profile value.
/// Portage: config.py, setcpv/environ (via `doebuild_environment`)
pub(crate) fn binary_hook_env(
    options: &MergeOptions,
    iuse: &str,
    built_use: &str,
) -> Vec<(String, String)> {
    let mut env = options.build_env.clone();
    let Some(config) = options.resolved_config.as_deref() else {
        return env;
    };
    let words = |s: &str| -> Vec<String> { s.split_whitespace().map(String::from).collect() };
    let overlay = portage_profile::phase_environ_pkg(
        config,
        Some(portage_profile::PhaseUse {
            iuse: &words(iuse),
            enabled: &words(built_use),
            // No `PKGUSE` on the binary path: the hook overlay only
            // carries `USE_EXPAND` keys, and Portage writes the file only
            // in a source build's `__dyn_install`.
            pkg_use: "",
        }),
    );
    for (key, value) in overlay {
        if !config.use_expand.contains(&key) || !ebuild_phases::environ_whitelisted(&key) {
            continue;
        }
        match env.iter_mut().find(|(k, _)| *k == key) {
            Some(slot) => slot.1 = value,
            None => env.push((key, value)),
        }
    }
    env
}

/// Portage: _emerge/Binpkg, vartree.py, dblink.treewalk
pub fn merge_binpkg(
    binpkg_path: &Path,
    root: &Path,
    portage_tmpdir: &Path,
    options: &MergeOptions,
) -> Result<MergeOutcome, String> {
    // Once `${T}/environment` exists, the calling environment is narrowed
    // to the whitelist, so harness-only vars never reach the regenerated
    // vdb env. Per-phase keys are added separately by
    // `run_phase_from_saved_env` and are unaffected.
    // Portage: config.py, filter_calling_env
    let filtered_options = {
        let build_env: Vec<(String, String)> = options
            .build_env
            .iter()
            .filter(|(k, _)| ebuild_phases::environ_whitelisted(k))
            .cloned()
            .collect();
        if build_env.len() == options.build_env.len() {
            None
        } else {
            let mut filtered = options.clone();
            filtered.build_env = build_env;
            Some(filtered)
        }
    };
    let options = filtered_options.as_ref().unwrap_or(options);

    // Peek the embedded metadata first (Portage knows the cpv before
    // extracting): the image lands straight in
    // `${PORTAGE_BUILDDIR}/image`, the `${D}` the hooks expect.
    let extracted = extract_binpkg_image(options, root, binpkg_path, portage_tmpdir)?;
    let hook_setup = prepare_hook_setup(options, root, &extracted)?;
    let ExtractedBinpkg {
        category,
        package,
        pf,
        full_slot,
        main_slot,
        repo_name,
        repository,
        builddir,
        image,
        build_info,
        ..
    } = extracted;
    let hooks = HookCtx {
        extracted_ebuild: &hook_setup.extracted_ebuild,
        defined_phases: &hook_setup.defined_phases,
        saved_env: &hook_setup.saved_env,
        seeded: &hook_setup.seeded,
        root,
        portage_tmpdir,
        options,
        replacing_versions: &hook_setup.replacing_versions,
        // The saved env alone never carries the repo (real re-derives it
        // from the binary record); without a usable record the hooks keep
        // today's behavior. Portage: doebuild.py, doebuild_environment
        repo_name: repo_name.as_deref(),
        build_env: &hook_setup.hook_env,
    };

    if let Some(outcome) = run_binpkg_pre_merge_hooks(PreMergeHookArgs {
        hooks: &hooks,
        image: &image,
        build_info: &build_info,
        setup: &hook_setup,
        options,
        root,
        portage_tmpdir,
    })? {
        return Ok(outcome);
    }

    // Same refusal as `merge_after_install`: the scan repeats for binary
    // packages.
    // Portage: vartree.py, dblink.treewalk (`paths_with_newlines`)
    let line_ending_paths = image_paths_with_line_endings(&image)?;
    if !line_ending_paths.is_empty() {
        let lines = refusal_lines(&format!("{category}/{pf}"), &line_ending_paths);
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
        category: &category,
        package: &package,
        new_pf: &pf,
        main_slot: &main_slot,
        image: &image,
        options,
    })? {
        return Err(message);
    }

    // Held from the collision check until the replaced instance is gone.
    let _vdb = portage_vdb::VdbLock::acquire(&portage_vdb::vdb_dir_path(root))
        .map_err(|e| e.to_string())?;
    // The collision check runs before `pkg_preinst` and the file copy,
    // shared with `merge_after_install`. A binpkg carries no ebuild/repo,
    // so the blocker term reads the already-USE-reduced `*DEPEND`
    // build-info files directly; the registry is consulted
    // unconditionally.
    let MergeBinpkgFindCollisionsOut {
        plib_registry,
        collisions,
        symlink_collisions,
        plib_collisions,
        image_files,
        image_symlinks,
        internal_collisions,
    } = merge_binpkg_find_collisions(MergeBinpkgFindCollisionsArgs {
        root,
        build_info: &build_info,
        image: &image,
        category: &category,
        package: &package,
        new_pf: &pf,
        main_slot: &main_slot,
        options,
    })?;
    // Same abort condition as `merge_after_install`. The listing opens
    // before the abort, like `merge_after_install`.
    // Portage: vartree.py, dblink._collision_protect, dblink.treewalk
    let mut listing = MergeListing::new(options.direct);
    listing.collision_line(image_files + image_symlinks);
    let cpv = format!("{category}/{pf}");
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

    // `>>> Merging` runs after the collision phase and before `preinst`.
    // Portage: vartree.py, dblink.treewalk
    listing.merging(&format!("{category}/{pf}"), root);

    // The `-MERGING-<pf>` temporary is created before `pkg_preinst` and
    // renamed into place after every replaced version is unmerged,
    // identical to `merge_after_install`.
    create_vdb_tmp(root, &category, &pf)?;
    let merge = crate::events::MergeBracket::start(&format!("{category}/{pf}"));
    let preinst_status = hooks.run_hook("preinst")?;
    if preinst_status != 0 {
        return Ok(MergeOutcome {
            status: preinst_status,
            postinst_failed: false,
            world_lines: Vec::new(),
        });
    }
    populate_vdb_tmp(PopulateVdbTmpArgs {
        root,
        category: &category,
        pf: &pf,
        build_info_dir: &build_info,
        slot: &full_slot,
        repository: &repository,
    })?;

    let installed_instance = installed_instance_pf(InstalledInstancePfArgs {
        root,
        category: &category,
        package: &package,
        new_pf: &pf,
        slot: &main_slot,
    });
    // A signal waits for the copy and the published VDB entry.
    let section = crate::ebuild_phases::merge_critical_section();
    let config_memory = fs_lock_group(root)?;
    let mut cfgfiledict = read_cfgfiledict(root);
    let mut contents = merge_tree(MergeTreeArgs {
        d: &image,
        root,
        category: &category,
        installed_instance_pf: installed_instance.as_deref(),
        protect_if_modified: options.protect_if_modified,
        config_protect: &options.config_protect,
        config_protect_mask: &options.config_protect_mask,
        noconfmem: options.noconfmem,
        cfgfiledict: &mut cfgfiledict,
        xattrs: &options.xattr_policy(),
        listing: &mut listing,
    })?;
    // Pre-replace-loop preserve-libs, identical to `merge_after_install`.
    let new_image_paths: BTreeSet<String> = portage_vdb::paths(&contents)
        .map(|(_, path)| path.to_string())
        .collect();
    merge_binpkg_finish(MergeBinpkgFinishArgs {
        root,
        category: &category,
        package: &package,
        pf: &pf,
        main_slot: &main_slot,
        new_image_paths: &new_image_paths,
        contents: &mut contents,
        cfgfiledict: &cfgfiledict,
        config_memory,
        plib_collisions: &plib_collisions,
        plib_registry,
        builddir: &builddir,
        portage_tmpdir,
        options,
        hooks: &hooks,
        listing: &mut listing,
        section,
        merge,
    })
}

/// The identity, paths and metadata of an extracted binpkg.
struct ExtractedBinpkg {
    category: String,
    package: String,
    pf: String,
    full_slot: String,
    main_slot: String,
    repo_name: Option<String>,
    repository: String,
    builddir: PathBuf,
    image: PathBuf,
    build_info: PathBuf,
    defined_phases_meta: String,
    iuse: String,
    built_use: String,
    _builddir_lock: BuildDirLock,
}

/// The metadata inside a `.gpkg.tar`, or else in an xpak.
fn read_binpkg_metadata(binpkg_path: &Path) -> Result<HashMap<String, String>, String> {
    let meta = if binpkg_path.to_string_lossy().ends_with(".gpkg.tar") {
        crate::binpkg::read_gpkg_metadata(binpkg_path)
    } else {
        crate::binpkg::read_xpak_metadata(binpkg_path)
    };
    meta.map_err(String::from)
}

/// Refuses a file that holds another package than `cpv`: the index that led
/// to it is not signed.
///
/// # Errors
///
/// The metadata cannot be read, or names another package.
pub(crate) fn check_binpkg_holds(binpkg_path: &Path, cpv: &str) -> Result<(), String> {
    let name = binpkg_name(&read_binpkg_metadata(binpkg_path)?, binpkg_path)?;
    let held = format!("{}/{}", name.category, name.pf);
    if held == cpv {
        return Ok(());
    }
    Err(format!(
        "{}: holds {held}, not {cpv}",
        binpkg_path.display()
    ))
}

/// What a binary package calls itself.
pub(crate) struct BinpkgName {
    pub(crate) category: String,
    pub(crate) package: String,
    pub(crate) pf: String,
}

/// Reads `CATEGORY` and `PF`. They name the directories the merge clears and
/// fills, before any signature is checked, so only a plain name is accepted.
///
/// # Errors
///
/// A value is missing, or the two are not `category/name-version`.
pub(crate) fn binpkg_name(
    meta: &HashMap<String, String>,
    binpkg_path: &Path,
) -> Result<BinpkgName, String> {
    let get = |key: &str| {
        meta.get(key)
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
            .ok_or_else(|| format!("{}: binpkg has no {key}", binpkg_path.display()))
    };
    let (category, pf) = (get("CATEGORY")?, get("PF")?);
    let cpv = format!("{category}/{pf}");
    match portage_dep::parse_candidate(&cpv) {
        Some(name) if name.slot.is_none() && name.repo.is_none() => Ok(BinpkgName {
            package: name.package,
            category,
            pf,
        }),
        _ => Err(format!(
            "{}: invalid package name {cpv:?}",
            binpkg_path.display()
        )),
    }
}

/// Peeks the binpkg metadata, extracts its image and writes `BINPKGMD5`.
fn extract_binpkg_image(
    options: &MergeOptions,
    root: &Path,
    binpkg_path: &Path,
    portage_tmpdir: &Path,
) -> Result<ExtractedBinpkg, String> {
    // Peek the embedded metadata first (Portage knows the cpv before
    // extracting): the image lands straight in
    // `${PORTAGE_BUILDDIR}/image`, the `${D}` the hooks expect.
    let meta = read_binpkg_metadata(binpkg_path)?;
    let meta_get = |key: &str| -> Option<String> {
        meta.get(key)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };
    let BinpkgName {
        category,
        package,
        pf,
    } = binpkg_name(&meta, binpkg_path)?;
    // The vdb `SLOT` keeps the full `slot/sub_slot`; the merge below
    // only wants the main slot.
    let full_slot = meta_get("SLOT").unwrap_or_else(|| "0".to_string());
    let main_slot = full_slot.split('/').next().unwrap_or("0").to_string();
    let repo_name = meta_get("repository").or_else(|| meta_get("REPO"));
    let repository = repo_name
        .clone()
        .unwrap_or_else(|| "__unknown__".to_string());

    // `${PORTAGE_BUILDDIR}` = `${PORTAGE_TMPDIR}/portage/<cat>/<pf>`,
    // derived here the same way `compute_environment` derives it from
    // the extracted ebuild.
    let builddir = portage_tmpdir.join("portage").join(&category).join(&pf);
    // The caller keeps it until the merge and the clean-up are over.
    let builddir_lock = BuildDirLock::acquire(&builddir)?;
    if builddir.exists() {
        std::fs::remove_dir_all(&builddir).map_err(|e| format!("{}: {e}", builddir.display()))?;
    }
    let task_log_file = binary_build_log_path(options, portage_tmpdir, &category, &package, &pf);
    crate::portageq::task_paths(
        &format!("{category}/{pf}"),
        &root.display().to_string(),
        Some(&builddir.display().to_string()),
        Some(&task_log_file.display().to_string()),
    );
    crate::ebuild_phases::create_builddir(&builddir)
        .map_err(|e| format!("{}: {e}", builddir.display()))?;
    let image = builddir.join("image");
    let build_info = builddir.join("build-info");
    crate::binpkg::extract_binpkg(
        binpkg_path,
        &image,
        &build_info,
        &options.gpg_verify,
        &options.xattr_policy(),
    )?;

    // `Binpkg` logs `>>> Extracting info`, the setup phase's `Package:`
    // header and `>>> Extracting <cpv>` to the build log whether or not
    // they reach the terminal (the failure replay shows them under `-q`).
    // Portage: _emerge/Binpkg.py, _unpack_metadata / _setup_exit
    let built_use = meta_get("USE").unwrap_or_default();
    write_extract_log(
        &task_log_file,
        &ExtractLogFacts {
            cpv: &format!("{category}/{pf}"),
            slot: &full_slot,
            repository: repo_name.as_deref(),
            built_use: &built_use,
            features: &crate::emerge_build::resolved_features(options),
        },
    )?;

    // "Store the md5sum in the vdb": the whole-file digest, so a later
    // `emerge -k` / index rebuild can tell a current instance from a
    // rebuilt one. Written into build-info so `populate_vdb_tmp` copies
    // it like every other file.
    // Portage: _emerge/Binpkg._start_task
    let binpkg_md5 = md5_hex(binpkg_path)?;
    std::fs::write(build_info.join("BINPKGMD5"), format!("{binpkg_md5}\n"))
        .map_err(|e| format!("{}: {e}", build_info.join("BINPKGMD5").display()))?;

    let defined_phases_meta = meta_get("DEFINED_PHASES").unwrap_or_default();
    let iuse = meta_get("IUSE").unwrap_or_default();
    Ok(ExtractedBinpkg {
        _builddir_lock: builddir_lock,
        category,
        package,
        pf,
        full_slot,
        main_slot,
        repo_name,
        repository,
        builddir,
        image,
        build_info,
        defined_phases_meta,
        iuse,
        built_use,
    })
}

/// The hook inputs resolved from the extracted binpkg.
struct HookSetup {
    defined_phases: String,
    saved_env: PathBuf,
    extracted_ebuild: Option<PathBuf>,
    seeded: std::cell::Cell<bool>,
    replacing_versions: String,
    hook_env: Vec<(String, String)>,
}

/// Resolves the hook phases, ebuild copy, saved env and hook env.
fn prepare_hook_setup(
    options: &MergeOptions,
    root: &Path,
    binpkg: &ExtractedBinpkg,
) -> Result<HookSetup, String> {
    let category = binpkg.category.as_str();
    let package = binpkg.package.as_str();
    let pf = binpkg.pf.as_str();
    let full_slot = binpkg.full_slot.as_str();
    let main_slot = binpkg.main_slot.as_str();
    // Hooks run from the extracted `<pf>.ebuild` + `environment.bz2`,
    // for the phases the package or a user's hook file defines, so the
    // others spawn no shell. Older binpkgs lack the files and get no hooks.
    let defined_phases = ebuild_phases::defined_or_hooked(
        &binpkg.defined_phases_meta,
        ebuild_phases::PackageHookFilesArgs {
            config: options.resolved_config.as_deref(),
            config_root: Path::new(&ebuild_phases::config_root_with_slash(&options.config_root)),
            category,
            pf,
            full_slot,
        },
    );
    let saved_env = binpkg.build_info.join("environment.bz2");
    let extracted_ebuild = {
        let src = binpkg.build_info.join(format!("{pf}.ebuild"));
        if src.is_file() && saved_env.is_file() {
            let pkgdir = binpkg
                .builddir
                .join("ebuild-src")
                .join(category)
                .join(package);
            std::fs::create_dir_all(&pkgdir).map_err(|e| format!("{}: {e}", pkgdir.display()))?;
            let dst = pkgdir.join(format!("{pf}.ebuild"));
            std::fs::copy(&src, &dst).map_err(|e| format!("{}: {e}", src.display()))?;
            Some(dst)
        } else {
            None
        }
    };
    // `always`: run even when the ebuild does not define the phase.
    //
    // The `${T}/environment` is extracted once per package; every hook
    // then evolves that one file. Seed on the first hook that runs,
    // `false` afterwards -- re-seeding would wipe the earlier hooks'
    // variable mutations.
    let seeded = std::cell::Cell::new(false);
    // `REPLACING_VERSIONS` is computed before the hooks so the closure
    // can thread it into `pkg_preinst`/`pkg_postinst`; `merge_tree`
    // reuses the same value. Always threaded (empty on a fresh install),
    // like `_emerge/Binpkg` sets it unconditionally: the replace-var
    // phase gate lives centrally in `apply_eapi_phase_env`.
    let installed_instance = installed_instance_pf(InstalledInstancePfArgs {
        root,
        category,
        package,
        new_pf: pf,
        slot: main_slot,
    });
    let replacing_versions =
        replacing_versions(package, installed_instance.as_deref()).unwrap_or_default();
    let hook_env = binary_hook_env(options, &binpkg.iuse, &binpkg.built_use);
    Ok(HookSetup {
        defined_phases,
        saved_env,
        extracted_ebuild,
        seeded,
        replacing_versions,
        hook_env,
    })
}

/// Arguments of [`run_binpkg_pre_merge_hooks`].
struct PreMergeHookArgs<'a, 'b> {
    hooks: &'a HookCtx<'b>,
    image: &'a Path,
    build_info: &'a Path,
    setup: &'a HookSetup,
    options: &'a MergeOptions,
    root: &'a Path,
    portage_tmpdir: &'a Path,
}

/// Runs the pretend, setup and instprep hooks and applies the install mask.
fn run_binpkg_pre_merge_hooks(
    args: PreMergeHookArgs<'_, '_>,
) -> Result<Option<MergeOutcome>, String> {
    let PreMergeHookArgs {
        hooks,
        image,
        build_info,
        setup,
        options,
        root,
        portage_tmpdir,
    } = args;
    // `pkg_pretend` runs for every package in the merge list, binary
    // included; folded into the per-package flow here when no up-front
    // pass ran, skipped when the scheduler (or the mixed-plan / `-j1` /
    // `--buildpkgonly` pass) already replayed it.
    // Portage: Scheduler._run_pkg_pretend
    if !options.skip_pretend {
        let pretend_status = hooks.run_hook("pretend")?;
        if pretend_status != 0 {
            return Ok(Some(MergeOutcome {
                status: pretend_status,
                postinst_failed: false,
                world_lines: Vec::new(),
            }));
        }
    }

    // `pkg_setup` runs right after extraction, before the merge.
    let setup_status = hooks.run_hook("setup")?;
    if setup_status != 0 {
        return Ok(Some(MergeOutcome {
            status: setup_status,
            postinst_failed: false,
            world_lines: Vec::new(),
        }));
    }

    // The `instprep` phase runs first on the extracted image, from the
    // binpkg's saved env. A binpkg without one gets no phase. Seed only
    // when no earlier hook seeded, to reuse the evolved env.
    // (see `ebuild_phases::run_instprep`).
    if let Some(ebuild) = &setup.extracted_ebuild {
        // Seed here only when no earlier hook seeded.
        let seed_instprep = !setup.seeded.replace(true);
        let instprep_status = ebuild_phases::run_instprep(ebuild_phases::RunInstprepArgs {
            ebuild_path: ebuild,
            saved_env_bz2: Some(&setup.saved_env),
            seed: seed_instprep,
            root,
            portage_tmpdir,
            build_env: &setup.hook_env,
            debug: options.debug,
            config_root: &options.config_root,
            shell: options.shell,
            log_file: binary_hook_log(options),
            repo_name: hooks.repo_name,
        })?;
        if instprep_status != 0 {
            eprintln!("!!! instprep failed");
            return Ok(Some(MergeOutcome {
                status: 1,
                postinst_failed: false,
                world_lines: Vec::new(),
            }));
        }
    }

    // `preinst_mask` + `install_mask_dir` run before the collision check
    // and before any copy; the resolved mask also lands in `build-info`.
    apply_install_mask(image, build_info, options)?;
    Ok(None)
}

/// What [`merge_binpkg_find_collisions`] hands back to its caller.
pub(crate) struct MergeBinpkgFindCollisionsOut {
    pub(crate) plib_registry: PlibRegistry,
    pub(crate) collisions: Vec<String>,
    pub(crate) symlink_collisions: Vec<String>,
    pub(crate) plib_collisions: BTreeMap<String, BTreeSet<String>>,
    pub(crate) image_files: usize,
    pub(crate) image_symlinks: usize,
    pub(crate) internal_collisions: Vec<(String, Vec<String>)>,
}

/// The values [`merge_binpkg_find_collisions`] reads from its caller.
pub(crate) struct MergeBinpkgFindCollisionsArgs<'a> {
    pub(crate) root: &'a Path,
    pub(crate) build_info: &'a Path,
    pub(crate) image: &'a Path,
    pub(crate) category: &'a str,
    pub(crate) package: &'a str,
    pub(crate) new_pf: &'a str,
    pub(crate) main_slot: &'a str,
    pub(crate) options: &'a MergeOptions,
}

/// Look up the preserved-library registry and the collisions of the new image.
pub(crate) fn merge_binpkg_find_collisions(
    args: MergeBinpkgFindCollisionsArgs<'_>,
) -> Result<MergeBinpkgFindCollisionsOut, String> {
    let MergeBinpkgFindCollisionsArgs {
        root,
        build_info,
        image,
        category,
        package,
        new_pf,
        main_slot,
        options,
    } = args;
    let plib_registry = read_plib_registry(root);
    let plib_inodes = plib_inode_map(root, &plib_registry.preserved_libs());
    let mut flat_deps: Vec<String> = Vec::new();
    for dep_key in ["DEPEND", "RDEPEND", "BDEPEND", "PDEPEND", "IDEPEND"] {
        if let Ok(d) = std::fs::read_to_string(build_info.join(dep_key)) {
            flat_deps.extend(d.split_whitespace().map(String::from));
        }
    }
    let blocked = blockers_from_flat_deps(root, &flat_deps);
    let (
        collisions,
        symlink_collisions,
        plib_collisions,
        image_files,
        image_symlinks,
        internal_collisions,
    ) = find_collisions(FindCollisionsArgs {
        d: image,
        root,
        category,
        package,
        new_pf,
        slot: main_slot,
        config_protect: &options.config_protect,
        config_protect_mask: &options.config_protect_mask,
        plib_inodes: &plib_inodes,
        blocked: &blocked,
        collision_ignore: &options.collision_ignore,
    })?;
    Ok(MergeBinpkgFindCollisionsOut {
        plib_registry,
        collisions,
        symlink_collisions,
        plib_collisions,
        image_files,
        image_symlinks,
        internal_collisions,
    })
}

/// The values [`merge_binpkg_finish`] reads from its caller.
pub(crate) struct MergeBinpkgFinishArgs<'a> {
    pub(crate) root: &'a Path,
    pub(crate) category: &'a str,
    pub(crate) package: &'a str,
    pub(crate) pf: &'a str,
    pub(crate) main_slot: &'a str,
    pub(crate) new_image_paths: &'a BTreeSet<String>,
    pub(crate) contents: &'a mut String,
    pub(crate) cfgfiledict: &'a BTreeMap<String, String>,
    /// Released once the config memory is written.
    pub(crate) config_memory: UnmergeFsLockGroup,
    pub(crate) plib_collisions: &'a BTreeMap<String, BTreeSet<String>>,
    pub(crate) plib_registry: PlibRegistry,
    pub(crate) builddir: &'a Path,
    pub(crate) portage_tmpdir: &'a Path,
    pub(crate) options: &'a MergeOptions,
    pub(crate) hooks: &'a HookCtx<'a>,
    pub(crate) listing: &'a mut MergeListing,
    /// Kept open through the published VDB entry.
    pub(crate) section: crate::ebuild_phases::MergeCriticalSection,
    /// The `merge_start` bracket opened before `pkg_preinst`.
    pub(crate) merge: crate::events::MergeBracket,
}

/// Preserve, replace, publish, postinst and elog of a binary-package merge.
pub(crate) fn merge_binpkg_finish(args: MergeBinpkgFinishArgs<'_>) -> Result<MergeOutcome, String> {
    let MergeBinpkgFinishArgs {
        root,
        category,
        package,
        pf,
        main_slot,
        new_image_paths,
        contents,
        cfgfiledict,
        config_memory,
        plib_collisions,
        plib_registry,
        builddir,
        portage_tmpdir,
        options,
        hooks,
        listing,
        section,
        merge,
    } = args;
    let mut preserve_paths = BTreeSet::new();
    if let Some((paths, old_contents_text)) =
        find_preserve_paths_for_merge(FindPreservePathsForMergeArgs {
            root,
            category,
            package,
            new_pf: pf,
            main_slot,
            new_image_paths,
            preserve_libs: preserve_libs_for_merge(PreserveLibsForMergeArgs {
                features_enabled: options.preserve_libs,
                root,
                category,
                package,
                new_pf: pf,
                main_slot,
            }),
        })?
    {
        let (injected, surviving) =
            inject_preserved_libs_into_contents(&old_contents_text, &paths, new_image_paths);
        contents.push_str(&injected);
        preserve_paths = surviving;
    }
    write_cfgfiledict(root, cfgfiledict)?;
    drop(config_memory);
    write_vdb_tmp_contents(root, category, pf, contents)?;

    // A preserved lib this version now provides is taken over from the
    // registry and stripped from the previous owner's `CONTENTS`.
    if !plib_collisions.is_empty() {
        let cpv = format!("{category}/{pf}");
        unregister_preserved_libs(root, &cpv, plib_registry, plib_collisions)?;
    }

    // Merge-then-unmerge while the new entry still sits in its temporary;
    // the just-preserved set travels with the replace loop.
    let replacement_preserved: BTreeMap<String, Vec<String>> = if preserve_paths.is_empty() {
        BTreeMap::new()
    } else {
        BTreeMap::from([(
            format!("{category}/{pf}"),
            preserve_paths.iter().cloned().collect(),
        )])
    };
    let replaced_same_slot = unmerge_replaced_same_slot(UnmergeReplacedSameSlotArgs {
        root,
        category,
        package,
        new_pf: pf,
        main_slot,
        scratch_dir: &builddir.join("unmerge-src"),
        portage_tmpdir,
        options,
        replacement_preserved: &replacement_preserved,
    })?;
    // Publish, then the post-replace-loop registration, identical to
    // `merge_after_install` (one commit on a database backend).
    publish_merged_entry(PublishMergedEntryArgs {
        root,
        category,
        pn: package,
        pf,
        main_slot,
        preserve_paths: &preserve_paths,
        replaced: &replaced_same_slot,
    })?;
    merge.finish();
    // The world record lands before the section drops, so a signal that
    // arrives as the section closes cannot win the exit ahead of it.
    let world_added = options.record_merged_world(category, package, Some(main_slot));
    drop(section);

    // `pkg_postinst` runs after the vdb entry is live and every replaced
    // version is gone, before `env_update()`. A non-zero exit is logged,
    // never fatal.
    //
    // `PORTAGE_UPDATE_ENV` regenerates the vdb env from the live,
    // merge-time environment (resolved `FEATURES`, no stale build-host
    // locals); `always` so it runs even with no `pkg_postinst`. No-op
    // when the binpkg carries no saved env.
    //
    // The live entry's own path, or a scratch copy on a database backend.
    let update_env = update_env_target(root, category, pf, &builddir.join("vdb-update-env"))?;
    let vdb_env_bz2 = &update_env.path;
    let postinst_status = hooks.run_hook_ex(
        "postinst",
        true,
        vdb_env_bz2.is_file().then_some(vdb_env_bz2.as_path()),
    )?;
    // `>>> <cpv> merged.`, right after a successful `postinst` — a
    // failed `postinst` prints nothing.
    // Portage: vartree.py, dblink.treewalk
    if postinst_status == 0 {
        listing.merged(&format!("{category}/{pf}"));
    }
    // A failed `pkg_postinst` still merges (the `_postinst_failure`
    // rule): elog it so the saved elog, the `Messages` summary and the
    // build log all carry the `FAILED postinst` line Portage prints
    // after the die block. Shared with the source merge. The log path is
    // the merge's own when it captures, else the build log Portage's
    // `Binpkg` always writes (a foreground run's hooks inherit the
    // terminal, so nothing has created it yet).
    // Portage: vartree.py, dblink.treewalk
    if postinst_status != 0 {
        let log_file = binary_build_log_path(options, portage_tmpdir, category, package, pf);
        record_postinst_failure(
            &builddir.join("temp"),
            Some(log_file.as_path()),
            postinst_status,
            options.log_file.is_none(),
        )?;
    }
    absorb_update_env(root, category, pf, &update_env)?;

    if !contents.is_empty() || !replaced_same_slot.is_empty() {
        env_update::run_env_update(root)?;
        if !contents.is_empty() {
            // Prune preserved libs orphaned by this merge, identical to
            // `merge_after_install` (no include feed: the new entry is
            // already renamed into place).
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

    // `success_hooks` after the binary merge body and before `elog_process`
    // (and the builddir removal below); a binpkg without an extracted
    // ebuild runs no hook code, the same cut as its phases.
    // Portage: vartree.py, dblink.merge (`success_hooks`)
    if let Some(ebuild) = hooks.extracted_ebuild.as_ref() {
        match ebuild_phases::compute_environment(ebuild, portage_tmpdir) {
            Ok(env) => {
                if let Err(e) =
                    ebuild_phases::run_success_hooks(ebuild_phases::RunSuccessHooksArgs {
                        env: &env,
                        root,
                        debug: options.debug,
                        config_root: &options.config_root,
                        shell: options.shell,
                        build_env: hooks.build_env,
                        log_file: ebuild_phases::PhaseLog::capture(options.log_file.as_deref()),
                    })
                {
                    eprintln!("{e}");
                }
            }
            Err(e) => eprintln!("{e}"),
        }
    }

    // `_elog_process` before the builddir removal below: the hooks'
    // output lives in this builddir's `${T}/logging`, which the removal
    // would take with it. Empty for a binpkg with no saved env. Skipped
    // after a postinst failure: like the source merge, the end-of-run
    // `Messages` flush prints it once, after the `Failed to install`
    // block and the die-log replay (a mid-merge flush would print it
    // twice, and before the failure block).
    // Portage: vartree.py, dblink.treewalk (`_elog_process`)
    if postinst_status == 0 {
        crate::elog::process_batch(crate::elog::ProcessBatchArgs {
            logdir: &crate::elog::logdir(root),
            root_display: &root.display().to_string(),
            items: &[crate::elog::ElogTarget::new(
                format!("{category}/{pf}"),
                builddir.join("temp"),
                Some(crate::ebuild_merge::installed_cpv_slot(root, category, pf)),
            )],
            phases: None,
            split_elog: feature_enabled(options, "split-elog"),
        });
    }

    // A postinst failure keeps the builddir (bug #704866), like the
    // source merge; the post-merge clean never runs for it either.
    if postinst_status == 0 {
        let _ = std::fs::remove_dir_all(builddir);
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

/// A binary merge's hook log: captured to the entry's build log in
/// background mode, teed through it in the foreground (Portage's phase
/// logging pipe in both).
// Portage: _emerge/Binpkg.py
fn binary_hook_log(options: &MergeOptions) -> ebuild_phases::PhaseLog<'_> {
    match options.log_file.as_deref() {
        Some(path) => ebuild_phases::PhaseLog::Capture(path),
        None => ebuild_phases::PhaseLog::Foreground,
    }
}

/// The entry's build log: the merge's own when it captures, else the
/// `PORTAGE_LOG_FILE` Portage's `Binpkg` always writes.
// Portage: _emerge/Binpkg.py
fn binary_build_log_path(
    options: &MergeOptions,
    portage_tmpdir: &Path,
    category: &str,
    package: &str,
    pf: &str,
) -> PathBuf {
    if let Some(path) = options.log_file.as_deref() {
        return path.to_path_buf();
    }
    let version = pf.strip_prefix(&format!("{package}-")).unwrap_or(pf);
    crate::emerge_build::build_log_path(
        portage_tmpdir,
        category,
        package,
        version,
        &crate::emerge_build::resolved_features(options),
    )
}

/// The `FEATURES` the setup phase's header lists, in Portage's order.
// Portage: _emerge/EbuildPhase.py, _features_display
const FEATURES_DISPLAY: [&str; 21] = [
    "ccache",
    "compressdebug",
    "dedupdebug",
    "distcc",
    "fakeroot",
    "installsources",
    "keeptemp",
    "keepwork",
    "network-sandbox",
    "network-sandbox-proxy",
    "nostrip",
    "packdebug",
    "preserve-libs",
    "sandbox",
    "selinux",
    "sesandbox",
    "splitdebug",
    "suidctl",
    "test",
    "userpriv",
    "usersandbox",
];

/// What the binary merge's log preamble reports.
pub(crate) struct ExtractLogFacts<'a> {
    pub(crate) cpv: &'a str,
    pub(crate) slot: &'a str,
    pub(crate) repository: Option<&'a str>,
    pub(crate) built_use: &'a str,
    pub(crate) features: &'a str,
}

/// The log text of the extract steps: `>>> Extracting info`, the setup
/// phase's `einfo` header (always colored: phase output renders with
/// `havecolor` set) and `>>> Extracting <cpv>`.
// Portage: _emerge/Binpkg.py, _unpack_metadata; _emerge/EbuildPhase.py, _async_start
pub(crate) fn extract_log_text(facts: &ExtractLogFacts<'_>) -> String {
    let bullet = crate::color::Colorizer::new(crate::color::wanted_by_env()).c("INFORM", " * ");
    let mut lines = vec![format!("Package:    {}:{}", facts.cpv, facts.slot)];
    if let Some(repo) = facts.repository {
        lines.push(format!("Repository: {repo}"));
    }
    lines.push(format!("USE:        {}", facts.built_use));
    let enabled: Vec<&str> = facts.features.split_whitespace().collect();
    let relevant: Vec<&str> = FEATURES_DISPLAY
        .iter()
        .copied()
        .filter(|f| enabled.contains(f))
        .collect();
    if !relevant.is_empty() {
        lines.push(format!("FEATURES:   {}", relevant.join(" ")));
    }
    let mut text = String::from(">>> Extracting info\n");
    for line in lines {
        text.push_str(&format!("{bullet}{line}\n"));
    }
    text.push_str(&format!(">>> Extracting {}\n", facts.cpv));
    text
}

/// Appends [`extract_log_text`] to the build log; a `.gz` log gets its own
/// gzip member, like every other phase's output.
fn write_extract_log(log: &Path, facts: &ExtractLogFacts<'_>) -> Result<(), String> {
    use std::io::Write;
    if let Some(parent) = log.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log)
        .map_err(|e| format!("{}: {e}", log.display()))?;
    portage_util::perms::set_portage_owned(log, 0o660);
    let text = extract_log_text(facts);
    let err = |e: std::io::Error| format!("{}: {e}", log.display());
    if log.extension().is_some_and(|ext| ext == "gz") {
        let mut enc = flate2::write::GzEncoder::new(file, flate2::Compression::default());
        enc.write_all(text.as_bytes()).map_err(err)?;
        enc.finish().map(drop).map_err(err)
    } else {
        let mut file = file;
        file.write_all(text.as_bytes()).map_err(err)
    }
}

/// Get the number of lines and columns of the tty connected to `fd`.
/// Returns `(0, 0)` if its dimensions cannot be determined.
// Portage: output.py, `get_term_size`
pub(crate) fn get_term_size(fd: std::os::unix::io::RawFd) -> (u16, u16) {
    // SAFETY: `size` is a live `winsize`; `ioctl` writes only into it and
    // fails with `ENOTTY` for a descriptor that is not a terminal.
    let mut size: libc::winsize = unsafe { std::mem::zeroed() };
    if unsafe { libc::ioctl(fd, libc::TIOCGWINSZ, &mut size) } == 0 {
        (size.ws_row, size.ws_col)
    } else {
        (0, 0)
    }
}

/// Portage `EOutput.term_columns`: the stdout tty width, else 80.
/// `COLUMNS` is never consulted.
// Portage: output.py, `EOutput`, `get_term_size`
pub(crate) fn merge_term_columns() -> usize {
    let (_, columns) = get_term_size(libc::STDOUT_FILENO);
    if columns > 0 { columns as usize } else { 80 }
}

/// One validated `user_patch.digests` row: the lowercased sha256 and the
/// display basename (already `renderPath`-cleaned).
type UserPatchRow = (String, String);

/// Portage's `renderPath`: lossy-decode, then control characters
/// (`\x01`–`\x1f`, `\x7f`) become `?`.
// Portage: output.py, `renderPath`
fn render_digest_basename(raw: &[u8]) -> String {
    String::from_utf8_lossy(raw)
        .chars()
        .map(|c| {
            if ('\u{1}'..='\u{1f}').contains(&c) || c == '\u{7f}' {
                '?'
            } else {
                c
            }
        })
        .collect()
}

/// Parse the binpkg's `user_patch.digests` member (`hash\0basename\0` rows):
/// `Some` rows on success, `None` when the bytes are malformed. Mirrors
/// Portage's strip-split-validate triple (`f.read().strip(b"\0").split(b"\0")`,
/// `^[0-9A-Fa-f]{64}$` hashes, `[^/]+\.(patch|diff)$` basenames, pairwise
/// count), including its edge semantics: one trailing newline still passes
/// (`$` matches before it), and a repeated digest keeps the last basename
/// (dict assignment order).
// Portage: _emerge/Binpkg.py, `_unpack_metadata`
pub(crate) fn parse_user_patch_digests(raw: &[u8]) -> Option<Vec<UserPatchRow>> {
    let mut stripped = raw;
    while let Some(rest) = stripped.strip_prefix(b"\0") {
        stripped = rest;
    }
    while let Some(rest) = stripped.strip_suffix(b"\0") {
        stripped = rest;
    }
    let tokens: Vec<&[u8]> = stripped.split(|b| *b == 0).collect();
    if !tokens.len().is_multiple_of(2) {
        return None;
    }
    let mut rows: Vec<UserPatchRow> = Vec::with_capacity(tokens.len() / 2);
    for pair in tokens.as_chunks::<2>().0 {
        let (hash_token, base_token) = (pair[0], pair[1]);
        let hash = hash_token.strip_suffix(b"\n").unwrap_or(hash_token);
        if hash.len() != 64 || !hash.iter().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let base = base_token.strip_suffix(b"\n").unwrap_or(base_token);
        let stem_ok = base
            .strip_suffix(b".patch")
            .or_else(|| base.strip_suffix(b".diff"))
            .is_some_and(|stem| !stem.is_empty() && !stem.contains(&b'/'));
        if !stem_ok {
            return None;
        }
        let row = (
            String::from_utf8(hash.to_ascii_lowercase()).unwrap_or_default(),
            render_digest_basename(base),
        );
        if let Some(pos) = rows.iter().position(|(h, _)| *h == row.0) {
            rows[pos] = row;
        } else {
            rows.push(row);
        }
    }
    Some(rows)
}

/// The `>>> Extracting info` user-patch table: stdout lines for the table,
/// stderr lines for the mismatch/malformed warnings (both without the
/// ` * ` prefix; the caller colors it). `None` when the binpkg carries no
/// `user_patch.digests` member at all. Truncation and padding mirror
/// Portage exactly (character counts, `term_columns - 4` row width, the
/// `term_columns - 3` bar); the mismatch gate is the same two-sided check
/// (`no local patch set, or digests differ`) with no
/// `--binpkg-respect-user-patches` exemption (the flag only gates the
/// resolve filter, and the oracle `16-merge-mismatch` warns under `=n`).
// Portage: _emerge/Binpkg.py, `_unpack_metadata`
pub(crate) fn user_patch_extract_report(
    digests_raw: Option<&[u8]>,
    local_has_patches: bool,
    local_digest: &str,
    index_digest: &str,
    columns: usize,
) -> Option<(Vec<String>, Vec<String>)> {
    let raw = digests_raw?;
    let Some(rows) = parse_user_patch_digests(raw) else {
        return Some((
            Vec::new(),
            vec![
                String::new(),
                "This binary package has invalid user patch digest metadata!!!".to_string(),
                String::new(),
            ],
        ));
    };
    const MIN_DIGEST: usize = 8;
    const MIN_BASENAME: usize = 25;
    let max_basename = (columns.saturating_sub(MIN_DIGEST + 6)).max(MIN_BASENAME);
    let mut stdout = vec!["This binary package was built with user patches applied:".to_string()];
    stdout.push("=".repeat(columns.saturating_sub(3)));
    for (digest, basename) in &rows {
        let max_digest = (columns
            .saturating_sub(basename.chars().count())
            .saturating_sub(6))
        .max(MIN_DIGEST);
        let basename: String = basename.chars().take(max_basename).collect();
        let digest: String = digest.chars().take(max_digest).collect();
        let pad = columns
            .saturating_sub(basename.chars().count())
            .saturating_sub(digest.chars().count())
            .saturating_sub(4);
        stdout.push(format!("{basename}{}{digest}", " ".repeat(pad)));
    }
    stdout.push("=".repeat(columns.saturating_sub(3)));
    let mut stderr = Vec::new();
    if !local_has_patches || local_digest != index_digest {
        stderr.push(String::new());
        stderr.push(
            "User patches in binary package different than configured for ebuild!!!".to_string(),
        );
        stderr.push(String::new());
    }
    stdout.push(String::new());
    Some((stdout, stderr))
}

/// Arguments of [`pretend_binary_entry`].
pub(crate) struct PretendBinaryEntryArgs<'a> {
    pub(crate) binpkg_path: &'a Path,
    pub(crate) root: &'a Path,
    pub(crate) portage_tmpdir: &'a Path,
    /// Merge options with `log_file` set to this entry's capture log (like
    /// the scheduler's captured pretend): the hook output lands there, and
    /// `skip_pretend` must be false here (this *is* the pretend run).
    pub(crate) options: &'a MergeOptions,
}

/// Run only the `pkg_pretend` hook of an already-downloaded binary package:
/// extract exactly like [`merge_binpkg`] (same `${PORTAGE_BUILDDIR}`,
/// which the later merge re-extracts from scratch after removing it),
/// then run the `pretend` hook with the capture log. No vdb write, no
/// image merge. Used by the mixed source+binary up-front pretend pass;
/// the later merge skips its inline hook via `MergeOptions::skip_pretend`.
/// A binary whose metadata carries no hook files pretends trivially
/// (`Ok`, like the merge's own hook gate).
// Portage: _emerge/Scheduler.py, _run_pkg_pretend_one (the `x.built` arm:
// fetch, verify, unpack metadata to build-info, `EMERGE_FROM=binary`)
pub(crate) fn pretend_binary_entry(args: PretendBinaryEntryArgs<'_>) -> Result<(), String> {
    let PretendBinaryEntryArgs {
        binpkg_path,
        root,
        portage_tmpdir,
        options,
    } = args;
    let meta = read_binpkg_metadata(binpkg_path)?;
    let meta_get = |key: &str| -> Option<String> {
        meta.get(key)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };
    let BinpkgName {
        category,
        package,
        pf,
    } = binpkg_name(&meta, binpkg_path)?;
    let full_slot = meta_get("SLOT").unwrap_or_else(|| "0".to_string());
    let main_slot = full_slot.split('/').next().unwrap_or("0").to_string();
    let repo_name = meta_get("repository").or_else(|| meta_get("REPO"));

    // Portage's `_pkg_needs_pretend` gate: no `pretend` in `DEFINED_PHASES`
    // (or EAPI 0-3) means the entry never pretends -- the pass skips it
    // without touching the archive at all. This is what lets a truncated
    // binpkg without a pretend hook reach the merge-time verifier (with its
    // `>>> Emerging binary` + digest block) instead of dying in the pass
    // on the unreadable image region.
    // Portage: _emerge/Scheduler.py, `_pkg_needs_pretend`
    let eapi_ok = !matches!(
        meta_get("EAPI").as_deref().unwrap_or(""),
        "0" | "1" | "2" | "3"
    );
    let defined_phases = meta_get("DEFINED_PHASES").unwrap_or_default();
    if !eapi_ok || !defined_phases.split_whitespace().any(|d| d == "pretend") {
        return Ok(());
    }

    // Same builddir derivation as `merge_binpkg` (metadata only here, never
    // the image: see `extract_binpkg_metadata_only`); the merge removes the
    // builddir first, so running pretend here never poisons the later merge.
    let builddir = portage_tmpdir.join("portage").join(&category).join(&pf);
    let _builddir_lock = BuildDirLock::acquire(&builddir)?;
    if builddir.exists() {
        std::fs::remove_dir_all(&builddir).map_err(|e| format!("{}: {e}", builddir.display()))?;
    }
    let build_info = builddir.join("build-info");
    crate::binpkg::extract_binpkg_metadata_only(binpkg_path, &build_info)?;

    let saved_env = build_info.join("environment.bz2");
    let extracted_ebuild = {
        let src = build_info.join(format!("{pf}.ebuild"));
        if src.is_file() && saved_env.is_file() {
            let pkgdir = builddir.join("ebuild-src").join(&category).join(&package);
            std::fs::create_dir_all(&pkgdir).map_err(|e| format!("{}: {e}", pkgdir.display()))?;
            let dst = pkgdir.join(format!("{pf}.ebuild"));
            std::fs::copy(&src, &dst).map_err(|e| format!("{}: {e}", src.display()))?;
            Some(dst)
        } else {
            None
        }
    };
    let seeded = std::cell::Cell::new(false);
    let installed_instance = installed_instance_pf(InstalledInstancePfArgs {
        root,
        category: &category,
        package: &package,
        new_pf: &pf,
        slot: &main_slot,
    });
    let replacing_versions =
        replacing_versions(&package, installed_instance.as_deref()).unwrap_or_default();
    let hook_env = binary_hook_env(
        options,
        meta_get("IUSE").as_deref().unwrap_or_default(),
        meta_get("USE").as_deref().unwrap_or_default(),
    );
    let hooks = HookCtx {
        extracted_ebuild: &extracted_ebuild,
        defined_phases: &defined_phases,
        saved_env: &saved_env,
        seeded: &seeded,
        root,
        portage_tmpdir,
        options,
        replacing_versions: &replacing_versions,
        repo_name: repo_name.as_deref(),
        build_env: &hook_env,
    };
    let status = hooks.run_hook("pretend")?;
    if status != 0 {
        return Err(format!("{category}/{pf}: pkg_pretend failed ({status})"));
    }
    process_pretend_binary_elog(ProcessPretendBinaryElogArgs {
        root,
        portage_tmpdir,
        category: &category,
        pf: &pf,
        full_slot: &full_slot,
        options,
    });
    Ok(())
}

/// Arguments of [`process_pretend_binary_elog`].
struct ProcessPretendBinaryElogArgs<'a> {
    root: &'a Path,
    portage_tmpdir: &'a Path,
    category: &'a str,
    pf: &'a str,
    full_slot: &'a str,
    options: &'a MergeOptions,
}

/// Hands a binpkg `pkg_pretend` run's logging to the elog modules.
fn process_pretend_binary_elog(args: ProcessPretendBinaryElogArgs<'_>) {
    let ProcessPretendBinaryElogArgs {
        root,
        portage_tmpdir,
        category,
        pf,
        full_slot,
        options,
    } = args;
    let cpv = format!("{category}/{pf}");
    let cpv_slot = crate::ebuild_phases::cpv_slot_from_slot(&cpv, full_slot);
    let t_dir = portage_tmpdir
        .join("portage")
        .join(category)
        .join(pf)
        .join("temp");
    crate::elog::process_batch(crate::elog::ProcessBatchArgs {
        logdir: &crate::elog::logdir(root),
        root_display: &root.display().to_string(),
        items: &[crate::elog::ElogTarget::new(cpv, t_dir, Some(cpv_slot))],
        phases: None,
        split_elog: feature_enabled(options, "split-elog"),
    });
}
