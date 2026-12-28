//! `mrg --remote-hostname <host> --unmerge` and `--depclean`: the local action
//! selects on the client's installed state, the client removes the selection.

use std::path::Path;
use std::process::ExitCode;

use clap::ArgMatches;

use crate::color::Colorizer;
use crate::remote::*;

/// Takes `CONFIG_PROTECT` and its mask from the client's config, unless they
/// were given on the command line.
pub(crate) fn protect_from_config(ctx: &mut RemoteContext, config: &portage_profile::Config) {
    if !ctx.config_protect_explicit
        && let Some(v) = config.resolved_incremental("CONFIG_PROTECT")
        && !v.is_empty()
    {
        ctx.config_protect = v.join(" ");
    }
    if !ctx.config_protect_mask_explicit
        && let Some(v) = config.resolved_incremental("CONFIG_PROTECT_MASK")
        && !v.is_empty()
    {
        ctx.config_protect_mask = v.join(" ");
    }
}

/// Why this run cannot remove packages on the client, if it cannot.
fn refusal(
    action: &str,
    matches: &ArgMatches,
    ctx: &RemoteContext,
    atoms: &[&String],
) -> Option<String> {
    if let Some(other) = crate::mrg::actions_selected(matches).find(|a| *a != action) {
        return Some(format!("--{action} cannot be combined with --{other}"));
    }
    if matches.get_flag("remote_list_installed") {
        return Some(format!(
            "--{action} cannot be combined with --remote-list-installed"
        ));
    }
    if matches.get_flag("remote_list_ledger") {
        return Some(format!(
            "--{action} cannot be combined with --remote-list-ledger"
        ));
    }
    if ctx.binpkg.is_some() {
        return Some(format!(
            "--{action} cannot be combined with --remote-binpkg"
        ));
    }
    if matches!(ctx.vdb, ConfigPlacement::Server(_)) || !client_vdb_under_root(ctx) {
        return Some(format!(
            "--{action} needs the client's database under --remote-root, not this --remote-vdb"
        ));
    }
    if action == "unmerge" && atoms.is_empty() {
        return Some("--unmerge needs package atoms".to_string());
    }
    atoms
        .iter()
        .find(|atom| portage_dep::parse_atom(atom).is_none())
        .map(|word| format!("--{action} takes package atoms only, not {word:?}"))
}

/// The entry point of a remote `--unmerge` or `--depclean`. Only what the
/// action reads goes to the emerge codepath, so no option can point the
/// selection elsewhere.
pub fn run_remote_removal(matches: &ArgMatches, ctx: RemoteContext) -> ExitCode {
    let action = if matches.get_flag("unmerge") {
        "unmerge"
    } else {
        "depclean"
    };
    let atoms: Vec<&String> = matches
        .get_many::<String>("package")
        .into_iter()
        .flatten()
        .collect();
    if let Some(why) = refusal(action, matches, &ctx, &atoms) {
        eprintln!("mrg: {why}");
        return ExitCode::from(2);
    }
    let pretend = matches.get_flag("pretend");
    let mut argv = vec![format!("--{action}")];
    for flag in ["pretend", "ask", "quiet", "verbose"] {
        if matches.get_flag(flag) {
            argv.push(format!("--{flag}"));
        }
    }
    if let Some(color) = matches.get_one::<String>("color") {
        argv.push(format!("--color={color}"));
    }
    argv.extend(atoms.into_iter().cloned());
    run_on_client_state(ctx, pretend, &argv)
}

/// Why a remote depclean cannot be computed as a local one would, if it
/// cannot. `scanned` are the packages `--depclean-lib-check` would look at,
/// `cleanlist` everything to be removed.
pub(crate) fn depclean_refusal(
    root: &Path,
    config: &portage_profile::Config,
    scanned: &[portage_repo::InstalledPackage],
    cleanlist: &[portage_repo::InstalledPackage],
) -> Option<String> {
    // A client profile that did not resolve leaves no system set, and then
    // nothing protects the system packages.
    if config.system_packages.is_empty() {
        return Some("the client's profile gives no system packages".to_string());
    }
    if scanned.is_empty() {
        return None;
    }
    // The link-level check reads the installed files, which are on the
    // client. The vdb alone tells whether it could keep anything.
    let needed = match portage_repo::needed_elf::read_all_needed_entries(root) {
        Ok(needed) => needed,
        Err(why) => return Some(why),
    };
    let cpvs =
        |list: &[portage_repo::InstalledPackage]| list.iter().map(|p| p.cpv()).collect::<Vec<_>>();
    let (scanned, removed) = (cpvs(scanned), cpvs(cleanlist));
    let kept_needs: std::collections::HashSet<&str> = needed
        .iter()
        .filter(|(cpv, _)| !removed.contains(cpv))
        .flat_map(|(_, entries)| entries)
        .flat_map(|entry| entry.needed.iter().map(String::as_str))
        .collect();
    needed
        .iter()
        .filter(|(cpv, _)| scanned.contains(cpv))
        .find(|(_, entries)| {
            entries
                .iter()
                .any(|entry| kept_needs.contains(entry.soname.as_str()))
        })
        .map(|(cpv, _)| {
            format!(
                "{cpv} provides a library that a kept package links to and will not be \
                 preserved; a remote run cannot check this"
            )
        })
}

