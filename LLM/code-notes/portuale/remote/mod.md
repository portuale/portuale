# crates/portuale/src/remote/mod.rs
Remote binary-package merge over SSH (`mrg --remote-*`): option validation and shared context.

## module
- Slice 1 covers this module's surface: option validation, the multiplexed `ssh` transport, and the read-only preflight; no payload streaming yet.
- Binary-format scope rationale: `mrg` does not target full binary-format compatibility (`docs/remote-merge.md` §1 / §14).

## enum ConfigPlacement
- The vdb/edb placements of the plan table land in slice 6 with the vdb shadow; only etc-portage is placed here.

## static REMOTE_EXEC
- Same process-global-options precedent as portage-repo's own `USEOLDPKG_ATOMS`/`BINPKG_CHANGED_DEPS_OVERRIDE` statics (plain `RwLock`, `unwrap()` like theirs).

## struct RemoteContext (fields)
- `vdb`: the stateless-client shape lands in slice 6.
- `portuale_binary`: backlog #326 D5/Q3.
- `portuale_dir`: backlog #326 Q1.
- `bin_plan`: backlog #326 S8.1 gates; local transport without the override keeps `current_exe()` and installs nothing (#326 D5).
- `config_protect`: the resolve path derives it from the placed config unless explicitly flagged (slice 6).

## enum ClientBinPlan
- Backlog #326 S8.1 gates. `Local` is the #326 D5 shape: no preflight checks, no install.

## fn provided
- The `REMOTE_OPTION_IDS` presence check must see both `Value` string options and `Flag` bools (which `get_one::<String>` would panic on).

## fn check_remote (edb)
- The client has no binhosts, so only `server:` parses (plan §7/§10). #1132: the value is read by `place_client_root`; `None` means the server's own `ROOT/var/cache/edb`, resolved there and not at parse time.

## fn shown_root
- #1136: a remote run resolves on a stand-in `ROOT`; rows and the `to '<root>'` notes must name `--remote-root`, as Portage would on the client. Only the exact stand-in path is replaced, so other roots are untouched. The ` for <root>/` suffix of `set_display_root` stays empty (target and running root are the same stand-in).

## const REMOTE_OPTION_IDS (listing)
- `remote_list_installed` rides the remote block last (OPTIONS-table order), so the flag without `--remote-hostname` is the same usage error as every other companion option.

## fn remote_exec_pending and fn peek_remote_exec
- #1119. A `--pretend` preview leaves the published `REMOTE_EXEC` in place (`pretend_remote_tail` peeks, `run_remote_resolve` clears it after `pretend::run`). While it is published (the whole preview; a real run up to the merge dispatch, which takes it) `pretend::run` skips the global updates (#1129: the real run too) and `pretend_end_news_notice` skips the notice. The pre-resolution news notice of a real run counts the client's read state, copied into the stand-in `ROOT`; what it writes is discarded.
- #1129: the resolve (preview and real run) reads the client's installed state through `place_client_root`; `pulled_vdb` hands that copy to the collision shadow, so a resolve run pulls the vdb once.
