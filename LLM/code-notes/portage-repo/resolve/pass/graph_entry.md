# crates/portage-repo/src/resolve/pass/graph_entry.rs
Adds the chosen candidate to the graph, with its autounmask suggestions.

## fn push_graph_entry
- Backlog #218: `resolved_depths` is still root-blind (one depth per slot); same-cp-both-roots depth arbitration is Slice C's dual-node modeling, not this slice's.
- Portage `output.py:648`: `attr_display.remote_binary = pkg.remote`.
- Portage `output.py::_append_build_id`: only a `type_name == "binary"` package's version gets the `-{build_id}` suffix.
- Keyword arm (Portage `--autounmask` keyword resolution): `resolve_pretend` accepted this candidate over an unaccepted `KEYWORDS` (Portage `_pkg_visibility_check` under an `allow_unstable_keywords` level). The implicit `=<cpv> <keyword>` change is recorded (Portage `depgraph.py::_display_autounmask`'s `unstable_keyword_msg` + `_get_dep_chain_as_comment`); `autounmask_unrestricted_atoms` defaults to `"n"`, so always the exact-version `=` form. The gate is per-category, not `keyword_masked_only`: a candidate masked by `~arch` *and* `LICENSE` records *both* changes.
- License arm (Portage `--autounmask-license`): `resolve_pretend` accepted this candidate over an unaccepted `LICENSE`; the missing licenses are recorded (Portage `_display_autounmask`'s `license_msg`). `check_if_latest(pkg)` without `check_visibility` selects the `>=` / `>=…:slot` / `=` form. The non-empty `missing` list *is* the "license needs a change" signal, so a multi-category mask still records its license part.
- Mask arm (Portage `--autounmask-keep-masks=n`): `resolve_pretend` accepted this candidate over an active `package.mask`; `=<cpv>` is recorded (Portage `p_mask_change_msg`). `autounmask_unrestricted_atoms` `"n"` means always the exact-version form with no token; gate is `package.mask` matched with nothing unmasking it, so a multi-category mask still records its mask part.
- `interactive`: `pkg.properties` is `PROPERTIES` after Portage USE-conditional evaluation (`_PackageMetadataWrapper`, gated on `"?" in v`); Portage `output.py:833` also requires `pkg.operation == "merge"`.
- Reinstall `myoldbest`: Portage's `vardb.cpv_exists(pkg.cpv)` arm (`output.py:721-731`) with `replace = True`, and `myoldbest` is the installed instance when its `(slot, sub_slot)` differs from the one being merged; the `[oldver]` bracket shows on a slot/sub-slot move (e.g. a slot-operator cascade rebuild landing at its tree ebuild's new sub-slot) or a repo change when repo display is not quieted (Portage's third disjunct, `not quiet_repo_display and installed_version.repo != pkg.repo`). Same rule the old post-pass slot-op synthesiser applied. The quiet half needs no threading: `--quiet-repo-display` stays an unimplemented option (it exits 2), so the `not quiet_repo_display` disjunct reduces to the repo comparison (owner B5 reopened this cut, backlog #247).
- Portage `_get_installed_best`'s `new_slot`: a `New` entry whose `category/package` is installed in some *other* slot (the in-slot New/Upgrade decision already happened inside `resolve_pretend`, so `New` here means nothing in *this* slot).
- The outcome is read before it moves into the entry: Portage's REQUIRED_USE gate is `not pkg.built` (`depgraph.py:3629-3632`), and an `AlreadyInstalled` outcome is exactly portuale's installed ("built") case.
- Portage `_get_installed_best`'s `myoldbest`: an `Upgrade`/`Downgrade` replaces the installed version(s) in *its* slot (`myinslotlist = vardb.match(pkg.slot_atom)`); a new-slot `New` lists every installed version, all slots (`myoldbest = installed_versions`). Version-sorted for a stable display order. A brand-new `New` -> empty.
- Portage `output.py:633`'s `not pkg.built and … "fetch" in pkg.restrict`. Filled in below, once `metadata`/`use_flags` (for `SRC_URI` flattening) are read -- a binary candidate (`pkg.built`) is never fetch-restricted, so it stays `false` here regardless.
- Track X Slice B (#242): the node carries its resolving root -- Portage `Package.root_config` / `pkg.root`.
- #346 S2: the `--autounmask-keep-keywords` gate reads the effective KEYWORDS (`effective_keywords`); the recorded suggestion token itself still comes from the raw metadata (`suggested_keyword`), as no capture covers that shape.
- Backlog #462: the mask-change record carries `mask_entry: provenance.mask_entry.clone()` (the stacked entry that matched) so the renderer can print Portage's `# <file>:` + comment lines. Only mask changes set it; keyword/license/USE sites record `None`.

## progress counter (#977 S2)
- `push_graph_entry` bumps `nodes` just before the entry push, the S0-measured site. Guarded by `ctx.progress`, so an uncounted run pays one `Option` test.

## fn replaced_installed
#1451: reads the root the node is merged into. It read the target root for every node: a package new on the running root was shown as `NS` with the target's version, and an update there without its old version. `resolve_root_deps_build_entries` uses it too.
