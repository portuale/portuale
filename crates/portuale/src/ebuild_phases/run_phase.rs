//! Running one phase on brush or bash.

use crate::ebuild_phases::*;

/// Arguments of [`run_one_phase`].
pub(crate) struct RunOnePhaseArgs<'a> {
    pub(crate) env: &'a Environment,
    pub(crate) root: &'a Path,
    pub(crate) phase: &'a str,
    pub(crate) debug: bool,
    pub(crate) extra_env: &'a [(String, String)],
    pub(crate) config_root: &'a Path,
    pub(crate) shell: ShellBackend,
    pub(crate) log_file: PhaseLog<'a>,
}

/// Runs one phase in a fresh embedded shell: Portage spawns a brand-new `bin/ebuild.sh`
/// process per phase, which matters because `ebuild.sh` makes `EBUILD_PHASE` readonly —
/// a second phase can't re-export it in a shared shell. Resume markers make re-running
/// done prerequisites cheap.
/// Portage: doebuild.py, spawnebuild
pub(crate) async fn run_one_phase(args: RunOnePhaseArgs<'_>) -> Result<i32, String> {
    let RunOnePhaseArgs {
        env,
        root,
        phase,
        debug,
        extra_env,
        config_root,
        shell,
        log_file,
    } = args;
    let bin_dir = bin_dir()?.to_path_buf();
    let helpers_dir = bin_dir.join("ebuild-helpers");

    // Isolated `src_*` phases run in a subprocess whatever the backend: no
    // namespace or sandbox can confine the in-process Brush interpreter.
    // A demoted phase likewise needs a real child: only a subprocess can
    // setuid to the build user before exec.
    let features = features_string(extra_env);
    // Portage: doebuild.py, _spawn_actionmap (:1780-1795) plus the username
    // default (data.py:169). Computed once here: the single NSS lookup feeds
    // both `phase_isolation` and the spawn, so an unknown user degrades to
    // undisturbed isolation and no demotion alike.
    let (restrict, _) = restrict_and_properties(env, &std::collections::HashSet::new());
    // SAFETY: `geteuid(2)` cannot fail.
    let is_root = unsafe { libc::geteuid() == 0 };
    // Portage: doebuild.py, _post_phase_userpriv_perms (:2485-2498): the same
    // `userpriv` + root gate that enables demotion, held for the whole run. One
    // lookup serves the spawn and the post-phase fixup.
    let userpriv_run = is_root && feature_token_present(&features, "userpriv");
    let build_ids = userpriv_run
        .then(|| portage_phase_ids(std::env::var("PORTAGE_USERNAME").ok().as_deref()))
        .flatten();
    let droppriv = if phase_droppriv(phase, &features, &restrict, is_root) {
        build_ids.clone()
    } else {
        None
    };
    let iso = phase_isolation(env, phase, &features, droppriv.is_some(), is_root);
    let effective_shell = if iso.any() || droppriv.is_some() {
        ShellBackend::Bash
    } else {
        shell
    };

    // Portage: prepare_build_dirs.py, prepare_build_dirs (:96-106) and
    // _prepare_workdir (:329-368): a demoted child must find a writable tree
    // on entry, so the run gate hands the builddir to the build user before
    // the backend spawns. Unknown user (`None`) skips silently; per-entry
    // failures inside only warn. Existence for ungated runs stays
    // `create_directories`' job.
    if userpriv_run && let Some(ids) = &build_ids {
        apply_userpriv_pre_perms(ids, env);
    }

    let (exit_marker, extra_env_with_marker) = arm_phase_exit_marker(env, phase, extra_env);
    let extra_env = extra_env_with_marker.as_slice();
    let result = match effective_shell {
        ShellBackend::Brush => {
            run_one_phase_brush(RunOnePhaseBrushArgs {
                env,
                root,
                phase,
                debug,
                extra_env,
                bin_dir: &bin_dir,
                helpers_dir: &helpers_dir,
                config_root,
                log_file,
            })
            .await
        }
        ShellBackend::Bash => run_one_phase_bash(RunOnePhaseBashArgs {
            env,
            root,
            phase,
            debug,
            extra_env,
            bin_dir: &bin_dir,
            helpers_dir: &helpers_dir,
            config_root,
            log_file,
            iso,
            droppriv,
        }),
    };
    // A phase that exits before its end (`exit 0`, fatal shell error) leaves
    // no marker and `die` is not involved, so it failed whatever it returned.
    // Portage: AbstractEbuildProcess.py, _async_wait
    let result = match result {
        Ok(_) if exit_marker.as_ref().is_some_and(|m| !m.exists()) => {
            report_unexpected_phase_exit(phase, log_file);
            Ok(1)
        }
        other => other,
    };
    if let Some(marker) = &exit_marker {
        let _ = std::fs::remove_file(marker);
    }
    // Portage: EbuildPhase.py:417-426 — a failed `test` with
    // `test-fail-continue` marks the phase complete and succeeds.
    let result = match result {
        Ok(code)
            if code != 0
                && phase == "test"
                && feature_token_present(&features, "test-fail-continue") =>
        {
            let _ = std::fs::write(env.portage_builddir().join(".tested"), []);
            Ok(0)
        }
        other => other,
    };
    // Portage: EbuildPhase.py:389-420 returns on a failed phase before calling
    // `_post_phase_userpriv_perms` (:420), so the fixup runs only on success. The
    // perms themselves are doebuild.py:2485-2498.
    let failed = !matches!(&result, Ok(0));
    if userpriv_run && !failed {
        match build_ids {
            Some(ids) => apply_userpriv_post_perms(&env.t(), &env.home(), &ids),
            None => eprintln!("warning: build user not found; skipping userpriv ownership fixup"),
        }
    }
    result
}

