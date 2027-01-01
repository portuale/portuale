//! The build environment of one package: paths, directories, fake DISTDIR.

use crate::ebuild_phases::*;

/// The directory layout `doebuild_environment()` computes, `PORTAGE_BUILDDIR`-relative.
/// Portage: doebuild.py, doebuild_environment
pub(crate) struct Environment {
    pub(crate) ebuild_abs: PathBuf,
    pub(crate) pkg_dir: PathBuf,
    pub(crate) category: String,
    pub(crate) split: PackageSplit,
    pub(crate) eapi: String,
    pub(crate) portage_tmpdir: PathBuf,
    pub(crate) portage_builddir: PathBuf,
    /// Space-joined eclass names for `INHERITED`, from the ebuild's md5-cache entry
    /// (`_eclasses_`, else the older `INHERITED` list); unset outside a repo.
    /// Exported into every phase env (see `phase_env_vars`).
    pub(crate) inherited: Option<String>,
}

/// Where Portage keeps unmerge hooks' scratch build directories, separate
/// from the package being merged so their `${T}` trees cannot collide.
/// Portage: doebuild.py, doebuild_environment (`PKG_TMPDIR`)
pub(crate) fn unmerge_build_prefix(portage_tmpdir: &Path) -> PathBuf {
    portage_tmpdir.join("portage").join("._unmerge_")
}

/// Whether `phase` runs in the separate `._unmerge_` build directory.
/// Portage: doebuild.py, doebuild_environment
pub(crate) fn phase_uses_unmerge_builddir(phase: &str) -> bool {
    matches!(phase, "unmerge" | "prerm" | "postrm" | "cleanrm")
}

/// Arguments of [`compute_phase_environment`].
pub(crate) struct PhaseEnvironmentArgs<'a> {
    pub(crate) ebuild_path: &'a Path,
    pub(crate) portage_tmpdir: &'a Path,
    pub(crate) phase: &'a str,
}

/// The environment for `phase`: unmerge hooks run under the separate
/// `._unmerge_` tree.
/// Portage: doebuild.py, doebuild_environment
pub(crate) fn compute_phase_environment(
    args: PhaseEnvironmentArgs<'_>,
) -> Result<Environment, String> {
    let PhaseEnvironmentArgs {
        ebuild_path,
        portage_tmpdir,
        phase,
    } = args;
    compute_environment_in(
        ebuild_path,
        portage_tmpdir,
        phase_uses_unmerge_builddir(phase),
    )
}

pub(crate) fn compute_environment(
    ebuild_path: &Path,
    portage_tmpdir: &Path,
) -> Result<Environment, String> {
    compute_environment_in(ebuild_path, portage_tmpdir, false)
}

/// Like [`compute_environment`], with the unmerge hooks' separate
/// `._unmerge_` build directory.
/// Portage: doebuild.py, doebuild_environment
pub(crate) fn compute_unmerge_environment(
    ebuild_path: &Path,
    portage_tmpdir: &Path,
) -> Result<Environment, String> {
    compute_environment_in(ebuild_path, portage_tmpdir, true)
}

