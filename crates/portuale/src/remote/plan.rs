//! The remote entry points: resolve, plan, and run each unit.

use crate::remote::*;

/// mrg entry point for remote mode: `--remote-binpkg` runs the
/// single-file flow, target atoms run the resolve flow (which enforces
/// `--getbinpkgonly`). `--pretend` skips this and goes straight to
/// `run_remote_resolve`.
pub fn run_remote_cli(matches: &ArgMatches, ctx: RemoteContext, argv: Vec<String>) -> ExitCode {
    let json = matches.get_flag("json");
    if matches.get_flag("remote_list_ledger") {
        let both = matches
            .get_flag("remote_list_installed")
            .then(|| "--remote-list-installed".to_string());
        if let Some(other) = both.or_else(|| not_with_a_listing(matches, &ctx)) {
            eprintln!("mrg: --remote-list-ledger cannot be combined with {other}");
            return ExitCode::from(2);
        }
        return run_list_ledger(&ctx);
    }
    if matches.get_flag("remote_list_installed") {
        if let Some(other) = not_with_a_listing(matches, &ctx) {
            eprintln!("mrg: --remote-list-installed cannot be combined with {other}");
            return ExitCode::from(2);
        }
        return run_list_installed(&ctx);
    }
    if ctx.binpkg.is_some() {
        if matches.get_many::<String>("package").is_some() {
            eprintln!("mrg: --remote-binpkg cannot be combined with target atoms");
            return ExitCode::from(2);
        }
        // The `--json` contract covers the preflight-only report; the
        // trial path keeps text output even with the flag.
        return run_remote(&ctx, false);
    }
    // No binpkg and no atoms: the slice-1 preflight-only run (no payload,
    // no resolve) -- `--getbinpkgonly` is only forced once targets exist.
    if matches.get_many::<String>("package").is_none() {
        return run_remote(&ctx, json);
    }
    run_remote_resolve(matches, ctx, argv)
}

/// What a listing was asked to run with, if anything.
fn not_with_a_listing(matches: &ArgMatches, ctx: &RemoteContext) -> Option<String> {
    if matches.get_many::<String>("package").is_some() {
        return Some("target atoms".to_string());
    }
    if ctx.binpkg.is_some() {
        return Some("--remote-binpkg".to_string());
    }
    if let Some(action) = crate::mrg::actions_selected(matches).next() {
        return Some(format!("--{action}"));
    }
    ["pretend", "update", "deep", "newuse", "oneshot"]
        .into_iter()
        .find(|id| matches.value_source(id) == Some(clap::parser::ValueSource::CommandLine))
        .map(|id| format!("--{}", id.replace('_', "-")))
}

// --- Resolve-path support ----------------------------------------------------------

/// The installed listing: read the placed VDB (pulled once for the
/// client, directly for a server tree) and print one JSON array. Reads
/// only: no preflight, no client binary, no ledger, no `PKGDIR` write.
fn run_list_installed(ctx: &RemoteContext) -> ExitCode {
    let control_dir = control_dir();
    let control = control_dir.as_deref();
    match load_installed_list(ctx, control) {
        Ok((list, _guard)) => {
            println!("{}", installed_list_json(&list));
            ExitCode::from(0)
        }
        Err(message) => {
            eprintln!("{message}");
            ExitCode::from(1)
        }
    }
}

/// The ledger listing: read the client's ledger and print one JSON array.
/// Reads only: no preflight and no client binary.
fn run_list_ledger(ctx: &RemoteContext) -> ExitCode {
    let control_dir = control_dir();
    match read_client_ledger(ctx, control_dir.as_deref()) {
        Ok(text) => {
            let (json, warnings) = ledger_json(&text);
            for warning in warnings {
                eprintln!("{warning}");
            }
            println!("{json}");
            ExitCode::from(0)
        }
        Err(message) => {
            eprintln!("{message}");
            ExitCode::from(1)
        }
    }
}

