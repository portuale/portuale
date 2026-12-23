//! Placing the client's config root on the server.

use crate::remote::*;

// --- Resolve-path support ------------------------------------------------------

/// Temporarily set an environment variable for a resolve run, restoring
/// the previous value on drop. `unsafe` because `std::env::set_var` is
/// (edition 2024):
/// SAFETY: the guarded region is `mrg`'s synchronous resolve path --
/// binary-only, so no build threads spawn, and nothing else in the
/// process writes these variables concurrently.
pub(crate) struct EnvOverride {
    key: &'static str,
    previous: Option<std::ffi::OsString>,
}

impl EnvOverride {
    pub(crate) fn set(key: &'static str, value: &std::path::Path) -> Self {
        let previous = std::env::var_os(key);
        // SAFETY: see the struct doc comment.
        unsafe {
            std::env::set_var(key, value);
        }
        Self { key, previous }
    }
}

impl Drop for EnvOverride {
    fn drop(&mut self) {
        // SAFETY: see the struct doc comment.
        unsafe {
            match &self.previous {
                Some(value) => std::env::set_var(self.key, value),
                None => std::env::remove_var(self.key),
            }
        }
    }
}

/// A placed `/etc/portage` config root for a resolve run: `Server`
/// paths are used directly, `Client` trees are pulled once into a temp
/// dir re-rooted as `<tmp>/etc/portage` (a valid `PORTAGE_CONFIGROOT`)
/// with `PORTAGE_CONFIGROOT` overridden for the whole resolve. The pulled temp
/// dir is removed best-effort on drop; the pulled tree additionally
/// carries a remapped `make.profile` (see `place_config_root`,
/// `remap_client_make_profile`).
/// Shared by `run_remote_resolve` and `run_bundle_stage`.
pub(crate) struct PlacedConfig {
    /// The dir to resolve from (the server path, or the pulled temp root).
    pub(crate) dir: std::path::PathBuf,
    pub(crate) _config_guard: EnvOverride,
    /// Temp dir holding a pulled client tree (`None` for `Server`).
    pub(crate) tmp: Option<std::path::PathBuf>,
}

impl Drop for PlacedConfig {
    fn drop(&mut self) {
        if let Some(tmp) = &self.tmp {
            let _ = std::fs::remove_dir_all(tmp);
        }
    }
}

/// Lexically normalize an absolute path (fold `.`/`..` without touching
/// the filesystem -- the client tree isn't here, only pulled symlink text).
pub(crate) fn lexical_normalize(path: &std::path::Path) -> std::path::PathBuf {
    use std::path::Component;
    let mut out = std::path::PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(prefix) => out.push(prefix.as_os_str()),
            Component::RootDir => out.push("/"),
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            Component::Normal(part) => out.push(part),
        }
    }
    if out.as_os_str().is_empty() {
        out.push("/");
    }
    out
}

