# crates/portuale/src/ebuild_phases/lafile.rs
Byte-level port of Portage's `lafilefixer` (`lib/portage/util/lafilefixer.py`).

## fn rewrite_lafile
- Backlog #1370 (wave P-8, 2026-12-26). `rewrite_lafile(contents)` parses `dependency_libs` and optional `inherited_linker_flags` lines from raw bytes (`_parse_lafile_contents`), rejects duplicate/missing/invalid entries, turns `/usr/lib64/libbar.la` into `-lbar` plus `-L/usr/lib64`, de-duplicates `-L`/`-l`/`-R`/flags, moves thread flags into `inherited_linker_flags` when that line exists, rewrites `-L` pkgconfig/X11R6/local paths with the same three regexes, orders `-R`, `-L`, then other entries, and returns `Some(new_contents)` only when something changed. `Err` carries Portage's `InvalidData` wording (`missing or invalid dependency_libs`, `duplicated dependency_libs entry`, `duplicated inherited_linker_flags entry`, `Error: Unexpected entry '<x>' in 'dependency_libs'`).
- `join_sections` builds Portage's space-prefixed expected values (`expected_dep_libs = b""; for x in (librpath, libladir, new_dep_libs): if x: expected += b" " + join(x)`); `replace_bytes` mirrors Python `bytes.replace` over the whole file, not just the matched line. `split_path` mirrors `os.path.split` on bytes (leading `/` keeps `/`).
- The test cases in `#[cfg(test)] mod tests` port `lib/portage/tests/lafilefixer/test_lafilefixer.py` (`get_test_cases_clean`, `_update`, `_broken`), including the large MagickCore case; the MagickCore update case is not copied verbatim, but the pkgconfig/X11/local/duplicate/thread-flag rules are each pinned.
- `parse_lafile_contents` returns `LafileFields` (struct added for clippy `type_complexity`); slices borrow from `contents` via `caps.get(1).as_bytes()`, not from the temporary `Captures` (the direct `&caps[1]` borrow failed to compile).

## ported regexes/constants
- `DEP_LIBS_RE`, `INH_LINK_FLAGS_RE`, `X11_LOCAL_SUB`, `PKGCONFIG_SUB1`, `PKGCONFIG_SUB2`, `FLAG_RE` mirror `lafilefixer.py`; all are `LazyLock` statics (Rust 1.98 has `LazyLock`).
- `FLAG_RE` is anchored `^(?:...)` because Rust `is_match` searches anywhere while Python `re.match` anchors at the start.
