# Parallel delivery waves for residues #923–#931, #941, #943–#944, #947–#949

> **For the orchestrator.** 15 backlog entries, each with its own plan file in
> this directory (named as final `LLM/<tier>.<item>-<slug>.opus.md` so the move
> is a rename). One writer per file at a time; tracks below are disjoint by
> file. S0 of every plan is capture-only (read-only, frozen binary) and all
> S0s may run in parallel.
>
> **This file is orchestrator scaffolding, not a slice plan. It must NOT move
> to `LLM/`** as named: `doc_status_check.py` globs `LLM/[0-9]*.opus.md` and
> flags a numbered plan with no backlog entry. On close-out, file it under
> `LLM/evidence/` (or the archive) and note where in the close-out commit.

**Status:** proposed (2026-12-01, revised after adversarial review
`REVIEW-923-949-adversarial.md`). Branches open in both repos under one name
before any task (e.g. `backlog/923-949-residues`), even for portuale-only
slices. Commits paired pmtest-first; standalone portuale commits say so.
`sh LLM/tools/check-work-space.sh` before every heavy run; long jobs via
`sh LLM/tools/scope/scoperun.sh <slug> <log> <cmd>`, liveness via
`ocgrep.sh`/`ocstatus.sh`, never `ps`/`pgrep`. Never run `gate.sh` (or any
bed) while another bed run is active, and never while any track still edits
the tree a bed/suite rebuilds — all beds and the full suite run in Wave 3 on
a frozen tree.

## Why these tracks (file-lock analysis, verified 2026-12-01, review C1)

- Hot file 1: `crates/portuale/src/portageq.rs` (dispatch table) + its six
  child modules. **Only the Track P owner edits `portageq.rs`.** Tracks O
  and E never touch it (`jobs` is already dispatched; `--status` lives in
  `mrg.rs`).
- Hot file 2: `crates/portuale/src/ebuild.rs` dispatch + `ebuild_digest.rs`
  + `ebuild_cli.rs`. **Track E is serial.**
- `crates/portage-fetch` (Cargo.toml + `manifest_write.rs` + `lib.rs`) is
  wanted by #941 and #943. Rule: #941 lands first, #943 rebases onto it.
- `crates/portage-repo` is wanted by #927 (chain share) and #923-S1 (new
  `maintainers.rs` + `lib.rs` mod line). Rule: #927 lands first, #923-S1
  starts after; the single Track P owner holds the dispatch-table rows.
- New `portageq/cgroup.rs` (#925-S1) is declared with one `mod cgroup;` line
  in `portageq/jobs.rs`, owned by the Track O agent; Track P must not touch
  that line even though the parent directory is shared.
- Merge-path items (gate: glibc+bash test merge + L1 bed, per-item evidence
  file — no shared appends): #926 (`merge-gate-926-vdb-ipc.md`), #947
  (`merge-gate-947-strict.md`, also covering #948's same-seam hook).

## Tracks (serial inside, disjoint across)

| Track | Items (serial order) | Touch set | Gate beyond the usual |
|---|---|---|---|
| P portageq | #924-decision → #927 → #928 → #923 → #931 | repo_config, portageq/repos.rs, visible.rs, pquery.rs (new), portageq.rs dispatch | L0 bed once after #927 (Wave 3, frozen tree) |
| O observability/IPC | #925 → #929 → #926 → #930 | jobs.rs, cgroup.rs (new), vdb_ipc.rs, mrg.rs | #929: L1 or written non-merge-path justification (plan rule); #926: L1 + glibc+bash (Wave 3) |
| E ebuild/manifest | #941 → #943 → #944 → #949 → #947 → #948 | portage-fetch, gemato, ebuild_digest.rs, ebuild.rs/ebuild_cli.rs | #947: L1 + glibc+bash (Wave 3, covers #948 same seam) |
| X docs/close (orchestrator) | Wave 3 | backlog lines, plan headers, what-this-proves | doc_status_check.py, code_notes_index, cut_registry_check |

#926 is independent of #930's owner decision, so it runs before #930; #949
(argv preprocessing feeding `parse_cli`) runs before the #947/#948 hook work
on the same dispatch.

## Waves

- **Wave 0 (parallel, read-only):** S0 of all 15 plans. Each writes
  `LLM/evidence/02.<item>/` (or `03.<item>/`). STOP rules apply per plan;
  a failed premise stops that item only, reported as NEEDS_CONTEXT.
  **Exit gate (all required before Wave 1/2):**
  1. Recorded owner answers for #930 (semantics) and #931 arm (d) (version
     text) — **DECIDED 2026-12-01: #930 = observability viewer; #931(d) =
     `portuale <version> (portageq-compatible)`**. #924 stays open: owner
     unsure, S0 diff decides (parity branch alive until the capture is in).
  2. Owner sign-off (or refusal) on the 02.862 P2 no-CASES/no-shared-fixture
     cut — **DECIDED 2026-12-01: APPROVED with mandatory pins.** Query-only
     items (#923–925, #927–931) skip CASES/pins; #926, #944, #947, #948 pin
     in pmtest regardless. The "unless/refused" fallbacks in the child plans
     are superseded by this decision (they remain as audit trail).
  3. Backlog-number blocks handed out (fresh `grep -nE '^[0-9]+\. \*\*'`
     scan over all tiers per AGENTS.md): each plan may file residues only
     inside its block.
- **Wave 1 (parallel, genuinely disjoint writers only):** #927
  (`portage-repo`), #941 (`portage-fetch`), #925-S1 (new `cgroup.rs`,
  unwired). #923-S1 waits for #927; #949 waits its Track E slot.
- **Wave 2 (serial per track):** remainder of P, O, E in track order. One
  agent per track; the agent holds the track's files until its last item.
- **Wave 3 (orchestrator, frozen tree):** L0 (Track P), L1 + glibc+bash
  merges at #926 and #947 (+ strict on/off), full `cargo fmt --check` /
  clippy zero-warnings / build / `cargo test --release`, full pmtest
  parallel suite with corpus review (bless only reviewed drift, pmtest
  commit). Then: backlog flips (#923–#931, #941, #943, #944, #947–#949 →
  DONE with branch/sha), plan `Status:` headers → done, one appended
  paragraph per item in `LLM/what-this-proves.md` (never rewrite),
  `python3 LLM/tools/doc_status_check.py`, `code_notes_index.py`,
  `cut_registry_check.py`. Wave 3 task: release the consumed 02.863 §9
  reservations explicitly (**CONFIRMED 2026-12-01: #940/#942/#945/#946 return
  to the free pool** in the S8 close-out). File this orchestrator note under
  `LLM/evidence/`.

## Commit order

pmtest first (fixtures, pins, corpus bless), then portuale quoting the pmtest
short sha. Standalone portuale commits (no fixture/pin change) say
"standalone, no pmtest counterpart". Pushes together, pmtest first, only when
asked.