/// Resolve a pulled client `make.profile` symlink against the server's
/// repos: only dangling symlinks whose target text names a repo profile
/// (a `/profiles/` component) are rewritten -- to the same-named server
/// repo's profile, else the first server repo providing it. Anything else
/// is left alone; nothing found is a hard `mrg: !!! …` error naming the
/// target, never a silent empty chain.
// Portage: package/ebuild/config.py, make.profile location warning
pub(crate) fn remap_client_make_profile(
    tmp: &std::path::Path,
    client_etc_portage: &str,
    server_config_root: &std::path::Path,
) -> Result<(), String> {
    let link = tmp.join("etc/portage/make.profile");
    let meta = match link.symlink_metadata() {
        Ok(meta) => meta,
        Err(_) => return Ok(()),
    };
    if !meta.file_type().is_symlink() {
        return Ok(());
    }
    // Already resolving inside the pulled tree: leave it -- only
    // dangling links need the server-repo mapping.
    if link.is_dir() {
        return Ok(());
    }
    // The link target *text*, never followed on the client; relative
    // targets resolve against the client's own `/etc/portage`.
    let target = std::fs::read_link(&link)
        .map_err(|e| format!("mrg: reading the pulled client make.profile link: {e}"))?;
    let target_text = target.display().to_string();
    let client_abs = if target.is_absolute() {
        target.clone()
    } else {
        lexical_normalize(&std::path::Path::new(client_etc_portage).join(&target))
    };
    let client_abs_text = client_abs.to_string_lossy().into_owned();
    let Some(split) = client_abs_text.find("/profiles/") else {
        return Ok(());
    };
    let prefix = lexical_normalize(std::path::Path::new(&client_abs_text[..split]));
    let rel = client_abs_text[split + "/profiles/".len()..].to_string();
    if rel.is_empty() {
        return Err(format!(
            "mrg: !!! the pulled client make.profile points at {target_text}, which names no profile under profiles/"
        ));
    }
    // The pulled client `repos.conf` (if any) names the repo whose
    // `location` is the link prefix; the same-named server repo
    // provides the profile.
    let client_repo_name: Option<String> = if tmp
        .join("etc/portage/repos.conf")
        .symlink_metadata()
        .is_ok()
    {
        portage_repo::find_repos(tmp).ok().and_then(|repos| {
            repos.into_iter().find_map(|repo| {
                (lexical_normalize(&repo.location) == prefix).then(|| repo.name.clone())
            })
        })
    } else {
        None
    };
    let server_repos = portage_repo::find_repos(server_config_root).map_err(|e| {
        format!(
            "mrg: !!! the pulled client make.profile points at {target_text}, and the server repos cannot be listed: {e}"
        )
    })?;
    // The same-named server repo first, then every server repo in
    // priority order with main first: the first existing
    // `<location>/profiles/<rel>` wins.
    let mut ordered: Vec<&portage_repo::RepoConfig> = Vec::new();
    if let Some(name) = client_repo_name.as_deref() {
        ordered.extend(server_repos.iter().filter(|repo| repo.name == name));
    }
    ordered.extend(server_repos.iter().filter(|repo| {
        client_repo_name
            .as_deref()
            .is_none_or(|name| repo.name != name)
    }));
    for repo in ordered {
        let candidate = repo.location.join("profiles").join(&rel);
        if candidate.is_dir() {
            std::fs::remove_file(&link)
                .map_err(|e| format!("mrg: replacing the pulled client make.profile link: {e}"))?;
            std::os::unix::fs::symlink(&candidate, &link).map_err(|e| {
                format!(
                    "mrg: pointing the pulled client make.profile at {}: {e}",
                    candidate.display()
                )
            })?;
            return Ok(());
        }
    }
    // Nothing found -- fail loudly, naming the target.
    let name_note = client_repo_name
        .as_deref()
        .map_or(String::new(), |name| format!(" for client repo {name:?}"));
    Err(format!(
        "mrg: !!! the pulled client make.profile points at {target_text}: no server repo provides profiles/{rel}{name_note} ({} server repo(s) checked)",
        server_repos.len()
    ))
}

/// Place `/etc/portage` per `ConfigPlacement` (see `PlacedConfig`).
/// `Err` is a pull failure (already a full `mrg: …` line); callers
/// print it and exit 1, like the resolve path's own errors.
pub(crate) fn place_config_root(
    ctx: &RemoteContext,
    control: Option<&std::path::Path>,
) -> Result<PlacedConfig, String> {
    // `make.globals` is the program's own file (embedded in `portage-profile`),
    // never read from a config root, so nothing is staged for it.
    // Portage: config.py, global_config_path
    let server_config_root = portage_repo::config_root_from_env();
    let (dir, tmp): (std::path::PathBuf, Option<std::path::PathBuf>) = match &ctx.etc_portage {
        ConfigPlacement::Server(path) => (std::path::PathBuf::from(path), None),
        ConfigPlacement::Client(path) => {
            let tmp = TempDir::new("portuale-remote-etc").keep();
            // The pulled tree is the *contents* of the client's
            // `/etc/portage`; re-root it as `<tmp>/etc/portage`.
            let pulled_portage = tmp.join("etc/portage");
            if let Err(message) = pull_dir(ctx, control, path, &pulled_portage) {
                // Best-effort: don't leave a partial pull behind.
                let _ = std::fs::remove_dir_all(&tmp);
                return Err(message);
            }
            // A pulled `make.profile` may dangle when the client holds
            // its repos elsewhere: remap its target text against the
            // server's repos before the override below (server repos
            // must be listed from the server root).
            if let Err(message) = remap_client_make_profile(&tmp, path, &server_config_root) {
                let _ = std::fs::remove_dir_all(&tmp);
                return Err(message);
            }
            // The pulled tree may hold no `repos.conf` at all while the
            // server holds the repos: seed the server's own global
            // `repos.conf`, but only when the pulled tree has none -- a
            // client file, if present, still wins. The loud `NoReposConf`
            // error is kept otherwise, never a silent empty repo set.
            let server_repos_conf = server_config_root.join("usr/share/portage/config/repos.conf");
            if tmp
                .join("etc/portage/repos.conf")
                .symlink_metadata()
                .is_err()
                && server_repos_conf.is_file()
                && let Err(e) =
                    std::fs::copy(&server_repos_conf, tmp.join("etc/portage/repos.conf"))
            {
                let _ = std::fs::remove_dir_all(&tmp);
                return Err(format!(
                    "mrg: staging the server repos.conf under {}: {e}",
                    tmp.display()
                ));
            }
            (tmp.clone(), Some(tmp.clone()))
        }
    };
    let guard = EnvOverride::set("PORTAGE_CONFIGROOT", &dir);
    Ok(PlacedConfig {
        dir,
        _config_guard: guard,
        tmp,
    })
}

