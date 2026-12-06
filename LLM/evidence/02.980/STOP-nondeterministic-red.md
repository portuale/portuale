# STOP — #980 Task 1: the mid-merge red is real but not deterministic

Date: 2026-12-04. Branch `backlog/980-merge-signal` in both repos. Today's
binary: `target/release/portuale` (not rebuilt for this task).

## Rule that fired

Plan [`../../02.980-merge-signal-deferral.opus.md`](../../02.980-merge-signal-deferral.opus.md)
Task 1 Step 4: "Expected: the mid-merge test FAILS (files of -2 on disk with no
-2 entry, or a CONTENTS mismatch); the preinst test PASSES. Paste both outcomes
into `s0.md`. **If the mid-merge test passes, STOP (premise wrong).**"
Coordinator `LLM/02.976-984-coordinator.md` §7 applies.

## Command

```
cd /home/vivo/repo/PORTUALE/pmtest
python -m pytest pytests-contract-suite/test_980_merge_signal.py -v            # plain
python -m pytest pytests-contract-suite/test_980_merge_signal.py --runxfail -q # warm repeats
```

## Expected

The mid-merge test (`test_980_signal_mid_merge_finishes_the_package`) fails on
today's binary, every run.

## Actual

- First (cold) plain run: **FAILED** with the documented half state — v2's 2000
  files live in `$ROOT`, v2 only in `var/db/pkg/dev-libs/-MERGING-p980sig-2`,
  v1's entry and CONTENTS still published with 2001 md5 mismatches.
- The preinst test: **PASSED**, as the plan expects.
- Warm repeats: the mid-merge test **PASSES** — `xfail(strict=True)` then
  reports `XPASS(strict)`, and 5 implementer runs plus 1 coordinator run with
  `--runxfail` all passed (`2 passed`, 22.84 s for the file). The passing root
  has a published v2 entry, no v1 entry and 2000 v2 files.
- The pmtest file is therefore not suite-green as left: strict xfail cannot be
  used for a red that passes warm.

## What had changed

Only the S0 material: the pmtest fixture `dev-libs/p980sig` (marker-file
triggers, direct `/usr/bin` write instead of `dobin`), its two md5-cache
entries, `pytests-contract-suite/test_980_merge_signal.py`, and
`LLM/evidence/02.980/s0.md`. No product code. Nothing committed. The tree is
left as it is.

## Diagnosis

The window is right (`pkg_prerm` runs between v2's copy and v2's publish), but
it is held by a *phase*. Today's watcher (`signal_exit.rs:112-135`) SIGTERMs
the live phases, then exits as soon as the phase map is empty (poll every
100 ms). Killing the sleeping `pkg_prerm` releases the merge thread, which then
has only the watcher's last poll (up to 100 ms) to finish `unmerge_pkgfiles_into`
and `publish_merged_entry`. At 2,000 files that is a race: cold it lost, warm it
won. Task 2's critical section would make the wait deterministic (the phase is
not stopped while the section is open), but S0 cannot pin the defect reliably
with this shape.
