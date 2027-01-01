//! The `ebuild` commands that are not phases of the build chain: `clean`,
//! `help`, `nofetch`, `instprep`, `fetch` and `fetchall`.
// Portage: doebuild.py, bin/ebuild

use crate::ebuild_phases::{self, ShellBackend};
use std::path::Path;

/// What every command here needs from the invocation.
pub(crate) struct DirectCtx<'a> {
    pub(crate) ebuild_path: &'a Path,
    pub(crate) root: &'a Path,
    pub(crate) portage_tmpdir: &'a Path,
    pub(crate) distdir: &'a Path,
    pub(crate) config_root: &'a Path,
    pub(crate) shell: ShellBackend,
    pub(crate) debug: bool,
    pub(crate) build_env: &'a [(String, String)],
    pub(crate) features: &'a str,
}

/// `clean`: removes the build directory with the vendored `__dyn_clean`,
/// then the category and `portage` directories if they are left empty.
/// A missing build directory is already clean, as in `__dyn_clean`, and
/// must not be created just to be removed.
// Portage: bin/phase-functions.sh, __dyn_clean; _emerge/EbuildBuildDir.py:139-147
pub(crate) fn run_clean(ctx: &DirectCtx<'_>) -> Result<i32, String> {
    let env = ebuild_phases::compute_environment(ctx.ebuild_path, ctx.portage_tmpdir)?;
    if !env.portage_builddir().is_dir() {
        return Ok(0);
    }
    let status = ebuild_phases::run_clean(ebuild_phases::RunCleanArgs {
        ebuild_path: ctx.ebuild_path,
        root: ctx.root,
        portage_tmpdir: ctx.portage_tmpdir,
        build_env: ctx.build_env,
        debug: ctx.debug,
        config_root: ctx.config_root,
        shell: ctx.shell,
        log_file: ebuild_phases::PhaseLog::Inherit,
    })?;
    remove_empty_parents(&env);
    Ok(status)
}

/// Removes the (empty) category directory and `${PORTAGE_TMPDIR}/portage`.
/// The second one is a portuale choice: Portage leaves it.
fn remove_empty_parents(env: &ebuild_phases::Environment) {
    if let Some(category_dir) = env.portage_builddir().parent() {
        let _ = std::fs::remove_dir(category_dir);
        if let Some(portage_dir) = category_dir.parent() {
            let _ = std::fs::remove_dir(portage_dir);
        }
    }
}

/// `help`: prints the vendored `__dyn_help` text. Portage makes no build
/// directory for it, so the scratch the phase runner creates is removed.
// Portage: bin/phase-functions.sh, __dyn_help; doebuild.py:1279
pub(crate) fn run_help(ctx: &DirectCtx<'_>) -> Result<i32, String> {
    let status = ebuild_phases::run_single_phase(ebuild_phases::RunSinglePhaseArgs {
        ebuild_path: ctx.ebuild_path,
        phase: "help",
        root: ctx.root,
        portage_tmpdir: ctx.portage_tmpdir,
        debug: ctx.debug,
        config_root: ctx.config_root,
        shell: ctx.shell,
        build_env: ctx.build_env,
        log_file: ebuild_phases::PhaseLog::Inherit,
    })?;
    remove_scratch(ctx)?;
    Ok(status)
}

/// `nofetch`: runs the ebuild's `pkg_nofetch` when it has something to say.
// Portage: doebuild.py:1145-1157, _spawn_nofetch.py
pub(crate) fn run_nofetch(ctx: &DirectCtx<'_>) -> Result<i32, String> {
    let env = ebuild_phases::compute_environment(ctx.ebuild_path, ctx.portage_tmpdir)?;
    let restrict_fetch = ebuild_phases::package_restricts_fetch(&env);
    ebuild_phases::shared_runtime()?.block_on(ebuild_phases::run_nofetch(
        ebuild_phases::RunNofetchArgs {
            env: &env,
            root: ctx.root,
            debug: ctx.debug,
            config_root: ctx.config_root,
            shell: ctx.shell,
            restrict_fetch,
        },
    ));
    ebuild_phases::remove_nofetch_scratch(&env);
    Ok(0)
}

