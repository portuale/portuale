//! Checking the binary plan and running the binpkg flow.

use crate::remote::*;
use crate::remote_bundle::StagedBundle;

// --- Vdb shadow + pre-ship collision pre-check ---------------------------------
///
/// The server reasons about installed-file ownership *before* shipping a
/// unit's tarball: a unit doomed by a foreign-owned collision fails here,
/// with zero client writes. The shadow is the placed vdb read directly
/// (`server:`) or pulled once at plan start (`client:`).
///
/// Deliberately lenient: only ownership by a *different* package fails
/// the pre-check. Same-package ownership (any version/slot) passes --
/// the client driver refines those against the live vdb, or fail-closed
/// without one.
///
// Installed-file ownership: absolute path -> owning `(category, pf)`.
pub(crate) struct VdbShadow {
    pub(crate) owners: std::collections::HashMap<String, (String, String)>,
}

/// `obj`/`sym` paths out of one vdb `CONTENTS` file (Portage
/// `dblink`/`vartree` shape: `obj <path> <md5> <mtime>`,
/// `sym <path> -> <target> <mtime>`). `dir` lines merge freely
/// client-side, so they never gate a pre-check.
pub(crate) fn contents_owned_paths(text: &str) -> Vec<String> {
    portage_vdb::paths(text)
        .filter(|(kind, _)| *kind == "obj" || *kind == "sym")
        .map(|(_, path)| path.to_string())
        .collect()
}

impl VdbShadow {
    /// Read `<dir>/<cat>/<pf>/CONTENTS` (two-level walk). Missing/unreadable
    /// files are skipped, not fatal: an empty shadow pre-checks nothing,
    /// and the client driver still gates every collision.
    pub(crate) fn load(dir: &std::path::Path) -> Self {
        Self::from_db(&portage_vdb::FilesDb::open_vdb_dir(dir))
    }

    /// The shadow of any installed-package database: entries in listing
    /// order (in-progress `-MERGING-<pf>` entries are never listed), the
    /// first owner of a path wins. An unlistable database or an
    /// unreadable / non-UTF-8 `CONTENTS` contributes nothing.
    pub(crate) fn from_db(db: &dyn portage_vdb::InstalledDb) -> Self {
        let mut owners = std::collections::HashMap::new();
        let Ok(keys) = db.entries() else {
            return Self { owners };
        };
        for key in keys {
            let Ok(Some(bytes)) = db.read_file(&key, "CONTENTS") else {
                continue;
            };
            let Ok(text) = String::from_utf8(bytes) else {
                continue;
            };
            for path in contents_owned_paths(&text) {
                owners
                    .entry(path)
                    .or_insert_with(|| (key.category.clone(), key.pf.clone()));
            }
        }
        Self { owners }
    }

    /// Owner `(category, pf)` of an absolute image path, if recorded.
    pub(crate) fn owner(&self, abspath: &str) -> Option<&(String, String)> {
        self.owners.get(abspath)
    }

    /// True when `pf` belongs to package `pn` (Portage `_pkgsplit`
    /// longest-trailing-version rule via `portage_repo::split_pf`).
    pub(crate) fn same_package(pf: &str, pn: &str) -> bool {
        portage_repo::split_pf(pf).is_some_and(|(name, _)| name == pn)
    }
}

/// `(kind, rel)` image paths out of a staged `filemeta` file (the exact
/// bytes the client will gate on: `<kind> <md5> <mtime> <rel>
/// [<target>]`, whitespace-free by bundle-build construction).
pub(crate) fn parse_filemeta_paths(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|line| {
            // Not CONTENTS: FILEMETA fields are whitespace-free by
            // bundle-build construction, so the split stays.
            let mut words = line.split_whitespace();
            let kind = words.next()?.to_string();
            if !matches!(kind.as_str(), "obj" | "sym" | "dir") {
                return None;
            }
            words.next()?;
            words.next()?;
            let rel = words.next()?.to_string();
            Some((kind, rel))
        })
        .collect()
}

