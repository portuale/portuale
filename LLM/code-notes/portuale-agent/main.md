# crates/portuale-agent/src/main.rs
The command-line entry point: the socket server, the hidden `job-exec` wrapper and a one-job `run`.

## fn dispatch / struct ServeArgs
- `ServeArgs` holds everything the serve path needs. It exists so `dispatch` and `serve_command` pass one value instead of a long parameter list. The parser accepts both `--flag=value` and `--flag value` for `--keep-jobs`, `--keep-days`, `--tls-cert`, `--tls-key` and `--client-ca`, like the flags that were already there.
- `--keep-jobs` and `--keep-days` are retention settings, not `emerge` options: they reach `Runner::adopt_with_retention`, never a job's argv. Their defaults are 200 and 30. Both forms reject a non-numeric value before any socket is taken.
- The three TLS flags are optional at parse time. They are required only when socket activation passed a `tcp` descriptor (`tcp_server_config` names the first missing flag). Without that descriptor they are ignored, because the plan gives the TCP socket to systemd alone and a hand-run `--socket` agent must not open a network listener.
- `--allowlist PATH` takes both spellings like the other path flags and defaults to `None`. `serve_command` resolves the default: an explicit path is loaded and must exist; `/etc/portuale-agent/allowlist` is loaded only when it exists; a missing default keeps the built-in table. The load happens before any socket is taken, so a bad file stops the process before it listens.
- `--allow-root-shell` is a bare switch (no value) that sets a bool in `ServeArgs`, default false. It reaches only `AllowlistValidator::with_root_shell`; it is not an `emerge` option, not a job word, and the allowlist file cannot carry it. Both listeners share the one validator, so the flag admits the shell over the Unix socket and, when the TCP listener exists, over mutual TLS too.

## fn serve_command
- Order matters: the validator is built with `AllowlistValidator::from_env` first, so a relative `EPREFIX` refuses startup before any socket is taken or bound. The allowlist file is loaded next (same reason), then `listening_socket`, because it strips the socket-activation environment and that is only safe before the runner starts its worker thread. `tcp_server_config` then refuses a missing TLS flag or a key that is not root-owned mode 0600. `Runner::adopt_with_retention` follows, and only then is the runtime built.
- The binary passes uid 0 to `check_key_file`; the key check's unit tests pass the test user's uid instead, so no test needs root.
- `ensure_allowlist` runs before the TCP task starts. The real binary always constructs `AllowlistValidator`, so this is a guard against a future caller wiring the TCP listener to a permissive validator, not a runtime branch that can currently fail.
- The runtime is `new_current_thread`. The Unix `serve` future is the one `block_on` drives; `runtime.spawn` puts `serve_tls` on the same runtime. A `serve_tls` error is printed and ends only the TCP task, so the Unix socket keeps serving.