/// The end-marker path for `phase`, or `None` for phases without a builddir
/// (`clean`, `cleanrm`, `depend`, `help`), which can run before `PORTAGE_BUILDDIR`
/// exists or delete it.
// Portage: AbstractEbuildProcess.py, _phases_without_builddir and _start
fn phase_exit_marker_path(env: &Environment, phase: &str) -> Option<PathBuf> {
    if matches!(phase, "clean" | "cleanrm" | "depend" | "help") {
        return None;
    }
    Some(env.portage_builddir().join(".exit_status"))
}

/// Removes any stale marker and appends `PORTAGE_EBUILD_EXIT_FILE` to `extra_env`.
/// `__ebuild_main` writes it after the phase completes and `die` writes it before
/// exiting, so a missing file afterwards means neither reached its end.
// Portage: AbstractEbuildProcess.py, _start; bin/phase-functions.sh, __ebuild_main
fn arm_phase_exit_marker(
    env: &Environment,
    phase: &str,
    extra_env: &[(String, String)],
) -> (Option<PathBuf>, Vec<(String, String)>) {
    let Some(marker) = phase_exit_marker_path(env, phase) else {
        return (None, extra_env.to_vec());
    };
    let _ = std::fs::remove_file(&marker);
    let mut vars = extra_env.to_vec();
    vars.push((
        "PORTAGE_EBUILD_EXIT_FILE".to_string(),
        marker.display().to_string(),
    ));
    (Some(marker), vars)
}

/// Reports a phase that exited without reaching its end marker, like Portage's
/// `_unexpected_exit` (wrapped to 72 columns, `eerror` star prefix).
// Portage: AbstractEbuildProcess.py, _unexpected_exit
fn report_unexpected_phase_exit(phase: &str, log_file: PhaseLog<'_>) {
    let msg = format!(
        "The ebuild phase '{phase}' has exited unexpectedly. This type of behavior is known to be \
         triggered by things such as failed variable assignments (bug #190128) or bad substitution \
         errors (bug #200313). Normally, before exiting, bash should have displayed an error message \
         above. If bash did not produce an error message above, it's possible that the ebuild has \
         called `exit` when it should have called `die` instead. This behavior may also be triggered \
         by a corrupt bash binary or a hardware problem such as memory or cpu malfunction. If the \
         problem is not reproducible or it appears to occur randomly, then it is likely to be \
         triggered by a hardware problem. If you suspect a hardware problem then you should try \
         some basic hardware diagnostics such as memtest. Please do not report this as a bug unless \
         it is consistently reproducible and you are sure that your bash binary and hardware are \
         functioning properly."
    );
    let color = crate::color::Colorizer::new(crate::color::resolve_havecolor(None));
    let star = color.c("BAD", " * ");
    for line in crate::emerge_build::wrap_words(&msg, 72) {
        emit_phase_line(&format!("{star}{line}"), log_file);
    }
}

