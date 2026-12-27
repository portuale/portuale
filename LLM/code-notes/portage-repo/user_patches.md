# crates/portage-repo/src/user_patches.rs

## fn binary_user_patches_ok
- Selection's `--binpkg-respect-user-patches` retain (backlog #509): a binary survives iff its recorded `USER_PATCHES` equals the local digest for its `(cat, pkg, version, slot)`. Default on in every mode (also `--usepkgonly`); `=n` skips the `retain` outright. Portage: `depgraph.py` (`binpkg_respect_user_patches and pkg.user_patches != pkgsettings.userPatchDigest(pkg)`, bug #917047). Wired at both selection sites (`collect_binary_candidates` in `resolve/pretend.rs`, `candidate_pool` in `resolve/pass/candidate_pool.rs`) and through `pool_memo`'s flags; the masked-row re-derivation (`masked_deps.rs`) uses the same predicate, so report and selection cannot drift.
- Modeling note: Portage checks `--usepkg-exclude/--include` first and `break`s out of the built loop, so an excluded pool never reaches the digest check. Portuale's retains are independent (same as the respect-use retain precedent): a binary both excluded and digest-mismatched is dropped either way. No oracle shape covers the combination; upstream's own test says exclude/include "do not change this behaviour".

## (moved)
- The notice about dropped binaries (#509: `render_ignored_user_patch_binaries`, `eliminate_ignored`, `ignored_user_patches_for_merging`, `ignored_user_patches_for_atom`, `SelectedPackage`) is now `binary_gate.rs`, for every reason: see `binary_gate.md`.