fn compute_environment_in(
    ebuild_path: &Path,
    portage_tmpdir: &Path,
    unmerge: bool,
) -> Result<Environment, String> {
    // The identity comes from the lexical repository path: a symlinked
    // package directory keeps its own category, while every read below still
    // follows the link to the real bytes.
    let ebuild_abs =
        std::path::absolute(ebuild_path).map_err(|e| format!("{}: {e}", ebuild_path.display()))?;
    let pkg_dir = ebuild_abs
        .parent()
        .ok_or_else(|| format!("{}: has no parent directory", ebuild_abs.display()))?
        .to_path_buf();
    // The category is the package dir's parent directory name
    // (<category>/<package>/<pf>.ebuild), read lexically.
    // Portage: doebuild.py, doebuild_environment
    let category = pkg_dir
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|s| s.to_str())
        .ok_or_else(|| {
            format!(
                "{}: cannot determine CATEGORY from path",
                ebuild_abs.display()
            )
        })?
        .to_string();

    let package_dir_name = pkg_dir
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| format!("{}: cannot determine package name", pkg_dir.display()))?;

    let ebuild_text = std::fs::read_to_string(&ebuild_abs)
        .map_err(|e| format!("{}: {e}", ebuild_abs.display()))?;
    let head_eapi = parse_eapi(&ebuild_text);
    let split = split_package(&ebuild_abs, package_dir_name)?;

    let build_prefix = if unmerge {
        unmerge_build_prefix(portage_tmpdir)
    } else {
        portage_tmpdir.join("portage")
    };
    let portage_builddir = build_prefix.join(&category).join(&split.pf);

    // `INHERITED` is the md5-cache `_eclasses_` names in order (stored tab-separated
    // with md5s); older caches carry a plain space list. Absent outside a repo.
    // The same entry also carries the normalized `EAPI`: Portage's phase EAPI
    // comes from the cache (`setcpv` → `aux_get`), not the head parse, and the
    // metadata writer word-splits every value (`echo ${!f}` in `bin/ebuild.sh`),
    // so `EAPI=" 8"` builds as `8` — while the head parse reads `"0"` (the PMS
    // head pattern matches neither). Outside a repo (or with no `EAPI` key)
    // the head value stands.
    // Portage: doebuild.py, doebuild_environment → setcpv
    let aux = repo_root_for(&pkg_dir).and_then(|repo_root| {
        portage_repo::repo_aux_metadata(&repo_root, &category, &split.pf).ok()
    });
    let inherited = aux.as_ref().and_then(|md| {
        if let Some(eclasses) = md.get("_eclasses_") {
            let names: Vec<&str> = eclasses.split('\t').step_by(2).collect();
            (!names.is_empty()).then(|| names.join(" "))
        } else {
            md.get("INHERITED")
                .map(|s| s.split_whitespace().collect::<Vec<_>>().join(" "))
                .filter(|s| !s.is_empty())
        }
    });
    let eapi = aux
        .as_ref()
        .and_then(|md| md.get("EAPI"))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or(head_eapi);

    // `${PORTAGE_BUILDDIR}/files` is always a symlink to the repo `files/` dir,
    // even dangling: consumers fail loudly either way, and `clean`'s `rm -f`
    // needs a link, not a directory. Skipped for a binary merge (self-loop).
    // Portage: prepare_build_dirs.py, _prepare_fake_filesdir
    let real_filesdir = pkg_dir.join("files");
    if pkg_dir != portage_builddir {
        ensure_fake_filesdir_link(&real_filesdir, &portage_builddir.join("files"));
    }

    Ok(Environment {
        ebuild_abs,
        pkg_dir,
        category,
        split,
        eapi,
        portage_tmpdir: portage_tmpdir.to_path_buf(),
        portage_builddir,
        inherited,
    })
}