/// Pre-ship gate for one unit: every `obj`/`sym` image path owned in the
/// shadow by a *different* package fails with a `not shipping` error
/// (zero client writes so far). Same-package ownership passes for the
/// client driver to refine.
pub(crate) fn shadow_precheck(
    shadow: &VdbShadow,
    cpv: &str,
    category: &str,
    pn: &str,
    staged_filemeta: &str,
) -> Result<(), String> {
    for (kind, rel) in parse_filemeta_paths(staged_filemeta) {
        if kind == "dir" {
            continue;
        }
        let abspath = format!("/{rel}");
        if let Some((cat, pf)) = shadow.owner(&abspath)
            && (cat != category || !VdbShadow::same_package(pf, pn))
        {
            return Err(format!(
                "mrg: not shipping {cpv}: {abspath} owned by {cat}/{pf} (vdb shadow)"
            ));
        }
    }
    Ok(())
}

/// Load the shadow for this run: read directly for `server:` placement,
/// pull once for `client:` placement.
pub(crate) fn load_vdb_shadow(
    ctx: &RemoteContext,
    control: Option<&std::path::Path>,
) -> Result<VdbShadow, String> {
    match &ctx.vdb {
        ConfigPlacement::Server(path) => Ok(VdbShadow::load(std::path::Path::new(path))),
        ConfigPlacement::Client(path) => {
            // A resolve run already holds a copy.
            if let Some(dir) = &ctx.pulled_vdb {
                return Ok(VdbShadow::load(dir));
            }
            // The shadow is read into memory, so the pulled copy goes
            // when this returns.
            let tmp = TempDir::new("portuale-remote-vdb");
            pull_dir(ctx, control, path, tmp.path())?;
            Ok(VdbShadow::load(tmp.path()))
        }
    }
}

// --- Installed listing (`--remote-list-installed`) -----------------------------

/// One installed package for the listing: the directory identity plus
/// the three served fields, with missing values already defaulted.
pub(crate) struct InstalledListing {
    pub(crate) cpv: String,
    pub(crate) slot: String,
    pub(crate) repository: Option<String>,
    pub(crate) build_time: Option<u64>,
}

/// One trimmed VDB file, `None` when missing, empty or non-UTF-8 (the
/// caller defaults it: same leniency as the shadow's `CONTENTS` read).
fn listing_field(
    db: &dyn portage_vdb::InstalledDb,
    key: &portage_vdb::EntryKey,
    name: &str,
) -> Option<String> {
    match db.read_file(key, name) {
        Ok(Some(bytes)) => String::from_utf8(bytes)
            .ok()
            .map(|text| text.trim().to_string())
            .filter(|text| !text.is_empty()),
        _ => None,
    }
}

/// Every installed package off an already-placed database, sorted by
/// `category/package-version`. Raw `SLOT` text (with any `/subslot`),
/// `"0"` when missing; missing repository is `None`; missing or
/// unparseable `BUILD_TIME` is `None`.
pub(crate) fn installed_list(db: &dyn portage_vdb::InstalledDb) -> Vec<InstalledListing> {
    let Ok(keys) = db.entries() else {
        return Vec::new();
    };
    let mut out: Vec<InstalledListing> = keys
        .iter()
        .map(|key| InstalledListing {
            cpv: format!("{}/{}", key.category, key.pf),
            slot: listing_field(db, key, "SLOT").unwrap_or_else(|| "0".to_string()),
            repository: listing_field(db, key, "repository"),
            build_time: listing_field(db, key, "BUILD_TIME")
                .and_then(|text| text.parse::<u64>().ok()),
        })
        .collect();
    out.sort_by(|a, b| a.cpv.cmp(&b.cpv));
    out
}

/// Load the listing for this run: read directly for `server:`
/// placement, pull once for `client:` placement. Reads only.
pub(crate) fn load_installed_list(
    ctx: &RemoteContext,
    control: Option<&std::path::Path>,
) -> Result<(Vec<InstalledListing>, Option<TempDir>), String> {
    match &ctx.vdb {
        ConfigPlacement::Server(path) => {
            let dir = std::path::Path::new(path);
            Ok((
                installed_list(&portage_vdb::FilesDb::open_vdb_dir(dir)),
                None,
            ))
        }
        ConfigPlacement::Client(path) => {
            let tmp = TempDir::new("portuale-remote-vdb");
            pull_dir(ctx, control, path, tmp.path())?;
            let dir = tmp.path();
            Ok((
                installed_list(&portage_vdb::FilesDb::open_vdb_dir(dir)),
                Some(tmp),
            ))
        }
    }
}

