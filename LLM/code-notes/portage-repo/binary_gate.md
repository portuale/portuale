# crates/portage-repo/src/binary_gate.rs
Why a visible binary is not used, asked in one place (#1221, #1282, #1284).

## struct BinaryGate, fn BinaryGate::rejection
- Four copies of the same checks became one: selection (`collect_binary_candidates`), the masked rows (`masked_rows_for_pool_inner`, formerly `BinaryRespectUseGate`), `--buildpkg-proactive` (`proactive_rebuild_wanted`) and the notice. Order as in Portage: USE, changed dependencies, user patches (`depgraph.py`, `_wrapped_select_pkg_highest_available_imp`, and the `elif` chain of `_show_unsatisfied_dep`).
- `ebuild_required` (#1284): `--use-ebuild-visibility=y` refuses a binary without a usable ebuild of its version. The report said there were no binary packages at all. Portage: `depgraph.py:7056-7066`, "ebuild not available"; for a masked ebuild portuale says "ebuild masked". Selection asks this later, with `--useoldpkg-atoms`, so its gate leaves the field unset.

## struct IgnoredBinary, fn ignored_binaries
- The notice after the merge list: a visible binary of exactly the version a row builds from source, and the first check it failed. Portage collects rejections while it searches and filters them afterwards by the displayed list and `_eliminate_ignored_binaries` (a better selection fills the slot); asking the final plan gives the same answer without state. The checks are pure and memoised.
- Not listed: masked binaries (not a surprise of the binary) and those `--usepkg-exclude`/`--usepkg-include` leave out.
- Both solvers fill `GraphResult::ignored_binaries` (`resolve/assemble.rs`, `LazyRepo::ignored_binaries`); pubgrub had no notice at all.

## fn render_ignored_binaries
- One block per reason, one wording. Portage has three functions with three layouts; #509 had ported the user-patches one byte for byte (five-space rows, `cpv:slot-build_id`, its own line breaks). Rows are `cpv::repo` now. The USE row is a `package.use` line with the flags as the binary has them, so pasting it makes the binary usable; with another root the root goes in a comment, so the line stays valid.
- Who prints it decides who is told: `pretend/final_gates.rs` leaves out a reason whose option was given as `y` or `n`, and everything under `--quiet`. `user_patches_abort_prefix` prints the user-patches block before a `--usepkgonly` abort (#509).
