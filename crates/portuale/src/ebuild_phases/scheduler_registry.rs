//! Spawns phase subprocesses in the placement the signal watcher expects.
//!
//! Every `NewSession` child enters its own session, so its pid is its process
//! group id and the signal watcher kills the whole tree by group; the
//! `ParentGroup` phases stay in portuale's group and are killed by pid. The
//! live child is registered with the watcher while it runs.
//! Portage: pid-ns-init, os.setsid(); doebuild.py, _global_pid_phases

/// Where a phase's process tree lives relative to the terminal.
/// Portage: pid-ns-init, `os.setsid()`; doebuild.py, `_global_pid_phases`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PhasePlacement {
    /// Own session and process group: `^C` and terminal job-control signals
    /// reach portuale only, which kills the group through the watcher.
    NewSession,
    /// portuale's own (foreground) process group: the phase may use the
    /// terminal, and is killed by pid only.
    ParentGroup,
}

impl PhasePlacement {
    /// `config`, `preinst`, `prerm`, `postinst` and `postrm` stay in the
    /// parent's group, every other script gets its own session.
    pub(crate) fn for_phase(phase: &str) -> Self {
        match phase {
            "config" | "preinst" | "prerm" | "postinst" | "postrm" => Self::ParentGroup,
            _ => Self::NewSession,
        }
    }
}

/// `cmd.status()` with `placement`, returning its status and pid.
///
/// For `NewSession` the child enters its own session (`setsid`), so its pid
/// is its process group id. The live child is registered with the signal
/// watcher for the time it runs.
pub(crate) fn spawn_trackable_pid(
    cmd: &mut std::process::Command,
    placement: PhasePlacement,
) -> std::io::Result<(std::process::ExitStatus, i32)> {
    use std::os::unix::process::CommandExt as _;
    if placement == PhasePlacement::NewSession {
        // SAFETY: only `setsid`, which is async-signal-safe, runs between
        // fork and exec. It also makes the child its own group leader.
        unsafe {
            cmd.pre_exec(|| {
                if libc::setsid() < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
    }
    let mut child = cmd.spawn()?;
    let pgid = child.id() as i32;
    super::signal_exit::note_spawned(pgid, placement);
    let status = child.wait();
    super::signal_exit::note_exited(pgid);
    status.map(|status| (status, pgid))
}
