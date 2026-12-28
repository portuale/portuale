# crates/portuale/src/ebuild_merge/cfg_notice.rs
The pending `._cfgNNNN_` update notice printed after a merge.

## fn show_updated_cfg_files_notice
- Ports Portage's `chk_updated_cfg_files(eroot, config_protect)` (`lib/_emerge/chk_updated_cfg_files.py`): scans the configured protected paths for `._cfg????_*` files and prints the `IMPORTANT: config file ... needs updating.` notice plus the man-page pointer. Portage calls it from `post_emerge()` (`post_emerge.py:153`) after a vdb-changing merge, between the preserved-libs block and the news notice; portuale calls it from `pretend::post_merge::show_post_merge_notices` in that same position, gated on `!buildpkgonly` like the rest of the post-merge block.
- `config_protect` is resolved `CONFIG_PROTECT` (the fold of `make.globals`, profile, `make.conf`, calling env, and env.d), reloaded from `<root>/etc/profile.env` when it changed during the merge, matching `post_emerge()`'s reload before reading `settings.get("CONFIG_PROTECT", "").split()`. `CONFIG_PROTECT_MASK` is not consulted, as in Portage.
- Color roles match Portage's `colorize('WARN', '* ' + 'IMPORTANT:')`, `yellow('*')`, `colorize('INFORM', ...)` and `bold('emerge')`; disabled color prints the plain text.
- Each found group starts with a blank line (`writemsg_level`'s leading `\n`); a single pending file prints the target path after stripping the 10-character `._cfgNNNN_` prefix, a protected file entry prints its own path, and more than one file prints the directory count.

## fn find_updated_config_files
- Ports Portage's `find_updated_config_files(target_root, config_protect)` (`lib/portage/util/__init__.py`): each entry is joined under the target root and skipped unless writable (`os.access(W_OK)`) and stat-able.
- A directory (including a symlink to a directory, per Portage's `stat` mode switch) is searched recursively for names matching `._cfg????_*`, pruning real directories whose basename starts with `.` and excluding `.*~` and case-insensitive `.*.bak`, the same expression as Portage's `find` command. A protected non-directory searches its parent at depth 1 for `._cfg????_<basename>`.
- The scan is a direct Rust walk rather than spawning `find`; result ordering is directory-entry order, which only affects group ordering, never the per-group count or single-file name. For a protected path that is a symlink to a directory the direct walk descends and finds pending updates, while Portage's noted branch sets `mymode` to the target directory but calls `find` without `-L` and finds none; this follows the charter's healthy-messages property instead of copying that accident.

## fn is_cfg_update_name / fn is_cfg_excluded / fn is_cfg_for
- Pure filename predicates for the `find` patterns: `._cfg` + four characters + `_` + anything for the recursive directory search, the exact same shape for one basename in the parent-depth-1 search, and the `.*~` / `.*.bak` exclusions. `starts_with_dot` is the `-name '.*' -type d -prune` condition.
