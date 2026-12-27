//! Portage's short-circuit lines around the phase chain: the stamp skip
//! pair, the WORKDIR freshness lines, and the stale-environment notice.
//! The Rust side prints them before spawning anything, so the vendored
//! bash's own differently-worded skip texts never surface (S5 before S6).
//! Portage: bin/ebuild (stale_env_warning), package/ebuild/doebuild.py
//! (spawnebuild, the WORKDIR block)

use super::{Environment, feature_token_present};

use md5::{Digest as _, Md5};
use std::path::Path;

/// `bin/ebuild`'s `build_dir_phases`: only invocations naming one of these
/// consult `${T}/environment` for the stale-env notice (`pretend` alone and
/// `clean`/`unmerge`/standalone phases never do).
/// Portage: bin/ebuild:254-265
pub(crate) const BUILD_DIR_PHASES: &[&str] = &[
    "setup",
    "unpack",
    "prepare",
    "configure",
    "compile",
    "test",
    "install",
    "package",
    "rpm",
    "merge",
    "qmerge",
];

/// The stamp file Portage checks before spawning `phase`, relative to
/// `${PORTAGE_BUILDDIR}` (`pretend` -> `.pretended`, `unpack` ->
/// `.unpacked`, `configure` -> `.configured`, and so on).
/// Portage: doebuild.py, spawnebuild (`f".{mydo.rstrip('e')}ed"`)
pub(crate) fn stamp_file_name(phase: &str) -> String {
    format!(".{}ed", phase.trim_end_matches('e'))
}

/// Whether `phase` is skipped without spawning: its stamp exists, except
/// `install` under `noauto` (which always re-runs).
/// Portage: doebuild.py, spawnebuild (`if not (mydo == "install" and
/// "noauto" in mysettings.features)`)
pub(crate) fn is_stamped(builddir: &Path, phase: &str, features: &str) -> bool {
    if phase == "install" && feature_token_present(features, "noauto") {
        return false;
    }
    builddir.join(stamp_file_name(phase)).exists()
}

/// The two stdout lines for a skipped phase, in order.
/// Portage: doebuild.py, spawnebuild
pub(crate) fn stamp_skip_lines(phase: &str, pf: &str, builddir: &Path) -> [String; 2] {
    [
        format!(">>> It appears that '{phase}' has already executed for '{pf}'; skipping."),
        format!(
            ">>> Remove '{}' to force {phase}.",
            builddir.join(stamp_file_name(phase)).display()
        ),
    ]
}

/// What the WORKDIR freshness check found.
pub(crate) enum WorkdirCheck {
    /// `WORKDIR` does not exist yet: a fresh build, and Portage prints nothing.
    Fresh,
    /// The stdout lines, in order. A stale tree was already wiped for
    /// recreation; the caller re-creates it with the build dirs.
    Lines(Vec<String>),
}

/// Portage's WORKDIR block for a chain containing `unpack`, checked before
/// any directory is created: a missing `WORKDIR` is silent; without
/// `.unpacked` the dir is recreated (`>>> Not marked as unpacked;
/// recreating WORKDIR...`); otherwise every distfile's mtime is compared
/// against `WORKDIR` (`>>> Checking ...` each, `>>> Timestamp of ... has
/// changed; recreating WORKDIR...` on the first newer one) and only a fully
/// up-to-date tree prints `>>> WORKDIR is up-to-date, keeping...`.
/// Portage: doebuild.py (`>>> Not marked as unpacked`, `>>> WORKDIR is up-to-date`)
pub(crate) fn check_workdir(
    builddir: &Path,
    workdir: &Path,
    distdir: &Path,
    alist: &[String],
) -> WorkdirCheck {
    let workdir_mtime = match std::fs::metadata(workdir).and_then(|meta| meta.modified()) {
        Ok(mtime) => mtime,
        Err(_) => return WorkdirCheck::Fresh,
    };
    if !builddir.join(stamp_file_name("unpack")).exists() {
        remove_workdir(workdir);
        return WorkdirCheck::Lines(vec![
            ">>> Not marked as unpacked; recreating WORKDIR...".to_string(),
        ]);
    }
    let mut lines = Vec::new();
    for file in alist {
        lines.push(format!(">>> Checking {file}'s mtime..."));
        let newer = std::fs::metadata(distdir.join(file))
            .and_then(|meta| meta.modified())
            .is_ok_and(|mtime| mtime > workdir_mtime);
        if newer {
            lines.push(format!(
                ">>> Timestamp of {file} has changed; recreating WORKDIR..."
            ));
            remove_workdir(workdir);
            return WorkdirCheck::Lines(lines);
        }
    }
    lines.push(">>> WORKDIR is up-to-date, keeping...".to_string());
    WorkdirCheck::Lines(lines)
}