/// Repo position for one merged entry: `(repo name, commit hash)` from
/// the repo checkout the entry resolved from (`unknown` when the repo is
/// not git or git is unavailable).
pub(crate) fn repo_position(
    repos: &[portage_repo::RepoConfig],
    repo_name: &Option<String>,
) -> (String, String) {
    let name = repo_name
        .clone()
        .unwrap_or_else(|| "__unknown__".to_string());
    let commit = repos
        .iter()
        .find(|repo| repo.name == name)
        .and_then(|repo| {
            std::process::Command::new("git")
                .args(["-C"])
                .arg(&repo.location)
                .args(["rev-parse", "HEAD"])
                .output()
                .ok()
                .filter(|out| out.status.success())
                .and_then(|out| String::from_utf8(out.stdout).ok())
                .map(|hash| hash.trim().to_string())
                .filter(|hash| !hash.is_empty())
        })
        .unwrap_or_else(|| "unknown".to_string());
    (name, commit)
}

/// mrg atoms-mode entry point: enforce `--getbinpkgonly`, place
/// `/etc/portage`, hand the resolve to `pretend::run` with the remote
/// execution published (under `--pretend`: print `Remote: <host>` first;
/// the pretend path then runs the read-only gates and stops). Exit 2 = usage error, else pretend's own code.
pub fn run_remote_resolve(matches: &ArgMatches, ctx: RemoteContext, argv: Vec<String>) -> ExitCode {
    if !matches.get_flag("getbinpkgonly") {
        eprintln!("mrg: remote execution requires --getbinpkgonly (no source build on client)");
        return ExitCode::from(2);
    }
    if matches.get_flag("buildpkgonly") {
        eprintln!(
            "mrg: --remote-* cannot be combined with --buildpkgonly (remote runs install, not build)"
        );
        return ExitCode::from(2);
    }
    if let Some(action) = crate::mrg::action_selected(matches) {
        eprintln!(
            "mrg: --remote-hostname cannot be combined with --{action} (remote runs install, not actions)"
        );
        return ExitCode::from(2);
    }
    run_on_client_state(ctx, matches.get_flag("pretend"), &argv)
}

/// Checks the client, places its config and installed state, and runs the
/// emerge codepath on them with the remote execution published.
pub(crate) fn run_on_client_state(
    mut ctx: RemoteContext,
    pretend: bool,
    argv: &[String],
) -> ExitCode {
    let control_dir = control_dir();
    let control = control_dir.as_deref();
    // Fail-early: client sanity before resolving.
    let (values, bin) = match run_preflight_inner(&ctx, control, false) {
        Ok(pair) => pair,
        Err(error) => {
            crate::events::remote_error(
                crate::events::classify_remote_error(error.message()),
                error.message(),
            );
            eprintln!("{}", error.message());
            return ExitCode::from(1);
        }
    };
    let mut outcome = evaluate_preflight(&ctx, &values);
    // Binary gates (read-only): the plan rides the handoff into
    // `run_remote_plan`, which installs only when units ship. Local
    // transport without the override skips the gates and keeps
    // `current_exe()`.
    match bin {
        Some(pre) => {
            let override_given = ctx.portuale_dir.is_some();
            let (plan, mut bin_failures, bin_notes) =
                evaluate_bin_gates(&values, &pre, override_given);
            outcome.failures.append(&mut bin_failures);
            for note in bin_notes {
                outcome.warnings.push(note);
            }
            ctx.bin_plan = plan;
        }
        None => {
            ctx.bin_plan = ClientBinPlan::Local(crate::self_exe::self_exe().display().to_string());
        }
    }
    let first_contact =
        ctx.strict_host_key_checking == StrictHostKeyChecking::AcceptNew && is_first_contact(&ctx);
    for check in &outcome.checks {
        crate::events::remote_preflight(check.name, check.ok, &check.detail);
    }
    if !outcome.failures.is_empty() {
        for failure in &outcome.failures {
            crate::events::remote_error(crate::events::classify_remote_error(failure), failure);
        }
        return print_preflight_report(PrintPreflightReportArgs {
            ctx: &ctx,
            checks: &outcome.checks,
            failures: &outcome.failures,
            warnings: &outcome.warnings,
            first_contact,
            json: false,
        });
    }
    // No failures are left, so the returned code is always success.
    let _ = print_preflight_report(PrintPreflightReportArgs {
        ctx: &ctx,
        checks: &outcome.checks,
        failures: &outcome.failures,
        warnings: &outcome.warnings,
        first_contact,
        json: false,
    });
    // Place etc-portage for the resolve; `_placed` stays alive across
    // it and its temp pull is removed best-effort on drop.
    let _placed = match place_config_root(&ctx, control) {
        Ok(placed) => placed,
        Err(message) => {
            crate::events::remote_error(crate::events::classify_remote_error(&message), &message);
            eprintln!("{message}");
            return ExitCode::from(1);
        }
    };
    // Installed state comes from the client, never the server's `ROOT`.
    let _client = match place_client_root(&mut ctx, control) {
        Ok(client) => client,
        Err(message) => {
            crate::events::remote_error(crate::events::classify_remote_error(&message), &message);
            eprintln!("{message}");
            return ExitCode::from(1);
        }
    };
    // A `--pretend` preview names the client first; the pretend path takes
    // the published exec after the rows to run the read-only gates.
    if pretend {
        println!("Remote: {}", ctx.hostname);
    }
    set_remote_exec(ctx);
    let code = crate::pretend::run(argv);
    // Defensive: the dispatch site takes the handoff, but an early return
    // (resolve error, unexpected action) must not leak it in-process.
    let _ = take_remote_exec();
    code
}

