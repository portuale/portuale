# Adversarial review: slice plans #923–#931, #941, #943–#944, #947–#949

Reviewer: read-only subagent (source-verified, no builds/beds run).
Scope: `/home/vivo/repo/PORTUALE/tmp/` (16 files) vs `LLM/backlog-tasks.md:860-876`,
`LLM/02.862-portageq-all-commands.opus.md`, `LLM/02.863-ebuild-all-commands.opus.md`,
`AGENTS.md`, `docs/charter.md`, `LLM/agent-context.md` (merge gate),
skills `portuale-slice-delivery`, `portuale-docs-and-charter`.

Provenance note: the plans were drafted directly in-session; no subagent wrote them.

## Verdict: FIX-FIRST

**Applied 2026-12-01:** all six blocking items plus I1–I8 and M1–M6 were
worked into the tmp/ documents (orchestrator rewritten; 02.926/929/930/931
and 02.944/947/948/949 rewritten; conformance, gate, citation and order
patches in the rest). Track orders now read P: #924-decision → #927 → #928
→ #923 → #931; O: #925 → #929 → #926 → #930; E: #941 → #943 → #944 → #949
→ #947 → #948, verified consistent across files. Remaining: Wave 0 owner
answers, P2 sign-off, and number-block hand-out at execution time.

Blocking list (fix before Wave 0):
1. Wave 1 violates the single-writer rule — remove #923-S1 and #949 from the Wave 1
   parallel set (`00-orchestrator-parallel-waves.md:53-55`). Same crate (`portage-repo`)
   and same file (`ebuild.rs`) written concurrently.
2. No approved basis for "Rust tests only (no CASES row, no corpus)" — parent 02.862 P2
   is a *proposal* (`02.862:61-67`, "pending owner OK"). Get owner sign-off before Wave 2
   or add CASES/pin pairs per AGENTS.md step 6. Most acute for #926 (rc 4→0), #947 (new
   merge abort), #948 (Manifest rewrite), #944 (signed bytes Portage reads).
3. Wave 0 needs an owner-answers exit gate — #924 (parity vs cut), #930 (semantics),
   #931 arm (d) (version text). Reorder: Track P `#924-decision → #927 → #928 → #923 → #931`;
   Track O `#925 → #929 → #926 → #930` (or #926 ∥ #929); split #931(d) into its own commit.
4. Beds/suite scheduled while writers hold the tree — move L0, L1, and full pmtest to
   Wave 3 on a frozen tree; delete mid-track suite promises (#931:56, 00-:28,56).
5. `00-orchestrator-parallel-waves.md` must NOT land in `LLM/` as named —
   `doc_status_check.py:8` globs `LLM/[0-9]*.opus.md`, rule (a) (`:11-14`) flags a
   numbered plan with no backlog entry. State where it goes instead.
6. Add "S1 conforms to S0" clauses in 02.948, 02.944, 02.947, 02.941, 02.930
   (S1 text currently prejudges S0 oracle questions); split #931 arm (d) out.

## Critical
- C1. Same-crate/same-file parallelism in Wave 1 (see blocking 1). Fix: Wave 1 =
  #927 + #941 + #925-S1 only; #923-S1 after #927; #949 at its Track E serial position;
  state #925-S1's one-line `mod` touch explicitly.
- C2. CASES waiver without approval (see blocking 2).
- C3. Decision gates mid-chain stall whole tracks (see blocking 3).
- C4. Concurrent beds/suite (see blocking 4).

## Important
- I1. #929 under-gates scheduler-adjacent code (socket server in merge-loop Monitor
  claims "not the full L1"). Take L1 + glibc+bash or justify with call-site grep
  outside `run_build_scheduler` (`emerge_build/scheduler.rs:798`).
- I2. #948's gate is conditional on its own edit — make unconditional or reuse #947's
  gate evidence explicitly on the same seam.
- I3. Shared gate-evidence file across parallel tracks — use per-item files
  (`merge-gate-926-vdb-ipc.md`, `merge-gate-947-strict.md`), orchestrator indexes.
- I4. Conformance clauses missing (see blocking 6). 02.923 S2, 02.924 S1, 02.929 already
  do this right — copy their wording. #941 keeps the `portage-binpkg/src/digest.rs:216-250`
  precedent pointer.
- I5. #949 cites moved code (`ebuild.rs:76-143` etc.); the dispatch now lives in
  `ebuild_cli` (`ebuild.rs:14,78,153,255,318-377`). Re-point S1 seams at `ebuild_cli.rs`.
- I6. #944 has verifiers, no proven signer (`gpg.rs:134-259` verify-only; signing only in
  tests at `tests/mod.rs:250`). S0 must confirm a product signing path or S1 adds one.
- I7. No backlog-number blocks for future residues; 02.863 §9 still reserves #940-949
  although six are consumed — Wave 3 task: release #940/#942/#945/#946 explicitly.
  Orchestrator hands out number blocks at Wave 0 (re-scan per AGENTS.md:209-214).
- I8. Charter stretch: #926 cites property 1 for operator visibility — should be
  property 5 (`docs/charter.md:66-67`) or owner-decision. #947's property-1 citation is
  correct. None repeats the old "property 2 (usable plan)" error — correction held.

## Minor
- M1. #931 `vdb_path` citation wrong: lives in `portageq/config.rs:130` (+`:176-195`),
  not `vdb_cmd.rs`. S0 must name the real FUSE-mountpoint reader.
- M2. #926's `portageq.rs` line pins approximate — soften to symbol names except the
  verified exit-4 path (`:437-443`, test `:1097-1121`, 34 names at `:1148`).
- M3. #930's `mrg.rs:196` / `emerge_options.rs:147` citations confirmed; re-verify at
  execution (hot files).
- M4. `phase-helpers.sh:961-962` not re-verified — #926 S1 must assert it in-tree.
- M5. Thinnest steps: #924 S1, #928 S1.1 — sharpen to named functions like the rest.
- M6. Uneven `code_notes_index.py` / `fact_coverage.py` discipline — add the standard
  close-out line to every plan (all 15 already respect the no-#NNN rule).
- M7. Tier prefixes (corrected post-review): the six ebuild-residue plans were
  drafted as `03.*`, but `doc_status_check.py` rule (d) tiers by backlog
  *section*, where #941–949 sit in Tier 2 — renamed to `02.94x` before filing.
  The entries' inline "Tier 3" tags vs their Tier 2 placement is a backlog
  inconsistency for the owner (charter does not decide tiers); the checker
  follows the section. All 15 entries OPEN with matching `proposed` headers.

## What the plans get right (preserve in the fix)
S0-always-capture-only with STOP rules; in-track dependency order (#927 before #924/#928;
#941 before #943; #947 before #948); verified citations (md5 copy, repo_tree_chain at
`repo_config.rs:57`, gemato sites, vdb_ipc protocol + mrg server start, MAX_SOCKET_PATH
precedent, --status acceptance, Cargo.toml + binpkg digest precedent); blast-radius
discipline (#925-S1 unwired-first, #926 read-only + old-server compat, feature-off
byte-identical, thin+thick coverage); two-repo branch/commit/push rules faithfully stated.
