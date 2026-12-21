// The running binary's path, resolved once.
//
// Every phase and generated script re-execs portuale through `PORTUALE_BIN`.
// Resolving once (and stripping a ` (deleted)` suffix from a late first
// resolution) keeps later execs opening whatever file is at the path now.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

static SELF_EXE: OnceLock<PathBuf> = OnceLock::new();

/// The path of the running portuale binary, resolved on first use.
/// Falls back to the bare name `portuale` when the kernel cannot report it.
pub(crate) fn self_exe() -> &'static Path {
    SELF_EXE.get_or_init(|| {
        std::env::current_exe()
            .map(strip_deleted)
            .unwrap_or_else(|_| PathBuf::from("portuale"))
    })
}

/// The `portuale` binary a phase re-execs through `PORTUALE_BIN`.
///
/// The library also links into `sestante` (`qpkg`/`quickpkg` build), where
/// `current_exe()` is the host binary, which cannot answer `__helper`.
/// Resolve the real binary instead: an explicit `$PORTUALE_BIN` file first
/// (a nested phase reuses the outer value), then the running binary when it
/// is already `portuale`, then a `portuale` beside it (the installed pair
/// ships in one directory; the grandparent covers the test harness under
/// `deps/`), then `PATH`. Falls back to the running binary, the old
/// behaviour, when nothing else names a file. Under `cfg(test)` the harness
/// stands in for the binary (the `ssh` test pins `current_exe`); the
/// resolution runs for real front ends only.
pub(crate) fn portuale_bin() -> PathBuf {
    #[cfg(test)]
    {
        self_exe().to_path_buf()
    }
    #[cfg(not(test))]
    {
        if let Some(path) = env_override_path(std::env::var_os("PORTUALE_BIN").as_deref()) {
            return path;
        }
        let exe = self_exe().to_path_buf();
        if exe.file_name().is_some_and(|name| name == "portuale") {
            return exe;
        }
        if let Some(beside) = beside_portuale(&exe) {
            return beside;
        }
        if let Some(found) = path_portuale() {
            return found;
        }
        exe
    }
}

/// `$PORTUALE_BIN` when it names an existing file; a missing or stale value
/// falls through to the sibling lookup instead of failing the exec.
fn env_override_path(var: Option<&std::ffi::OsStr>) -> Option<PathBuf> {
    let path = PathBuf::from(var.filter(|v| !v.is_empty())?);
    path.is_file().then_some(path)
}

/// A `portuale` beside `exe`: its directory first, then the parent (the test
/// harness lives in `deps/` one level below the built binary).
fn beside_portuale(exe: &Path) -> Option<PathBuf> {
    exe.ancestors()
        .skip(1)
        .take(2)
        .map(|dir| dir.join("portuale"))
        .find(|candidate| candidate.is_file())
}

/// The first `portuale` on `PATH`, if any. Pure (the path value is a
/// parameter) so it is unit-testable without touching the process env.
fn path_portuale_on(path: Option<&std::ffi::OsStr>) -> Option<PathBuf> {
    let path = path?;
    std::env::split_paths(path)
        .map(|dir| dir.join("portuale"))
        .find(|candidate| candidate.is_file())
}

/// The first `portuale` on `PATH`, if any. Real front ends only; under
/// `cfg(test)` the harness stands in for the binary (see `portuale_bin`).
#[cfg(not(test))]
fn path_portuale() -> Option<PathBuf> {
    path_portuale_on(std::env::var_os("PATH").as_deref())
}
/// Drops the ` (deleted)` marker the kernel appends to `/proc/<pid>/exe`.
fn strip_deleted(path: PathBuf) -> PathBuf {
    match path.to_str().and_then(|s| s.strip_suffix(" (deleted)")) {
        Some(stripped) => PathBuf::from(stripped),
        None => path,
    }
}

/// The `portuale` binary beside the running test executable, for the unit
/// tests that spawn it as a child process.
///
/// `cargo test` does not build the binary target, so on a fresh tree the path
/// is missing and on a stale tree it predates the current sources: either way
/// the child would run the wrong code (or fail to spawn) far from the cause.
/// Fail fast instead, naming the fix.
///
/// "Stale" means a file in the binary's own cargo dep-info (`portuale.d`
/// beside it) is newer than the binary. Test-only sources are not in that
/// list, so editing a test never asks for a rebuild `cargo build` would skip.
#[cfg(test)]
pub(crate) fn built_portuale_bin() -> PathBuf {
    let mut bin = std::env::current_exe().expect("current test exe");
    bin.pop();
    if bin.ends_with("deps") {
        bin.pop();
    }
    bin.push("portuale");
    let Some(bin_mtime) = std::fs::metadata(&bin).ok().and_then(|m| m.modified().ok()) else {
        panic!(
            "run `cargo build --release` first: {} is missing",
            bin.display()
        );
    };
    if let Some(newer) = newer_dep(&bin, bin_mtime) {
        panic!(
            "run `cargo build --release` first: {} is older than {}",
            bin.display(),
            newer.display()
        );
    }
    bin
}