/// BFS-drop the transitive dependents of a failed package (Portage
/// `_calc_resume_list`): every skipped cp records the failed cpv that
/// doomed it, for the `skipped (… failed)` trailer.
pub(crate) fn drop_dependents(
    dependents: &std::collections::HashMap<(String, String), Vec<(String, String)>>,
    skip: &mut std::collections::HashMap<(String, String), String>,
    failed_cp: (String, String),
    failed_cpv: &str,
) {
    let mut queue = vec![failed_cp];
    while let Some(x) = queue.pop() {
        if let Some(deps) = dependents.get(&x) {
            for p in deps {
                if skip.insert(p.clone(), failed_cpv.to_string()).is_none() {
                    queue.push(p.clone());
                }
            }
        }
    }
}

/// Arguments of [`run_remote_plan`].
pub(crate) struct RunRemotePlanArgs<'a> {
    pub(crate) entries: &'a [portage_repo::GraphEntry],
    pub(crate) config: &'a portage_profile::Config,
    pub(crate) repos: &'a [portage_repo::RepoConfig],
    pub(crate) root: &'a std::path::Path,
    pub(crate) pkgdir: &'a std::path::Path,
    pub(crate) portage_tmpdir: &'a std::path::Path,
    pub(crate) ctx: &'a RemoteContext,
    pub(crate) keep_going: bool,
    /// Told what merged, to record it on the client.
    pub(crate) world: &'a mut ClientWorld,
}

/// The read-only stages every remote plan passes before anything ships,
/// shared by the real run and the `--pretend` preview: the phase-runtime
/// check, the client vdb shadow and the strict ledger gate. Returns the
/// shadow and the server ledger base the units then use.
fn run_readonly_gates(
    entries: &[portage_repo::GraphEntry],
    ctx: &RemoteContext,
    control: Option<&std::path::Path>,
    pkgdir: &std::path::Path,
) -> Result<(VdbShadow, std::path::PathBuf), String> {
    use portage_repo::PretendOutcome;
    // Every shipped unit carries the vendored phase runtime, so a binary
    // that cannot find it fails here -- before the vdb shadow, the ledger
    // gate, any ssh and any write -- instead of panicking after the plan.
    if entries.iter().any(|e| {
        !matches!(
            e.outcome,
            PretendOutcome::AlreadyInstalled { .. } | PretendOutcome::NoVisibleCandidate
        )
    }) {
        crate::ebuild_phases::require_phase_runtime().map_err(crate::events::remote_fail)?;
    }
    // A server-side vdb leaves the client no vdb to unmerge from, so a plan
    // with an `[uninstall]` row is refused before anything ships.
    if matches!(ctx.vdb, ConfigPlacement::Server(_)) {
        let rows: Vec<String> = entries
            .iter()
            .filter_map(|e| match &e.outcome {
                PretendOutcome::Uninstall { version } => {
                    Some(format!("{}/{}-{version}", e.category, e.package))
                }
                _ => None,
            })
            .collect();
        if !rows.is_empty() {
            return Err(format!(
                "the plan unmerges {} but --remote-vdb=server: keeps no client vdb to unmerge \
                 from; rerun with --remote-vdb=client: or unmerge it on the server",
                rows.join(" ")
            ));
        }
    }
    if ctx.moves.is_some() {
        check_moves_reach_vdb(ctx)?;
    }
    // Vdb shadow for the pre-ship pre-check: pulled once for client
    // placement, read directly for server placement.
    let shadow = load_vdb_shadow(ctx, control).map_err(crate::events::remote_fail)?;
    if matches!(ctx.vdb, ConfigPlacement::Server(_)) {
        println!(
            "mrg: note: --remote-vdb is server-side: client merges run stateless (no old hooks, fail-closed collisions)"
        );
    }
    // Server ledger base: `--remote-ledger-dir` wins, else the placed
    // config's own `<PKGDIR>/remote-ledger`.
    let server_ledger_base: std::path::PathBuf = match &ctx.ledger_dir {
        Some(dir) => std::path::PathBuf::from(dir),
        None => pkgdir.join("remote-ledger"),
    };
    // Strict-mode provenance gate: fail early, before anything ships,
    // when the client and server ledger record disagree.
    if ctx.require_ledger_match {
        check_ledger_match(ctx, control, &server_ledger_base)?;
    }
    Ok((shadow, server_ledger_base))
}

