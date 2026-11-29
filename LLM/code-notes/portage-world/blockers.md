# crates/portage-world/src/blockers.rs
The blocker rule of the fast plan: what a plan's rows unmerge and what that leaves unmet (backlog #845).

## module
- Owner rule 2026-11-29, charter property 1: the end state of a plan is consistent. `analyse_with_blockers` is `analyse` plus the rule of `removal_orphans.rs` (`LLM/code-notes/portage-repo/resolve/feedback/removal_orphans.md`), applied to the fast plan, reusing `portage_repo::plan_removal_orphans` (the same `depclean_cleanlist` closure; no second implementation). Evidence: `LLM/evidence/02.845/` (`before/` = the plans at HEAD, `after/`, `after848/`).
- Blockers are read from the `*DEPEND` of each row's chosen version with the planned USE (`World::planned_use`), strong and weak alike. An installed package a blocker matches goes unless the plan replaces its slot; the consumers a depclean would remove anyway go with it (`[uninstall     ]` rows after the builds, consumers first, `removal_order`); a consumer a depclean keeps makes the owner's exact version banned (`Options` pins `banned`, `analyse_banned`) and the walk starts again.
- A blocker that matches another row of the same plan (`Clash`, root `old`: `p838old-1` blocks the planned `p569prov-5.44`) cannot be settled by an unmerge: the owner is banned the same way and the plan is refused with `clash_message` when nothing else takes its place.
- `moves_on` ends the retry: the ban stands only when a walk without the owner still plans a version of an owner the world names, and gains no atom nothing satisfies (an alternative `||` arm or an older version takes its place; roots `or848`, `dp848`; `dpx848` refuses). Refusal prints the text, exit 1, no rows.
- Blockers recorded by installed packages (#850): `planned_blocks` also reads each kept installed package's runtime blockers (`portage_repo::installed_blockers`) and matches them against the planned rows; the holder joins the removals (with the consumers a depclean would remove) unless a depclean keeps it, then the row's version is banned like an owner (`moves_on`) and the plan stays at the older version, else `held_message` refuses. The header no longer says "not checked: blockers of installed packages". Not done: `--solver=pubgrub` does not read installed blockers (residue #854); the solvers refuse the kept-holder case where the fast plan keeps the older row.

## fn avoidable_owner (#851)
- Owner decision 2026-11-29, charter property 3: when a blocker owner's rows make the plan unmerge removable orphans and a walk without that exact version unmerges nothing and does not bring the owner back, the owner is banned (an `||` arm that forces no unmerge wins even if it comes later). A named owner, or an older version of the same owner, never qualifies (root `dpr848` keeps its newest owner). Test `an_or_arm_that_unmerges_nothing_wins_over_one_that_does`.

## fn analyse_with_blockers (#852)
- The refusal for a kept consumer is `portage_repo::blocker_refusal` over every kept orphan: one message, the provider once, each consumer listed, one action line. Root `m852`.

