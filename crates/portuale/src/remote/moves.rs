//! `profiles/updates` package moves for a remote client. The server moves
//! its copy of the client's state before planning; the client's own binary
//! moves the client before the plan is carried out.

use std::path::{Path, PathBuf};

use portage_vdb::InstalledDb;

use crate::global_updates::{
    GlobalUpdatesSettings, RunGlobalUpdatesArgs, changed_updates_files, run_global_updates,
};
use crate::remote::*;

/// The updates the client has not applied yet, ready to ship.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingMoves {
    /// Tar of the updates directories, under their server paths.
    tar: Vec<u8>,
    /// Name, whether it is the main repo, and location of each repository
    /// with an updates directory.
    repos: Vec<(String, bool, PathBuf)>,
    case_insensitive: bool,
}

/// Before the global updates of a run: whether they may apply at all. A
/// local run says yes. A remote run says yes only when the client has moves
/// to apply, which are kept for [`ship_moves`]. A `server:` vdb is never
/// moved: its tree is not this run's to write.
pub(crate) fn prepare_moves(
    repos: &[portage_repo::RepoConfig],
    config: &portage_profile::Config,
    root: &Path,
    enabled: bool,
) -> bool {
    let Some(mut ctx) = peek_remote_exec() else {
        return true;
    };
    if !enabled || matches!(ctx.vdb, ConfigPlacement::Server(_)) {
        return false;
    }
    let case_insensitive = crate::global_updates::settings_for(config).case_insensitive;
    ctx.moves = match pending_moves(repos, root, case_insensitive) {
        Ok(moves) => moves,
        Err(e) => {
            eprintln!("emerge: global updates: {e}");
            None
        }
    };
    let pending = ctx.moves.is_some();
    if pending {
        link_user_config(&ctx, root);
    }
    set_remote_exec(ctx);
    pending
}

/// The user's `package.*` are moved under the target root, as on a local
/// run. When the pulled config is that directory, let the move reach the
/// copy the plan reads.
fn link_user_config(ctx: &RemoteContext, stand_in: &Path) {
    let under_root = Path::new(&ctx.root).join("etc/portage");
    if let ConfigPlacement::Client(path) = &ctx.etc_portage
        && lexical_normalize(Path::new(path)) == lexical_normalize(&under_root)
    {
        let pulled = portage_repo::config_root_from_env().join("etc/portage");
        let _ = std::fs::create_dir_all(stand_in.join("etc"));
        let _ = std::os::unix::fs::symlink(pulled, stand_in.join("etc/portage"));
    }
}

/// The updates files the record under `root` has not seen, or `None` when
/// they hold no valid directive.
fn pending_moves(
    repos: &[portage_repo::RepoConfig],
    root: &Path,
    case_insensitive: bool,
) -> Result<Option<PendingMoves>, String> {
    let prev = crate::mtimedb::read_updates_mtimes(root);
    let io = |e: std::io::Error| format!("packing profiles/updates: {e}");
    let mut tar = tar::Builder::new(Vec::new());
    let mut shipped = Vec::new();
    let mut valid = 0;
    for repo in repos {
        let updates = repo.location.join("profiles/updates");
        if !updates.is_dir() {
            continue;
        }
        let relative = |path: &Path| path.strip_prefix("/").unwrap_or(path).to_path_buf();
        tar.append_dir(relative(&updates), &updates).map_err(io)?;
        for (key, _, text) in changed_updates_files(&updates, &prev, None) {
            valid += portage_repo::parse_updates_with_errors(&text).valid;
            let path = PathBuf::from(key);
            // The file's own header keeps its mtime, which the record holds.
            tar.append_path_with_name(&path, relative(&path))
                .map_err(io)?;
        }
        shipped.push((repo.name.clone(), repo.is_main, repo.location.clone()));
    }
    if valid == 0 {
        return Ok(None);
    }
    Ok(Some(PendingMoves {
        tar: tar.into_inner().map_err(io)?,
        repos: shipped,
        case_insensitive,
    }))
}

/// Whether the client's database is the one under its root, which is all a
/// helper on the client reads.
pub(crate) fn client_vdb_under_root(ctx: &RemoteContext) -> bool {
    let (vdb, _) = client_vdb_placement(ctx);
    // The client's database is a files tree, whatever backend the server uses.
    portage_vdb::FilesDb::new(Path::new(&ctx.root))
        .vdb_dir()
        .is_some_and(|dir| lexical_normalize(&dir) == lexical_normalize(Path::new(&vdb)))
}

