# #1083 S0: why `@world` keeps `kde-plasma/kup` (2026-12-20)

Capture only, no product code. Binary `target/release/portuale` built from
`8cb8ea32` (code identical to `0071fe3b`); Portage 3.0.84 on the same
container; same command on both sides:
`sudo [env PORTUALE_BT_TRACE=1] <pm> emerge -puDvN --with-bdeps=y --getbinpkg=y @world`.
(`sudo` drops `PORTUALE_BT_TRACE`; pass it as `sudo env PORTUALE_BT_TRACE=1`.)

## What the two sides print

- Portage (`portage-pretend.out/.err`): `Total: 0 packages`, backtrack 3/20,
  only the `app-misc/mime-types` skipped-update warning.
- portuale (`portuale-pretend.out`): `[binary rRg] kde-plasma/kup-6.8.4-2`
  and `[binary rRg] dev-vcs/pkgcruft-git-0.0.5-r2-2`, backtrack 17/20, the
  same mime-types warning, the wine stale-binding NOTE, and the world-file
  notice for `dev-util/scc` only.

So Portage does not propose kup: the rows are portuale's own.

## Installed state

`/var/db/pkg/kde-plasma/kup-6.8.4`: no `BUILD_ID` (source build of today),
`DEPEND`/`RDEPEND` bind `dev-libs/libgit2:0/1.9=`, `USE` without `handbook`,
needed libraries all present (`ldd` clean). Installed `dev-libs/libgit2` is
1.9.8. `dev-vcs/pkgcruft-git-0.0.5-r2` records `DEPEND libgit2:0/2.0=`
(its own #1081 case).

## What the trace shows (`portuale-bt-trace.err`)

1. The binhost has `dev-libs/libgit2-2.0.0` (sub-slot `0/2.0`). The binaries
   `pkgcruft-git-0.0.5-r2` build 3, `kup-6.8.4` build 3 and `cargo-c` were
   built against it, and the walk tries `libgit2-2.0.0` first (try 1..34:
   `BT conflict dev-libs/libgit2`, `abi-pass Some(2) [(libgit2-2.0.0, cargo-c),
   (libgit2-2.0.0, kup-6.8.4)]`).
2. The search ends by masking `!=dev-libs/libgit2-2.0.0` (`masks-in` of tries
   34..36): libgit2 stays at 1.9.8, which matches kup's recorded `0/1.9=`.
   The three build-3 binaries are masked with `reason=SlotOperatorBuilt`.
3. The `replace-in` set (the installed consumers seeded for a rebuild) was
   filled while libgit2-2.0.0 was a candidate and is never emptied: at the
   last try (`Settle`) it is still `["dev-vcs/pkgcruft-git", "kde-plasma/kup"]`
   (`prune=true` dropped only `cargo-c`). The final plan therefore rebuilds
   kup and pkgcruft-git from the older binary build 2, against a provider that
   did not move.

## Verdict for the entry

A portuale defect, not a shared Portage behaviour: after the move of a
provider is rejected, the consumers seeded only for that move stay in the
plan, so the plan is not idempotent (a rebuilt kup comes back). Open
question for the next slice: why `prune=true` keeps kup and pkgcruft-git but
drops cargo-c (look at the prune rule in `resolve/feedback`, the
`fold_rebuild_scan` and `assemble` path), and whether a consumer whose
recorded binding equals the final provider's sub-slot must leave the set.
Do not widen #1082's gate (it checks needed libraries, not the binding).

## Side finding, #1072 (corrected the same day)

The first reading of the Portage capture cut its stderr and wrongly said
Portage printed neither block. The recapture with `--ignore-default-opts`
(`1072-portage.err`, `1072-portuale.out`) shows: Portage prints the world-file
block and `dev-util/scc dev-util/tokei`; portuale prints the world-file block
and lists `dev-util/scc` only. `scc` appears because the walk masks its
installed instance for a missing `go` binding; `tokei` resolves to its
installed instance and stays silent, which is the gap #1072 describes.
