//! Helpers shared by several applets.

use std::path::PathBuf;

/// Where the `portuale` binary is: `$PORTUALE`, beside this executable, or in `PATH`.
pub(crate) fn portuale_binary() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("PORTUALE") {
        return Some(PathBuf::from(p));
    }
    let beside = std::env::current_exe()
        .ok()?
        .ancestors()
        .skip(1)
        .take(2)
        .map(|d| d.join("portuale"))
        .find(|p| p.is_file());
    beside.or_else(|| {
        std::env::split_paths(&std::env::var_os("PATH")?)
            .map(|d| d.join("portuale"))
            .find(|p| p.is_file())
    })
}
