# crates/sestante/src/applets/useflags.rs

## fn Settings::load
Reads USE settings without `portage-profile` (sestante does not depend on it): make.globals, the
make.profile chain (`parent` files, `repo:path` parents), make.defaults, use.force/use.mask and the
`package.use.force/mask` files, make.conf (file or directory), package.use, `$USE`. USE_EXPAND
variables become `name_value` flags, also in `package.use` (`NAME: a b`). Deliberate limits:
make.conf is not sourced as shell (`source` lines and `${VAR}` are ignored), `use.stable.*` files
and per-keyword masks are not read, USE_EXPAND_IMPLICIT is not applied.

## fn Status::render
The column string of gentoolkit's `euse`: result, then environment, make.conf, profile defaults,
make.globals, force, mask. Deliberate difference: the result is mask first, then force, then the
first layer that says something (euse's own script lets the layers win in the other order).
Masked prints a small `m`, forced a capital `F`, as the original does for masked flags.

## fn metadata_flags
Minimal `<use><flag name=..>` scanner (no XML crate): English `<use>` blocks only, inner tags
stripped, entities decoded, white space collapsed. `use.local.desc` fills what metadata.xml lacks.
