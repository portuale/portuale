# crates/sestante/src/applets/freeze.rs
`freeze` applet. User documentation: `docs/sestante-freeze.md`. Owner decisions 2026-12-31: mask the name and unmask the installed versions, an applet in sestante, freeze a set with its dependencies.

## fn freeze
`package.mask` `cat/pn` plus `package.unmask` `=cat/pf`, not `<`/`>` bounds: with several installed slots the bounds of one slot mask the other. `package.use` uses `=cat/pf` because two slots can have different flags. Checked 2026-12-31 on a live `@system` (540 packages) with Portage 3.0.84 and a copied `PORTAGE_CONFIGROOT`: `match-visible` over the masked names returned exactly the installed versions.

## fn closure
All installed versions of a reached name are added, and their dependencies followed, because the mask covers the name.

## fn matching
The sub-slot and slot operator are dropped from the atom: the VDB holds built `:S/SS=` atoms and only the installed instance matters.