/// Arguments of [`remove_on_client`].
pub(crate) struct RemoveOnClientArgs<'a> {
    pub(crate) ctx: RemoteContext,
    /// `(category, package, version)` in display order.
    pub(crate) removal_list: &'a [(String, String, String)],
    pub(crate) config: &'a portage_profile::Config,
    pub(crate) pretend: bool,
    pub(crate) ask: bool,
    pub(crate) color: &'a Colorizer,
}

/// Lists the selection under `--pretend`, else unmerges it on the client.
/// The first failure stops the run, like a local unmerge.
pub(crate) fn remove_on_client(args: RemoveOnClientArgs<'_>) -> ExitCode {
    let RemoveOnClientArgs {
        mut ctx,
        removal_list,
        config,
        pretend,
        ask,
        color,
    } = args;
    if pretend {
        print_would_unmerge(removal_list);
        return ExitCode::SUCCESS;
    }
    if ask && !crate::pretend::ask_confirm(color, "Would you like to unmerge these packages?") {
        return ExitCode::from(130);
    }
    crate::pretend::clean_delay_countdown(Some(config));
    protect_from_config(&mut ctx, config);
    let keep_libs = crate::pretend::config_has_preserve_libs(config);
    let env_exports = unmerge_env_exports(config);
    let noinfo = crate::pretend::config_features_string(config)
        .split_whitespace()
        .any(|t| t == "noinfo");
    let hooks = HookSource {
        config,
        config_root: &portage_repo::config_root_from_env(),
    };
    let removed = unmerge_all(&ctx, removal_list, keep_libs, &env_exports, hooks);
    // Also after a failure: the packages before it are gone.
    let finished = run_unmerge_post_stage(&ctx, noinfo);
    match removed.and(finished) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            crate::events::remote_error(crate::events::classify_remote_error(&message), &message);
            eprintln!("emerge: {message}");
            ExitCode::from(1)
        }
    }
}

/// The resolved client config values the client removal helper reads.
pub(crate) fn unmerge_env_exports(config: &portage_profile::Config) -> String {
    let mut out = format!(
        "export FEATURES={}\n",
        sh_quote(&crate::pretend::config_features_string(config))
    );
    for key in [
        "PKGDIR",
        "DISTDIR",
        "BINPKG_FORMAT",
        "BINPKG_COMPRESS",
        "BINPKG_COMPRESS_FLAGS",
        "PORTAGE_BZIP2_COMMAND",
        "MAKEOPTS",
        "UNINSTALL_IGNORE",
        "PORTAGE_LOGDIR",
        "PORTAGE_ELOG_SYSTEM",
        "PORTAGE_ELOG_CLASSES",
        "PORTAGE_ELOG_COMMAND",
        "PORTAGE_ELOG_MAILURI",
        "PORTAGE_ELOG_MAILFROM",
        "PORTAGE_ELOG_MAILSUBJECT",
    ] {
        // An empty value counts too: `UNINSTALL_IGNORE=""` ignores nothing.
        if let Some(value) = portage_profile::env_over_config_scalar(config, key) {
            out.push_str(&format!("export {key}={}\n", sh_quote(&value)));
        }
    }
    out
}

/// The preview lines of a remote removal, one per package and then a count.
pub(crate) fn print_would_unmerge(removal_list: &[(String, String, String)]) {
    for (category, package, version) in removal_list {
        println!("would unmerge {category}/{package}-{version}");
    }
    println!("would unmerge {} package(s)", removal_list.len());
}

fn unmerge_all(
    ctx: &RemoteContext,
    removal_list: &[(String, String, String)],
    keep_libs: bool,
    env_exports: &str,
    hooks: HookSource<'_>,
) -> Result<(), String> {
    let control_dir = control_dir();
    let control = control_dir.as_deref();
    ensure_client_binary(ctx, control)?;
    // The selection was made on the moved state: move the client first.
    if let Some(moves) = &ctx.moves {
        carry_out_moves(ctx, control, moves)?;
    }
    for (category, package, version) in removal_list {
        let pf = format!("{package}-{version}");
        let cpv = format!("{category}/{pf}");
        let removed = run_unmerge_stage(RunUnmergeStageArgs {
            ctx,
            control,
            category,
            package,
            pf: &pf,
            keep_libs,
            env_exports,
            hooks,
        })
        .and_then(|unmerged| {
            deselect_on_client(ctx, control, category, package)?;
            Ok(unmerged)
        });
        match removed {
            Ok(unmerged) => {
                if unmerged {
                    println!(">>> Remote unmerged {cpv}");
                }
                crate::events::remote_unit(&cpv, "unmerge", "unmerged");
            }
            Err(message) => {
                println!("!!! Remote {cpv}: unmerge failed");
                crate::events::remote_unit(&cpv, "unmerge", "failed");
                return Err(message);
            }
        }
    }
    Ok(())
}