/// The listing as one JSON line: one object per package, `null` where
/// the VDB file was missing.
// Portage: dbapi/vartree.py, the SLOT/repository/BUILD_TIME served fields
pub(crate) fn installed_list_json(list: &[InstalledListing]) -> String {
    let rows: Vec<serde_json::Value> = list
        .iter()
        .map(|entry| {
            serde_json::json!({
                "cpv": entry.cpv,
                "slot": entry.slot,
                "repository": entry.repository.as_deref(),
                "build_time": entry.build_time,
            })
        })
        .collect();
    serde_json::to_string(&rows).unwrap_or_else(|_| "[]".to_string())
}

/// Every merge-bound entry must be `Binary` in a remote plan (the
/// `--getbinpkgonly` resolve guarantees it); anything else is a usage
/// error naming the offenders (exit 2 at the call site).
pub(crate) fn check_binary_plan(entries: &[portage_repo::GraphEntry]) -> Result<(), String> {
    use portage_repo::{CandidateSource, PretendOutcome};
    let mut offenders = Vec::new();
    for entry in entries {
        let merge_bound = !matches!(
            entry.outcome,
            PretendOutcome::AlreadyInstalled { .. }
                | PretendOutcome::NoVisibleCandidate
                | PretendOutcome::Uninstall { .. }
        );
        if merge_bound && entry.source != CandidateSource::Binary {
            let version = match &entry.outcome {
                PretendOutcome::New { version } | PretendOutcome::Reinstall { version, .. } => {
                    version.clone()
                }
                PretendOutcome::Upgrade { to, .. } | PretendOutcome::Downgrade { to, .. } => {
                    to.clone()
                }
                _ => String::new(),
            };
            offenders.push(format!("{}/{}-{version}", entry.category, entry.package));
        }
    }
    if offenders.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "remote plan is not binary-only (needs --getbinpkgonly): {}",
            offenders.join(" ")
        ))
    }
}

/// Arguments of [`run_binpkg_flow`].
pub(crate) struct RunBinpkgFlowArgs<'a> {
    pub(crate) ctx: &'a RemoteContext,
    pub(crate) control: Option<&'a std::path::Path>,
    pub(crate) binpkg_path: &'a Path,
    pub(crate) ledger: Option<&'a LedgerSpec>,
    pub(crate) repo_override: Option<&'a str>,
    pub(crate) shadow: Option<&'a VdbShadow>,
    pub(crate) install_mask: &'a str,
    pub(crate) install_mask_prunes_usr_share: bool,
    pub(crate) regen_features: Option<&'a str>,
    pub(crate) regen_bzip2: Option<&'a str>,
    pub(crate) hooks: HookSource<'a>,
}

