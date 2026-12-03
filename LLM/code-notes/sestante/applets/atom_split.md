# crates/sestante/src/applets/atom_split.rs
Splits an atom or a `pf` into the named parts qatom prints, and writes an atom back (#857, #879).

## struct Split / fn parse
- The accepted shape is `[pfx]cat/pn[-ver[-rN]][:slot[/sub]][::repo][sfx]`. `pfx` holds the leading operator/blocker characters as typed (`>=`, `~`, `!`); `sfx` is the trailing `*`, accepted only when `pfx` contains `=`. Category is optional, repository and slot are split at `::` and `:` (empty parts are errors), and category and name characters are checked against the PMS sets (the slot is taken as written).
- `parse` does not validate operator combinations, use dependencies, slot operators or blockers; it only takes the pieces apart. `split_pnv` decides whether the tail is a version, using `portage_versions::ververify`.
- Grounding: PMS §8.3 (package dependency specifications, including the slot rules at §8.3.3), §3.2 (version specifications) and §7.2 (the `SLOT` variable's sub-slot); portage-utils 0.97.1 `libq/atom.c:46-367` (`atom_explode_cat`) for the same split. A written `:slot` keeps a sub-slot only when one is written, whereas portage-utils makes `SUBSLOT` default to `SLOT` (`libq/atom.c:222`, PMS 7.2); `qatom.md` records that as the reason a bare `:3.13` prints `<unset>` for `%{SUBSLOT}`.

## fn pvr / fn render
- `pvr` is `pv` with `-rN` appended when a revision was written. `render` rebuilds the typed atom: prefix, category and name, `pvr`, the glob suffix, then slot/sub-slot and repository. `qatom` uses it for the printed atom; `crates/sestante/tests/qatom.rs` and the unit tests pin the round trip.
- Unit tests: `full_atom_is_split_and_rendered_back`, `names_that_look_like_versions_are_names`, `category_is_optional_and_junk_is_refused`, `glob_suffix_belongs_to_equals_atoms`.

## fn split_pnv
- Splits `pn-ver[-rN]` at the revision suffix (digits only) and then at the last `-` before a version that `ververify` accepts. A name with no valid version is not split; the caller keeps the whole string as a name. Shared by `pkgmatch`, `qpkg` and `qatom`.
