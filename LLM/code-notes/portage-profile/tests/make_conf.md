# crates/portage-profile/src/tests/make_conf.rs
Context moved out of the code comments.

## fn backslash_newline_in_an_unquoted_word_reads_as_a_space
- Backlog numbers removed from the comment (original text): Unquoted `C=a\<newline>b`: the same capture, case C, reads `a b`; the token must not stop at the joined space (backlog #410).

## fn env_file_continuation_lines_expand_like_portage
- Backlog numbers removed from the comment (original text): The owner's `llvm-lto` env file (#409): `package.env` values keep no stray `\` from a continued `RUSTFLAGS`.

## unit tests for #1291, #1297, #1298
- `parse_kv_line_handles_export_and_rejects_trailing_words`: `export` with space/tab accepted, `exportFOO` kept as variable name, unquoted trailing words (`CFLAGS=-O2 -g`, `USE= foo bar`) and shell `if` lines return `None` (Portage `getconfig` grammar).
- `make_conf_export_and_eroot_portdir_expansion`: `export` assignments in `make.conf` apply to `CFLAGS` and `ACCEPT_KEYWORDS`; `${EROOT}` expands with trailing `/` from `eroot` arg and `${PORTDIR}` to `main_repo_location`; unassigned `EROOT`/`PORTDIR` seeds are absent from `config.other_vars`.
- `make_conf_syntax_and_missing_source_errors_carry_file_and_line`: four failure shapes (`No closing quotation` on line 3, `Invalid token 'bar' (not '=')` on line 2, missing `source` on line 1, shell `if` line) return `Error::ConfigSyntax` with exact `line` and `Display` equal to `"<path>", line N: <detail>`.
- `valid_source_and_missing_package_env_files_and_env_export`: relative `source extra.conf` works, `export` env file expands `${PORTDIR}` from the global seed map, missing top-level `package.env` files are ignored (`gone`, `missingonly`), and a missing `source` inside an env file returns `ConfigSyntax` naming the env file.
