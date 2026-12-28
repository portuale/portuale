//! The standalone actions: --resume, --config, --search, --check-news, --info, --status, --clean, --rage-clean, --unmerge, --depclean, --prune.

use crate::ebuild_phases::ShellBackend;
use crate::pretend::*;
use portage_profile::Config;
use portage_repo::RepoConfig;

/// The values [`dispatch_standalone_actions`] reads from its caller.
pub(crate) struct DispatchStandaloneActionsArgs<'a> {
    pub(crate) opts: &'a EmergeOpts<'a>,
    pub(crate) config: &'a mut Config,
    pub(crate) root: &'a Path,
    pub(crate) config_root: &'a Path,
    pub(crate) color: &'a Colorizer,
    pub(crate) repos: &'a [RepoConfig],
    /// The run-shared allow-list, built once by the caller.
    pub(crate) categories: &'a portage_repo::Categories,
}

/// The standalone actions: --resume, --config, --search, --check-news, --info, --status, --clean, --rage-clean, --unmerge, --depclean, --prune.
pub(crate) fn dispatch_standalone_actions(
    args: DispatchStandaloneActionsArgs<'_>,
) -> Option<ExitCode> {
    let DispatchStandaloneActionsArgs {
        opts,
        config,
        root,
        config_root,
        color,
        repos,
        categories,
    } = args;
    let &EmergeOpts {
        resume,
        skipfirst,
        pretend,
        json,
        color_opt,
        jobs,
        load_average,
        shell,
        debug,
        quiet,
        ask,
        read_news,
        config_action,
        ref atom_args,
        search_action,
        searchdesc,
        fuzzy_search,
        regex_search_auto,
        search_similarity,
        check_news,
        info_action,
        status_action,
        usepkg,
        usepkgonly,
        getbinpkg,
        getbinpkgonly,
        misspell_suggestions,
        clean_action,
        rage_clean,
        unmerge,
        depclean,
        verbose,
        lib_check,
        deselect_n,
        prune,
        nodeps,
        dynamic_deps,
        ignore_built_slot_operator_deps,
        ..
    } = opts;
    let verbose = verbose > 0;
    // `--resume` replays the saved `mtimedb["resume"]` mergelist. No atoms.
    // `--resume --pretend` prints the saved list and stops (see `run_resume`).
    // Portage: _emerge/actions.py
    if resume {
        let portage_tmpdir = std::env::var_os("PORTAGE_TMPDIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| portage_repo::portage_tmpdir_from_config(config));
        return Some(run_resume(RunResumeArgs {
            root,
            config_root,
            config,
            portage_tmpdir: &portage_tmpdir,
            skipfirst,
            pretend,
            color_opt,
            jobs,
            load_average,
            shell,
            debug,
            quiet,
            ask,
            read_news,
            opts,
        }));
    }

    // `--config <atom>`: run `pkg_config` for one installed package.
    // Needs nothing from the resolved `config`.
    // Portage: _emerge/actions.py, action_config
    dispatch_queries(DispatchQueriesArgs {
        config_action,
        atom_args,
        root,
        shell,
        debug,
        ask,
        color,
        search_action,
        repos,
        searchdesc,
        quiet,
        fuzzy_search,
        regex_search_auto,
        search_similarity,
        check_news,
        config_root,
        config,
        categories,
        info_action,
        status_action,
        usepkg,
        usepkgonly,
        getbinpkg,
        getbinpkgonly,
        misspell_suggestions,
        clean_action,
        pretend,
        json,
        rage_clean,
        unmerge,
        depclean,
        verbose,
        lib_check,
        deselect_n,
        prune,
        nodeps,
        dynamic_deps,
        ignore_built_slot_operator_deps,
        jobs,
        load_average,
    })
}

/// The values [`dispatch_queries`] reads from its caller.
pub(crate) struct DispatchQueriesArgs<'a> {
    pub(crate) config_action: bool,
    pub(crate) atom_args: &'a Vec<&'a str>,
    pub(crate) root: &'a Path,
    pub(crate) shell: ShellBackend,
    pub(crate) debug: bool,
    pub(crate) ask: bool,
    pub(crate) color: &'a Colorizer,
    pub(crate) search_action: bool,
    pub(crate) repos: &'a [RepoConfig],
    pub(crate) searchdesc: bool,
    pub(crate) quiet: bool,
    pub(crate) fuzzy_search: bool,
    pub(crate) regex_search_auto: bool,
    pub(crate) search_similarity: f64,
    pub(crate) check_news: bool,
    pub(crate) config_root: &'a Path,
    pub(crate) config: &'a mut Config,
    /// The run-shared allow-list, built once by the caller.
    pub(crate) categories: &'a portage_repo::Categories,
    pub(crate) info_action: bool,
    pub(crate) status_action: bool,
    pub(crate) usepkg: bool,
    pub(crate) usepkgonly: bool,
    pub(crate) getbinpkg: bool,
    pub(crate) getbinpkgonly: bool,
    pub(crate) misspell_suggestions: bool,
    pub(crate) clean_action: bool,
    pub(crate) pretend: bool,
    pub(crate) json: bool,
    pub(crate) rage_clean: bool,
    pub(crate) unmerge: bool,
    pub(crate) depclean: bool,
    pub(crate) verbose: bool,
    pub(crate) lib_check: bool,
    pub(crate) deselect_n: bool,
    pub(crate) prune: bool,
    pub(crate) nodeps: bool,
    pub(crate) dynamic_deps: bool,
    pub(crate) ignore_built_slot_operator_deps: bool,
    pub(crate) jobs: usize,
    pub(crate) load_average: Option<f64>,
}

