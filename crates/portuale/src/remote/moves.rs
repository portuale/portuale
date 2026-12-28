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
    /// The updates files the client has applied already.
    applied: std::collections::BTreeMap<String, i64>,
}

/// Before the global updates of a run: whether they may apply at all. A
/// local run says yes. A remote run says yes only when the client has moves
/// to apply, which are kept for [`carry_out_moves`]. The stand-in then gets
/// its own copy of a `server:` vdb, which it only links otherwise: a preview
/// must not write it.
pub(crate) fn prepare_moves(
    repos: &[portage_repo::RepoConfig],
    config: &portage_profile::Config,
    root: &Path,
    enabled: bool,
) -> bool {
    let Some(mut ctx) = peek_remote_exec() else {
        return true;
    };
    if !enabled {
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
        if let Err(e) = copy_linked_vdb(root) {
            eprintln!("emerge: global updates: {e}");
            ctx.moves = None;
            set_remote_exec(ctx);
            return false;
        }
        link_user_config(&ctx, root);
    }
    set_remote_exec(ctx);
    pending
}

/// Puts a copy in the place of a vdb that `root` only links.
fn copy_linked_vdb(root: &Path) -> Result<(), String> {
    let vdb = portage_vdb::for_root(root)
        .vdb_dir()
        .ok_or("no installed database")?;
    let Ok(stored) = std::fs::read_link(&vdb) else {
        return Ok(());
    };
    let io = |e: std::io::Error| format!("copying {}: {e}", stored.display());
    // Complete the copy before the link goes, so a failure leaves the plan
    // with the installed packages it had.
    let copy = vdb.with_extension("copy");
    std::fs::create_dir(&copy).map_err(io)?;
    let status = std::process::Command::new("cp")
        .arg("-a")
        .arg(stored.join("."))
        .arg(&copy)
        .status()
        .map_err(io)?;
    if !status.success() {
        return Err(format!("copying {} failed ({status})", stored.display()));
    }
    std::fs::remove_file(&vdb).map_err(io)?;
    std::fs::rename(&copy, &vdb).map_err(io)
}

/// Applies the moves to the client: here for a `server:` vdb, and on the
/// client for everything under its root. The client records them last, so a
/// failure leaves them pending.
///
/// # Errors
///
/// The moves do not reach the vdb, or applying them failed.
pub(crate) fn carry_out_moves(
    ctx: &RemoteContext,
    control: Option<&Path>,
    moves: &PendingMoves,
) -> Result<(), String> {
    check_moves_reach_vdb(ctx)?;
    if let ConfigPlacement::Server(stored) = &ctx.vdb {
        move_stored_vdb(ctx, control, Path::new(stored), moves)?;
    }
    ship_moves(ctx, control, moves)
}

/// Applies the moves to a client's vdb that is kept on this machine, and to
/// the client's world file, whose entries move with the installed packages.
fn move_stored_vdb(
    ctx: &RemoteContext,
    control: Option<&Path>,
    stored: &Path,
    moves: &PendingMoves,
) -> Result<(), String> {
    let temp = portage_util::TempDir::new("portuale-remote-moves-vdb");
    let vdb = portage_vdb::for_root(temp.path())
        .vdb_dir()
        .ok_or("no installed database")?;
    let io = |e: std::io::Error| format!("{}: {e}", stored.display());
    if let Some(parent) = vdb.parent() {
        std::fs::create_dir_all(parent).map_err(io)?;
    }
    let stored = std::path::absolute(stored).map_err(io)?;
    std::os::unix::fs::symlink(&stored, &vdb).map_err(|e| format!("{}: {e}", stored.display()))?;
    crate::mtimedb::write_updates_mtimes(temp.path(), &moves.applied)?;
    let world = temp.path().join(WORLD);
    pull_files(ctx, control, &ctx.root, &[WORLD], temp.path())?;
    let before = std::fs::read(&world).unwrap_or_default();
    let repos: Vec<_> = moves
        .repos
        .iter()
        .map(|(name, main, location)| updates_repo(name, *main, location.clone()))
        .collect();
    let settings = vdb_settings(temp.path(), moves.case_insensitive);
    apply_moves(temp.path(), &repos, &settings)?;
    let after = std::fs::read(&world).unwrap_or_default();
    if after == before {
        return Ok(());
    }
    replace_world(ctx, control, &after)
}

const WORLD: &str = "var/lib/portage/world";

