# crates/portuale/src/vdb_ipc.rs
The parent pipe (`PORTUALE_VDB_IPC`): installed-package lookups mid-merge.

## module
- Origin: feat#157, backlog #305 S6.3. Design: `docs/vdb_to_db.md` §10; plan step S6.3; owner question Q5 (default: the pipe for redb only, files and sqlite keep opening the database directly).
- Portage parallel: Portage has the same shape for its own helpers (`ebuild-ipc`: a phase asks the parent emerge over a FIFO in `${PORTAGE_BUILDDIR}/.ipc`).
- Split of the logic: the child (`portageq.rs`) keeps every rule of `LLM/evidence/305-s6-portageq.md` (arguments, strict parse, EAPI QA notice, USE-conditional evaluation, `dep_expand`, output and exit codes) and the config load for the profile's implicit IUSE. The parent only runs the two installed-package lookups those rules need, through the same functions the child uses on a files or sqlite root, against the backend registered for its ROOT: `match` = `portage_repo::best_installed_match` (the resolver's own installed-package matcher); `categories` = `portageq::installed_categories_of` (the `dep_expand` lookup for a bare package name, only reached outside a phase).
- Protocol detail: the implicit IUSE field is space-separated; the `match` version is the PF's version part; the `categories` reply is empty after the TAB when none match. `<eroot>` is compared with `portageq::same_root`; the client only uses the pipe for that root anyway. The implicit IUSE is sent only when the atom has USE dependencies (otherwise empty: the matcher never asks for it).
- Lifecycle: `mrg` starts the server right after it opened and registered the database, before `pretend::run`. The socket lives in a private directory (mode 0700) `$TMPDIR/portuale-vdb-ipc-<pid>-<nanos>/s` (`/tmp` when that path is too long for a socket address). Outside the unit tests a panic hook removes it too (the release profile aborts on panic, so `Drop` would not run). What a `SIGKILL` leaves behind is removed by the next server start (the directories of dead pids are swept, as `portage_util::TempDir` does).
- Never blocking the merge: every lookup is a read transaction of the registered handle, and redb readers never wait for the writer. While `mrg --vdb-backend=redb` merges, it holds the file read-write. A read sees the last committed state, never the merge's open write transaction nor its pending (`merging`) entry, which is exactly Portage's `has_version`'s view during `pkg_preinst`: the old instance until the new one is published. A malformed request gets an `err` reply and the server keeps serving; the accept thread is not the merge thread.
- Consistency: one request makes several read calls (candidate list, `repository`, `IUSE`, `USE`), each its own snapshot. A commit landing between them can make one answer mix two committed states; the merge commits only at entry boundaries, and a phase asking while its own package's entry is being published cannot tell the order apart anyway.