/// A `portuale` child command for the unit tests that run `portuale ebuild`,
/// with the build-log directory switched off (`PORTAGE_LOGDIR` empty), so a
/// test never writes under the host's `/var/log/portuale`.
#[cfg(test)]
pub(crate) fn hermetic_portuale() -> std::process::Command {
    let mut command = std::process::Command::new(built_portuale_bin());
    command.env("PORTUALE_LOGDIR", "").env("PORTAGE_LOGDIR", "");
    command
}

/// The first file in `<bin>.d` (cargo's dep-info: `target: dep dep ...`,
/// spaces in paths escaped as `\ `) whose mtime is after `bin_mtime`.
/// Cached per process: nothing under test rewrites sources. No dep-info
/// file means no check.
#[cfg(test)]
fn newer_dep(bin: &Path, bin_mtime: std::time::SystemTime) -> Option<PathBuf> {
    static NEWER: OnceLock<Option<PathBuf>> = OnceLock::new();
    NEWER
        .get_or_init(|| {
            let info = std::fs::read_to_string(bin.with_extension("d")).ok()?;
            let deps = info
                .lines()
                .next()?
                .split_once(": ")?
                .1
                .replace("\\ ", "\0");
            deps.split_whitespace()
                .map(|d| PathBuf::from(d.replace('\0', " ")))
                .find(|d| {
                    std::fs::metadata(d)
                        .and_then(|m| m.modified())
                        .is_ok_and(|t| t > bin_mtime)
                })
        })
        .clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_deleted_drops_only_the_kernel_marker() {
        assert_eq!(
            strip_deleted(PathBuf::from("/usr/local/bin/portuale (deleted)")),
            PathBuf::from("/usr/local/bin/portuale")
        );
        assert_eq!(
            strip_deleted(PathBuf::from("/usr/bin/portuale")),
            PathBuf::from("/usr/bin/portuale")
        );
        // A name that merely contains the words keeps them.
        assert_eq!(
            strip_deleted(PathBuf::from("/opt/x (deleted)/portuale")),
            PathBuf::from("/opt/x (deleted)/portuale")
        );
    }

    /// A scratch dir with an optional `portuale` file in it.
    fn scratch_dir(name: &str, with_bin: bool) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("portuale-self-exe-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        if with_bin {
            std::fs::write(dir.join("portuale"), "#!/bin/sh\n").unwrap();
        }
        dir
    }

    #[test]
    fn env_override_wins_when_it_names_a_file() {
        let dir = scratch_dir("env", true);
        let file = dir.join("portuale");
        assert_eq!(
            env_override_path(Some(file.as_os_str())),
            Some(file.clone())
        );
        assert_eq!(env_override_path(Some("".as_ref())), None);
        assert_eq!(
            env_override_path(Some(dir.join("missing").as_os_str())),
            None
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn beside_finds_the_parent_before_the_grandparent() {
        let top = scratch_dir("beside", false);
        let inner = top.join("deps");
        std::fs::create_dir_all(&inner).unwrap();
        std::fs::write(top.join("portuale"), "#!/bin/sh\n").unwrap();
        let exe = inner.join("sestante");
        assert_eq!(beside_portuale(&exe), Some(top.join("portuale")));
        let own = top.join("sestante");
        std::fs::write(top.join("sestante"), "#!/bin/sh\n").unwrap();
        std::fs::write(inner.join("portuale"), "#!/bin/sh\n").unwrap();
        assert_eq!(beside_portuale(&exe), Some(inner.join("portuale")));
        assert_eq!(beside_portuale(&own), Some(top.join("portuale")));
        std::fs::remove_dir_all(&top).ok();
    }

    #[test]
    fn path_lookup_finds_portuale_without_touching_the_process_env() {
        let dir = scratch_dir("on-path", true);
        let path =
            std::env::join_paths([dir.as_os_str(), std::ffi::OsStr::new("/nonexistent")]).unwrap();
        assert_eq!(
            path_portuale_on(Some(path.as_os_str())),
            Some(dir.join("portuale"))
        );
        assert_eq!(path_portuale_on(None), None);
        assert_eq!(
            path_portuale_on(Some(std::ffi::OsStr::new("/nonexistent"))),
            None
        );
        std::fs::remove_dir_all(&dir).ok();
    }
}