fn remove_scratch(ctx: &DirectCtx<'_>) -> Result<(), String> {
    let env = ebuild_phases::compute_environment(ctx.ebuild_path, ctx.portage_tmpdir)?;
    ebuild_phases::remove_nofetch_scratch(&env);
    Ok(())
}

/// `instprep`: the `install` chain first (Portage's `actionmap_deps`), then
/// the instprep phase.
// Portage: doebuild.py:900
pub(crate) fn run_instprep(ctx: &DirectCtx<'_>) -> Result<i32, String> {
    let status = ebuild_phases::run_commands(ebuild_phases::RunCommandsArgs {
        ebuild_path: ctx.ebuild_path,
        commands: &["install"],
        root: ctx.root,
        portage_tmpdir: ctx.portage_tmpdir,
        distdir: ctx.distdir,
        debug: ctx.debug,
        config_root: ctx.config_root,
        shell: ctx.shell,
        log_file: ebuild_phases::PhaseLog::Foreground,
        build_env: ctx.build_env,
        skip_noop_src_phases: false,
        skip_pretend: false,
    })?;
    if status != 0 {
        return Ok(status);
    }
    ebuild_phases::run_instprep(ebuild_phases::RunInstprepArgs {
        ebuild_path: ctx.ebuild_path,
        saved_env_bz2: None,
        seed: false,
        root: ctx.root,
        portage_tmpdir: ctx.portage_tmpdir,
        build_env: ctx.build_env,
        debug: ctx.debug,
        config_root: ctx.config_root,
        shell: ctx.shell,
        log_file: ebuild_phases::PhaseLog::Foreground,
        repo_name: None,
    })
}

