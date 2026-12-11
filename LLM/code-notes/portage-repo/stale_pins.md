# crates/portage-repo/src/stale_pins.rs
Installed packages built before a dependency they are pinned to.

## fn stale_pinned_closure
- Finds the content the dependency graph cannot see: every version is satisfied, yet the files were compiled against another build. Field case `/Portuale/2026-12-11T02:00:04-00:00`: `llvm-core/clang-23.1.7-r1` pinned `~llvm-23.1.7`, but its `ClangConfig.cmake` (newest file mtime 1796238022) asked for LLVM 23.1.6, because `llvm-23.1.7` was built later (`BUILD_TIME` 1796240275). `openmp` and `lldb` then failed at configure on Portage and portuale alike.
- Not a Portage port: Portage has no such check. The signal is the newest `obj` mtime in `CONTENTS` (about when the image was made; headers copied from a tarball keep old mtimes, so the maximum is used, never the minimum) against the pinned dependency's `BUILD_TIME`, with a 60 s margin so two builds that finish together do not read as stale.
- A pin is `=`, `~`, `=*` or a `:=` slot operator. Only pins are followed, so an old unpinned dependency is never reported. A package with no `BUILD_TIME` or no `obj` mtime is never stale.
- Result order is dependencies first (depth first, a package after what is found under it), so a rebuild in that order never builds against a stale package.
- Only runs after a failed build (`emerge_build::stale_heal`): scanning every installed package on every plan would cost more than it finds, and a false positive there would rebuild a healthy package.