/// Whether a merge outcome puts a unit on the client.
fn ships(outcome: &portage_repo::PretendOutcome) -> bool {
    use portage_repo::PretendOutcome;
    matches!(
        outcome,
        PretendOutcome::New { .. }
            | PretendOutcome::Reinstall { .. }
            | PretendOutcome::Upgrade { .. }
            | PretendOutcome::Downgrade { .. }
    )
}

/// The `--pretend` tail of a remote run, after the rows are printed: the
/// binary-plan check and the read-only gates a real run starts with,
/// then `would ship N unit(s)`. Never installs the client binary,
/// writes a ledger or ships. `Some(code)` is a failure with the real
/// run's exit code; `None` is a clean preview. Without a published
/// remote execution it does nothing.
pub(crate) fn pretend_remote_tail(
    entries: &[portage_repo::GraphEntry],
    config: &portage_profile::Config,
) -> Option<ExitCode> {
    let ctx = peek_remote_exec()?;
    let code = pretend_remote_preview(entries, &ctx, std::path::Path::new(&config.pkgdir));
    (code != ExitCode::SUCCESS).then_some(code)
}

/// [`pretend_remote_tail`] for an explicit context.
pub(crate) fn pretend_remote_preview(
    entries: &[portage_repo::GraphEntry],
    ctx: &RemoteContext,
    pkgdir: &std::path::Path,
) -> ExitCode {
    if let Err(e) = check_binary_plan(entries) {
        eprintln!("emerge: {e}");
        return ExitCode::from(2);
    }
    let control_dir = control_dir();
    if let Err(e) = run_readonly_gates(entries, ctx, control_dir.as_deref(), pkgdir) {
        eprintln!("emerge: {e}");
        return ExitCode::from(1);
    }
    let units = entries.iter().filter(|e| ships(&e.outcome)).count();
    println!("would ship {units} unit(s)");
    ExitCode::SUCCESS
}