/// Gives the client's world file new content; owner and mode stay.
fn replace_world(
    ctx: &RemoteContext,
    control: Option<&Path>,
    content: &[u8],
) -> Result<(), String> {
    let staged = format!("{}/world", ctx.workdir.trim_end_matches('/'));
    send_bytes(ctx, control, content, &staged)?;
    let script = format!(
        concat!(
            "w={root}/{world}\n",
            "cp -p \"$w\" \"$w.new\" && cat {staged} > \"$w.new\" && mv -f \"$w.new\" \"$w\"\n",
            "rc=$?\nrm -f {staged} \"$w.new\"\nexit $rc\n",
        ),
        root = sh_quote(ctx.root.trim_end_matches('/')),
        world = WORLD,
        staged = sh_quote(&staged),
    );
    let output = run_script_stdin(ctx, control, &script)?;
    if output.status.success() {
        return Ok(());
    }
    Err(format!(
        "mrg: updating the world file on {} failed: {}",
        ctx.hostname,
        String::from_utf8_lossy(&output.stderr).trim()
    ))
}

/// Pending moves read from the client's own `mtimedb` (for `--remote-binpkg`,
/// which has no client-root stand-in).
///
/// # Errors
///
/// The client state cannot be pulled or the updates cannot be packed.
pub(crate) fn client_pending_moves(
    ctx: &RemoteContext,
    control: Option<&Path>,
    repos: &[portage_repo::RepoConfig],
    case_insensitive: bool,
) -> Result<Option<PendingMoves>, String> {
    let temp = portage_util::TempDir::new("portuale-remote-moves");
    pull_files(
        ctx,
        control,
        &ctx.root,
        &["var/cache/edb/mtimedb"],
        temp.path(),
    )?;
    pending_moves(repos, temp.path(), case_insensitive)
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
        // A `..` cannot be packed.
        let location = lexical_normalize(&repo.location);
        let updates = location.join("profiles/updates");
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
        shipped.push((repo.name.clone(), repo.is_main, location));
    }
    if valid == 0 {
        return Ok(None);
    }
    Ok(Some(PendingMoves {
        tar: tar.into_inner().map_err(io)?,
        repos: shipped,
        case_insensitive,
        applied: prev,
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

/// The client helper only moves the database under the client root, so a plan
/// with moves for a client vdb elsewhere is refused before anything ships.
///
/// # Errors
///
/// The client vdb is not under the client root.
pub(crate) fn check_moves_reach_vdb(ctx: &RemoteContext) -> Result<(), String> {
    let (vdb, _) = client_vdb_placement(ctx);
    if matches!(ctx.vdb, ConfigPlacement::Server(_)) || client_vdb_under_root(ctx) {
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
fn ship_moves(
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
        .map(|repo| {
            let location = stage.join(repo[2].trim_start_matches('/'));
            updates_repo(&repo[0], repo[1] == "main", location)
        })
        .collect();
    let root = Path::new(root);
    let settings = GlobalUpdatesSettings {
        config_protect: protect.clone(),
        config_protect_mask: mask.clone(),
        key_root: Some(stage.to_path_buf()),
        ..vdb_settings(stage, case == "1")
    };
    match apply_moves(root, &repos, &settings) {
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

/// A repository that only its `profiles/updates` are read of.
fn updates_repo(name: &str, is_main: bool, location: PathBuf) -> portage_repo::RepoConfig {
    portage_repo::RepoConfig {
        name: name.to_string(),
        location,
        priority: 0,
        is_main,
        masters: Vec::new(),
        profile_formats: Vec::new(),
        cache_formats: Vec::new(),
        aliases: Vec::new(),
        sync_type: None,
        sync_uri: None,
        volatile: false,
        module_specific_options: Vec::new(),
        eclass_overrides: Vec::new(),
    }
}

/// Settings that move no binary package: `scratch` holds none.
fn vdb_settings(scratch: &Path, case_insensitive: bool) -> GlobalUpdatesSettings {
    GlobalUpdatesSettings {
        config_protect: String::new(),
        config_protect_mask: String::new(),
        case_insensitive,
        pkgdir: scratch.join("pkgdir"),
        multi_instance: false,
        binpkg_compress: None,
        binpkg_compress_flags: None,
        portage_bzip2_command: None,
        makeopts: None,
        compress_index: false,
        key_root: None,
    }
}

/// Applies the updates files of `repos` that `root` has not recorded.
fn apply_moves(
    root: &Path,
    repos: &[portage_repo::RepoConfig],
    settings: &GlobalUpdatesSettings,
) -> Result<bool, String> {
    run_global_updates(RunGlobalUpdatesArgs {
        root,
        repos,
        settings,
        privileged: crate::privileges::is_privileged(root),
        sandboxed: false,
        quiet: true,
        out: &mut std::io::sink(),
    })
}
