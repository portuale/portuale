# crates/portage-use-reduce/src/masked_use.rs
`MASKED_USE` evaluation, ported from Portage 3.0.84 `portage.dep.get_masked_use` and `get_masked_use_reasons`.

## fn get_masked_use
- Validates the entire expression first with `use_reduce(matchall=True, flat=True)`: every group is checked regardless of whether its conditionals are satisfied. With `is_valid_flag` present, conditional flags go through the `IUSE.missing` branch (`is_active_validated`, message `USE flag '<f>' referenced in conditional '<c>' is not in IUSE`); without it, conditionals go through the use-flag regex (`invalid use flag ...`). `||` survives the flat walk and is rejected as an invalid MASKED_USE token; `^^` likewise; `??` is rejected by the conditional flag regex.
- Each flat token is then checked against `_get_useflag_re` (`invalid MASKED_USE token: '<t>'`) before `is_valid_flag` (`MASKED_USE flag '<t>' is not in IUSE`). Portage's `_get_useflag_re(eapi)` returns the same regex for every EAPI, so no EAPI parameter is needed here (Portuale's established no-EAPI-parametrization design).
- `matchall` returns every validated token; otherwise it returns the keys of `get_masked_use_reasons`.

## fn get_masked_use_reasons
- Single-pass scan over whitespace tokens with a stack of enclosing group conditionals: `Some(Flag)` for an active conditional (negated names prefixed `-`), `Unsatisfied` for an inactive one, `None` for a group without a conditional. Tokens in a group with any `Unsatisfied` ancestor are skipped; a flag keeps the first matching group's reason tuple.
- Conditionals are evaluated against the configured USE set before any masking, so a masked flag never makes a later conditional active.
- Also ported in `portage-dep`'s `EapiAttrs.masked_use` and `eapi_has_masked_use`, and `portage-repo`'s `md5_dict::eapi_has_masked_use`.