/// The query actions: config, search, news, info and status, then the cleaning and removal actions.
pub(crate) fn dispatch_queries(args: DispatchQueriesArgs<'_>) -> Option<ExitCode> {
    let DispatchQueriesArgs {
        config_action,
        atom_args,
        root,
        shell,
        debug,
        ask,
        color,
        search_action,
        repos,
        searchdesc,
        quiet,
        fuzzy_search,
        regex_search_auto,
        search_similarity,
        check_news,
        config_root,
        config,
        categories,
        info_action,
        status_action,
        usepkg,
        usepkgonly,
        getbinpkg,
        getbinpkgonly,
        misspell_suggestions,
        clean_action,
        pretend,
        json,
        rage_clean,
        unmerge,
        depclean,
        verbose,
        lib_check,
        deselect_n,
        prune,
        nodeps,
        dynamic_deps,
        ignore_built_slot_operator_deps,
        jobs,
        load_average,
    } = args;
    if config_action {
        return Some(run_config_action(RunConfigActionArgs {
            atom_args,
            root,
            shell,
            debug,
            ask,
            color,
        }));
    }

    // `--search`/`-s` (`--searchdesc`/`-S` also matches DESCRIPTION).
    // The full `Latest version` / `Homepage` / `Description` block shows
    // by default and `-q` makes it terse; `-v` is irrelevant to search.
    // Portage: _emerge/actions.py, action_search
    if search_action {
        return Some(run_search(RunSearchArgs {
            context: SearchContext {
                repos,
                root,
                config,
                color,
            },
            terms: atom_args,
            categories,
            searchdesc,
            verbose: !quiet,
            matching: SearchMatching {
                fuzzy: fuzzy_search,
                regex_auto: regex_search_auto,
                similarity: search_similarity,
            },
        }));
    }

    // `--check-news`: output gated on `--quiet` not being given.
    // Portage: _emerge/actions.py, count_unread_news
    if check_news {
        return Some(run_check_news(RunCheckNewsArgs {
            repos,
            root,
            config_root,
            config,
            quiet,
            color,
        }));
    }

    // `--info`: narrowed to its deterministic config block plus the
    // per-atom "Package Settings" block.
    // Portage: _emerge/actions.py, action_info
    if info_action {
        let info_usepkg = usepkg || usepkgonly || getbinpkg || getbinpkgonly;
        // Portage consults the local `$PKGDIR` pool for its `(bindb,
        // "binary")` search half whenever `--usepkg` is on, so scan
        // `$PKGDIR` here too, exactly as the ordinary `--usepkg` resolve
        // path does further down (that scan runs after this dispatch,
        // so `--info` needs its own).
        if info_usepkg {
            match crate::binpkg::populate_local_pkgdir(
                Path::new(&config.pkgdir),
                pkgdir_index_trusted(config),
                pkgdir_gpkg_only(config),
            ) {
                // `Some` even when empty: see the resolve_plan scan.
                Ok(entries) => config.scanned_binpkgs = Some(entries),
                Err(e) => {
                    eprintln!("emerge: scanning {}: {e}", config.pkgdir);
                    return Some(ExitCode::from(1));
                }
            }
        }
        return Some(run_info(RunInfoArgs {
            config,
            repos,
            root,
            atom_args,
            misspell_suggestions,
            usepkg: info_usepkg,
            config_root,
            categories,
            shell,
            debug,
            color,
        }));
    }

    // `--clean`: keep only the newest version per slot. `--status` runs
    // only when nothing else claimed the run: combined with another
    // action it is ignored, so a passive viewer can never swallow a
    // resolving or destructive action.
    // Portage: _emerge/main.py, myaction == "status"
    if let Some(code) = dispatch_maintenance(DispatchMaintenanceArgs {
        clean_action,
        atom_args,
        root,
        config_root,
        pretend,
        json,
        ask,
        shell,
        debug,
        color,
        quiet,
        config,
        repos,
        rage_clean,
        unmerge,
        depclean,
        verbose,
        lib_check,
        deselect_n,
        prune,
        nodeps,
        dynamic_deps,
        ignore_built_slot_operator_deps,
        jobs,
        load_average,
    }) {
        return Some(code);
    }
    if status_action {
        return Some(crate::portageq::run_status(json));
    }
    None
}

