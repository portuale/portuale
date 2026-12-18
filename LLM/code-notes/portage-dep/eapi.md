# crates/portage-dep/src/eapi.rs
Rust port of Portage's EAPI attribute table. Context moved out of the code comments (#341 S1); the code keeps only the short why.

## module
- Ports `lib/portage/eapi.py` `_eapi_attrs` (eapi.py:163-205), `_get_eapi_attrs` (eapi.py:239-329), `Eapi.__init__` (eapi.py:224-229) and `lib/portage/__init__.py` `eapi_is_supported` (with `_testing_eapis`/`_deprecated_eapis`), Portage 3.0.82.2. All 38 fields are modeled since #348 S1 (thresholds copied from `_get_eapi_attrs`, not re-derived); the phase-side ones are still unwired (plan #348 S2/S5/S6).
- 3.0.84 adds the experimental EAPI `10-pre` (bug 790422): `"10"` joins `Eapi.ALL_EAPIS` so `Eapi("10-pre")` parses, while `eapi_is_supported("10")` stays false and `10-pre` joins `_testing_eapis`. The new `masked_use` attribute is true only for `10-pre` (and in the permissive set); `eapi_has_masked_use` mirrors Portage's accessor. `ALL_EAPIS` and `SUPPORTED_EAPIS` are separate constants in Rust because `Eapi.__init__` checks the former while `eapi_is_supported` checks the latter.
- `None`/unsupported (`"10"`, `"9-foo"`) gives the permissive set (eapi.py:247-287). A *supported* spelling `Eapi.__init__` cannot parse (`3_pre1`, `" 8"`) raises `ValueError` there, so `eapi_attrs` returns `Err(EapiValueError)`; callers with no Portage behaviour to mirror treat it as a deliberate cut (`parse_atom_with` maps it to `AtomError`, S2). Never split on `_`: Portage reads `3_pre1` via `partition("-")[0]` = `"3_pre1"`, not 3 (review I2, proven live 2026-10-12).
- `md5_dict.rs`'s `eapi_*` helpers delegate here but keep their historical answers: trim, `""` → false, numeric-prefix reading for unsupported (`"10"` idepend/iuse_effective true, where Portage's permissive set says false) and for the deprecated underscore spellings. Changing those is a behaviour change, not done in S1 (plan task S1 Step 4; S0 matrix records whether any reachable path sees an unsupported EAPI). Proven identical by a temporary old-vs-new equivalence test over 31 inputs × 5 helpers (removed after passing).
- Live checks (host Portage 3.0.82.2, 2026-10-12): `_get_eapi_attrs` row-by-row (`None`, `0`–`9`, `10`, `9-foo`, `9-pre1` == `9`, `ValueError` for `3_pre1`/`7_pre1`/`" 8"`/`"8 "`) and `eapi_is_supported` spellings (`3_pre1`/`9-pre1`/`" 8 "` true; `""`/`"10"`/`"9-foo"`/`"8-pre1"` false). `portage.const.EAPI == 9`, so the supported digits are `0`–`9`.
- Backlog numbers removed from the comment (original text): Port of Portage's EAPI attribute table (`lib/portage/eapi.py`: `_eapi_attrs`, `_get_eapi_attrs`, `Eapi.__init__`) and `portage.eapi_is_supported` (`lib/portage/__init__.py`).  The struct carries all 38 `_eapi_attrs` fields; later slices wire the phase-side ones to their call sites (plan #348 S2/S5/S6).

## const SUPPORTED_EAPIS
- `Eapi.ALL_EAPIS` (eapi.py:209-221). The testing (`9-pre1`) and deprecated (`*_pre*`) spellings live in separate consts because `Eapi.__init__` rejects them while `eapi_is_supported` accepts them.

## fn eapi_is_supported
- `str(eapi).strip()` membership, exactly like Portage (`lib/portage/__init__.py`).

## struct EapiValueError
- Carries the input string; its `Display` matches Portage's `ValueError` text (`'<e>' not recognized as a valid EAPI`).

## struct EapiAttrs
- All 39 `_eapi_attrs` fields (3.0.84 adds `masked_use`) in Portage's tuple order. Uppercase Portage names read lowercase (`exports_AA` → `exports_aa`, `exports_EBUILD_PHASE_FUNC` → `exports_ebuild_phase_func`, `exports_ECLASSDIR` → `exports_eclassdir`, `exports_KV` → `exports_kv`, `exports_PORTDIR` → `exports_portdir`): an uppercase field would trip `non_snake_case`. No existing field was renamed (all 17 already matched Portage).
- Thresholds new in S1 (all live-checked, see tests): `broot` ≥7, `dosed_dohard` ≤3, `exports_AA` ≤3, `exports_EBUILD_PHASE_FUNC` ≥5, `exports_ECLASSDIR` ≤6, `exports_KV` ≤3, `exports_merge_type` ≥4, `exports_pms_vars` ≤8, `exports_PORTDIR` ≤6, `exports_replace_vars` ≥4, `posixish_locale` ≥6, `path_variables_end_with_trailing_slash` ≤6, `pkg_pretend` ≥4, `prefix` ≥3, `profile_file_dirs` ≥7, `rdepend_depend` ≤3, `src_prepare_src_configure` ≥2, `stablemask` ≥5, `use_stable` ≥9, `symlink_rewrite` ≤8, `sysroot` ≥7. Permissive set (None/unsupported) copied verbatim from eapi.py:247-287 (note `exports_PORTDIR=True`, `symlink_rewrite=False` there).

## fn eapi_attrs
- `partition("-")[0]` is `split_once('-')` (Rust's `str` has no `partition`); the `>=`/`<=` compares are plain `u8` compares against the digit key.

## tests
- `attrs_match_portage_eapi_table`: every row live-checked against `_get_eapi_attrs` (see module note); `is_supported_matches_portage`: live-checked against `portage.eapi_is_supported`.
- `attrs_match_generated_oracle_tsv` (#348 S1): every row of `crates/portage-dep/src/testdata/eapi-attrs-3.0.82.2.tsv`, generated from the host Portage by `LLM/tools/eapi_attrs_table.py` (13 eapis × 38 fields OK + 2 ERR spellings). The expected struct is built field-by-field from the TSV, so a field added without a row fails (compile-time missing field + run-time missing row); trailing check rejects extra rows. Mutation-proven 2026-10-13 (flipped `broot` to `n >= 8`, test failed, restored). Regenerated from Portage 3.0.83 (`testdata/eapi-attrs-3.0.83.tsv`).

## fn parse_eapi_head
- #348 S5: the single copy of Portage `_parse_eapi_ebuild_head` (`lib/portage/__init__.py:401`, PMS 7.3.1), moved here from `portuale::ebuild_phases::parse_eapi` so the resolver (`unsupported_head_eapi`) and the `ebuild` CLI gate share it. Three explicit quote-shape alternatives (no backref in Rust `regex`); first non-blank non-comment line only, else `"0"`. `EAPI=" 8"` matches neither Portage's nor this pattern (both read `"0"`); the normalized `8` surfaces only after sourcing (metadata writer word-splits, `bin/ebuild.sh`), which is why the phase env prefers the cache value (see `portuale::ebuild_phases::compute_environment`).
