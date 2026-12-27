# crates/portage-repo/src/resolve/feedback/running_root.rs
The installed state of each root, read apart when the running root differs from the target root.

## fn entries_of_root / fn target_entries
- #1111: every scan that compares installed packages of one vdb with the pass's entries reads that root's entries only. With both roots' entries in the target scans, a running-root upgrade pinned or rebuilt target packages (a target pin held the running `lib`, and the other way round). A single-root run borrows the slice unchanged.

## fn running_consumers
- #1111: Portage's `_complete_graph` pulls the required sets of every root (`for root in self._frozen_config.roots`, skipped for `--root-deps=rdeps`). The running root's seeds are `Config::running_seed_atoms` (its world, selected sets and the profile's system packages, filled by `resolve_plan.rs`) plus the pass's running entries. The `rdeps` skip is not ported.

## fn file_running_rebuilds
- #1111: Portage keys `_slot_operator_replace_installed` by `(root, slot_atom)`. The running root's set lives in `BacktrackParams::running_replace_installed` (with its forced upgrades in `running_forced_upgrade`), and runs the installed-parent update probe, the rebuild scan and the force scan against the running vdb. Not run for the running root: the built-parent (binary) probe, the unsatisfied-dep probe, the slot-conflict ABI step, `_eliminate_rebuilds` and the `--backtrack=0` refusal half; no "causing rebuilds" pairs are recorded for it.

## fn step_running_reverse_pins
- #1111: the running twin of `step_reverse_dep_pins`. It files positive constraints only, read by running-root atoms through `BacktrackParams::running_union_constraints`; it files no mask, so a running-root hold prints no skipped-update block (Portage 3.0.84 prints the conflict). Target pins record what they filed in `target_pin_filed` so that running atoms can leave it out.
- Slot-conflict masks, solvable-conflict wants and `runtime_pkg_mask` in general are still keyed by `cat/pkg` for both roots.

## fn target_entries
- #1177: with `--onlydeps` the requested package is not merged, so its new sub-slot must not rebuild the installed `:=` consumers, nor pin them.
