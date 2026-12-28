# crates/portage-profile/src/envd.rs
Reading `<eroot>/etc/profile.env` (env.d): the scalar layer, the tracked incremental layers, and the `USE=` tokens.

## struct EnvdParse
- Shared by the first load in `resolve_config` and by `Config::reload_env_d`, so the two can never drift apart in what "reading env.d" means.
- Parsing mirrors the first load's long-standing semantics (Portage's `_get_env_d`'s `getconfig(..., expand=False)` plus portuale's eager within-file `${VAR}` chaining): each line's optional leading `export` token is stripped (now inside [`parse_kv_line`] via `parse_conf_line`, so `export\t` works too and `envd.rs` no longer strips `export ` itself), the value is shlex-tokenized by `parse_kv_line` and `${VAR}`-substituted against the earlier lines of this same file (plus the process env fallback [`substitute`] already has), seeding every later line -- Portage's `expand_map = env_d.copy()` seeding. A Portage sourced `profile.env` re-assigning a key keeps the last assignment (bash semantics), as does each tracked incremental's recorded layer. The caller applies `_env_d_blacklist`.

## fn read_envd_use_tokens
- Portage's `configdict["env.d"]["USE"]`: Portage's `_get_env_d`'s `getconfig(..., expand=False)` (an optional leading `export ` keyword, then `KEY=value` with quote removal, no `${VAR}` expansion). Returned in file order for `effective_use_flags` to fold in via `apply_incremental`.
- #1292: `append_envd_use_expand_tokens` appends the `USE_EXPAND` variables present in `profile.env` after its `USE` tokens, with the same `-<prefix>_*` clear; `fold_package_use` and `Config::reload_env_d` both use it so `Config::envd_use_tokens` is the complete env.d USE_ORDER tier (Portage `config.py:2980-3088`).