/// One binpkg end to end (bundle, stream, unpack, phases, merge,
/// postinst): shared by the `--remote-binpkg` path (no ledger, no
/// shadow) and the resolve path (ledger per merged entry, shadow
/// pre-check before anything ships). Prints the stage report lines;
/// `Ok(cpv)` is the merged `category/package-version`.
pub(crate) fn run_binpkg_flow(args: RunBinpkgFlowArgs<'_>) -> Result<bool, String> {
    let RunBinpkgFlowArgs {
        ctx,
        control,
        binpkg_path,
        ledger,
        repo_override,
        shadow,
        install_mask,
        install_mask_prunes_usr_share,
        regen_features,
        regen_bzip2,
        hooks,
    } = args;
    let staging = TempDir::new("portuale-remote-bundle").keep();
    if let Err(message) = std::fs::create_dir_all(&staging) {
        return Err(format!("mrg: staging dir {}: {message}", staging.display()));
    }
    let staged = match crate::remote_bundle::build_bundle(crate::remote_bundle::BuildBundleArgs {
        binpkg_path,
        staging_tmp: &staging,
        repo_override,
        gpg: &crate::binpkg::GpgVerify::from_env(),
        install_mask,
        install_mask_prunes_usr_share,
        hooks: Some(hooks),
    }) {
        Ok(staged) => staged,
        Err(message) => {
            let _ = std::fs::remove_dir_all(&staging);
            return Err(format!("mrg: bundle build failed: {message}"));
        }
    };
    let pf = staged
        .manifest
        .cpv
        .rsplit('/')
        .next()
        .unwrap_or_default()
        .to_string();
    // Pre-ship gate: fail a foreign-owned unit before its tarball
    // streams anywhere (the staged `filemeta` is what the client gates on).
    if let Some(shadow) = shadow {
        let filemeta_path = staging.join(&pf).join("filemeta");
        match std::fs::read_to_string(&filemeta_path) {
            Ok(text) => {
                if let Err(message) = shadow_precheck(
                    shadow,
                    &staged.manifest.cpv,
                    &staged.category,
                    &staged.pn,
                    &text,
                ) {
                    let _ = std::fs::remove_dir_all(&staging);
                    return Err(message);
                }
            }
            Err(e) => {
                let _ = std::fs::remove_dir_all(&staging);
                return Err(format!("mrg: reading staged filemeta: {e}"));
            }
        }
    }
    let dest_tar = format!("{}/{pf}/bundle.tar", ctx.workdir);
    // Fail-early: the stream lands (or fails) before the driver runs.
    if ctx.transport == RemoteTransport::Ssh {
        // The unit dir must exist for `cat >` (no `mkdir -p` hiding a
        // wrong workdir -- preflight already proved creatability).
        let unit = sh_quote(&format!("{}/{pf}", ctx.workdir));
        let mkdir = format!("mkdir -p {unit} && chmod 700 {unit}");
        match run_script_stdin(ctx, control, &mkdir) {
            Ok(output) if output.status.success() => {}
            Ok(output) => {
                let stderr = String::from_utf8_lossy(&output.stderr);
                let _ = std::fs::remove_dir_all(&staging);
                return Err(format!(
                    "mrg: creating unit dir failed (exit {}):\n{stderr}",
                    output.status.code().unwrap_or(-1)
                ));
            }
            Err(message) => {
                let _ = std::fs::remove_dir_all(&staging);
                return Err(message);
            }
        }
    }
    if let Err(message) = send_file(ctx, control, &staged.tarball, &dest_tar) {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(message);
    }
    let script = unpack_script(&ctx.workdir, &pf, staged.byte_count);
    let output = match run_script_stdin(ctx, control, &script) {
        Ok(output) => output,
        Err(message) => {
            let _ = std::fs::remove_dir_all(&staging);
            return Err(message);
        }
    };
    let _ = std::fs::remove_dir_all(&staging);
    let code = output.status.code();
    let stderr = String::from_utf8_lossy(&output.stderr);
    for line in stderr.lines() {
        println!("{line}");
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let unpack = parse_kv(&stdout).get("UNPACK").cloned().unwrap_or_default();
    if !(output.status.success() && unpack == "ok") {
        let mut message = format!(
            "mrg: bundle unpack failed (exit {}, UNPACK={unpack}):",
            code.unwrap_or(-1)
        );
        for line in stderr.lines().take(5) {
            message.push_str(&format!("\nmrg:   {line}"));
        }
        return Err(message);
    }
    println!(
        ">>> Remote bundle {}: unpacked ({} bytes, slot {}, repo {})",
        staged.manifest.cpv, staged.byte_count, staged.manifest.slot, staged.manifest.repo,
    );
    let (vdb, stateless) = client_vdb_placement(ctx);
    // Stage the replaced instance's saved env for the merge driver's
    // old hooks (server-decompressed, so the client needs no bzip2).
    // Best-effort: failures warn and the driver falls back to the
    // client vdb. Stateless merges run no old hooks.
    if !stateless {
        let unit_dir = format!("{}/{pf}", ctx.workdir);
        let mainslot = staged.manifest.slot.split('/').next().unwrap_or("0");
        let shipment = ship_old_hook_envs(ShipOldHookEnvsArgs {
            ctx,
            control,
            unit_dir: &unit_dir,
            vdb: &vdb,
            category: &staged.category,
            pn: &staged.pn,
            new_pf: &staged.pf,
            new_mainslot: mainslot,
            hooks,
        });
        for pf in &shipment.shipped {
            println!(
                ">>> Remote old-env {}: staged for {pf}",
                staged.manifest.cpv
            );
        }
        for warning in &shipment.warnings {
            println!("{}", old_hook_warn_message(&staged.manifest.cpv, warning));
        }
    }
    // An empty phase list (no hooks, or no ebuild/env shipped) is a note,
    // not a failure -- and not a skip: the copy+vdb merge below runs
    // regardless (a hookless binpkg still installs files).
    if staged.phases.is_empty() {
        println!(
            ">>> Remote phases {}: none defined, skipped",
            staged.manifest.cpv
        );
    } else {
        let unit_dir = format!("{}/{pf}", ctx.workdir);
        match run_phases_stage(ctx, control, &unit_dir, &staged) {
            Ok(done) => {
                println!(
                    ">>> Remote phases {}: {}",
                    staged.manifest.cpv,
                    done.join(", ")
                );
            }
            Err(message) => {
                return Err(message);
            }
        }
    }
    let unit_dir = format!("{}/{pf}", ctx.workdir);
    // The regen postinst below stays non-fatal, like the local merge's
    // own `_postinst_failure` rule.
    match run_merge_stage(ctx, control, &unit_dir, &staged, ledger) {
        Ok(markers) => {
            for marker in &markers {
                println!(">>> Remote merge {}: {marker}", staged.manifest.cpv);
            }
        }
        Err(message) => {
            return Err(message);
        }
    }
    // The postinst phase runs for every merged unit -- defined or not --
    // as the merge-time environment regeneration. Any regen/pull/compress
    // failure keeps the build-time env already in the vdb with one `!!!`
    // warning and continues.
    // Portage: vartree.py, PORTAGE_UPDATE_ENV; phase-functions.sh, postinst block
    finish_postinst_regen(FinishPostinstRegenArgs {
        staged: &staged,
        ctx,
        control,
        unit_dir: &unit_dir,
        regen_features,
        stateless,
        vdb: &vdb,
        regen_bzip2,
    })
}

/// The values [`finish_postinst_regen`] reads from its caller.
pub(crate) struct FinishPostinstRegenArgs<'a> {
    pub(crate) staged: &'a StagedBundle,
    pub(crate) ctx: &'a RemoteContext,
    pub(crate) control: Option<&'a Path>,
    pub(crate) unit_dir: &'a str,
    pub(crate) regen_features: Option<&'a str>,
    pub(crate) stateless: bool,
    pub(crate) vdb: &'a str,
    pub(crate) regen_bzip2: Option<&'a str>,
}

