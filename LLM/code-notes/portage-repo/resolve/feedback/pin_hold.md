# crates/portage-repo/src/resolve/feedback/pin_hold.rs

## module (#1457)
Split out of `co_upgrade.rs`. Older sections below name `pin_hold_request`: it is `PinHold::new` + `PinHold::extend` now. Charter property 1: every package that stays installed has its runtime dependencies at the end of a plan. An order of tries: the consumer follows (its own update or rebuild joins), the provider is held, the plan is refused.

## fn note_orphaned / fn replaced_instance (#1513)
A provider with two upgraded slots has two moves. Each consumer atom is paired
only with the move that replaces an instance it accepted, else the note said
`=p-1.0 is not satisfied by p-2.1`.

## struct BrokenPackages / fn InstalledCheck::breaking_moves (#1457)
Looks at every installed package of the target root that stays. A move breaks a consumer when the installed versions met its recorded `RDEPEND`/`PDEPEND`/`IDEPEND` and the versions left at the end do not; what was unmet already is not the plan's fault. All slots left at the end count, and a `||` group is judged as a tree. A stale `:=` binding counts when `--rebuild-if-new-slot` is on, `--ignore-built-slot-operator-deps` is off and the consumer still has a visible ebuild; without one it only gets a NOTE (owner, #768, #778).
Which of them must keep working: see the 2026-12-28 note below (#1472); it replaces the older "reached only through a replaced package" split, decided for `@world` in #490, #1068 and #1071.

## fn PinHold::extend (#1457)
Called again on the plan of each held walk: what is done for one package may break the next (`b-2` follows `d-2`, and an installed `a` needs `<b-2`). The walks are bounded by `PIN_HOLD_WALKS` in `driver.rs`.

## fn no_sound_plan (#1457)
The refusal when following and holding both failed. A refusal is better than rc 0 with a broken package.

## fn pin_hold_request (#826)
- Plan `LLM/02.826-default-solver-pin-hold.opus.md`, review `LLM/02.826-review.md`. The default solver files recorded-pin refusals (`stale_pin_refusals`) but nothing used them to decide; this reads them after the whole pipeline (walk + `co_upgrade_request`), so a refusal that only appears after the co-upgrade walk is seen too. A consumer qualifies when its pin refuses the provider move, it has no ebuild-based route (`holder_has_route` is `None`), and it is not already reached (`slot_op_reachable`). #842: the earlier clause "the request wants the provider updated (`request_updates`)" is gone: on root `pull` with a plain `--update` the provider is not a request target (it moves because a planned package needs it), so the clause skipped the hold and the plan left `p573virt-1` unmet. The refusal itself says the provider moves; whether the user asked for it does not matter (owner rule 2026-11-28).
- The hold is made by reaching the consumer: its cp joins `config.complete_seed_atoms` only (what a world member is). `atoms` would file an unrequested `R` of the consumer and lose the skip WARNING; `set_args` changes the slot-operator scan's reach (review D5). Nothing else is added: the existing skip block then names `=provider-old* required by (consumer ... installed in ...)`.
- Owner rules (2026-11-28): the end state of a plan must be consistent, inconsistency only inside one run. So no request atom (versioned or not) disables the hold, and no package the plan installs does either: on root `pull` the walk plans the older `p569pull-1` with the provider kept at 5.42. There is no "plan requires the move" guard (the earlier plan's step 5/6 and the D1 follower exception were dropped with that decision). pubgrub and the fast plan still keep the old exception: backlog #840 and #841; pubgrub's `named` clause is #836.
- `--backtrack=0` used to file no refusal (the settle-tail scan was skipped), so no hold started there. #839 fixed in `step_unsatisfied_dead_end`: the scan runs for its refusals at every budget.
- `complete_seed_atoms` empty (no world): nobody is protected, no hold, as `co_upgrade_request`.
- Corrected 2026-12-28 (#1472): "outside the world" alone no longer makes a consumer protected. Only a consumer a depclean keeps at the end of the plan is held for; one listed in no set and needed by nothing is named. The roots above that have such a consumer (`pull`, `a10pin`, ...) now move the provider.

## fn hold_is_clean (#826)
- Belt over the held walk: its skipped-update rows must be rows of the first result or rows of a held provider (review D3 compared by category, package, slot and atom). There is deliberately no slot-conflict clause: `emerge =dev-libs/p569prov-5.44` on a held root ends in the slot-conflict abort, which is the hold working (owner Q1).

## fn hold_refusal (#826)
- When the held walk drops a world or requested package the first walk would newly install (no visible version accepts the kept provider), the plan must not end with the consumer unmet and must not silently drop the package ("masked or don't exist" would mislead). `backtracking_resolve` returns `Error::Detail` with the consumer and the provider named and "Unmerge <consumer>" as the one action; the CLI prints it and exits 1. Only the first pin is named. Fixture: `p826only` (`fixtures/repo/dev-libs/p826only`).

## fn pin_holds (#837)
- `GraphResult::pin_holds` is `(consumer cpv, provider cat/pkg)` per held pin, copied from `PinHold::pins` in `backtracking_resolve` when the held walk replaces the first one. `show_skipped_updates` reads it to add `To let it move: emerge --unmerge <consumer cat/pkg>` to the provider's group in the skip WARNING; a provider the skip block shows for any other reason has no entry, so every other output is unchanged (probe `LLM/evidence/02.826/probe.sh` over every root, `LLM/evidence/02.841/`). Pubgrub fills no `pin_holds`: its NOTE (`held_back_no_route`) carries the same hint line.

## fn pin_hold_request (#838)
- Review D4 of `LLM/02.826-review.md`. The slot-operator scan files ONE refusal per consumer (`held_back` returns at the first pinned provider), so a consumer recording two pins named only the first provider; the held walk then also skipped the second provider, `hold_is_clean` saw a skip row of a provider that was not held, and the whole hold was discarded: the plan moved both providers and left the consumer unmet (root `dual`, `LLM/evidence/02.838/before/dual.df.health.txt`). `pinned_moves` now adds every other moved provider whose versioned pin in the consumer's recorded runtime text rejects the new version (a `:=` binding alone is mended by a rebuild, so it does not count). `hold_is_clean` stays as the backstop.
- Blocker removals (review D7, backlog #838) are NOT fixed here, on purpose. Root `blk`: the world's `p838blk-2` has `!<p569prov-5.44`, the walk meets it by unmerging the installed provider, and the out-of-walk `p573virt-1`/`p569virt-1` end unmet on both solvers. A prototype that refused such removals (`removal_orphans`: an installed package outside the plan whose recorded runtime atoms no remaining instance meets, added to `blocker_retry_seed_atoms` in the held walk and in the pubgrub bridge's blocker filing) worked on both solvers at every depth, but it moves ~40 pinned contract tests and 5 unit tests that pin the Portage `b` behaviour (`blockerpkg` unmerging `samepkg` while five installed fixtures still need it): an owner decision, so it was reverted. Evidence `LLM/evidence/02.838/`.
- The USE-conditional case of D7 (`flag? ( =p569prov-5.44* )`, flag on) needs no code: the first walk already reads the planned USE, merges the newer version and files the refusal, and the held walk plans the older one. Root `use` pins it.


## fn pin_hold_request (#844)
- Supersedes the "NOT fixed here" paragraph of #838 about blocker removals: the prototype that only refused is replaced by `removal_orphans` (owner decision 2026-11-29 (A)): a consumer a depclean removes is unmerged in the same run, one it keeps refuses after the older owner version is tried. The ~40 pinned tests that moved are re-pinned in pmtest (docstrings cite the owner rule). See `removal_orphans.md`.


## struct BrokenPackages (#1472)
2026-12-28, charter property 1, "An abandoned package never holds anything" (owner). `protected` = a depclean keeps it once the plan is done (`kept_at_end`); the rest is `abandoned` (before this plan already) or `dropped` (`dropped_slot_op_consumers`: this plan's replacements abandon it). Both are only named by `note_orphaned`. Without any set (`--ignore-world`, empty world and no system set) nobody can say what a depclean removes, so everything stays protected, as before. The walk of the whole installed tree runs only when something is broken.

## fn BrokenPackages::of_running_root (#1472)
The same rule with the running root's sets (`running_seed_atoms`) plus what the builds need there (`build_atoms`). The system and profile atoms passed to the depclean walk are the target's (`ctx.config`); the running ones are already in the seeds, so this can only keep more, never less.

## fn PinHold::abandoned / fn follow_abandoned (#1472)
Following is kept as a bonus for a package abandoned before the plan (an out-of-set consumer with a newer version or a rebuild that accepts the new provider). One extra walk; its plan is taken only when `costs_nothing` and it is sound, else the first plan stands and the package is named. All followers of that walk go together: one costly follower drops them all. The new plan goes through `settle_plan` like any other: pubgrub's caller had settled only its own plan, so a blocker's removals lost the consumers unmerged with them (`user` stayed without `gone`).

## fn unrebuildable (#1472)
A slot-operator rebuild of an abandoned consumer whose tree ebuild still pins the old provider put that pin into the graph and held the provider back (root `a10`, `p573virt-1` with only `:0/5.42=` recorded). Such a consumer is left out of the scans, like a dropped one. A consumer a rebuild of the installed version mends stays in them.