/// One resolved binary plan, executed remotely entry by entry in merge
/// order (sequential). Report is per-unit trailers plus a closing
/// `>>> Remote summary: …` line. Without `--keep-going` the first unit
/// error aborts the plan; with it, the error fails just that unit and
/// BFS-drops its transitive dependents, merging the rest.
/// `AlreadyInstalled` stays a silent no-op like the local plan; an
/// `[uninstall]` row unmerges its package on the client at its place. Anything
/// else non-`Binary` cannot occur (`check_binary_plan` gates first) and
/// fails loudly.
pub(crate) fn run_remote_plan(args: RunRemotePlanArgs<'_>) -> Result<(), String> {
    let RunRemotePlanArgs {
        entries,
        config,
        repos,
        root,
        pkgdir,
        portage_tmpdir,
        ctx,
        keep_going,
        world,
    } = args;
    use portage_repo::PretendOutcome;
    use std::collections::HashMap;
    let control_dir = control_dir();
    let control = control_dir.as_deref();
    let (shadow, server_ledger_base) = run_readonly_gates(entries, ctx, control, pkgdir)?;
    // cp -> the cps that depend on it (each entry's own `required_by`).
    let dependents: HashMap<(String, String), Vec<(String, String)>> = entries
        .iter()
        .map(|e| {
            (
                (e.category.clone(), e.package.clone()),
                e.required_by.clone(),
            )
        })
        .collect();
    // Skipped cp -> the failed cpv that doomed it (for the trailer).
    let mut skip: HashMap<(String, String), String> = HashMap::new();
    let mut failures: Vec<(String, String)> = Vec::new();
    let mut skipped: Vec<String> = Vec::new();
    let mut merged: u32 = 0;
    // The placed config's resolved `INSTALL_MASK` + the `no{man,info,doc}`
    // fold, through the same resolver the local merge uses -- so a remote
    // merge masks exactly what a local one would.
    let (install_mask, install_mask_prunes_usr_share) = crate::pretend::config_install_mask(config);
    // The same placed config's resolved `FEATURES` list rides every
    // unit's regen postinst run, so the vdb env carries the merge-time
    // features, not the binpkg's build-time ones.
    let regen_features = crate::pretend::config_features_string(config);
    // The same placed config's resolved `PORTAGE_BZIP2_COMMAND` rides the
    // regen install too, so the scrubbed vdb env records the client's
    // configured compressor.
    let regen_bzip2 = crate::pretend::config_bzip2_command(config);
    let unmerge_env = unmerge_env_exports(config);
    let config_root = portage_repo::config_root_from_env();
    // Client-binary install (a client mutation, so after the read-only
    // stages): one stage per invocation, only when at least one unit
    // ships. `--pretend` never reaches here.
    if ctx.moves.is_some()
        || entries
            .iter()
            .any(|e| ships(&e.outcome) || crate::emerge_build::is_uninstall(e))
    {
        ensure_client_binary(ctx, control).map_err(crate::events::remote_fail)?;
        world.binary_ready = true;
    }
    // The plan was made on the moved state: move the client first.
    if let Some(moves) = &ctx.moves {
        carry_out_moves(ctx, control, moves).map_err(crate::events::remote_fail)?;
    }
    // Packages whose merge failed or was dropped: an `[uninstall]` row
    // that follows one of them stays undone.
    let mut gone: std::collections::HashSet<(String, String)> = std::collections::HashSet::new();
    for entry in entries {
        if let PretendOutcome::Uninstall { version } = &entry.outcome {
            let pf = format!("{}-{version}", entry.package);
            let cpv = format!("{}/{pf}", entry.category);
            let is_gone = |p: &(String, String)| gone.contains(p) || skip.contains_key(p);
            if crate::emerge_build::uninstall_waits_on_gone(entry, is_gone) {
                println!(">>> Remote {cpv}: unmerge skipped (a package it follows did not merge)");
                crate::events::remote_unit(&cpv, "unmerge", "skipped");
                continue;
            }
            match run_unmerge_stage(RunUnmergeStageArgs {
                ctx,
                control,
                category: &entry.category,
                package: &entry.package,
                pf: &pf,
                keep_libs: false,
                env_exports: &unmerge_env,
                hooks: HookSource {
                    config,
                    config_root: &config_root,
                },
            }) {
                Ok(unmerged) => {
                    if unmerged {
                        println!(">>> Remote unmerged {cpv}");
                    }
                    crate::events::remote_unit(&cpv, "unmerge", "unmerged");
                }
                Err(message) => {
                    println!("!!! Remote {cpv}: unmerge failed");
                    crate::events::remote_unit(&cpv, "unmerge", "failed");
                    crate::events::remote_error(
                        crate::events::classify_remote_error(&message),
                        &message,
                    );
                    if !keep_going {
                        return Err(message);
                    }
                    failures.push((cpv, message));
                }
            }
            continue;
        }
        let version = match &entry.outcome {
            PretendOutcome::AlreadyInstalled { .. } | PretendOutcome::Uninstall { .. } => continue,
            PretendOutcome::New { version } | PretendOutcome::Reinstall { version, .. } => {
                version.clone()
            }
            PretendOutcome::Upgrade { to, .. } | PretendOutcome::Downgrade { to, .. } => to.clone(),
            PretendOutcome::NoVisibleCandidate => {
                let message = format!(
                    "no binary package available for {}/{}",
                    entry.category, entry.package
                );
                crate::events::remote_error(
                    crate::events::classify_remote_error(&message),
                    &message,
                );
                return Err(message);
            }
        };
        let cpv = format!("{}/{}-{version}", entry.category, entry.package);
        let cp = (entry.category.clone(), entry.package.clone());
        if let Some(culprit) = skip.get(&cp) {
            skipped.push(cpv.clone());
            println!(">>> Remote {cpv}: skipped ({culprit} failed)");
            crate::events::remote_unit(&cpv, "merge", &format!("skipped:{culprit}"));
            continue;
        }
        let is_gone = |p: &(String, String)| gone.contains(p) || skip.contains_key(p);
        if let Some(blocker) = crate::emerge_build::blocker_left_standing(entry, entries, is_gone) {
            let blocked = crate::emerge_build::blocked_cpv(blocker);
            skipped.push(cpv.clone());
            println!(">>> Remote {cpv}: skipped (it blocks {blocked}, which stays installed)");
            crate::events::remote_unit(&cpv, "merge", &format!("skipped:{blocked}"));
            gone.insert(cp.clone());
            drop_dependents(&dependents, &mut skip, cp, &cpv);
            continue;
        }
        let unit = run_one_remote_unit(RunOneRemoteUnitArgs {
            entry,
            version: &version,
            cpv: &cpv,
            config,
            repos,
            root,
            pkgdir,
            ctx,
            control,
            shadow: &shadow,
            server_ledger_base: &server_ledger_base,
            install_mask: &install_mask,
            install_mask_prunes_usr_share,
            regen_features: Some(&regen_features),
            regen_bzip2: Some(&regen_bzip2),
            world: &mut *world,
        });
        match unit {
            Ok(()) => {
                // The flow's own `>>> Remote merged <cpv>` line is this
                // unit's trailer; only failed/skipped need plan-level ones.
                crate::events::remote_unit(&cpv, "merge", "merged");
                merged += 1;
            }
            Err(message) => {
                let short = message.lines().next().unwrap_or(&message).to_string();
                println!("!!! Remote {cpv}: failed: {short}");
                crate::events::remote_unit(&cpv, "merge", "failed");
                crate::events::remote_error(
                    crate::events::classify_remote_error(&message),
                    &message,
                );
                if !keep_going {
                    return Err(message);
                }
                failures.push((cpv.clone(), message));
                gone.insert(cp.clone());
                drop_dependents(&dependents, &mut skip, cp, &cpv);
            }
        }
    }
    println!(
        ">>> Remote summary: {merged} merged, {} failed, {} skipped",
        failures.len(),
        skipped.len()
    );
    crate::events::remote_summary(
        u64::from(merged),
        failures.len() as u64,
        skipped.len() as u64,
    );
    let _ = portage_tmpdir;
    if failures.is_empty() && !world.postinst_failed {
        return Ok(());
    }
    if failures.is_empty() {
        return Err("Remote plan finished with a failed pkg_postinst".to_string());
    }
    let mut msg = format!(
        "Remote plan finished with {} failed unit(s) (--keep-going):\n{}",
        failures.len(),
        failures
            .iter()
            .map(|(cpv, e)| format!("  {cpv}: {}", e.lines().next().unwrap_or(e)))
            .collect::<Vec<_>>()
            .join("\n")
    );
    if !skipped.is_empty() {
        msg.push_str(&format!(
            "\n{} dependent package(s) not merged:\n{}",
            skipped.len(),
            skipped
                .iter()
                .map(|s| format!("  {s}"))
                .collect::<Vec<_>>()
                .join("\n")
        ));
    }
    Err(msg)
}