/// The values [`dispatch_maintenance`] reads from its caller.
pub(crate) struct DispatchMaintenanceArgs<'a> {
    pub(crate) clean_action: bool,
    pub(crate) atom_args: &'a Vec<&'a str>,
    pub(crate) root: &'a Path,
    pub(crate) config_root: &'a Path,
    pub(crate) pretend: bool,
    pub(crate) json: bool,
    pub(crate) ask: bool,
    pub(crate) shell: ShellBackend,
    pub(crate) debug: bool,
    pub(crate) color: &'a Colorizer,
    pub(crate) quiet: bool,
    pub(crate) config: &'a mut Config,
    pub(crate) repos: &'a [RepoConfig],
    pub(crate) rage_clean: bool,
    pub(crate) unmerge: bool,
    pub(crate) depclean: bool,
    pub(crate) verbose: bool,
    pub(crate) lib_check: bool,
    pub(crate) deselect_n: bool,
    pub(crate) prune: bool,
    pub(crate) nodeps: bool,
    pub(crate) dynamic_deps: bool,
    pub(crate) ignore_built_slot_operator_deps: bool,
    pub(crate) jobs: usize,
    pub(crate) load_average: Option<f64>,
}

/// The cleaning actions: clean and rage-clean, then the removal actions.
pub(crate) fn dispatch_maintenance(args: DispatchMaintenanceArgs<'_>) -> Option<ExitCode> {
    let DispatchMaintenanceArgs {
        clean_action,
        atom_args,
        root,
        config_root,
        pretend,
        json,
        ask,
        shell,
        debug,
        color,
        quiet,
        config,
        repos,
        rage_clean,
        unmerge,
        depclean,
        verbose,
        lib_check,
        deselect_n,
        prune,
        nodeps,
        dynamic_deps,
        ignore_built_slot_operator_deps,
        jobs,
        load_average,
    } = args;
    if clean_action {
        return Some(run_clean_pretend(RunCleanPretendArgs {
            targets: atom_args,
            root,
            config_root,
            pretend,
            json,
            ask,
            shell,
            debug,
            color,
            quiet,
            noinfo: config_features_list(config).iter().any(|t| t == "noinfo"),
            repos,
            config,
            jobs,
            load_average,
        }));
    }
    // `--rage-clean`: a fast `--unmerge` (identical `--pretend` display).
    if rage_clean {
        return Some(run_unmerge_pretend(RunUnmergePretendArgs {
            targets: atom_args,
            action: "rage-clean",
            safety_note: true,
            root,
            config_root,
            config,
            repos,
            preserve_order: false,
            clean_world: !deselect_n,
            pretend,
            json,
            ask,
            shell,
            debug,
            color,
            quiet,
            noinfo: config_features_list(config).iter().any(|t| t == "noinfo"),
            jobs,
            load_average,
            ordered: true,
            unmerge_deps: None,
        }));
    }

    // `--unmerge`/`-C`: the `@system` target support and system-profile
    // check both need the resolved config, so dispatch before the
    // ordinary resolve-graph path below.
    dispatch_removal(DispatchRemovalArgs {
        unmerge,
        atom_args,
        root,
        config_root,
        config,
        repos,
        pretend,
        json,
        ask,
        shell,
        debug,
        color,
        quiet,
        depclean,
        verbose,
        lib_check,
        deselect_n,
        prune,
        nodeps,
        dynamic_deps,
        ignore_built_slot_operator_deps,
        jobs,
        load_average,
    })
}

