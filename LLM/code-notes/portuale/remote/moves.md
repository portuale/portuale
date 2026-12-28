# crates/portuale/src/remote/moves.rs

## module
- #1131, owner option C: ship `profiles/updates` and let the client binary apply them, the plan being made on a stand-in moved the same way. Residue of #1129. `run_global_updates` is reused on both sides.

## struct PendingMoves
- Only the files the client's `mtimedb["updates"]` has not seen are shipped. Each repository with an updates directory is listed even without a changed file: `RepoMatch` decides main-repo fallback from the set of repositories.
- The record keys are the server's repo paths (`key_root` strips the unpack dir) and the tar keeps each file's mtime, so the server's next run reads the client's record and finds nothing pending. An errored file is never recorded and ships every run, as on a local run.

## fn prepare_moves
- Runs where the local run calls `global_updates_force`, so `--package-moves=n` and preview behave alike. For a `server:` vdb with pending moves the stand-in gets a private copy (`copy_linked_vdb`) so the preview never writes the stored tree; a real run goes through `carry_out_moves`. `cp -a <stored>/.` because the stored path may itself be a symlink.
- The binhost `PKGDIR` of the server is not moved by a remote run (`pretend/global_updates.rs` points it elsewhere); a local run on the server does that.

## fn client_pending_moves
- `--remote-binpkg` has no client-root stand-in, so it pulls only the client's `var/cache/edb/mtimedb` into a temp root and computes pending moves with the same `pending_moves`.

## fn carry_out_moves / move_stored_vdb
- #1164 (2026-12-28, reworked from the opencode version). The stored tree is moved in a temp root that links it, with the client's own record of applied updates (`PendingMoves::applied`); the client then moves its config and writes the record, as for a `client:` vdb. The world file is moved here too and sent back (`replace_world`): an entry moves only when an installed package matches it, and the client has no vdb to look in. The record comes last, so a failure on either side leaves the moves pending, and moving an already moved tree changes nothing.
- The first version pulled the client's whole `etc/portage`, moved the copy and unpacked it over the client: the tar followed `make.profile` and would have put the server's owners on the client's files.

## fn link_user_config
- `_do_global_updates` rewrites `<root>/etc/portage`. Protected files only gain `._cfg` siblings, so the link matters when the client masks protection for them. Made only when moves are pending.

## fn pending_moves (paths)
- A repository location with `..` (a `repos.conf` relative to the config root) cannot be packed, so it is normalized first; the client records the normalized path and the next run compares with the same one.
- Tried with BusyBox `tar` 1.36.1 on 2026-12-28: it unpacks the shipped updates.

## fn check_moves_reach_vdb
- `portage_vdb::for_root` knows only `<root>/var/db/pkg`. A `server:` vdb is applied by the server itself, so it is allowed here.

## fn copy_linked_vdb
Copies beside the link and swaps last: a failed copy leaves the plan on the linked database, not on an empty one.
