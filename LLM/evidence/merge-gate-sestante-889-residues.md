# Merge-path gate — branch `sestante-889-residues`

Status: **pending** (lane C, 2026-12-03). The library seam is built here; the
successful test merges of `sys-libs/glibc` and `app-shells/bash` and the L1
binpkg bed are run by the coordinator after the lane merges (T16 step 4 of
`LLM/09.889-sestante-medium-hard-residues.opus.md`). This file records the
signature audit only; it is not a green gate.

## T16 step 0 — signatures re-read (2026-12-03)

- `crates/portuale/src/ebuild_package.rs`: `QuickpkgFromVdbArgs` (was
  `pub(crate)`, fields `pub(crate)`) now `pub` with `pub` fields:
  `root: &Path`, `category: &str`, `package: &str`, `pf: &str`,
  `scratch_ebuild_dir: &Path`, `portage_tmpdir: &Path`,
  `options: &PackageOptions`, `config_protect: &str`,
  `config_protect_mask: &str`.
- `quickpkg_from_vdb(args: QuickpkgFromVdbArgs<'_>) -> Result<Option<PathBuf>, String>`
  is now `pub`.
- `PackageOptions` was already `pub` (module now `pub mod ebuild_package`);
  its field types are `bool`, `PathBuf`, `String`,
  `ebuild_phases::ShellBackend` (reachable as `portuale::ShellBackend`) and
  `Option<portage_profile::PkgIndexHeader>`.
- The builder `pretend::env_config::package_options_from_env(shell, debug,
  resolved_features, config)` is reachable as `portuale::package_options_from_env`.
- `crates/portuale/src/lib.rs` holds the modules and `pub fn run()`;
  `main.rs` is `fn main() -> ExitCode { portuale::run() }`.
- `crates/sestante/tests/seam.rs` constructs every field from a scratch root
  and names the entry point's function type; it fails to compile if any field
  or type is still private.

## Not run here

`differential-test-bed/run/l1-merge-from-binpkg.sh` and the
`L1_SKIP_BUILD=1 L1_CONSUME_REINSTALL=1` /
`L1_CONSUME_INSTALL_MASK="/usr/share/doc /usr/share/info /usr/share/man"`
variants, plus the dedicated `sys-libs/glibc` + `app-shells/bash` test merge,
are FORBIDDEN to the lane implementer and are left to the coordinator.