/// Runs the after-removal info-dir regeneration and preserved-libs notice on
/// the client.
fn run_unmerge_post_stage(ctx: &RemoteContext, noinfo: bool) -> Result<(), String> {
    let control_dir = control_dir();
    let control = control_dir.as_deref();
    let script = format!(
        "{} __helper remote-unmerge-post {} {}\n",
        sh_quote(client_bin_abs(ctx)?),
        sh_quote(&ctx.root),
        if noinfo { "1" } else { "0" },
    );
    let output = run_script_stdin(ctx, control, &script)?;
    print!("{}", String::from_utf8_lossy(&output.stdout));
    eprint!("{}", String::from_utf8_lossy(&output.stderr));
    if output.status.success() {
        Ok(())
    } else {
        Err(format!(
            "mrg: the removal post-step on {} failed (exit {})",
            ctx.hostname,
            output.status.code().unwrap_or(-1)
        ))
    }
}

/// `__helper remote-unmerge <root> <category> <package> <pf> <keep-libs>`,
/// run on the client. Returns the exit code.
pub(crate) fn run_remote_unmerge_helper(argv: &[std::ffi::OsString]) -> i32 {
    let words: Vec<String> = argv
        .iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    let [root, category, package, pf, keep_libs] = words.as_slice() else {
        eprintln!("portuale: remote-unmerge: missing arguments");
        return 2;
    };
    let root = Path::new(root);
    crate::elog::log_below(root);
    let features = std::env::var("FEATURES").unwrap_or_default();
    let shell = crate::ebuild_phases::ShellBackend::default();
    let mut options = crate::ebuild_merge::MergeOptions::from_env(shell, false);
    options.resolved_config = shipped_hook_config().map(std::sync::Arc::new);
    options.config_protect = std::env::var("CONFIG_PROTECT").unwrap_or_default();
    options.config_protect_mask = std::env::var("CONFIG_PROTECT_MASK").unwrap_or_default();
    options.set_resolved_features(&features);
    options.preserve_libs = keep_libs == "1";
    let backup = features
        .split_whitespace()
        .any(|t| t == "unmerge-backup")
        .then(|| crate::pretend::package_options_from_env(shell, false, Some(&features), None));
    let portage_tmpdir = std::env::var_os("PORTAGE_TMPDIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| root.join("var/tmp"));
    let scratch = portage_tmpdir.join("portage").join("_unmerge_src");
    let result =
        crate::ebuild_merge::unmerge_one_installed(crate::ebuild_merge::UnmergeOneInstalledArgs {
            root,
            category,
            package,
            pf,
            also_keep: &[],
            scratch_dir: &scratch,
            portage_tmpdir: &portage_tmpdir,
            options: &options,
            backup: backup.as_ref(),
            is_replacement: false,
            replaced_by_version: None,
            replacement_preserved: &std::collections::BTreeMap::new(),
            replacement_needed: &[],
            deferred_delete: None,
        });
    match result {
        Ok(()) => {
            crate::elog::flush_echo_summary(&Colorizer::new(false));
            0
        }
        Err(e) => {
            eprintln!("portuale: remote-unmerge: {e}");
            1
        }
    }
}

/// `__helper remote-unmerge-post <root> <noinfo>`, run on the client.
/// Returns the exit code.
pub(crate) fn run_remote_unmerge_post_helper(argv: &[std::ffi::OsString]) -> i32 {
    let words: Vec<String> = argv
        .iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    let [root, noinfo] = words.as_slice() else {
        eprintln!("portuale: remote-unmerge-post: missing arguments");
        return 2;
    };
    let root = Path::new(root);
    let color = Colorizer::new(false);
    if let Err(e) = crate::info_files::post_merge_info_update(root, &color, false, noinfo == "1") {
        eprintln!("emerge: {e}");
        return 1;
    }
    crate::preserved_libs::show_preserved_libs_notice(root, &color, false, false);
    0
}

/// Drops the removed package from the client's world file.
fn deselect_on_client(
    ctx: &RemoteContext,
    control: Option<&Path>,
    category: &str,
    package: &str,
) -> Result<(), String> {
    let words = [
        client_bin_abs(ctx)?,
        "__helper",
        "deselect-world",
        &ctx.root,
        category,
        package,
    ];
    let script = words.map(sh_quote).join(" ") + "\n";
    let output = run_script_stdin(ctx, control, &script)?;
    if output.status.success() {
        return Ok(());
    }
    Err(format!(
        "mrg: updating the world file on {} for {category}/{package} failed: {}",
        ctx.hostname,
        String::from_utf8_lossy(&output.stderr).trim()
    ))
}

/// `__helper deselect-world <root> <category> <package>`, run on the client.
/// Returns the exit code.
pub(crate) fn run_deselect_helper(argv: &[std::ffi::OsString]) -> i32 {
    let words: Vec<_> = argv.iter().map(|a| a.to_string_lossy()).collect();
    let [root, category, package] = words.as_slice() else {
        eprintln!("portuale: deselect-world: expected <root> <category> <package>");
        return 2;
    };
    match crate::pretend::deselect_from_world(Path::new(root.as_ref()), category, package) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("portuale: deselect-world: {e}");
            1
        }
    }
}
