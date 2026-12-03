# Merge-path gate — branch `sestante-889-residues`

Status: **green** (coordinator, 2026-12-03). Three L1 runs, all
`merged 2/2, 0 hard / 0 unexplained`, health 0 failures. The gate covers
the T16 seam plus the brush repin and the filetime-seam fix merged on top
(`61b42e27`): `ebuild_merge::{protect,tree}` now go through the
`set_file_mtime`/`set_symlink_file_times` wrappers, and the bed rebuilt
portuale from the final tree (registry version `61b42e27`) before merging.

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

(nothing — the coordinator ran the bed; see below.)

## T16 step 4 — L1 bed verdicts (coordinator, 2026-12-03)

From `../pmtest`, `differential-test-bed/run/l1-merge-from-binpkg.sh
differential-test-bed/atomlists/l1-merge-gate.txt` (`sys-libs/glibc` +
`app-shells/bash`, first run builds the pair):

| run | env | log dir | verdict |
|---|---|---|---|
| 1 plain | — | `logs/l1-20261203T184759Z` | merged 2/2 both sides, 0 hard / 0 unexplained, health 0 failures |
| 2 re-merge | `L1_SKIP_BUILD=1 L1_CONSUME_REINSTALL=1` | `logs/l1-20261203T192755Z` | merged 2/2 both sides, 0 hard / 0 unexplained, health 0 failures |
| 3 masked | run 2 + `L1_CONSUME_INSTALL_MASK="/usr/share/doc /usr/share/info /usr/share/man"` | `logs/l1-20261203T192953Z` | merged 2/2 both sides, 0 hard / 0 unexplained, health 0 failures |

Payload diffs 0, mtime-only diffs 1418/1418/1415 (non-fatal, tolerated). Full log:
`/tmp/t16-l1.log` (chain rc 0). T16 (#915) is DONE.