impl Environment {
    /// `${PORTAGE_BUILDDIR}` (`${PORTAGE_TMPDIR}/portage/<cat>/<pf>`): callers hang
    /// their own temp subdirectories off it.
    pub(crate) fn portage_builddir(&self) -> &Path {
        &self.portage_builddir
    }
    /// `${PORTAGE_TMPDIR}`: must be an exported var when `FEATURES=sandbox` is on,
    /// for `bin/ebuild.sh`'s `addwrite`.
    pub(crate) fn portage_tmpdir(&self) -> &Path {
        &self.portage_tmpdir
    }
    pub(crate) fn d(&self) -> PathBuf {
        self.portage_builddir.join("image")
    }
    pub(crate) fn workdir(&self) -> PathBuf {
        self.portage_builddir.join("work")
    }
    /// `${T}`: also read by the per-package `elog` flush before the post-merge clean.
    pub(crate) fn t(&self) -> PathBuf {
        self.portage_builddir.join("temp")
    }
    pub(crate) fn s(&self) -> PathBuf {
        self.workdir().join(&self.split.p)
    }
    pub(crate) fn home(&self) -> PathBuf {
        self.portage_builddir.join("homedir")
    }
    pub(crate) fn filesdir(&self) -> PathBuf {
        self.portage_builddir.join("files")
    }
    /// `${PORTAGE_BUILDDIR}/distdir`: the per-package fake `DISTDIR`.
    /// Portage: config.py
    pub(crate) fn fake_distdir(&self) -> PathBuf {
        self.portage_builddir.join("distdir")
    }
    /// `${PORTAGE_BUILDDIR}/build-info`: pre-exists by packaging time — Portage's
    /// `__dyn_install` already created it and copied the ebuild file in.
    pub(crate) fn build_info(&self) -> PathBuf {
        self.portage_builddir.join("build-info")
    }
    /// `${PORTAGE_BUILDDIR}/.installed`: Portage's `__dyn_install` creates it on a
    /// successful `src_install`; `run_qmerge` skips the install phase when present.
    /// Portage: phase-functions.sh, doebuild.py
    pub(crate) fn installed_marker(&self) -> PathBuf {
        self.portage_builddir.join(".installed")
    }
}

/// `${PORTAGE_BUILDDIR}` of `ebuild_path`, worked out from the path alone:
/// [`compute_environment`] also creates it. `None` when the path names no
/// category.
pub(crate) fn builddir_of(ebuild_path: &Path, portage_tmpdir: &Path) -> Option<PathBuf> {
    let ebuild = std::path::absolute(ebuild_path).ok()?;
    let category = ebuild.parent()?.parent()?.file_name()?;
    let pf = ebuild.file_stem()?;
    Some(portage_tmpdir.join("portage").join(category).join(pf))
}

/// Creates the build directory, closed to others from the start: some callers
/// never reach [`set_workdir_mode`]. An existing one keeps its mode.
pub(crate) fn create_builddir(dir: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt as _;
    if let Some(parent) = dir.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
}

/// Links `${PORTAGE_BUILDDIR}/files` to the repo package dir's `files/`,
/// unconditionally — dangling included, like Portage.
///
/// Removal safety (the target may live anywhere, including the repo itself):
/// only the link entry (or a stray file) is ever `remove_file`d; a plain
/// directory is removed with `remove_dir_all`, strictly bounded to this one
/// known in-builddir path (never followed, never a user path). The parent
/// builddir is created first so a first-ever build has somewhere for the link.
/// Portage: prepare_build_dirs.py, _prepare_fake_filesdir
pub(crate) fn ensure_fake_filesdir_link(target: &Path, link_path: &Path) {
    if link_path
        .parent()
        .is_some_and(|parent| create_builddir(parent).is_err())
    {
        return;
    }
    match std::fs::read_link(link_path) {
        Ok(current) if current == target => {}
        _ => {
            match std::fs::symlink_metadata(link_path) {
                Ok(meta) if meta.file_type().is_symlink() || meta.file_type().is_file() => {
                    let _ = std::fs::remove_file(link_path);
                }
                Ok(_) => {
                    let _ = std::fs::remove_dir_all(link_path);
                }
                Err(_) => {}
            }
            let _ = std::os::unix::fs::symlink(target, link_path);
        }
    }
}

