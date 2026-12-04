# Merge-path safety gate — branch `backlog/957-958-966`

Status: **green** (2026-12-03/04). The branch's only merge-path change is
#957's: `pretend_one_entry` now runs the GLEP 74 tree check before the
source pretend chain. Everything else on the branch is tests (#966) and
docs (#958 withdrawn).

The file name follows `LLM/tools/pair_check.sh`'s rule
(`merge-gate-<branch>.md`, `/` → `-`); the plan's short
`merge-gate-957-958-966.md` would not satisfy the checker.

## What changed on the merge path

`crates/portuale/src/emerge_build/scheduler.rs` (merging commit `5dec17bd`):

- `entry_features(build_env, options)` — the funnel's "last `FEATURES` in
  `build_env`, else `options.features`" derivation, now one helper used by the
  funnel and the pretend pass.
- `pretend_one_entry` calls
  `manifest_check::check_tree_digests(pkg_dir, pkg_dir/Manifest)` before the
  pretend chain, only when the entry's `FEATURES` lacks `digest`, and returns
  `{cp}-{version}: ` plus the joined error lines on failure.
- No tree write: with `digest` the entry is left to the build funnel, which
  refreshes the Manifest and then checks.

## Why this gate is not `l1-merge-from-binpkg.sh`

Structural, not a shortcut. The L1 gate merges an identical prebuilt
**binary** set; binary entries pretend through
`pretend_binary_entry_from_path` (`emerge_getbinpkg.rs:1028`) and never reach
`pretend_one_entry`. The changed function is called only for source entries:
the scheduler's pretend pass (`SourcePretendEntry::run_pretend`,
`scheduler.rs:556`), `--buildpkgonly`'s up-front pass
(`buildpkgonly.rs:77-99`), and the source half of a mixed plan
(`emerge_getbinpkg.rs:1073`). A binpkg merge cannot execute the new line, so
it cannot discriminate it either way. The bed's source cell is the one that
does: `atomlists/l3-smoke.txt`'s header says glibc + bash "re-merging them
from source also exercises the SOURCE half of the merge-path safety gate".

`pair_check.sh` still flags `emerge_build/` because its list is path-based;
this file is what it looks for and it names both packages.

## glibc + bash source merges (L3, `L3_PM=portuale`)

From `../pmtest`:

```
L3_PM=portuale L3_JOBS=12 GENTOO_MIRRORS="http://10.48.0.229:8080" \
  differential-test-bed/run/l3-source-parity.sh differential-test-bed/atomlists/l3-smoke.txt
```

Run directory `differential-test-bed/logs/l3-20261204T000012Z` (log
`/tmp/opencode/s4-l3.log`), scope `STOPPED`, **rc 0**. PM stamped
`portuale e3d34331-dirty` (the pmtest registry build, sha256
`d106e67d…512907`), Portage 3.0.83,
`--oneshot --usepkg=n --color=n`, `-j12`, tmpfs peak `0.9 GiB`.

| package | installed before | merged by portuale | result |
|---|---|---|---|
| `sys-libs/glibc` | `2.43-r2` | `2.43-r4` | merged, `>>> Running pre-merge checks for sys-libs/glibc-2.43-r4` |
| `app-shells/bash` | `5.3_p15` | `5.3_p20-r1` | merged |

Both were built from source and installed by portuale (`portuale.exit` = 0,
`merged-cpvs.txt` = 5/5: bash, tree, dmidecode, pv, glibc). The determinism
block's `FEATURES` (`-buildpkg -sign … sandbox pid-sandbox xattr filecaps
splitdebug`) has **no** `digest`, so `pretend_one_entry` ran
`check_tree_digests` on both real package directories. The log contains
**zero** tree-check refusals (`cannot be read`, `not listed in the
Manifest`, `listed in the Manifest but missing`, `size differs`,
`… differs (expected`): the check passes on a real thick tree, and the
glibc `pkg_pretend` that follows it is evidence the chain proceeded past the
new check. Health (`health_checker.py --installed`, pre-merge baseline):
`0 failure(s) introduced by the merge` (the one finding, systemd's private
library, is `pre_existing: true`).

Note on the plan's premise: glibc defines `pkg_pretend`
(`glibc-2.43-r4.ebuild:987`) and the run shows it. `app-shells/bash-5.3_p20-r1`
defines **no** `pkg_pretend` (it inherits `flag-o-matic`, `toolchain-funcs`,
`prefix`, `verify-sig`; none defines one — checked with
`grep -cE '^pkg_pretend\(\)'` on the tree). So bash exercises the new tree
check on a large real package directory, but has no pretend function to run
behind it; only glibc exercises the full "check, then run `pkg_pretend`"
sequence.

The bed printed one environment warning at preflight: `!!! repo drift:
/.gentoo/repos differs from differential-test-bed/repo-pins.txt`. It is the
image's pinned repo revision, three weeks older than `repo-pins.txt`; both
managers read the same tree and the run is a merge-success gate, not a
parity diff, so it does not affect the verdict.

## L0 resolver bed (once)

```
differential-test-bed/run/l0-resolver.sh
```

Run directory `differential-test-bed/logs/l0-20261204T000606Z` (log
`/tmp/opencode/s4-l0.log`), scope `STOPPED`, **rc 0**. Portage 3.0.83,
gentoo `61107b97…`, buildovl `86451726…`, porttest `36c95d72…`, default
solver, `usepkg: false`.

| probes | clean | explained | UNEXPLAINED | invariants |
|---|---|---|---|---|
| 120 | 91 | 104 | **0** | 120 probes, 0 portuale and 0 control violations |

Byte-for-byte the same summary as the pre-branch baseline
`l0-20261203T193247Z` (120 / 91 / 104 / 0, parity rate 0.758, same allowlist
hits). A change confined to the up-front pretend pass cannot move the
resolver bed, and it did not.

## Not run

- `l1-merge-from-binpkg.sh` — structural reason above. It is also the only
  cell that would exercise a binary pretend, which the change cannot reach.
- Its `INSTALL_MASK` third invocation — that one is for the **unmerge** half
  (`remove_contents`, the replace loop); this branch does not touch it.
