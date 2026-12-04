# crates/portage-repo/src/resolve/pass/mod.rs
One resolver pass (BFS walk) over the dependency graph.

## fn run_pass
- Phase A3 (backlog #023): `PassState` holds `use_overlay` / `use_change_overlay` / `use_broke`, read back overlay-then-`bp` within the pass.
- The same effective-config view the loop feeds `collect_feedback` + driver / `assemble_result` (cloned out of `bp`; only `&bp` is borrowed in here, so no `config_owned` dance is needed).
- `union_constraints` is pass-constant (`bp` is never mutated mid-walk, only the overlay): C1 readers see positives + rendered negatives as one bucket.
- First-pass `--debug` prints each argument as `Arg:` / `Atom:` lines via `resolver_trace::tr!`.
- Backlog numbers removed from the comment (original text): Pass-constant: `bp` is never mutated mid-walk (only the overlay). Stale pre-skip wants die here, so every `||` re-pops against the post-skip graph instead of vetoing the retry (backlog #652 leg A). Portage: depgraph.py, _backtrack_depgraph.

## fn run_pass (walk-long installed-metadata memo, backlog #441 S1 / #457)
- Swaps `ctx.installed_meta_memo` into the fresh `PassState` at pass start and back at every exit (the `?` arm restores too: a failed pass retries on the same ctx). The `?`-to-`match` rewrite is only the restore; verdicts are unchanged.

## fn run_pass (stale-positive drop, backlog #652 leg A)
- The pass-constant `union_constraints` map goes through `drop_stale_positives` (see `backtrack_params.md`) before the walk: one hook, all readers re-resolve post-skip. No stored state changes (branch-local filtering only); the #650 withhold and #651 skip-if-masked paths read masks, not positives, and stay byte-identical where the trigger is absent.

## progress phase (#977 S2)
- `run_pass` stores `Phase::Resolve` at the top, so a previous pass's assembly leaving `Phase::Order` does not stick into the search.