/// `fetch` (the USE set) and `fetchall` (every `SRC_URI` file).
// Portage: doebuild.py:1377-1410
pub(crate) fn run_fetch(
    ctx: &DirectCtx<'_>,
    all_uri: bool,
    skip_manifest: bool,
) -> Result<i32, String> {
    let env = ebuild_phases::compute_environment(ctx.ebuild_path, ctx.portage_tmpdir)?;
    let args = ebuild_phases::FetchSourcesArgs {
        env: &env,
        root: ctx.root,
        distdir: ctx.distdir,
        debug: ctx.debug,
        config_root: ctx.config_root,
        shell: ctx.shell,
        features: ctx.features,
        use_flags: "",
    };
    let restrict_fetch = ebuild_phases::package_restricts_fetch(&env);
    let runtime = ebuild_phases::shared_runtime()?;
    if skip_manifest {
        eprintln!("!!! --skip-manifest: distfile digests are not verified");
    }
    let mode = ebuild_phases::FetchMode {
        all_uri,
        verify: !skip_manifest,
    };
    let fetched = runtime.block_on(ebuild_phases::fetch_sources_with(args, mode));
    ebuild_phases::remove_nofetch_scratch(&env);
    let Err(e) = fetched else {
        return Ok(0);
    };
    // Portage names only the file; `RESTRICT=fetch` already printed its notice.
    // Portage: fetch.py, "Couldn't download '%s'. Aborting."
    match e.split_once(": ") {
        _ if restrict_fetch => {}
        Some((file, _)) if !file.contains(' ') => {
            eprintln!("!!! Couldn't download '{file}'. Aborting.");
        }
        _ => eprintln!("!!! {e}"),
    }
    Ok(1)
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::process::Output;

    fn fixture(rel: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures")
            .join(rel)
    }

    /// Runs `portuale ebuild <fixture ebuild> <commands>` with a scratch
    /// `PORTAGE_TMPDIR` and `DISTDIR`.
    fn ebuild(ebuild_rel: &str, commands: &[&str], tmp: &Path, distdir: &Path) -> Output {
        crate::self_exe::hermetic_portuale()
            .arg("ebuild")
            .arg(fixture(ebuild_rel))
            .args(commands)
            .env("PORTAGE_TMPDIR", tmp)
            .env("DISTDIR", distdir)
            .env("GENTOO_MIRRORS", fixture("distfiles"))
            .output()
            .expect("spawn portuale")
    }

    fn entries(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .map(|d| {
                d.flatten()
                    .map(|e| e.file_name().to_string_lossy().into())
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        names
    }

    const PHASEPKG: &str = "repo/dev-libs/phasepkg/phasepkg-1.0.ebuild";
    const FETCHPKG: &str = "repo/dev-libs/p863fetch/p863fetch-1.0.ebuild";
    const NOFETCHPKG: &str = "repo/dev-libs/fetchrestrictpkg/fetchrestrictpkg-1.0.ebuild";

    /// Devmanual `ebuild.5`: `clean` removes the build tree; a missing one
    /// is already clean and must not be created.
    #[test]
    fn clean_on_a_missing_builddir_creates_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let out = ebuild(PHASEPKG, &["clean"], tmp.path(), tmp.path());
        assert!(out.status.success());
        assert!(entries(tmp.path()).is_empty());
    }

    /// A build directory another process holds is not cleaned until it is
    /// released (Portage's `EbuildBuildDir` lock).
    #[test]
    fn clean_waits_for_the_holder_of_the_build_directory() {
        let tmp = tempfile::tempdir().unwrap();
        let builddir = tmp.path().join("portage/dev-libs/phasepkg-1.0");
        std::fs::create_dir_all(&builddir).unwrap();
        let held = crate::portage_lock::PortageLockfile::acquire_new_lockfile(&builddir).unwrap();

        std::thread::scope(|s| {
            let run = s.spawn(|| ebuild(PHASEPKG, &["clean"], tmp.path(), tmp.path()));
            std::thread::sleep(std::time::Duration::from_secs(3));
            let kept = builddir.is_dir() && !run.is_finished();
            drop(held);
            let out = run.join().unwrap();
            assert!(kept, "the held build directory was cleaned");
            assert!(out.status.success());
            assert!(String::from_utf8_lossy(&out.stderr).contains("Waiting for lock"));
        });
        assert!(entries(tmp.path()).is_empty());
    }

    /// Portage `EbuildBuildDir.async_unlock` removes the empty category
    /// directory; removing `portage/` itself is a portuale choice.
    #[test]
    fn clean_removes_empty_category_and_portage_dirs() {
        let tmp = tempfile::tempdir().unwrap();
        let out = ebuild(PHASEPKG, &["unpack", "clean"], tmp.path(), tmp.path());
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(entries(tmp.path()).is_empty(), "{:?}", entries(tmp.path()));
    }

    #[test]
    fn clean_keeps_a_sibling_package_build() {
        let tmp = tempfile::tempdir().unwrap();
        let sibling = tmp.path().join("portage/dev-libs/other-1.0");
        std::fs::create_dir_all(&sibling).unwrap();
        let out = ebuild(PHASEPKG, &["unpack", "clean"], tmp.path(), tmp.path());
        assert!(out.status.success());
        assert!(sibling.is_dir());
        assert!(!tmp.path().join("portage/dev-libs/phasepkg-1.0").exists());
    }

    /// A list runs every command: `compile clean` builds, then cleans.
    #[test]
    fn a_list_with_clean_runs_both_commands() {
        let tmp = tempfile::tempdir().unwrap();
        let out = ebuild(PHASEPKG, &["compile", "clean"], tmp.path(), tmp.path());
        let stderr = String::from_utf8_lossy(&out.stderr);
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success(), "{stderr}");
        assert!(stdout.contains(">>> Compiling") || stderr.contains(">>> Compiling"));
        assert!(entries(tmp.path()).is_empty());
    }

    /// `bin/phase-functions.sh` `__dyn_help` text; no build dir is left.
    #[test]
    fn help_prints_the_help_text_and_leaves_no_build_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let out = ebuild(PHASEPKG, &["help"], tmp.path(), tmp.path());
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success());
        assert!(
            stdout.contains("How to use the ebuild command:"),
            "{stdout}"
        );
        assert!(entries(tmp.path()).is_empty());
    }

    /// `pkg_nofetch` output goes to stderr (`einfo`/`elog`); nothing stays behind.
    #[test]
    fn nofetch_prints_the_ebuilds_instructions_and_leaves_no_build_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let out = ebuild(NOFETCHPKG, &["nofetch"], tmp.path(), tmp.path());
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{stderr}");
        assert!(
            stderr.contains("Please download fetchrestrictpkg-1.0.tar.gz"),
            "{stderr}"
        );
        assert!(entries(tmp.path()).is_empty(), "{:?}", entries(tmp.path()));
    }

    #[test]
    fn nofetch_on_a_package_with_nothing_to_say_prints_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let out = ebuild(PHASEPKG, &["nofetch"], tmp.path(), tmp.path());
        assert!(out.status.success());
        assert!(out.stdout.is_empty() && out.stderr.is_empty());
    }

    /// Portage `actionmap_deps["instprep"] = ["install"]`: standalone
    /// `instprep` installs first, then stamps the image.
    #[test]
    fn instprep_runs_after_install_and_stamps_the_image() {
        let tmp = tempfile::tempdir().unwrap();
        let out = ebuild(PHASEPKG, &["instprep"], tmp.path(), tmp.path());
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let builddir = tmp.path().join("portage/dev-libs/phasepkg-1.0");
        assert!(builddir.join(".installed").is_file());
        assert!(builddir.join(".instprepped").is_file());
    }

    #[test]
    fn ebuild_fetch_downloads_the_use_set_only() {
        let tmp = tempfile::tempdir().unwrap();
        let dist = tmp.path().join("dist");
        let out = ebuild(FETCHPKG, &["fetch"], tmp.path(), &dist);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(entries(&dist), ["p863-a-1.0.tar.gz"]);
        assert!(!tmp.path().join("portage").exists());
    }

    /// Portage `fetchall`: every `SRC_URI` file whatever USE (doebuild.py:980-982).
    #[test]
    fn ebuild_fetchall_downloads_every_file() {
        let tmp = tempfile::tempdir().unwrap();
        let dist = tmp.path().join("dist");
        let out = ebuild(FETCHPKG, &["fetchall"], tmp.path(), &dist);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(entries(&dist), ["p863-a-1.0.tar.gz", "p863-b-1.0.tar.gz"]);
    }

    #[test]
    fn ebuild_fetch_is_a_noop_when_files_are_present() {
        let tmp = tempfile::tempdir().unwrap();
        let dist = tmp.path().join("dist");
        assert!(
            ebuild(FETCHPKG, &["fetch"], tmp.path(), &dist)
                .status
                .success()
        );
        let out = ebuild(FETCHPKG, &["fetch"], tmp.path(), &dist);
        assert!(out.status.success());
        assert!(!String::from_utf8_lossy(&out.stdout).contains("Downloading"));
    }

    #[test]
    fn ebuild_fetch_failure_names_the_file_and_exits_1() {
        let tmp = tempfile::tempdir().unwrap();
        let dist = tmp.path().join("dist");
        let out = crate::self_exe::hermetic_portuale()
            .arg("ebuild")
            .arg(fixture(FETCHPKG))
            .arg("fetch")
            .env("PORTAGE_TMPDIR", tmp.path())
            .env("DISTDIR", &dist)
            .env("GENTOO_MIRRORS", tmp.path().join("empty-mirror"))
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1));
        assert!(
            String::from_utf8_lossy(&out.stderr)
                .contains("!!! Couldn't download 'p863-a-1.0.tar.gz'. Aborting."),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}
