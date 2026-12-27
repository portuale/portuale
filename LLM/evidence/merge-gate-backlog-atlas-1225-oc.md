# Merge gate — backlog/atlas-1225-oc

Wave 0 end, 2026-12-26. Binary built from portuale `81f840594` and pmtest
`80b439c`; frozen copy `/var/tmp/bedbin/portuale`, sha256
`6d15460078c754194efc693788a6964570ce82c480c48b7eda491cccb5753d07`.
Run from the integration worktree's `pmtest` with
`differential-test-bed/atomlists/l1-merge-gate.txt` (`sys-libs/glibc`,
`app-shells/bash`), `PMTEST_PM=portuale-bed PMTEST_NO_BUILD=1 L1_SKIP_BUILD=1`,
first merge then `L1_CONSUME_REINSTALL=1` re-merge over the running pair, for
each `L1_PORTUALE_VDB` backend.

| VDB backend | first merge | re-merge |
|---|---|---|
| files | rc 0, `l1-20261226T011510Z` | rc 0, `l1-20261226T011704Z` |
| sqlite | rc 0, `l1-20261226T011856Z` | rc 0, `l1-20261226T012050Z` |
| redb | rc 0, `l1-20261226T012244Z` | rc 0, `l1-20261226T012438Z` |

All six cells: `merged_count 2` on both sides, rc 0, 0 hard findings, 0
unexplained, 0 payload diffs, 0 health failures introduced. Logs:
`/home/vivo/repo/PORTUALE/olanes/.batch/logs/wave0-merge-*.log`.

Wave 0 changed no merge logic: it moved tests, split `solver_bridge.rs`, and
cleaned test temporary directories. `sys-libs/glibc` and `app-shells/bash`
merge results agree on all three database backends.

## Wave 1 — W-3 (#1323, #1339, #1351) with W-2 follow-up (#1321), 2026-12-26

Binary built from portuale `53815a812` and pmtest `3817c38`; frozen copy
`/var/tmp/bedbin/portuale`, sha256
`3cc4154d0c7b624a499e558ba1d6ec54c3e430d231364908f687f36b72f7a6e1`.
Same commands and shared `_l1-pkgcache`; all six cells:

| VDB backend | first merge | re-merge |
|---|---|---|
| files | rc 0, `l1-20261226T101323Z` | rc 0, `l1-20261226T101732Z` |
| sqlite | rc 0, `l1-20261226T102242Z` | rc 0, `l1-20261226T102759Z` |
| redb | rc 0, `l1-20261226T103355Z` | rc 0, `l1-20261226T103928Z` |

All six cells: `merged_count 2` on both sides, rc 0, 0 hard findings, 0
unexplained, 0 payload diffs, 0 health failures introduced. Logs:
`/home/vivo/repo/PORTUALE/olanes/.batch/logs/w3-gate-*.log`.

## Wave 1 — W-4 (#1324), 2026-12-26

Lane binary built from W-4 (`portuale d74bd96` after cherry-pick; tested
binary sha256 `3afb548d7fae0bb5fc636f2a9706ff35cd3ec0d4b254297a0d8de2aeaedbdf94`),
run in lane `w/pmtest` with `PMTEST_PM=portuale` and shared pkgcache. All six
cells rc 0, `merged_count 2` both sides, 0 hard findings, 0 unexplained, 0
payload diffs, 0 health failures:

| VDB backend | first merge | re-merge |
|---|---|---|
| files | rc 0, `l1-20261226T103822Z` | rc 0, `l1-20261226T104328Z` |
| sqlite | rc 0, `l1-20261226T104743Z` | rc 0, `l1-20261226T105200Z` |
| redb | rc 0, `l1-20261226T105557Z` | rc 0, `l1-20261226T105939Z` |

Atlas row 119 (`g18_files` suid-hardlink) still prints `present` because its
check only tests Portuale rc 0; the log now shows `/keep-hardlink` 0o755 on
Portuale versus 0o4755 on Portage. Logs:
`/home/vivo/repo/PORTUALE/olanes/w/pmtest/differential-test-bed/logs/`.

## Wave 1 — W-5 (#1337), 2026-12-26

Binary built from portuale `bf048d78b` and pmtest `eb1aa78`; frozen copy
sha256 `29532c8f446bda59f4ca23a9f63104149611673c28994c63edeba934005b0f11`.
Full six cells (files, sqlite, redb; first merge and re-merge) all rc 0,
`merged_count 2` both sides, 0 hard findings, 0 unexplained, 0 payload
diffs, 0 health failures:

| VDB backend | first merge | re-merge |
|---|---|---|
| files | rc 0, `l1-20261226T131548Z` | rc 0, `l1-20261226T131923Z` |
| sqlite | rc 0, `l1-20261226T132247Z` | rc 0, `l1-20261226T132603Z` |
| redb | rc 0, `l1-20261226T132924Z` | rc 0, `l1-20261226T133240Z` |

