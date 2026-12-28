# crates/portuale/src/remote/plan.rs
The remote entry points: resolve, plan, and run each unit.

## module
- Resolve-path support (slice 5).

## fn run_remote_resolve
- Fail-early stage 2 (plan §5.5): client sanity before resolving.
- #1129: after `place_config_root`, `place_client_root` swaps `ROOT` for the client stand-in; a failed pull exits 1 before the resolve.
- S8.1 binary gates (read-only): the plan rides the handoff into `run_remote_plan`, which installs only when units ship. Local transport without the override skips the gates and keeps `current_exe()` (#326 D5).
- Always reports in text mode (`json: false`) and exits 1 on any preflight error, reachable or not: only the preflight-only run may exit 255.

- Backlog #1021 S1: under `--pretend`, `run_remote_resolve` keeps the usage checks, preflight and `place_config_root`, prints `Remote: <host>` and calls `pretend::run`. S2 (`pretend_remote_tail`) then runs `check_binary_plan`, the vdb shadow and the ledger match and prints `would ship N unit(s)`.

## fn drop_dependents
- The `run_merge_loop` `_calc_resume_list` policy.

## fn run_remote_plan
- Sequential; `--remote-jobs` stays a reserved knob. Report is per-unit trailers (the flow's `>>> Remote merged <cpv>` line, plus `!!! Remote <cpv>: failed: …` and `>>> Remote <cpv>: skipped (…)` from the loop) with a closing `>>> Remote summary: …` line (plan §11). With `--keep-going` the loop returns a combined failed+skipped report (the `run_merge_loop` `_calc_resume_list` policy).
- Backlog #322: every shipped unit carries the vendored phase runtime (`build_bundle`); the gate stage runs before the vdb shadow, the ledger gate, any ssh and any write, instead of panicking after the plan is printed.
- Vdb shadow for the pre-ship pre-check (plan §7). Server ledger base (plan §8). Strict-mode provenance gate (plan §8).
- Portage `preinst_mask()` (`bin/misc-functions.sh`): backlog #170. `ConfigPlacement::Client` resolves the pulled client `/etc/portage`; `ConfigPlacement::Server` the server's own (both are `config` here: the resolve already ran under the `PORTAGE_CONFIGROOT` override for the placed root).
- Backlog #171: the local `refresh_features` rule. Backlog #171 review: the scrubbed vdb env records the client's configured compressor (e.g. `lbzip2`), not always the `make.globals` default.
- S8.2 install: after the read-only stages (the shadow, the ledger gate and the resolve above); never with an empty plan. `--pretend` never reaches here: `mrg` routes it to `run_remote_resolve`, which publishes the remote exec and resolves with the placed client config; `pretend_remote_tail` runs the read-only gates and never reaches `take_remote_exec` or the merge plan.

## fn run_remote_plan (loop)
- #72 B3: a removal was once not remotely merged (execution a non-goal).
- #1075: an `[uninstall]` row is unmerged on the client at its place in the list (`run_unmerge_stage`, same shared `unmerge_one_installed` helper as a remote removal). It stays undone when a package it follows (`required_by`) failed or was dropped, like the local #1073 rule (`uninstall_waits_on_gone`). A failed unmerge fails the run (or is listed under `--keep-going`) and drops no dependent. With server-side vdb placement there is no client vdb to unmerge from: #1087 refuses such a plan in `run_readonly_gates` (before any ship, also under `--pretend`) with a message naming the package and the two ways out (`--remote-vdb=client:` or unmerge on the server). Unmerging from the server vdb would need a new protocol (ship CONTENTS), so the refusal was taken; the old "left installed (stateless)" report was silent in effect and is gone. Before the fix `check_binary_plan` counted the row as merge-bound and refused the whole plan (exit 2) instead of skipping it.

## fn run_remote
- Slice-1 entry point; slice 2+ entry point with `--remote-binpkg`. Backlog #322: an explicit `--remote-binpkg` bundles the phase runtime into the unit.
- The trial path enforces the S8.1 binary gates like the resolve path.
- Takes the preflight-only `--json` flag and narrows it to the preflight-only shape (`json && ctx.binpkg.is_none()`): the trial path keeps text output. The `Err` arm matches on the `PreflightError` variant, never on message text: unreachable on the preflight-only run exits 255 (plain or JSON object with `"unreachable":true` on stdout), every other failure exits 1, and real runs keep exit 1 on an unreachable client.
- The preflight-only call in `run_remote_cli` passes the CLI `--json` flag through; the trial call passes `false`.

## fn run_remote_cli (listing branch)
- `--remote-list-installed` is checked first: atoms, `--remote-binpkg` and actions are refused with combination-naming messages (exit 2, same shape as the binpkg+atoms guard and the action guard); `--getbinpkgonly` is neither required nor refused with the flag. The branch then runs `run_list_installed` directly: no preflight, no config placement, no client-binary install, no ledger, no `PKGDIR` write.
- `action_selected` names the refused action (`--{action}`), so every action shares one message shape.

## fn run_list_installed
- Read-only executor for the listing: placed-VDB read plus one JSON line on stdout (exit 0); a placement or read failure goes to stderr (exit 1).

## fn run_remote_plan (remote events)
- The loop emits `remote_unit` per unit (`merged`, `failed`,
  `skipped:<culprit cpv>`) beside the text trailer, then `remote_summary`
  with the closing counts; every unit failure also emits a classified
  `remote_error`. The ledger gate keeps its `?` shape: the typed emission
  lives inside `check_ledger_match`, and the shadow and client-binary
  errors go through `remote_fail`.

## fn run_remote and fn run_remote_resolve (remote events)
- The `Unreachable` and `Failed` arms emit the classified reason before the
  report. After the gates, every check emits `remote_preflight`; every
  failure emits a classified `remote_error`. The trial path reuses the same
  arms; its post-preflight stages live in `binpkg_flow.rs` and emit nothing.

## fn run_readonly_gates and fn pretend_remote_preview
- Backlog #1021 S2. The read-only prefix of a real remote run (phase-runtime check, vdb shadow, strict ledger gate) lives in one function used by `run_remote_plan` and by the `--pretend` preview, so the two cannot drift. `ships` is the one definition of "outcome puts a unit on the client" for the same reason.
- The preview adds `check_binary_plan` first (`emerge: <message>`, exit 2, like `run_binary_merge_plan`) and maps a gate failure to exit 1 (the real run's `Err` path). It prints `would ship N unit(s)` and never calls `ensure_client_binary`, writes a ledger or ships. `Remote summary` stays real-run only.
- `run_remote_resolve` now publishes the exec under `--pretend` too; `pretend_remote_tail` takes it from `run_after_display`. A pretend that returns before that point leaves the slot set, and the defensive `take_remote_exec` after `pretend::run` clears it.

## fn pretend_remote_tail (no writes)
- #1119. The preview reads the client VDB, reads the ledgers and runs the preflight. It may still leave: the ssh control socket and directory, a `known_hosts` entry, the binhost index cache and the preflight's `mkdir -p` of the workdir. Pin: `pmtest` `test_1119_remote_preview_changes_nothing.py`.

## fn run_on_client_state
- #1167: the shared half of a resolve run and a removal run (preflight, binary gates, config and installed-state placement, published exec, `pretend::run`).

- `run_remote_plan` returns Err when a unit's `pkg_postinst` failed even with no other failures; the merge is kept, the world entry is not recorded, and `--keep-going` does not drop dependents.

## fn run_remote_cli (ledger listing branch)
- Backlog #1169. Checked before the installed listing. Stricter than it: also refuses `--deselect`, `--pretend` and the update options (`not_with_list_ledger`). `mrg::run` sends `--pretend` here, not to `run_remote_resolve`, so the refusal is reached.

- `--remote-list-installed` refuses target atoms, `--remote-binpkg`, actions (including `--deselect`), `--pretend`, `--update`, `--deep`, `--newuse` and `--oneshot` through `not_with_a_listing`, shared with the ledger listing; `mrg::run` routes `--pretend` here for both listings so the refusal is reached.

## fn run_list_ledger
- Backlog #1169. One plain read over the transport; no preflight, placement pull or client binary.

## run_remote_plan moves
- `carry_out_moves` does it for both placements of the vdb (`remote/moves.md`).