/// `${PORTAGE_BUILDDIR}/distdir` holds one symlink per file of the package's `A`,
/// each pointing at the actual dir, so a phase sees only its declared distfiles.
/// Anything else in it is removed; a wrong-target symlink is recreated. The
/// portage-gid chown is left out (like every builddir directory).
/// Portage: prepare_build_dirs.py, _prepare_fake_distdir
pub(crate) fn prepare_fake_distdir(
    env: &Environment,
    actual: &Path,
    alist: &[String],
) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let fake = env.fake_distdir();
    let io = |path: &Path, e: std::io::Error| format!("{}: {e}", path.display());
    if !std::fs::symlink_metadata(&fake).is_ok_and(|m| m.is_dir()) {
        // A non-directory squatter must go before the dir is (re)created.
        if std::fs::symlink_metadata(&fake).is_ok() {
            std::fs::remove_file(&fake).map_err(|e| io(&fake, e))?;
        }
        std::fs::create_dir_all(&fake).map_err(|e| io(&fake, e))?;
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755))
            .map_err(|e| io(&fake, e))?;
    }
    for entry in std::fs::read_dir(&fake).map_err(|e| io(&fake, e))? {
        let entry = entry.map_err(|e| io(&fake, e))?;
        let path = entry.path();
        let meta = std::fs::symlink_metadata(&path).map_err(|e| io(&path, e))?;
        let keep = meta.file_type().is_symlink()
            && alist
                .iter()
                .any(|x| std::ffi::OsStr::new(x) == entry.file_name());
        if keep {
            continue;
        }
        if meta.is_dir() {
            std::fs::remove_dir_all(&path).map_err(|e| io(&path, e))?;
        } else {
            std::fs::remove_file(&path).map_err(|e| io(&path, e))?;
        }
    }
    for x in alist {
        let link = fake.join(x);
        let target = actual.join(x);
        match std::fs::read_link(&link) {
            Ok(current) if current == target => continue,
            Ok(_) => std::fs::remove_file(&link).map_err(|e| io(&link, e))?,
            Err(_) => {}
        }
        std::os::unix::fs::symlink(&target, &link).map_err(|e| io(&link, e))?;
    }
    Ok(())
}

pub(crate) fn create_directories(env: &Environment) -> Result<(), String> {
    create_builddir(&env.portage_builddir)
        .map_err(|e| format!("{}: {e}", env.portage_builddir.display()))?;
    // `WORKDIR` is created up front like the rest: Portage's
    // `prepare_build_dirs` (`_prepare_workdir`) brings it to life for every
    // build-dir phase, which is what lets a later `unpack` notice it
    // predates `.unpacked`. `S` stays uncreated: only `unpack` extracting an
    // archive or the ebuild itself may bring it to life, so a source-less
    // ebuild still fails the `[[ -d ${S} ]]` check.
    // `D` stays uncreated too: whoever writes there first must own it.
    for dir in [
        env.t(),
        env.workdir(),
        env.home(),
        env.filesdir(),
        // `bin/ebuild.sh` sources into `${PORTAGE_BUILDDIR}/empty` when it exists
        // (its "safe cwd" branch); always pre-created so the fallback never triggers.
        env.portage_builddir.join("empty"),
        // `${T}/logging`: without it `__elog_base` silently drops all elog output.
        env.t().join("logging"),
    ] {
        // `files` is a (possibly dangling) symlink, never a dir: don't follow it.
        if dir == env.filesdir()
            && std::fs::symlink_metadata(&dir).is_ok_and(|m| m.file_type().is_symlink())
        {
            continue;
        }
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    Ok(())
}

/// Gives the build directory and `WORKDIR` the mode `PORTAGE_WORKDIR_MODE` of
/// `vars` asks for, whatever the umask or an earlier run left. 0700 when it is
/// not set or no octal number: others may not read an unfinished build.
// Portage: prepare_build_dirs.py, _prepare_workdir
pub(crate) fn set_workdir_mode(env: &Environment, vars: &[(String, String)]) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let wanted = vars.iter().rev().find(|(k, _)| k == "PORTAGE_WORKDIR_MODE");
    let mode = match wanted.map(|(_, value)| (value, u32::from_str_radix(value.trim(), 8))) {
        None => 0o700,
        Some((_, Ok(mode))) if mode & !0o7777 == 0 => mode,
        Some((value, _)) => {
            eprintln!("!!! PORTAGE_WORKDIR_MODE=\"{value}\" is no file mode: using 0700.");
            0o700
        }
    };
    for dir in [env.portage_builddir().to_path_buf(), env.workdir()] {
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(mode))
            .map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    Ok(())
}
