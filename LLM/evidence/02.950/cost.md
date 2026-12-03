# 02.950 S3 cost — keeps-check live overlay, before vs after

Workload root `/var/tmp/950c` (since cleaned): a copy of the pmtest
fixtures with `world` extended by `dev-libs/s950consumer` and
`dev-libs/s950blocker`, plus the S0 vdb shape (`s950consumer-1` with no
recorded `RDEPEND`, `s950provider-1` needing `s950victim`,
`s950victim-1`, all `repository=testrepo`).

Binaries: `/tmp/opencode/926-956/before-portuale-950` (built from the
worktree before the S2 edits) and
`/tmp/opencode/926-956/after-portuale-950` (built after). Only the #950
threading differs between them (the worktree also carries the sibling
slices' uncommitted `vdb_ipc.rs`/`portageq` work, identical in both).
Method: `sh /tmp/opencode/926-956/cost-950.sh <bin> <label>` — one warm
run, then five timed runs, wall clock via `date +%s%N`; idle machine
(the first attempt shared the machine with the test suite and was
noisier, same direction).

| workload | before (warm, runs ms) | after (warm, runs ms) | median delta |
|---|---|---|---|
| A: `emerge -p --verbose dev-libs/s950blocker` (before: merges blocker, unmerges provider+victim, rc 0; after: refuses, rc 1) | 278; 172 168 167 168 169 | 171; 170 169 170 170 170 | 168 → 170, +1% |
| B: `mrg --plan-world --root/--config-root` (before: uninstall rows; after: keeps-refusal, rc 1) | 38; 36 39 38 38 38 | 45; 45 43 45 45 44 | 38 → 45, +18% |

No gate breach (threshold: +20%). B's +7 ms absolute comes with a
changed code path: the (correct) refusal re-walks the world
(`moves_on` bans the owner and analyses again), so the delta is not
pure live-view cost; the live view itself reads each installed
package's md5-cache entry once per keeps-check. The shared per-run
live-view cache stays a follow-up idea (own number) if this ever
matters at scale.