/// Wipe `WORKDIR` for recreation. Only this one known in-builddir path is
/// ever removed (never followed when it is a link).
fn remove_workdir(workdir: &Path) {
    if std::fs::remove_dir_all(workdir).is_err() {
        let _ = std::fs::remove_file(workdir);
    }
}

/// The stale-env notice bodies (`>>> ` prefix added by the caller):
/// `bin/ebuild` prints them to stderr when `${T}/environment` survives
/// from a previous run (`portage.writemsg` defaults to stderr, and the
/// `${T}` stays literal).
/// Portage: bin/ebuild:363-389 (stale_env_warning)
pub(crate) fn stale_env_lines(pf: &str) -> Vec<String> {
    let msg = format!(
        "Existing ${{T}}/environment for '{pf}' will be sourced. Run 'clean' to start \
         with a fresh environment."
    );
    crate::emerge_build::wrap_words(&msg, 70)
}

/// The file in `${T}` recording the ebuild digest and `USE` of the
/// build whose stamps were kept.
const BUILD_INPUTS_MARKER: &str = ".portuale-build-inputs";

/// Build state `__dyn_clean` keeps under `keepwork` / `keeptemp`, plus
/// `.installed` from a direct `ebuild` build.
const KEPT_BUILD_STATE: &[&str] = &[
    ".ebuild_changed",
    ".pretended",
    ".setuped",
    ".unpacked",
    ".prepared",
    ".configured",
    ".compiled",
    ".tested",
    ".installed",
    ".packaged",
    ".instprepped",
    ".die_hooks",
    ".exit_status",
    ".src_patches",
];

/// The marker content for one build: the ebuild digest and the resolved
/// `USE`, separated by a newline.
pub(crate) fn build_inputs_value(ebuild_bytes: &[u8], use_flags: &str) -> String {
    format!(
        "{}\n{}\n",
        portage_util::hex_lower(&Md5::digest(ebuild_bytes)),
        use_flags
    )
}

/// Arguments of [`reset_stale_kept_state`].
pub(crate) struct ResetStaleKeptStateArgs<'a> {
    pub(crate) env: &'a Environment,
    pub(crate) ebuild_path: &'a Path,
    pub(crate) use_flags: &'a str,
    pub(crate) extra_env: &'a [(String, String)],
    pub(crate) root: &'a Path,
    pub(crate) config_root: &'a Path,
}

/// Drops the kept build state when the ebuild or `USE` changed since the
/// marker was written, returning the marker text to write. Missing markers
/// beside existing kept state are stale too.
pub(crate) fn reset_stale_kept_state(
    args: ResetStaleKeptStateArgs<'_>,
) -> Result<Option<String>, String> {
    let ResetStaleKeptStateArgs {
        env,
        ebuild_path,
        use_flags,
        extra_env,
        root,
        config_root,
    } = args;
    let bytes =
        std::fs::read(ebuild_path).map_err(|e| format!("{}: {e}", ebuild_path.display()))?;
    let effective_use = if extra_env.iter().any(|(k, _)| k == "USE") {
        use_flags.to_string()
    } else {
        super::phase_standalone_base_env(env, config_root, root, "install", extra_env).0
    };
    let current = build_inputs_value(&bytes, &effective_use);
    let marker = env.t().join(BUILD_INPUTS_MARKER);
    let previous = std::fs::read_to_string(&marker).ok();
    if previous.as_deref() == Some(current.as_str()) {
        return Ok(None);
    }
    let builddir = env.portage_builddir();
    let has_kept_state = KEPT_BUILD_STATE
        .iter()
        .any(|name| builddir.join(name).exists());
    if previous.is_some() || has_kept_state {
        invalidate_kept_state(env)?;
    }
    Ok(Some(current))
}