/// The host `bash` binary, as a phase's `$BASH` (brush never sets it, which broke
/// `__filter_readonly_variables`). First `bash` on `PATH`, resolved once.
pub(crate) fn real_bash_path() -> String {
    use std::sync::OnceLock;
    static RESOLVED: OnceLock<String> = OnceLock::new();
    RESOLVED
        .get_or_init(|| {
            if let Some(path) = std::env::var_os("PATH") {
                for dir in std::env::split_paths(&path) {
                    let candidate = dir.join("bash");
                    if candidate.is_file() {
                        return candidate.to_string_lossy().into_owned();
                    }
                }
            }
            "bash".to_owned()
        })
        .clone()
}

/// A fresh embedded brush shell with `$BASH` set to the host bash (a shell-state
/// assignment, not an exported variable).
pub(crate) async fn new_brush_phase_shell(leaf: Option<PathBuf>) -> Result<PhaseShell, String> {
    let launcher = PhaseLauncher {
        cgroup_procs: leaf.map(|leaf| leaf.join("cgroup.procs")),
    };
    let mut shell = brush_core::Shell::builder_with_extensions()
        .process_launcher(launcher)
        .default_builtins(brush_builtins::BuiltinSet::BashMode)
        .build()
        .await
        .map_err(|e| format!("brush shell failed to start: {e}"))?;
    shell
        .env_mut()
        .set_global("BASH", brush_core::ShellVariable::new(real_bash_path()))
        .map_err(|e| format!("setting $BASH failed: {e}"))?;
    Ok(shell)
}

/// Restores the process umask on drop: the embedded shell's `umask` builtin is
/// process-wide, while Portage runs every phase in its own process.
pub(crate) struct UmaskGuard(pub(crate) libc::mode_t);

impl UmaskGuard {
    pub(crate) fn save() -> Self {
        // No `umask(0)` dance: that would briefly make other threads' files world-writable.
        let from_proc = std::fs::read_to_string("/proc/self/status")
            .ok()
            .and_then(|s| {
                s.lines()
                    .find_map(|l| l.strip_prefix("Umask:"))
                    .and_then(|v| libc::mode_t::from_str_radix(v.trim(), 8).ok())
            });
        Self(from_proc.unwrap_or_else(|| {
            // SAFETY: `umask(2)` cannot fail.
            let old = unsafe { libc::umask(0) };
            unsafe { libc::umask(old) };
            old
        }))
    }
}

impl Drop for UmaskGuard {
    fn drop(&mut self) {
        // SAFETY: `umask(2)` cannot fail.
        unsafe { libc::umask(self.0) };
    }
}
/// The `ebuild.sh` argument for `phase`: `cleanrm` runs the `clean` step
/// while `EBUILD_PHASE` stays `cleanrm`.
/// Portage: doebuild.py, _doebuild_spawn
fn shell_phase_arg(phase: &str) -> &str {
    if phase == "cleanrm" { "clean" } else { phase }
}

/// Arguments of [`run_one_phase_brush`].
pub(crate) struct RunOnePhaseBrushArgs<'a> {
    pub(crate) env: &'a Environment,
    pub(crate) root: &'a Path,
    pub(crate) phase: &'a str,
    pub(crate) debug: bool,
    pub(crate) extra_env: &'a [(String, String)],
    pub(crate) bin_dir: &'a Path,
    pub(crate) helpers_dir: &'a Path,
    pub(crate) config_root: &'a Path,
    pub(crate) log_file: PhaseLog<'a>,
}