/// The client postinst and info-regen stage, then the success line. `false`
/// when `pkg_postinst` failed; the merge is kept either way.
pub(crate) fn finish_postinst_regen(args: FinishPostinstRegenArgs<'_>) -> Result<bool, String> {
    let FinishPostinstRegenArgs {
        staged,
        ctx,
        control,
        unit_dir,
        regen_features,
        stateless,
        vdb,
        regen_bzip2,
    } = args;
    let cpv = staged.manifest.cpv.clone();
    // The calling environment for the client phase is the server
    // process, so forward its set locale variables (never invented
    // defaults).
    let server_locale = collect_server_locale(|name| std::env::var(name).ok());
    let mut postinst_ok = true;
    match run_postinst_regen_stage(RunPostinstRegenStageArgs {
        ctx,
        control,
        unit_dir,
        staged,
        features: regen_features,
        locale: &server_locale,
    }) {
        Ok(report) => {
            if report.skipped_no_hooks {
                println!(">>> Remote postinst {cpv}: none to run from, skipped");
            } else {
                if !staged.postinst_defined {
                    println!(">>> Remote postinst {cpv}: no pkg_postinst defined, regen only");
                }
                if report.phase_rc == 0 {
                    println!(">>> Remote postinst {cpv}: ok");
                } else {
                    postinst_ok = false;
                    println!(
                        ">>> Remote postinst {cpv}: FAILED (exit {}) -- merge kept (as Portage's _postinst_failure)",
                        report.phase_rc
                    );
                }
                if report.regen_present {
                    if stateless {
                        println!(">>> Remote env-regen {cpv}: skipped (stateless, no client vdb)");
                    } else {
                        let vdb_env =
                            format!("{vdb}/{}/{}/environment.bz2", staged.category, staged.pf);
                        match install_regenerated_env(ctx, control, unit_dir, &vdb_env, regen_bzip2)
                        {
                            Ok(()) => println!(
                                ">>> Remote env-regen {cpv}: vdb environment.bz2 regenerated"
                            ),
                            Err((step, detail)) => {
                                println!("{}", regen_warn_message(&cpv, &step));
                                for line in detail.lines().take(3) {
                                    println!("mrg:   {line}");
                                }
                            }
                        }
                    }
                } else {
                    println!("{}", regen_warn_message(&cpv, "postinst"));
                }
            }
        }
        Err(message) => {
            println!(">>> Remote postinst {cpv}: transport failed, merge kept: {message}");
            println!("{}", regen_warn_message(&cpv, "postinst"));
        }
    }
    println!(">>> Remote merged {cpv}");
    Ok(postinst_ok)
}