/// The client helper only moves the database under the client root, so a plan with moves
/// for a client vdb elsewhere is refused before anything ships.
///
/// # Errors
///
/// The client vdb is not under the client root.
pub(crate) fn check_moves_reach_vdb(ctx: &RemoteContext) -> Result<(), String> {
    let (vdb, _) = client_vdb_placement(ctx);
    if ctx.moves.is_none() || client_vdb_under_root(ctx) {
        return Ok(());
    }
    Err(format!(
        "the client has package moves to apply, which reach only the database under \
         --remote-root, not --remote-vdb=client:{vdb}"
    ))
}

/// Ship the pending updates and let the client's binary apply them.
///
/// # Errors
///
/// A transport failure, or the client applying nothing.
pub(crate) fn ship_moves(
    ctx: &RemoteContext,
    control: Option<&Path>,
    moves: &PendingMoves,
) -> Result<(), String> {
    let stage = format!("{}/global-updates", ctx.workdir.trim_end_matches('/'));
    let quoted = sh_quote(&stage);
    let run = |script: String| -> Result<(), String> {
        let output = run_script_stdin(ctx, control, &script)?;
        for line in String::from_utf8_lossy(&output.stderr)
            .lines()
            .chain(String::from_utf8_lossy(&output.stdout).lines())
        {
            println!("{line}");
        }
        if output.status.success() {
            return Ok(());
        }
        Err(format!(
            "mrg: applying the package moves on {} failed (exit {})",
            ctx.hostname,
            output.status.code().unwrap_or(-1)
        ))
    };
    run(format!("rm -rf {quoted} && mkdir -p {quoted}\n"))?;
    send_bytes(ctx, control, &moves.tar, &format!("{stage}/updates.tar"))?;
    let mut words = vec![
        stage.clone(),
        ctx.root.clone(),
        ctx.config_protect.clone(),
        ctx.config_protect_mask.clone(),
        if moves.case_insensitive { "1" } else { "0" }.to_string(),
    ];
    for (name, main, location) in &moves.repos {
        words.push(name.clone());
        words.push(if *main { "main" } else { "-" }.to_string());
        words.push(location.display().to_string());
    }
    let words: Vec<String> = words.iter().map(|w| sh_quote(w)).collect();
    run(format!(
        "tar -xf {quoted}/updates.tar -C {quoted} && {} __helper global-updates {}\n\
         rc=$?\nrm -rf {quoted}\nexit $rc\n",
        sh_quote(client_bin_abs(ctx)?),
        words.join(" "),
    ))
}

/// `__helper global-updates <stage> <root> <protect> <mask> <case>
/// (<repo> <main|-> <location>)...`, run on the client. Returns the exit
/// code.
pub(crate) fn run_updates_helper(argv: &[std::ffi::OsString]) -> i32 {
    let words: Vec<String> = argv
        .iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    let [stage, root, protect, mask, case, repos @ ..] = words.as_slice() else {
        eprintln!("portuale: global-updates: missing arguments");
        return 2;
    };
    let stage = Path::new(stage);
    let repos: Vec<portage_repo::RepoConfig> = repos
        .as_chunks::<3>()
        .0
        .iter()
        .map(|repo| portage_repo::RepoConfig {
            name: repo[0].clone(),
            location: stage.join(repo[2].trim_start_matches('/')),
            priority: 0,
            is_main: repo[1] == "main",
            masters: Vec::new(),
            profile_formats: Vec::new(),
            cache_formats: Vec::new(),
            aliases: Vec::new(),
            sync_type: None,
            sync_uri: None,
            volatile: false,
            module_specific_options: Vec::new(),
            eclass_overrides: Vec::new(),
        })
        .collect();
    let root = Path::new(root);
    let settings = GlobalUpdatesSettings {
        config_protect: protect.clone(),
        config_protect_mask: mask.clone(),
        case_insensitive: case == "1",
        // The client keeps no binary packages of the server's to move.
        pkgdir: stage.join("pkgdir"),
        multi_instance: false,
        binpkg_compress: None,
        binpkg_compress_flags: None,
        portage_bzip2_command: None,
        makeopts: None,
        compress_index: false,
        key_root: Some(stage.to_path_buf()),
    };
    match run_global_updates(RunGlobalUpdatesArgs {
        root,
        repos: &repos,
        settings: &settings,
        privileged: crate::privileges::is_privileged(root),
        sandboxed: false,
        quiet: true,
        out: &mut std::io::sink(),
    }) {
        Ok(true) => {
            println!(">>> Remote package moves applied");
            0
        }
        Ok(false) => {
            eprintln!(
                "portuale: global-updates: nothing applied under {}",
                root.display()
            );
            1
        }
        Err(e) => {
            eprintln!("portuale: global-updates: {e}");
            1
        }
    }
}