/// The values [`dispatch_removal`] reads from its caller.
pub(crate) struct DispatchRemovalArgs<'a> {
    pub(crate) unmerge: bool,
    pub(crate) atom_args: &'a Vec<&'a str>,
    pub(crate) root: &'a Path,
    pub(crate) config_root: &'a Path,
    pub(crate) config: &'a mut Config,
    pub(crate) repos: &'a [RepoConfig],
    pub(crate) pretend: bool,
    pub(crate) json: bool,
    pub(crate) ask: bool,
    pub(crate) shell: ShellBackend,
    pub(crate) debug: bool,
    pub(crate) color: &'a Colorizer,
    pub(crate) quiet: bool,
    pub(crate) depclean: bool,
    pub(crate) verbose: bool,
    pub(crate) lib_check: bool,
    pub(crate) deselect_n: bool,
    pub(crate) prune: bool,
    pub(crate) nodeps: bool,
    pub(crate) dynamic_deps: bool,
    pub(crate) ignore_built_slot_operator_deps: bool,
    pub(crate) jobs: usize,
    pub(crate) load_average: Option<f64>,
}

/// The removal actions: unmerge, depclean and prune.
pub(crate) fn dispatch_removal(args: DispatchRemovalArgs<'_>) -> Option<ExitCode> {
    let DispatchRemovalArgs {
        unmerge,
        atom_args,
        root,
        config_root,
        config,
        repos,
        pretend,
        json,
        ask,
        shell,
        debug,
        color,
        quiet,
        depclean,
        verbose,
        lib_check,
        deselect_n,
        prune,
        nodeps,
        dynamic_deps,
        ignore_built_slot_operator_deps,
        jobs,
        load_average,
    } = args;
    // `--nodeps` forces `--dynamic-deps` off: no dep walk to apply it to.
    // Portage: _emerge/create_depgraph_params.py; resolve_plan.rs does the
    // same for the merge path.
    let dynamic_deps = dynamic_deps && !nodeps;
    if unmerge {
        // `pretend` last: without it, `run_unmerge_pretend` really
        // removes the selected packages after the display.
        return Some(run_unmerge_pretend(RunUnmergePretendArgs {
            targets: atom_args,
            action: "unmerge",
            safety_note: true,
            root,
            config_root,
            config,
            repos,
            preserve_order: false,
            clean_world: !deselect_n,
            pretend,
            json,
            ask,
            shell,
            debug,
            color,
            quiet,
            noinfo: config_features_list(config).iter().any(|t| t == "noinfo"),
            jobs,
            load_average,
            ordered: true,
            unmerge_deps: None,
        }));
    }
    if depclean {
        return Some(run_depclean_pretend(RunDepcleanPretendArgs {
            targets: atom_args,
            root,
            config_root,
            config,
            repos,
            dynamic_deps,
            ignore_built_slot_operator_deps,
            verbose,
            lib_check,
            deselect: !deselect_n,
            pretend,
            json,
            ask,
            shell,
            debug,
            color,
            quiet,
            noinfo: config_features_list(config).iter().any(|t| t == "noinfo"),
            jobs,
            load_average,
        }));
    }
    if prune {
        if nodeps {
            return Some(run_prune_nodeps_pretend(RunPruneNodepsPretendArgs {
                targets: atom_args,
                root,
                config_root,
                pretend,
                json,
                ask,
                shell,
                debug,
                color,
                quiet,
                noinfo: config_features_list(config).iter().any(|t| t == "noinfo"),
                repos,
                config,
                jobs,
                load_average,
            }));
        }
        return Some(run_prune_pretend(RunPrunePretendArgs {
            targets: atom_args,
            root,
            config_root,
            config,
            repos,
            dynamic_deps,
            ignore_built_slot_operator_deps,
            verbose,
            lib_check,
            pretend,
            json,
            ask,
            shell,
            debug,
            color,
            quiet,
            noinfo: config_features_list(config).iter().any(|t| t == "noinfo"),
            jobs,
            load_average,
        }));
    }
    None
}