pub(crate) async fn run_one_phase_brush(args: RunOnePhaseBrushArgs<'_>) -> Result<i32, String> {
    let RunOnePhaseBrushArgs {
        env,
        root,
        phase,
        debug,
        extra_env,
        bin_dir,
        helpers_dir,
        config_root,
        log_file,
    } = args;
    let _umask = UmaskGuard::save();
    let leaf = crate::emerge_build::ensure_leaf_for_phase(&env.category, &env.split.pf);
    let mut shell = new_brush_phase_shell(leaf).await?;
    let (params, pump) = brush_phase_params(&mut shell, log_file)?;

    let setup = phase_setup_script(PhaseSetupScriptArgs {
        env,
        root,
        ebuild_phase_value: phase,
        debug,
        bin_dir,
        helpers_dir,
        config_root,
        extra_env,
        drop_ebuild_phase: false,
    });
    // Shell must drop before pump (EOF then finish): capture the outcome, drop in
    // order, then return. No `?` may return between here and the drops.
    let outcome: Result<i32, String> = async {
        let setup_result = shell
            .run_string(&setup, &brush_core::SourceInfo::default(), &params)
            .await
            .map_err(|e| format!("environment setup failed: {e}"))?;
        // A non-zero setup or shell exit is a hard stop: the environment never
        // loaded, so the ebuild's own functions must not run.
        if !setup_result.is_success() || setup_result.is_exit() {
            return Ok(i32::from(u8::from(setup_result.exit_code)));
        }

        // `bin/ebuild.sh` already sources the ebuild itself; sourcing it again here
        // would fail on the now-`readonly` vars.
        let source_result = shell
            .source_script(
                bin_dir.join("ebuild.sh"),
                std::iter::empty::<String>(),
                &params,
            )
            .await
            .map_err(|e| format!("sourcing bin/ebuild.sh failed: {e}"))?;
        // A non-zero source or shell exit means a top-level guard died or ran
        // `exit`; `__ebuild_main` must not run on a half-loaded environment.
        if !source_result.is_success() || source_result.is_exit() {
            return Ok(i32::from(u8::from(source_result.exit_code)));
        }

        shell
            .invoke_function("__ebuild_main", [shell_phase_arg(phase)], params)
            .await
            .map_err(|e| format!("phase {phase} failed: {e}"))
            .map(|result| i32::from(u8::from(result.exit_code)))
    }
    .await;
    drop(shell);
    drop(pump);
    outcome
}

/// Arguments of [`run_one_phase_bash`].
pub(crate) struct RunOnePhaseBashArgs<'a> {
    pub(crate) env: &'a Environment,
    pub(crate) root: &'a Path,
    pub(crate) phase: &'a str,
    pub(crate) debug: bool,
    pub(crate) extra_env: &'a [(String, String)],
    pub(crate) bin_dir: &'a Path,
    pub(crate) helpers_dir: &'a Path,
    pub(crate) config_root: &'a Path,
    pub(crate) log_file: PhaseLog<'a>,
    pub(crate) iso: Isolation,
    /// The demoted identity from [`run_one_phase`]'s `userpriv` gate (`None`
    /// keeps root). An in-process brush backend cannot demote, so a `Some`
    /// here always arrives with [`ShellBackend::Bash`].
    pub(crate) droppriv: Option<PhaseIds>,
}