/// Arguments of [`run_one_remote_unit`].
pub(crate) struct RunOneRemoteUnitArgs<'a> {
    pub(crate) entry: &'a portage_repo::GraphEntry,
    pub(crate) version: &'a str,
    pub(crate) cpv: &'a str,
    pub(crate) config: &'a portage_profile::Config,
    pub(crate) repos: &'a [portage_repo::RepoConfig],
    pub(crate) root: &'a std::path::Path,
    pub(crate) pkgdir: &'a std::path::Path,
    pub(crate) ctx: &'a RemoteContext,
    pub(crate) control: Option<&'a std::path::Path>,
    pub(crate) shadow: &'a VdbShadow,
    pub(crate) server_ledger_base: &'a std::path::Path,
    pub(crate) install_mask: &'a str,
    pub(crate) install_mask_prunes_usr_share: bool,
    pub(crate) regen_features: Option<&'a str>,
    pub(crate) regen_bzip2: Option<&'a str>,
    pub(crate) world: &'a mut ClientWorld,
}

/// One merge-bound plan entry end to end: locate the binpkg (binhost
/// download or local `$PKGDIR`), run it through the client
/// (bundle → unpack → phases → merge → postinst, shadow pre-check
/// before anything ships), then record the server ledger. `Err` is the
/// unit's failure; the caller decides abort vs. keep-going.
pub(crate) fn run_one_remote_unit(args: RunOneRemoteUnitArgs<'_>) -> Result<(), String> {
    let RunOneRemoteUnitArgs {
        entry,
        version,
        cpv,
        config,
        repos,
        root,
        pkgdir,
        ctx,
        control,
        shadow,
        server_ledger_base,
        install_mask,
        install_mask_prunes_usr_share,
        regen_features,
        regen_bzip2,
        world,
    } = args;
    let binpkg_path = if entry.remote_binary {
        let (binrepo, record) =
            portage_repo::find_remote_binpkg_instance(portage_repo::FindRemoteBinpkgInstanceArgs {
                binrepos: &config.binrepos,
                root,
                category: &entry.category,
                package: &entry.package,
                version,
                build: portage_repo::BinaryBuild::of_entry(entry),
            })
            .ok_or_else(|| {
                format!(
                    "{}/{}-{version}: not found in any binhost `Packages` index",
                    entry.category, entry.package
                )
            })?;
        crate::emerge_getbinpkg::download_and_verify(
            crate::emerge_getbinpkg::DownloadAndVerifyArgs {
                sync_uri: &binrepo.sync_uri,
                record: &record,
                category: &entry.category,
                package: &entry.package,
                version,
                pkgdir: &crate::emerge_getbinpkg::binrepo_download_dir(
                    config,
                    binrepo,
                    &crate::emerge_getbinpkg::eprefix_from_env(),
                    pkgdir,
                ),
                config,
            },
        )
        .map_err(|e| e.to_string())?
    } else {
        crate::emerge_getbinpkg::resolve_local_binpkg(
            pkgdir,
            &entry.category,
            &entry.package,
            version,
            entry.build_id.as_deref(),
        )
        .ok_or_else(|| {
            format!(
                "{}/{}-{version}: no binpkg file under {}",
                entry.category,
                entry.package,
                pkgdir.display()
            )
        })?
    };
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|t| t.as_secs())
        .unwrap_or(0);
    let (repo, commit) = repo_position(repos, &entry.repo_name);
    let ledger_entry = LedgerEntry {
        ts,
        repo,
        commit,
        cpv: cpv.to_string(),
    };
    let ledger = LedgerSpec {
        file: client_ledger_file(ctx),
        line: ledger_entry.line(),
    };
    let postinst_ok = run_binpkg_flow(RunBinpkgFlowArgs {
        ctx,
        control,
        binpkg_path: &binpkg_path,
        ledger: Some(&ledger),
        repo_override: Some(&ledger_entry.repo),
        shadow: Some(shadow),
        install_mask,
        install_mask_prunes_usr_share,
        regen_features,
        regen_bzip2,
        hooks: HookSource {
            config,
            config_root: &portage_repo::config_root_from_env(),
        },
    })?;
    // As locally, a failed `pkg_postinst` records no world entry.
    if postinst_ok {
        world.unit_merged(entry);
    } else {
        world.postinst_failed = true;
    }
    record_server_ledger(server_ledger_base, &ctx.hostname, &ledger_entry)?;
    Ok(())
}

