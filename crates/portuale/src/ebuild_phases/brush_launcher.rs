//! Starts the embedded shell's external commands.

use std::io::Write as _;
use std::path::PathBuf;

use brush_core::extensions::{
    DefaultErrorFormatter, DefaultProcessLauncher, ProcessLauncher, ShellExtensionsImpl,
};
use brush_core::processes::{ChildProcess, LaunchRequest};

/// Starts each command of a brush phase, in the package's leaf cgroup when
/// there is one.
#[derive(Clone, Default)]
pub(crate) struct PhaseLauncher {
    /// The leaf's `cgroup.procs`.
    pub(crate) cgroup_procs: Option<PathBuf>,
}

impl ProcessLauncher for PhaseLauncher {
    fn spawn(&self, request: LaunchRequest) -> std::io::Result<ChildProcess> {
        let child = DefaultProcessLauncher.spawn(request)?;
        // Joined after the start: a command that forks before this write
        // would leave that first child outside.
        if let (Some(procs), Some(pid)) = (&self.cgroup_procs, child.pid()) {
            // Accounting is best effort, as on the bash path.
            let _ = std::fs::OpenOptions::new()
                .append(true)
                .create(true)
                .open(procs)
                .and_then(|mut file| writeln!(file, "{pid}"));
        }
        Ok(child)
    }

    fn exec(&self, request: LaunchRequest) -> std::io::Error {
        DefaultProcessLauncher.exec(request)
    }
}

/// The embedded shell of a phase.
pub(crate) type PhaseShell =
    brush_core::Shell<ShellExtensionsImpl<DefaultErrorFormatter, PhaseLauncher>>;

#[cfg(test)]
mod tests {
    use crate::ebuild_phases::*;
    use std::path::Path;

    #[test]
    fn a_brush_command_is_listed_in_the_leaf_cgroup() {
        let tmp = portage_util::TempDir::new(&format!("brush-cgroup-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();
        let procs = tmp.join("cgroup.procs");
        let child = tmp.join("child");
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let mut shell = new_brush_phase_shell(Some(tmp.to_path_buf()))
                .await
                .unwrap();
            let params = shell.default_exec_params();
            let script = format!("sh -c 'echo $$' > '{}'", child.display());
            let _ = shell
                .run_string(&script, &brush_core::SourceInfo::default(), &params)
                .await
                .unwrap();
        });
        let listed = std::fs::read_to_string(&procs).unwrap_or_default();
        assert_eq!(listed, std::fs::read_to_string(&child).unwrap());
    }

    #[test]
    fn a_brush_phase_uses_the_package_leaf() {
        let _lock = crate::portageq::TEST_ACTIVE.lock().unwrap();
        let tmp = portage_util::TempDir::new(&format!("brush-phase-leaf-{}", std::process::id()));
        let pkg_dir = tmp.join("pkg/dev-libs/leafpkg");
        std::fs::create_dir_all(&pkg_dir).unwrap();
        let ebuild_path = pkg_dir.join("leafpkg-1.0.ebuild");
        std::fs::write(
            &ebuild_path,
            "EAPI=8\nSLOT=\"0\"\npkg_config() { sh -c 'exit 0' || die; }\n",
        )
        .unwrap();
        let root = tmp.join("cgroup");
        let _active = crate::emerge_build::activate_forced_for_test(&root);
        let status = run_single_phase(RunSinglePhaseArgs {
            ebuild_path: &ebuild_path,
            phase: "config",
            root: Path::new("/"),
            portage_tmpdir: &tmp.join("build"),
            debug: false,
            config_root: Path::new("/dev/null/no-config-root"),
            shell: ShellBackend::Brush,
            build_env: &[],
            log_file: PhaseLog::Inherit,
        })
        .unwrap();
        assert_eq!(status, 0);
        let procs = root
            .join(format!("emerge-{}", std::process::id()))
            .join("dev-libs_leafpkg-1.0/cgroup.procs");
        assert!(
            !std::fs::read_to_string(procs)
                .unwrap_or_default()
                .is_empty()
        );
    }
}