/// A stand-in `ROOT` on the server that holds the client's installed state,
/// so the resolve never reads or writes the server's own. Removed on drop.
pub(crate) struct ClientRoot {
    _root: EnvOverride,
    _running_root: EnvOverride,
    _dir: TempDir,
}

/// A temp dir holding the client's `etc/profile.env`, to load the config
/// from without the server's `ROOT`.
///
/// # Errors
///
/// The pull failed.
pub(crate) fn place_client_env(
    ctx: &RemoteContext,
    control: Option<&std::path::Path>,
) -> Result<TempDir, String> {
    let dir = TempDir::new("portuale-remote-env");
    pull_files(ctx, control, &ctx.root, &["etc/profile.env"], dir.path())?;
    Ok(dir)
}

/// The client's environment files the config and the library search read,
/// and its news read state.
const CLIENT_FILES: &[&str] = &["etc/profile.env", "etc/ld.so.conf", "var/lib/gentoo/news"];

/// Build the [`ClientRoot`] and point `ROOT` and `PORTAGE_RUNNING_ROOT` at
/// it: the client's installed database (pulled, or the `server:` tree of
/// `--remote-vdb`), its world files, preserved-library registry and the
/// environment files the config reads.
///
/// # Errors
///
/// A pull that fails, or a local write under the temp dir.
pub(crate) fn place_client_root(
    ctx: &mut RemoteContext,
    control: Option<&std::path::Path>,
) -> Result<ClientRoot, String> {
    let server_root = portage_repo::root_from_env();
    let dir = TempDir::new("portuale-remote-root");
    let root = dir.path();
    let io = |e: std::io::Error| format!("mrg: preparing the client root: {e}");
    let mut files = CLIENT_FILES.to_vec();
    files.extend(portage_vdb::STORE_FILES);
    // The client's record of the package moves it has applied.
    if matches!(ctx.vdb, ConfigPlacement::Client(_)) {
        files.push("var/cache/edb/mtimedb");
    }
    pull_files(ctx, control, &ctx.root, &files, root)?;
    let vdb = portage_vdb::for_root(root)
        .vdb_dir()
        .ok_or("mrg: preparing the client root: no installed database")?;
    if let Some(parent) = vdb.parent() {
        std::fs::create_dir_all(parent).map_err(io)?;
    }
    match &ctx.vdb {
        ConfigPlacement::Client(path) => {
            pull_dir(ctx, control, path, &vdb)?;
            ctx.pulled_vdb = Some(vdb);
        }
        ConfigPlacement::Server(path) => {
            let path = std::path::absolute(path).map_err(io)?;
            std::os::unix::fs::symlink(path, &vdb).map_err(io)?;
        }
    }
    // The binhost index cache stays on the server.
    let cache = match &ctx.edb {
        Some(edb) => std::path::absolute(edb).map_err(io)?,
        None => server_root.join("var/cache/edb"),
    }
    .join("binhost");
    if std::fs::create_dir_all(&cache).is_ok() {
        std::fs::create_dir_all(root.join("var/cache/edb")).map_err(io)?;
        std::os::unix::fs::symlink(&cache, root.join("var/cache/edb/binhost")).map_err(io)?;
    }
    stand_in_preserved_libs(ctx, control, root)?;
    ctx.stand_in = Some(root.to_path_buf());
    Ok(ClientRoot {
        _root: EnvOverride::set("ROOT", root),
        _running_root: EnvOverride::set("PORTAGE_RUNNING_ROOT", root),
        _dir: dir,
    })
}

/// An empty file for every library of the client's registry that the client
/// still has: the resolve drops registry paths that do not exist under `ROOT`.
fn stand_in_preserved_libs(
    ctx: &RemoteContext,
    control: Option<&std::path::Path>,
    root: &std::path::Path,
) -> Result<(), String> {
    let Ok(registry) = portage_vdb::for_root(root).preserved_libs() else {
        return Ok(());
    };
    let mut wanted = Vec::new();
    for path in registry.entries.values().flat_map(|entry| &entry.paths) {
        // Client text: fold `..` so nothing lands outside `root`, and
        // never write through the linked database.
        let path = lexical_normalize(&std::path::Path::new("/").join(path));
        if let Ok(relative) = path.strip_prefix("/")
            && !relative.starts_with("var")
        {
            wanted.push(relative.to_string_lossy().into_owned());
        }
    }
    if wanted.is_empty() {
        return Ok(());
    }
    let io = |e: std::io::Error| format!("mrg: preparing the client root: {e}");
    for relative in client_files(ctx, control, &ctx.root, &wanted)? {
        // Only names that were asked for.
        if !wanted.contains(&relative) {
            continue;
        }
        let file = root.join(relative);
        if let Some(parent) = file.parent() {
            std::fs::create_dir_all(parent).map_err(io)?;
        }
        std::fs::write(file, "").map_err(io)?;
    }
    Ok(())
}