Logs: `/home/vivo/repo/PORTUALE/olanes/.batch/logs/w5-gate-*.log`.
A later test-only portuale commit (`d8b412f92`, sestante qpkg test update)
follows this gate.

## Wave 1 — P-2 (#1360), 2026-12-26

Lane binary built from integration `d5d89fda6` plus P-2 (integrated as
`portuale 217b893e9`, pmtest `c726e65`), sha256
`dd1f1d600dc23c0987092d60e8b7a9156a8825842a8ada95d9fc44480097b635`.
All six cells rc 0, `merged_count 2` both sides, 0 hard findings, 0
unexplained, 0 payload diffs, 0 health failures:

| VDB backend | first merge | re-merge |
|---|---|---|
| files | rc 0, `l1-20261226T172021Z` | rc 0, `l1-20261226T170931Z` |
| sqlite | rc 0, `l1-20261226T171126Z` | rc 0, `l1-20261226T171322Z` |
| redb | rc 0, `l1-20261226T171517Z` | rc 0, `l1-20261226T171714Z` |

Logs: `/home/vivo/repo/PORTUALE/olanes/p/pmtest/differential-test-bed/logs/`.

## Wave 1 end — Tier 3 on integration, 2026-12-27

Integration tips: portuale `8b7a09407`, pmtest `39b737a` (`8b7a09407` is the
wave-end regression fix commit for the P-4/P-8/P-10 findings; the tree is clean).
Frozen binary: `/var/tmp/bedbin/portuale`, sha256
`d7e40c23fd17280cfe3529c0ea33981629dc57401aa82b5905ab85ebc529e0b6`
(a private copy `/home/vivo/repo/PORTUALE/olanes/.batch/bin/Wave1/`).

- **Full gate** (`LLM/tools/gate.sh`, logs `.batch/logs/wave1-gate2.log` and
  `.batch/logs/wave1-gate2-out/`): doc-status/skills/cut-registry/pair-check
  rc 0; fmt rc 0; clippy 0 warnings; build rc 0; workspace tests 5658 passed,
  0 failed, 112 suites; contract suite 6007 passed, 4 skipped, 2 xfailed,
  1 xpassed, 0 failed (286 s, 16 workers). A first gate run
  (`wave1-gate-out`) exposed six regressions from P-4, P-8 and P-10, all
  fixed in `8b7a09407` before this green run.
- **All atlas rows** (`scenarios/run.py`, full run, binary sha above, log
  `.batch/bin/Wave1/rows.log`): 234 rows vs S0-2 baseline 228 present / 6
  gone -> **132 present, 98 gone, 4 unclear**; no baseline `gone` row
  regressed. The four `unclear` rows are the known abort-fix rows 93
  (#1298), 106 (#1311), 154 (#1359), 158 (#1363) (`needs_ok=True` atlas
  predicate; behaviour matches Portage, atlas untouched). Rows 84 (#1290,
  D3), 119 (#1324, check asserts only Portuale rc 0) and 176 (#1381,
  predicate matches resumed wget line) remain `present` as documented; all
  other Wave 1 rows are `gone`.
- **L0 resolver bed** (`PMTEST_PM=portuale-bed PMTEST_NO_BUILD=1`, binary
  sha above, log `.batch/logs/wave1-l0.log`, run `l0-20261227T005057Z`):
  rc 0, 120 probes, 84 clean, 672 allowlisted findings, **UNEXPLAINED 0**,
  invariants 120 probes / 0 portuale violations / 0 control violations.
- **Full L1 merge bed** (default `l1-merge.txt`, Portage upgrade enabled,
  `PMTEST_PM=portuale-bed PMTEST_NO_BUILD=1`, run `l1-20261227T005915Z`,
  log `.batch/logs/wave1-l1.log`): rc 0, both sides `merge_rc 0`,
  `merged_count 18`, 2145 files, **hard findings 0, UNEXPLAINED 0, payload
  diffs 0**, mtime-only 922, **0 health failures introduced**.
- **glibc+bash merge gate, 6 cells** (`l1-merge-gate.txt`,
  `PMTEST_PM=portuale-bed PMTEST_NO_BUILD=1 L1_SKIP_BUILD=1`, Portage
  upgrade enabled, logs `.batch/logs/wave1-gate-<vdb>-<mode>.log`):

| VDB backend | first merge | re-merge (`L1_CONSUME_REINSTALL=1`) |
|---|---|---|
| files | rc 0, `l1-20261227T010659Z` | rc 0, `l1-20261227T010855Z` |
| sqlite | rc 0, `l1-20261227T011051Z` | rc 0, `l1-20261227T011248Z` |
| redb | rc 0, `l1-20261227T011445Z` | rc 0, `l1-20261227T011642Z` |

All six cells: `merge_rc 0` and `merged_count 2` both sides, 0 hard
findings, 0 unexplained, 0 payload diffs, 0 health failures introduced.
