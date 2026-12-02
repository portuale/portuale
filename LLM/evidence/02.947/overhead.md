# 02.947 S0b — thick tree-check overhead (warm cache only)

Method: `measure-overhead.py` (run with `python3 -I`), twice back to
back on 2026-12-02; the numbers below are the **second** (warm) run.
For every installed package (`/var/db/pkg/*/*`, 2181 entries) the
script resolves the recorded repository (`repository` file via
`/etc/portage/repos.conf`), finds the package directory
(`<repo>/<CATEGORY>/<PN>`, longest dash-prefix of `PF`), and hashes
every file a thick Manifest would list (top-level regular files except
dot names and `Manifest`, plus `files/` recursively except dot names,
`CVS` and `digest-*`) with the repository's own `manifest-hashes`,
plus one `os.walk` of the directory. Cold cache was **not** measured;
`/proc/sys/vm/drop_caches` was never touched (owner decision).

Host repositories are both thin (`thin-manifests = true` in
`/.gentoo/repos/gentoo` with `manifest-hashes = BLAKE2B SHA512`, and
in `/.gentoo/repos/buildovl` with `manifest-hashes = BLAKE2B`), so
the run-time cost of the S1 check on this host is **zero** — the check
is skipped for thin repos. What follows is what a thick repository
with the same tree would cost.

## Warm-cache numbers (kept run)

- Installed packages measured: 2181 / 2181 (0 missing repo, 0 missing dir).
- Total wall time (walk + BLAKE2B/SHA512 over the tree files): **0.231 s**.
- Total files hashed: 10241; total bytes hashed: 23404697 (~23 MB).
- Per package: median **0.077 ms**, p95 **0.252 ms**, max **3.015 ms**.
- Cold run (first, discarded): total 0.905 s, median 0.263 ms, p95
  1.161 ms — about 4x the warm total, kept here only to show the cache
  effect.

Largest five package directories (warm run):

| package | files | bytes | wall |
|---|---|---|---|
| sys-libs/glibc-2.44-r4 | 34 | 1239056 | 3.015 ms |
| dev-lang/python-3.14.10 | 31 | 446448 | 1.359 ms |
| sys-devel/binutils-2.47 | 31 | 356823 | 1.146 ms |
| app-shells/bash-5.3_p20-r1 | 42 | 247003 | 1.046 ms |
| dev-lang/rust-1.99.0 | 14 | 393728 | 1.037 ms |

## Ratio to a typical build

No source-merge wall time for `app-shells/bash` was available
in-worktree: the glibc+bash gate logs live under pmtest
`differential-test-bed/logs/` (local-only, absent from this worktree)
and record binpkg merges, not source builds. Order of magnitude only:
the most expensive single package directory above costs ~3 ms warm
(`bash` itself ~1.0 ms); a `bash` source merge takes minutes, so the
per-merge check costs well under a hundredth of a percent of the
build it gates — negligible next to fetch, unpack and compile.

Raw JSON: `/tmp/opencode/926-956/947-overhead-run2.json` (kept run;
run 1 discarded except for the cold-cache sentence above).