/// Entry point: connect, preflight, report. Exit 0 = every hard gate
/// passed; 1 = a gate failed; 255 = the client is unreachable, but only on
/// the preflight-only run (`ctx.binpkg.is_none()`). A real run
/// (`--remote-binpkg`, resolve) keeps exit 1 on an unreachable client.
/// With `--json` (preflight-only): the single preflight object on stdout,
/// nothing else there. With `--remote-binpkg`: preflight, then bundle,
/// stream, unpack and verify one explicit binpkg file.
pub fn run_remote(ctx: &RemoteContext, json: bool) -> ExitCode {
    // The `--json` contract covers the preflight-only report; the trial
    // path keeps text output even with the flag.
    let json = json && ctx.binpkg.is_none();
    // An explicit `--remote-binpkg` bundles the phase runtime into the
    // unit, so a binary with no runtime fails here, with one message,
    // before the first connection -- not after the preflight.
    if ctx.binpkg.is_some()
        && let Err(message) = crate::ebuild_phases::require_phase_runtime()
    {
        let message = format!("mrg: {message}");
        crate::events::remote_error(crate::events::classify_remote_error(&message), &message);
        eprintln!("{message}");
        return ExitCode::from(1);
    }
    let control_dir = control_dir();
    let control = control_dir.as_deref();
    // Before the first connection: afterwards the key is present even on
    // first contact, so this decision cannot be made later.
    let first_contact =
        ctx.strict_host_key_checking == StrictHostKeyChecking::AcceptNew && is_first_contact(ctx);
    let (values, bin) = match run_preflight_inner(ctx, control, json) {
        Ok(pair) => pair,
        Err(PreflightError::Unreachable(message)) => {
            crate::events::remote_error(crate::events::classify_remote_error(&message), &message);
            if ctx.binpkg.is_none() {
                if json {
                    println!(
                        "{}",
                        preflight_json(PreflightJsonArgs {
                            hostname: &ctx.hostname,
                            checks: &[],
                            ok: false,
                            unreachable: true,
                        })
                    );
                }
                eprintln!("{message}");
                return ExitCode::from(255);
            }
            eprintln!("{message}");
            return ExitCode::from(1);
        }
        Err(PreflightError::Failed(message)) => {
            crate::events::remote_error(crate::events::classify_remote_error(&message), &message);
            eprintln!("{message}");
            return ExitCode::from(1);
        }
    };
    let mut outcome = evaluate_preflight(ctx, &values);
    // The trial path ships one unit, so it enforces the binary gates
    // like the resolve path; the preflight-only run ships nothing and
    // skips them (like `--pretend`, which installs nothing).
    let mut ctx = ctx.clone();
    if ctx.binpkg.is_some() {
        match bin {
            Some(pre) => {
                let override_given = ctx.portuale_dir.is_some();
                let (plan, mut bin_failures, bin_notes) =
                    evaluate_bin_gates(&values, &pre, override_given);
                outcome.failures.append(&mut bin_failures);
                for note in bin_notes {
                    outcome.warnings.push(note);
                }
                ctx.bin_plan = plan;
            }
            None => {
                ctx.bin_plan =
                    ClientBinPlan::Local(crate::self_exe::self_exe().display().to_string());
            }
        }
    }
    if !outcome.failures.is_empty() {
        for check in &outcome.checks {
            crate::events::remote_preflight(check.name, check.ok, &check.detail);
        }
        for failure in &outcome.failures {
            crate::events::remote_error(crate::events::classify_remote_error(failure), failure);
        }
        return print_preflight_report(PrintPreflightReportArgs {
            ctx: &ctx,
            checks: &outcome.checks,
            failures: &outcome.failures,
            warnings: &outcome.warnings,
            first_contact,
            json,
        });
    }
    for check in &outcome.checks {
        crate::events::remote_preflight(check.name, check.ok, &check.detail);
    }
    // No failures are left, so the returned code is always success.
    let _ = print_preflight_report(PrintPreflightReportArgs {
        ctx: &ctx,
        checks: &outcome.checks,
        failures: &outcome.failures,
        warnings: &outcome.warnings,
        first_contact,
        json,
    });
    match &ctx.binpkg {
        None => ExitCode::from(0),
        Some(path) => {
            let path = Path::new(path).to_path_buf();
            run_bundle_stage(&ctx, control, &path)
        }
    }
}
