# STOP — 987 T1: the capture contradicted the premise

Rule: coordinator plan §7, "987 or 990 S0: a Portage capture contradicts the
plan's premise."

Command (required root, unmodified fixtures):
`emerge -1 =dev-libs/p987fail-1` then
`emerge --keep-going dev-libs/p987fail dev-libs/p987sub dev-libs/p987use dev-libs/p987def dev-libs/p987ok`.

Expected: `p987sub` and `p987use` dropped, `p987def` and `p987ok` merged.
Actual: all four dropped, empty VDB.

Cause (not the premise): every p987 ebuild has `src_install`/`src_compile` but
no `S` and no `src_unpack`; EAPI 8 has no `S`→`WORKDIR` fallback, so Portage
3.0.83 dies in `__dyn_install` (`phase-functions.sh:638-649`) before any
merge. Command 1 exits 1 and nothing is installed.

Probe (diagnostic, not the capture; `S="${WORKDIR}"` added, `_md5_`
recomputed): `p987sub` dropped naming `dev-libs/p987fail:0/2`, `p987use`
dropped naming `dev-libs/p987fail[flag]`, `p987def` and `p987ok` merged, VDB
`p987def-1 p987fail-1 p987ok-1`. The plan's premise holds.

Resolution: no expected value was changed. The fixtures are being corrected
in Task 1 Step 1 (`S="${WORKDIR}"` on all six, md5-cache regenerated), then
the capture is re-run on the corrected fixture set and this file is annotated
with the new result. The affected atoms/text are recorded in
`LLM/evidence/02.987/s0.md`.

If the owner disagrees with correcting the fixture rather than stopping the
plan, 987 stays OPEN with this file as its STOP record.

## Resolution (2026-12-05)

The fixture correction was made in Task 1 Step 1 and is uncommitted in pmtest:
all six p987 ebuilds now set `S="${WORKDIR}"`, and the six md5-cache entries
were regenerated with `egencache` (each `_md5_` matches its ebuild). The
capture was re-run on the corrected set in a fresh `/var/tmp/p987` root.

- Command 1, `emerge -1 =dev-libs/p987fail-1`: rc 0; VDB `p987fail-1`.
- Command 2, `emerge --keep-going dev-libs/p987fail dev-libs/p987sub
  dev-libs/p987use dev-libs/p987def dev-libs/p987ok`: rc 1. `p987fail-1.1`
  fails in `src_compile` with the fixture's own
  `die "p987fail build failure (fixture)"`, then:
  - `p987sub` dropped: `emerge --keep-going: dev-libs/p987sub-1 for
    /var/tmp/p987/root/ dropped because it requires dev-libs/p987fail:0/2`
  - `p987use` dropped: `emerge --keep-going: dev-libs/p987use-1 for
    /var/tmp/p987/root/ dropped because it requires dev-libs/p987fail[flag]`
  - `p987def` and `p987ok` merged; final VDB
    `p987def-1 p987fail-1 p987ok-1`, world `dev-libs/p987def`,
    `dev-libs/p987ok`.

Expected equals observed on all four dependents; no expected value was
changed. The capture is [`s0.md`](s0.md).