## fn start_in_dir
- Test-only (backlog #595): binds `<dir>/s` inside a directory the caller already owns, makes it private (0700) like `make_private_dir`, and leaves `Drop` to remove only the socket. The socket path no longer grows a second `portuale-vdb-ipc-<pid>-<nanos>` level, so a long `TMPDIR` no longer trips the `sun_path` limit. `Server::bind` is the shared body (`start_in` passes `remove_dir = true`, `start_in_dir` `false`); `too_long_socket_path_is_refused` still drives `start_in` and still leaves its parent empty.

## tests: server_answers_like_the_direct_match_and_survives_garbage
- (a) The server answers the S6.2 query set exactly as the direct lookup does, on a redb copy of the fixture VDB registered under its own root key (the shape `mrg` has: the handle open read-write in this process, the queries on another thread). (c) The socket is gone after the drop and the caller's directory stays -- the test binds through `start_in_dir` (backlog #595), which owns no directory; `start_in` still removes the private directory it created. (d) Garbage gets an `err` reply and the server keeps serving.

## v2 protocol: read-only installed-DB requests while the redb file is held
- Plan `LLM/02.926-redb-ipc-installed.opus.md`, slice S1 (protocol only; the client wiring is the later S2 slice and lives in `portageq.rs`/`installed.rs`, untouched here). Spec: the S0 capture `LLM/evidence/02.926/before.txt` (all 8 commands exit 4 with the held-open message while the redb file is held; the protocol must serve them while held). No new fixtures: the in-tree fixture VDB has no CONTENTS and no preserved registry, so the loopback test seeds a hand-built files source (one entry with CONTENTS, a virtual entry pointing at it, a preserved registry) and copies it into redb.
- Framing: every request starts with the tag `v2` (`PROTO_V2`); an old server answers any of them with `unknown request "v2"`, which `is_old_server_error` recognises so the client can fall back instead of hanging. Reply values escape `%`, TAB, newline, CR, `\x1e`, `\x1f` as `%XX` (`esc`/`unesc`); TAB separates values, `\x1f` separates the package from its files. `ok` always carries its TAB (never bare `ok`), so an empty payload still parses; `none` means a missing entry/CONTENTS (the commands read that as "not found", never exit 4).
- Server arms (`answer_v2`): `matches` = `installed_matches`; `contents` = prefixed sorted CONTENTS paths; `owners` = claim lookup over caller-normalised absolute paths or bare basenames (an out-of-root absolute query is refused, not silently skipped); `preserved` = registry by cpv; `auxget` = entry values (`none` without the entry, error on a foreign key); `expand` = the printed virtual expansion. The expansion helpers (`expand_parse_deps`/`expand_satisfied`/`expand_pick`/`expand_virtual_atom`) duplicate the `expand_virtual` command's reduction (first satisfied `||` branch, blockers dropped at print) because the command's own helpers are private to `portageq`; keep the two in sync.
- Client surface (`query_matches`, `query_contents`, `query_owners`, `query_preserved_libs`, `query_aux_get`, `query_expand_virtual` plus `request_values`/`request_groups`/`split_group`) carries `cfg_attr(not(test), allow(dead_code))` until the client slice wires it; the S2 slice should drop those allows as it connects each caller. Test: `ipc_answers_contents_and_owners_while_held` (loopback server over a held redb, all six ops plus the escaping round-trip, the old-server detector shape, and the old `match` request still answered).

## S2b: `IpcDb` and the setting-1 wiring
- Plan `LLM/02.926-redb-ipc-installed.opus.md`, slices S2b (new ops, `IpcDb`, wiring, two tests) and S2c (remove the S1 ops the trait subsumes). Owner decision 2026-12-02: one wiring for BOTH settings (the code is the same; removing the `Lookup::Parent` refusal is the point), and no setting-1 pin on a fictional caller.
- New `v2` ops, one per reached method S1 did not cover (S2a union in `LLM/evidence/02.926/README.md`; `auxget`/`owners`/`preserved` stay): `categories`, `catentries`, `category_generation` as `catgen`, `generation`, `hasentry` (`ok 1` / `ok 0`), `readfile` (bytes, `none` without entry or file), `readfileall` (every live entry; a bare cpv when missing). Same escaping, same `check_served_root`; the generation op is read fresh on every call, never cached client-side. The nine commands need only these plus the S1 three; nothing else was added.
- `IpcDb` lives in `vdb_ipc/client_db.rs` (kept out of `vdb_ipc.rs` by the `portuale-code-conventions` size rule). It implements the S2a reached methods over the socket and answers every other method, all writes included, with `Error::Invalid("<method> is not served over PORTUALE_VDB_IPC")` locally. Two deliberate losses, both unused by the nine commands: `preserved_libs` carries no counters (the pipe sends packages and paths only), and `owners` pairs each claiming install-relative path the server's CONTENTS spelling produced (the command layer re-prefixes the root, so the printed absolute paths are identical). `kind` reports `Redb`, `vdb_dir` is `None`.
- Wiring (`portageq.rs` `setup_backend`, `installed.rs` `open_for_query`): `Lookup::Parent` now registers `IpcDb` for the root instead of refusing; `open_for_query` probes it with one `generation` request, so an old server keeps exit 4 with its message and never hangs. `has_version`/`best_version` keep the v1 `match` path untouched.
- S2c removed the S1 per-command ops the trait subsumes (`matches`, `expand`, `contents` arms, the `query_*` clients, the expansion helpers, the protocol-doc lines and the loopback sections) and all twelve `dead_code` allows: nothing dead remains. What the loopback test still pins: the `IpcDb` queries, the escaping round-trip, the old-server detector, and the still-served old `match` request.
- Tests: `portageq/tests` `installed_commands_answer_on_a_held_redb` (one held-redb fixture, all nine commands incl. a `match` USE dep and a `best_visible installed` masked plus unaccepted-LICENSE candidate; rc and stdout equal the same command on a files-VDB copy) and `installed_commands_exit_4_on_an_old_server` (stub answers `err unknown request "v2"`; every command exits 4 within one second with the old-server message). Red evidence: with the pre-S2b refusal arm temporarily restored the held-redb test fails (exit 4 vs 0 on the first case); wired, it is green.

## const INVALID
- T2's marker (batch 959-964, slice #962): every `v2` error meaning "the
  client asked for something invalid" starts with `"invalid request: "`,
  including a backend `portage_vdb::Error::Invalid` reworded by `vdb_err`.
  `IpcDb::failure` (`client_db.rs`) matches on the substring `"invalid"`,
  so these stay `Error::Invalid` on the client side while refusals and lost
  servers become `Error::Backend`. The v1 `match` arm's `invalid atom` error
  is out of scope and untouched: v1 replies never reach `IpcDb::failure`.

## fn component
- T2's gate (slice #962): a client-supplied `category`, `pf` half or `name`
  must be one path component — not empty, not `.`/`..`, no `/`, no NUL —
  else `Err("{INVALID}{what} {value:?}")`. Called in `answer_v2` right after
  `check_served_root`, before any `for_root`: `catentries`/`catgen` check
  the category, `readfile`/`readfileall` the name, and every `cpv` goes
  through `entry_key`, which checks both halves.
- Why rejecting `/` is safe: VDB names are flat in all three backends (one
  file directly under `<vdb>/<category>/<pf>/`; redb and sqlite look names
  up as keys, never as paths), and no legitimate caller needs a separator:
  every in-tree `name` is `CONTENTS`, `SLOT`, `COUNTER`, `CATEGORY` or
  `metadata`, every `cpv` is `category/pf` from `IpcDb::cpv`
  (`LLM/evidence/02.959/t1-fields.txt`). The write side agrees:
  `files_write.rs` `insert_entry` refuses the same set (empty, `.`, `..`,
  `/`, NUL) in file names.
- This is hardening, not a trust boundary move: the socket directory is
  already 0700, so only the merge's own children can connect. Without the
  check a `name` like `../../etc/x` on the files backend would join outside
  the VDB (`files.rs` `read_file` joins `<entry>/<name>` unchecked).

## fn vdb_err
- T2's rewording (slice #962): `Error::Invalid(what)` becomes
  `"{INVALID}{what}"` so backend client mistakes (foreign `aux_get` key,
  bad entry names from redb/sqlite) carry the one marker the client
  matches; every other backend error keeps its own `Display` unchanged.
  Replaces all twelve `.map_err(|e| e.to_string())` sites in `answer_v2`.

## S3: the operator shell follows the pointer
- Plan `LLM/02.926-redb-ipc-installed.opus.md`, slice S3 (the operator-shell setting: no `PORTUALE_VDB_IPC`). `mrg` publishes `<redb path>.ipc` after `Server::start` (`Server::publish_pointer`: temp file plus rename in the same directory, mode 0600) and drops it with the server; a pointer whose socket is gone is swept at the next publish (`sweep_stale_pointer`) and reads as stale to a shell that finds it first. The panic hook removes pointer files too (release aborts, so `Drop` never runs).
- Trust (`follow_pointer`, `trusted`): the client follows the pointer only when the pointer file is a regular file and the socket directory is a directory (symlinks fail the kind check, so a pointer can never redirect through another user's file), both are owned by the client's euid, and neither is group- or world-writable. Anything else keeps the `Busy` exit 4 and says why: an unreadable file or a foreign owner names the path and says to run portageq as the same user that runs `mrg` (a non-root operator cannot reach a root `mrg`'s 0700 directory, nor even read its 0600 pointer); bad modes say the path is not trusted; a trusted pointer whose socket is gone or unreachable says the pointer is stale and names it. One `generation` probe at most, so a dead server answers within `CLIENT_IO_TIMEOUT`, never hangs.
- Tests: `portageq/tests` `operator_shell_follows_the_pointer` (no `PORTUALE_VDB_IPC`, held redb, real `publish_pointer` output: rc and stdout equal the files backend for the nine commands plus the USE-dep and LICENSE cases), `pointer_owned_by_another_user_is_ignored` (root-only via `chown`: file and directory; skipped with a note otherwise), `pointer_with_group_write_is_ignored` (file and directory; no root needed), `stale_pointer_says_so` (dead socket: exit 4 naming the pointer); `vdb_ipc.rs` `pointer_file_is_private_and_removed_on_drop` (0600, content, stale swept, live kept, drop removes). Red evidence: before the slice the first test failed with exit 4 and the refusal tests with the bare `Busy` message (the extra line missing); the ownership test was mutation-checked (disabling the uid comparison fails it under `sudo`).

## fn follow_pointer
- Trust before read (slice #963): the pointer's own `symlink_metadata`
  decides the missing-file case (`NotFound` → `Absent`) before `trusted`
  runs, and only then is the text read. Every `Refused` text is unchanged;
  only the check order moved, which changes two outcomes: a dangling
  symlink used to read as `Absent` (`read_to_string` got `NotFound` through
  the link) and is now `Refused` (`is not a regular file`, since a symlink
  is never trusted, so it is named rather than silently ignored); an empty
  pointer with group/world writability used to read as `names no socket`
  and is now `Refused` as not trusted.

## #989 deterministic mode: the printed socket path
- `make_private_dir` keeps creating the real `$TMPDIR/portuale-vdb-ipc-<pid>-<nanos>` directory (the pid and nanos still make it unique, so two servers never collide and `sweep_stale` keeps working); `publish_pointer` still writes that real path into `<redb path>.ipc`, which operator shells need.
- Only the diagnostics change. `shown_socket_with(deterministic, socket)` returns the real `socket.display()` outside the mode and `deterministic::PLACEHOLDER_SOCKET_PATH` (`/tmp/portuale-vdb-ipc-0-0/s`) inside it; `request_with(deterministic, …)` threads the flag through every reply error, and `shown_socket` covers `bind`'s too-long path, `follow_pointer`'s stale socket and the `query_*` malformed-reply arms, reading `deterministic::enabled()` once per call. The both-mode test `request_errors_differ_only_in_the_socket_path_between_the_modes` compares a missing-socket `request_with(false, …)` against `request_with(true, …)`.
- Why: the path embeds the pid and a nanosecond clock (#989 Task 1 inventory, `vdb_ipc.rs:281`), so two otherwise identical runs could differ in that number; no pmtest pin reads it.