/// `Bash`: a genuine `bash <bin_dir>/ebuild.sh <phase>` subprocess (Portage's
/// `_doebuild_spawn` shape; `<phase>` arrives via argv like `EBUILD_SH_ARGS`).
/// Env vars are subprocess vars, so no quoting step and no expansion risk.
/// Blocking `Command`, like `fetch.rs`.
/// Portage: doebuild.py
pub(crate) fn run_one_phase_bash(args: RunOnePhaseBashArgs<'_>) -> Result<i32, String> {
    let RunOnePhaseBashArgs {
        env,
        root,
        phase,
        debug,
        extra_env,
        bin_dir,
        helpers_dir,
        config_root,
        log_file,
        iso,
        droppriv,
    } = args;
    let vars = phase_env_vars(PhaseEnvVarsArgs {
        env,
        root,
        ebuild_phase_value: phase,
        debug,
        bin_dir,
        helpers_dir,
        config_root,
        extra_env,
        drop_ebuild_phase: false,
    });
    spawn_bash_script(SpawnBashScriptArgs {
        script: &bin_dir.join("ebuild.sh"),
        argv_word: shell_phase_arg(phase),
        vars,
        iso,
        category: &env.category,
        pf: &env.split.pf,
        log_file,
        context: &format!("phase {phase}"),
        interactive: properties_name_interactive(env),
        droppriv,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use portage_util::TempDir;

    const NO_SANDBOX_FEATURES: &str =
        "-sandbox -usersandbox -network-sandbox -ipc-sandbox -pid-sandbox -userpriv";

    fn write_test_ebuild(pkg_dir: &Path, name: &str, body: &str) -> PathBuf {
        std::fs::create_dir_all(pkg_dir).unwrap();
        let path = pkg_dir.join(format!("{name}.ebuild"));
        std::fs::write(
            &path,
            format!("EAPI=8\nSLOT=\"0\"\nS=\"${{WORKDIR}}\"\n{body}\n"),
        )
        .unwrap();
        path
    }

    #[test]
    fn cleanrm_runs_the_clean_step() {
        assert_eq!(shell_phase_arg("cleanrm"), "clean");
        for phase in ["clean", "install", "postrm"] {
            assert_eq!(shell_phase_arg(phase), phase);
        }
    }

    #[test]
    fn exit_marker_exempts_only_phases_without_a_builddir() {
        let tmp = TempDir::new("portuale-exit-marker-path");
        let ebuild = write_test_ebuild(
            &tmp.join("repo/app-misc/m1359"),
            "m1359-1",
            "src_install() { :; }",
        );
        let env = compute_environment(&ebuild, &tmp.join("pt")).unwrap();
        for phase in ["clean", "cleanrm", "depend", "help"] {
            assert_eq!(phase_exit_marker_path(&env, phase), None, "{phase}");
        }
        for phase in [
            "pretend",
            "setup",
            "unpack",
            "prepare",
            "configure",
            "compile",
            "test",
            "install",
            "preinst",
            "postinst",
            "prerm",
            "postrm",
        ] {
            assert_eq!(
                phase_exit_marker_path(&env, phase),
                Some(env.portage_builddir().join(".exit_status")),
                "{phase}"
            );
        }
    }

    #[test]
    fn exit0_fails_and_die_keeps_its_status_on_bash_and_brush() {
        let tmp = TempDir::new("portuale-exit-marker-outcomes");
        let root = tmp.join("root");
        let config_root = tmp.join("cfg");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&config_root).unwrap();
        let extra_env = vec![("FEATURES".to_string(), NO_SANDBOX_FEATURES.to_string())];
        let runtime = shared_runtime().unwrap();

        let cases = [
            ("exit_install", "src_install() { exit 0; }", "install", 1),
            ("exit_global", "exit 0", "install", 1),
            ("die_install", "src_install() { die stop; }", "install", 1),
            (
                "normal_install",
                "src_install() { dodir /usr/s; }",
                "install",
                0,
            ),
            ("clean_exit", "src_install() { :; }", "clean", 0),
        ];
        for (label, body, phase, want_rc) in cases {
            let pt = tmp.join(label);
            let ebuild = write_test_ebuild(
                &tmp.join(format!("src-{label}/app-misc/m1359{label}")),
                &format!("m1359{label}-1"),
                body,
            );
            let env = compute_environment(&ebuild, &pt).unwrap();
            create_directories(&env).unwrap();
            for (shell, shell_name) in
                [(ShellBackend::Bash, "bash"), (ShellBackend::Brush, "brush")]
            {
                let status = runtime
                    .block_on(run_one_phase(RunOnePhaseArgs {
                        env: &env,
                        root: &root,
                        phase,
                        debug: false,
                        extra_env: &extra_env,
                        config_root: &config_root,
                        shell,
                        log_file: PhaseLog::Inherit,
                    }))
                    .unwrap();
                assert_eq!(status, want_rc, "{label} on {shell_name}");
                assert!(
                    !env.portage_builddir().join(".exit_status").exists(),
                    "marker cleaned up after {label} on {shell_name}"
                );
            }
        }
    }
}
