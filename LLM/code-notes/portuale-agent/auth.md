# crates/portuale-agent/src/auth.rs
The peer authorizer and the argv validator.

## module
- Two independent checks. `UnixPeerAuthorizer` admits a peer whose effective uid is 0 or whose effective gid is `ponte` (`SO_PEERCRED` exposes only the effective gid, so a non-root client is expected to run with `ponte` as its effective group). `AllowlistValidator` is the second check and decides what the admitted peer may run. `Authorizer` belongs to the Unix socket only: the TCP transport is authorized by its mutual-TLS handshake and has no `Authorizer`.
- `Validator` is deliberately independent of the transport: `validate(&RunRequest) -> Result<(), InvalidArg>` returns the first refused word, and the server calls it before `Runner::submit` adds the agent's own `--ignore-default-opts`. That order is what keeps the agent's token out of the allowlist and a client-supplied `--ignore-default-opts` in it.
- `PermissiveValidator` is test-only (`#[cfg(test)]`). Integration tests compile the library without `cfg(test)`, so the socket tests define their own `AcceptEveryArgv`; the real-binary test exercises `AllowlistValidator` end to end.
- `Validator::is_allowlist` is a defaulted method: false unless a validator overrides it. `AllowlistValidator` returns true and the test-only `PermissiveValidator` returns false, which lets the TCP startup guard refuse a permissive validator without a downcast or a type name. The Unix path never consults it.

## impl Validator for AllowlistValidator
- The trusted bin directory is read once from the agent's own environment: `$EPREFIX/usr/bin` when `EPREFIX` is set and non-empty, else `/usr/bin`. The request cannot influence it (`env_allow` is stored for the child, never read here), and an empty or relative `EPREFIX` fails closed to an empty directory that accepts no program.
- The program words are matched by *lexical* path equality against `<bin_dir>/<emerge|portuale|sestante|revdep-rebuild|qcheck>`, after collapsing `.`, `..` and duplicate slashes. The filesystem is never consulted, so validation has no symlink/TOCTOU oracle and a program that does not exist yet is still judged by its path. Relative names, `/tmp/evil/emerge`, `/usr/bin/../tmp/evil/emerge` and any other parent are `program not allowed` at index 0.
- This check is a security boundary, not a convenience: `job_exec::execute` runs the request's `argv[0]` as root, so a basename-only check would let an admitted `ponte` peer run a script it owns named `emerge`. The earlier version did exactly that; the tests `refuses_a_program_that_is_not_the_agent_s` and `accepts_programs_only_from_the_trusted_bin_directory` pin the rule, including an `EPREFIX` tree used by the socket test.
- `user_extra` indices are the request's `argv` positions. They are shifted down by the program-word count before `validate_argv`, whose indexes are relative to the words after the program, and `InvalidArg.index` is shifted back and clamped to the last request word. The proto test `index_counts_from_args_not_argv` and the agent test `user_extra_is_shifted_with_the_program_words` pin both directions.

## Tests
- `index_counts_from_args_not_argv`, `user_extra_is_shifted_with_the_program_words`, `refuses_a_program_that_is_not_the_agent_s`, `program_paths_are_normalised_lexically`, `accepts_programs_only_from_the_trusted_bin_directory`, `allowlist_validator_accepts_an_allowed_job`.
