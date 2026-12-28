# crates/portuale/src/remote/binpkg_flow.rs
Checking the binary plan and running the binpkg flow: bundle, stream, unpack, phases, merge, postinst.

## struct VdbShadow
- Vdb shadow plus pre-ship collision pre-check (slice 6). The shadow reasons about installed-file ownership before a unit's tarball ships (plan §7); the pull is the same `tar -c`/`tar -x` shape as the etc-portage pull.
- Same-package ownership refines to same-slot replace vs. collision. A passed pre-check is necessary but not sufficient; a failed one is final.

## impl VdbShadow::load
- No new dependencies: the vdb is exactly two levels deep.

## fn load_vdb_shadow
- Plan §7's pull-once-per-run. The pulled copy used to be kept for forensics; #1119 (owner 2026-12-22: a preview keeps no copy of the client VDB) removes it when the function returns, in the real run too. `VdbShadow::load` reads everything into memory, so nothing later needs the files (old hooks are read on the client, by `ship_old_hook_envs`).

## fn run_binpkg_flow
- `install_mask` / `install_mask_prunes_usr_share` are the resolve's own `config_install_mask` values for the placed config; both paths resolve the client config now (backlog #170/#171b: the trial path's `run_bundle_stage` places and loads it like `run_remote_resolve` does).
- `regen_features` is the resolve's own `config_features_string` for the placed config (the merge-time `FEATURES` the regen'd vdb env carries, backlog #171); `regen_bzip2` is the resolve's own `config_bzip2_command` for the placed config (the merge-time `PORTAGE_BZIP2_COMMAND` the scrubbed vdb env records).

## fn run_binpkg_flow (phases)
- Slice-3 phases (pretend/setup/preinst, `DEFINED_PHASES`-gated at bundle time). Postinst waits for the slice-4 merge. Same degrade as the local merge; returning early on an empty phase list silently unmerged the hookless binpkg.

## fn run_binpkg_flow (merge)
- Slice-4 merge (copy+vdb+replace).

## fn finish_postinst_regen (regen postinst)
- Backlog #171: an undefined `pkg_postinst` is a no-op that still re-saves the env (Portage `vartree.py:5334` + `phase-functions.sh:1072-1082`). Any regen/pull/compress/install failure keeps the build-time env with one `!!!` warning and continues (Portage `_postinst_failure`: "It's stupid to bail out here").

## fn finish_postinst_regen (locale)
- Backlog #171b: Portage's `environ_whitelist` rule; the server process is the calling environment.

## fn run_bundle_stage
- Backlog #171b: the trial path places and loads the client config like `run_remote_resolve` does (same shape as `run_remote_resolve`), then loads the same repos + resolved config `pretend::run` merges with (`load_repos_and_config`: one shared resolver call, no duplicate logic). The placed config's `INSTALL_MASK` (+ the `no{man,info,doc}` fold), resolved `FEATURES`, and `PORTAGE_BZIP2_COMMAND` feed `build_bundle` / the env regen exactly as `run_remote_plan`'s own values do. There is no config-less mode left here; a pull or resolve failure is a hard error like the resolve path's own.
- The S8.2 install, like the resolve path.

## fn installed_list / fn load_installed_list / fn installed_list_json
- Read-only installed listing: one row per live entry off the already-placed database (`entries` listing order, then sorted by `category/package-version`), raw `SLOT` text with any `/subslot` (`"0"` when missing), `repository` as `None` when missing, `BUILD_TIME` parsed to `u64` (`None` when missing or unparseable). Reads via `read_file`, not `aux_get`: the listing keeps the raw slot text, which `aux_get` would collapse. Field semantics from Portage `lib/portage/dbapi/vartree.py:79-105` (the served field set) and `lib/portage/package/ebuild/doebuild.py:2762-2768` (the `BUILD_TIME` writer).
- `load_installed_list` mirrors `load_vdb_shadow`'s placement arms (direct read for `server:`, one `pull_dir` for `client:`), so the listing costs one round trip on the default placement and zero on a server tree.
- `installed_list_json` always renders the array (`serde_json` is a main dependency for this printer).

## run_bundle_stage package moves
- Computes pending moves from the client's pulled mtimedb and applies them before the bundle flow (`carry_out_moves`).