/// Removes every marker and directory a kept build state carries. `T` holds
/// the marker that calls the rest stale, so it goes last: after a failure
/// the next run finds it and tries again.
///
/// # Errors
/// Something could not be removed, and would pass for part of the new build.
fn invalidate_kept_state(env: &Environment) -> Result<(), String> {
    let builddir = env.portage_builddir();
    for path in [env.d(), env.build_info(), env.workdir()] {
        remove_kept_path(&path)?;
    }
    for name in KEPT_BUILD_STATE {
        remove_kept_path(&builddir.join(name))?;
    }
    remove_kept_path(&env.t())
}

fn remove_kept_path(path: &Path) -> Result<(), String> {
    let removed = std::fs::symlink_metadata(path).and_then(|meta| {
        if meta.is_dir() {
            std::fs::remove_dir_all(path)
        } else {
            std::fs::remove_file(path)
        }
    });
    match removed {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            Err(format!("{}: {e}", path.display()))
        }
        _ => Ok(()),
    }
}

/// Writes the inputs marker after the build directory exists.
pub(crate) fn write_build_inputs_marker(env: &Environment, value: &str) -> Result<(), String> {
    let path = env.t().join(BUILD_INPUTS_MARKER);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    std::fs::write(&path, value).map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    use portage_util::TempDir;

    #[test]
    fn stamp_names_match_portages_rstrip_e_rule() {
        let cases = [
            ("pretend", ".pretended"),
            ("setup", ".setuped"),
            ("unpack", ".unpacked"),
            ("prepare", ".prepared"),
            ("configure", ".configured"),
            ("compile", ".compiled"),
            ("test", ".tested"),
            ("install", ".installed"),
        ];
        for (phase, stamp) in cases {
            assert_eq!(stamp_file_name(phase), stamp, "phase {phase}");
        }
    }

    #[test]
    fn skip_lines_match_the_s02_capture_verbatim() {
        // Portage 3.0.82.2, S0 cell `s02-unpack-again` stdout lines 2-3
        // (full argv `ebuild t348-b-phases-8.ebuild unpack`).
        let builddir = Path::new("/tmp/portage/app-misc/t348-b-phases-8");
        let [first, second] = stamp_skip_lines("pretend", "t348-b-phases-8", builddir);
        assert_eq!(
            first,
            ">>> It appears that 'pretend' has already executed for \
             't348-b-phases-8'; skipping."
        );
        assert_eq!(
            second,
            ">>> Remove '/tmp/portage/app-misc/t348-b-phases-8/.pretended' \
             to force pretend."
        );
    }

    #[test]
    fn only_install_under_noauto_ignores_its_stamp() {
        let dir = TempDir::new("stamp-skip-noauto");
        let builddir: &Path = &dir;
        std::fs::write(builddir.join(".installed"), []).unwrap();
        std::fs::write(builddir.join(".unpacked"), []).unwrap();
        assert!(
            is_stamped(builddir, "install", "-sandbox -news"),
            "install without noauto skips"
        );
        assert!(
            !is_stamped(builddir, "install", "-sandbox -news noauto"),
            "install under noauto re-runs (S0 cell s06)"
        );
        assert!(
            is_stamped(builddir, "unpack", "-sandbox noauto"),
            "noauto exempts install only"
        );
        assert!(
            !is_stamped(builddir, "compile", ""),
            "a missing stamp never skips"
        );
    }

    #[test]
    fn stale_env_wraps_exactly_like_the_s02_capture() {
        // Portage 3.0.82.2, S0 cell `s02-unpack-again` stderr lines 9-10.
        assert_eq!(
            stale_env_lines("t348-b-phases-8"),
            vec![
                "Existing ${T}/environment for 't348-b-phases-8' will be \
                 sourced. Run"
                    .to_string(),
                "'clean' to start with a fresh environment.".to_string(),
            ]
        );
    }

    #[test]
    fn missing_workdir_is_silent_like_the_s01_capture() {
        let dir = TempDir::new("stamp-skip-fresh-workdir");
        let builddir = dir.join("portage/cat/pkg-1");
        std::fs::create_dir_all(&builddir).unwrap();
        assert!(matches!(
            check_workdir(&builddir, &builddir.join("work"), &dir, &[]),
            WorkdirCheck::Fresh
        ));
    }

    #[test]
    fn workdir_without_unpacked_stamp_recreates() {
        let dir = TempDir::new("stamp-skip-not-marked");
        let builddir = dir.join("portage/cat/pkg-1");
        let workdir = builddir.join("work");
        std::fs::create_dir_all(&workdir).unwrap();
        std::fs::write(workdir.join("stale.txt"), "stale\n").unwrap();
        let WorkdirCheck::Lines(lines) = check_workdir(&builddir, &workdir, &dir, &[]) else {
            panic!("expected the Not-marked line");
        };
        assert_eq!(
            lines,
            vec![">>> Not marked as unpacked; recreating WORKDIR...".to_string()]
        );
        assert!(!workdir.exists(), "the stale tree is wiped for recreation");
    }

    #[test]
    fn stamped_workdir_with_empty_alist_is_up_to_date() {
        // The S0 shape: t348-b-phases-8 has no SRC_URI, so no `Checking`
        // lines precede the verdict (s02 stdout line 1).
        let dir = TempDir::new("stamp-skip-up-to-date");
        let builddir = dir.join("portage/cat/pkg-1");
        let workdir = builddir.join("work");
        std::fs::create_dir_all(&workdir).unwrap();
        std::fs::write(builddir.join(".unpacked"), []).unwrap();
        let WorkdirCheck::Lines(lines) = check_workdir(&builddir, &workdir, &dir, &[]) else {
            panic!("expected the up-to-date line");
        };
        assert_eq!(
            lines,
            vec![">>> WORKDIR is up-to-date, keeping...".to_string()]
        );
        assert!(workdir.exists(), "an up-to-date tree is kept");
    }

    #[test]
    fn newer_distfile_recreates_after_a_checking_line() {
        let dir = TempDir::new("stamp-skip-mtime");
        let builddir = dir.join("portage/cat/pkg-1");
        let workdir = builddir.join("work");
        std::fs::create_dir_all(&workdir).unwrap();
        std::fs::write(builddir.join(".unpacked"), []).unwrap();
        let distdir = dir.join("dist");
        std::fs::create_dir_all(&distdir).unwrap();
        // Created after the workdir, so strictly newer on any real fs.
        std::fs::write(distdir.join("foo-1.tar.gz"), "new\n").unwrap();
        // Timestamp granularity makes create-order flaky: pin the workdir
        // to 2020 so the just-written distfile is strictly newer.
        set_mtime(&workdir, 1_600_000_000);
        let WorkdirCheck::Lines(lines) =
            check_workdir(&builddir, &workdir, &distdir, &["foo-1.tar.gz".to_string()])
        else {
            panic!("expected the Timestamp lines");
        };
        assert_eq!(
            lines,
            vec![
                ">>> Checking foo-1.tar.gz's mtime...".to_string(),
                ">>> Timestamp of foo-1.tar.gz has changed; recreating WORKDIR...".to_string(),
            ]
        );
        assert!(!workdir.exists(), "the stale tree is wiped for recreation");
    }

    #[test]
    fn build_inputs_value_tracks_ebuild_and_use() {
        let base = build_inputs_value(b"EAPI=8\n", "foo");
        assert_eq!(base, build_inputs_value(b"EAPI=8\n", "foo"));
        assert_ne!(base, build_inputs_value(b"EAPI=8\n# v2\n", "foo"));
        assert_ne!(base, build_inputs_value(b"EAPI=8\n", "foo bar"));
    }

    #[test]
    fn changed_inputs_drop_the_kept_build_state() {
        let dir = TempDir::new("stamp-skip-build-inputs");
        let ebuild = dir.join("repo/dev-libs/pkg/pkg-1.ebuild");
        std::fs::create_dir_all(ebuild.parent().unwrap()).unwrap();
        std::fs::write(&ebuild, "EAPI=8\n").unwrap();
        let env = crate::ebuild_phases::compute_environment(&ebuild, &dir).unwrap();
        let builddir = env.portage_builddir();
        for path in [env.d(), env.build_info(), env.t(), env.workdir()] {
            std::fs::create_dir_all(&path).unwrap();
        }
        std::fs::write(env.d().join("image-file"), "x").unwrap();
        std::fs::write(env.build_info().join("USE"), "foo\n").unwrap();
        std::fs::write(env.t().join("environment"), "old").unwrap();
        std::fs::write(env.workdir().join("obj"), "v1").unwrap();
        for stamp in [".compiled", ".installed", ".unpacked"] {
            std::fs::write(builddir.join(stamp), []).unwrap();
        }
        let marker = env.t().join(BUILD_INPUTS_MARKER);
        std::fs::write(&marker, build_inputs_value(b"EAPI=8\n", "foo")).unwrap();

        let reset = |use_flags: &str| {
            reset_stale_kept_state(ResetStaleKeptStateArgs {
                env: &env,
                ebuild_path: &ebuild,
                use_flags,
                extra_env: &[("USE".to_string(), use_flags.to_string())],
                root: Path::new("/"),
                config_root: Path::new("/nonexistent"),
            })
        };
        assert_eq!(reset("foo").unwrap(), None);
        assert!(builddir.join(".compiled").exists());
        assert!(env.t().join("environment").exists());

        let value = reset("foo bar").unwrap().expect("changed USE resets");
        assert_eq!(value, build_inputs_value(b"EAPI=8\n", "foo bar"));
        for stamp in [".compiled", ".installed", ".unpacked"] {
            assert!(!builddir.join(stamp).exists(), "{stamp} must be dropped");
        }
        for path in [env.d(), env.build_info(), env.t(), env.workdir()] {
            assert!(!path.exists(), "{} must be dropped", path.display());
        }

        std::fs::write(builddir.join(".compiled"), []).unwrap();
        std::fs::create_dir_all(env.t()).unwrap();
        std::fs::write(&marker, build_inputs_value(b"EAPI=8\n", "foo")).unwrap();
        std::fs::write(&ebuild, "EAPI=8\n# edited\n").unwrap();
        let value = reset("foo").unwrap().expect("edited ebuild resets");
        assert_eq!(value, build_inputs_value(b"EAPI=8\n# edited\n", "foo"));
        assert!(!builddir.join(".compiled").exists());
    }

    #[test]
    fn failed_kept_state_removal_is_an_error_and_keeps_the_stale_tree() {
        use std::os::unix::fs::PermissionsExt;
        let dir = TempDir::new("stamp-skip-kept-removal-error");
        let ebuild = dir.join("repo/dev-libs/pkg/pkg-1.ebuild");
        std::fs::create_dir_all(ebuild.parent().unwrap()).unwrap();
        std::fs::write(&ebuild, "EAPI=8\n").unwrap();
        let env = crate::ebuild_phases::compute_environment(&ebuild, &dir).unwrap();
        for path in [env.d(), env.build_info(), env.t()] {
            std::fs::create_dir_all(&path).unwrap();
        }
        std::fs::create_dir_all(env.workdir()).unwrap();
        std::fs::write(env.workdir().join("stale.txt"), "old\n").unwrap();
        std::fs::write(
            env.t().join(BUILD_INPUTS_MARKER),
            build_inputs_value(b"EAPI=8\n", "foo"),
        )
        .unwrap();
        // Permissions do not stop root.
        if unsafe { libc::geteuid() } == 0 {
            return;
        }
        std::fs::set_permissions(env.workdir(), std::fs::Permissions::from_mode(0o500)).unwrap();
        let reset = || {
            reset_stale_kept_state(ResetStaleKeptStateArgs {
                env: &env,
                ebuild_path: &ebuild,
                use_flags: "foo bar",
                extra_env: &[("USE".to_string(), "foo bar".to_string())],
                root: Path::new("/"),
                config_root: Path::new("/nonexistent"),
            })
        };
        let result = reset();
        std::fs::set_permissions(env.workdir(), std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(
            result.is_err(),
            "a failed kept-state removal must not look like a clean reset: {result:?}"
        );
        assert!(matches!(reset(), Ok(Some(_))), "the next run tries again");
        assert!(!env.workdir().exists(), "and drops the stale tree");
    }

    /// Pin `path`'s atime+mtime to `secs` (UTC epoch): coarse filesystems
    /// otherwise make create-ordered mtime comparisons flaky.
    fn set_mtime(path: &Path, secs: libc::time_t) {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        let raw = CString::new(path.as_os_str().as_bytes()).unwrap();
        let stamp = libc::timespec {
            tv_sec: secs,
            tv_nsec: 0,
        };
        let times = [stamp, stamp];
        // SAFETY: `raw` is a valid NUL-terminated path, `times` a valid pair.
        let rc = unsafe { libc::utimensat(libc::AT_FDCWD, raw.as_ptr(), times.as_ptr(), 0) };
        assert_eq!(rc, 0, "utimensat on {}", path.display());
    }
}