pub(crate) fn run_bundle_stage(
    ctx: &RemoteContext,
    control: Option<&std::path::Path>,
    binpkg_path: &Path,
) -> ExitCode {
    if !binpkg_path.is_file() {
        eprintln!("mrg: --remote-binpkg {}: not found", binpkg_path.display());
        return ExitCode::from(1);
    }
    // The trial path resolves the client config exactly like the plan
    // path: place `/etc/portage` through the shared `place_config_root`
    // helper, then load the same repos + resolved config. Both placements
    // always name a path; a pull or resolve failure is a hard error.
    // `_placed` stays alive across the flow; its temp pull is removed
    // best-effort on drop.
    let _placed = match place_config_root(ctx, control) {
        Ok(placed) => placed,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::from(1);
        }
    };
    let config_dir = _placed.dir.to_path_buf();
    let env_root = match place_client_env(ctx, control) {
        Ok(dir) => dir,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::from(1);
        }
    };
    let (repos, config) = match crate::pretend::load_repos_and_config(&config_dir, env_root.path())
    {
        Ok(loaded) => loaded,
        Err(message) => {
            eprintln!("mrg: --remote-binpkg: cannot resolve the client config: {message}");
            return ExitCode::from(1);
        }
    };
    let case_insensitive = crate::global_updates::settings_for(&config).case_insensitive;
    let moves = match client_pending_moves(ctx, control, &repos, case_insensitive) {
        Ok(moves) => moves,
        Err(message) => {
            eprintln!("mrg: --remote-binpkg: package moves: {message}");
            return ExitCode::from(1);
        }
    };
    let (install_mask, install_mask_prunes_usr_share) =
        crate::pretend::config_install_mask(&config);
    let regen_features = crate::pretend::config_features_string(&config);
    let regen_bzip2 = crate::pretend::config_bzip2_command(&config);
    // The trial ships exactly one unit, so the install stage always runs
    // here (never under `--pretend`, which never reaches this executor).
    if let Err(message) = ensure_client_binary(ctx, control) {
        eprintln!("{message}");
        return ExitCode::from(1);
    }
    if let Some(moves) = &moves
        && let Err(message) = carry_out_moves(ctx, control, moves)
    {
        eprintln!("mrg: --remote-binpkg: package moves: {message}");
        return ExitCode::from(1);
    }
    match run_binpkg_flow(RunBinpkgFlowArgs {
        ctx,
        control,
        binpkg_path,
        ledger: None,
        repo_override: None,
        shadow: None,
        install_mask: &install_mask,
        install_mask_prunes_usr_share,
        regen_features: Some(&regen_features),
        regen_bzip2: Some(&regen_bzip2),
        hooks: HookSource {
            config: &config,
            config_root: &config_dir,
        },
    }) {
        Ok(_) => ExitCode::from(0),
        Err(message) => {
            eprintln!("{message}");
            ExitCode::from(1)
        }
    }
}
