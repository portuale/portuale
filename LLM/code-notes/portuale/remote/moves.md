# crates/portuale/src/remote/moves.rs

## module
- #1131, owner option C: ship `profiles/updates` and let the client binary apply them, the plan being made on a stand-in moved the same way. Residue of #1129. `run_global_updates` is reused on both sides.

## struct PendingMoves
- Only the files the client's `mtimedb["updates"]` has not seen are shipped. Each repository with an updates directory is listed even without a changed file: `RepoMatch` decides main-repo fallback from the set of repositories.
- The record keys are the server's repo paths (`key_root` strips the unpack dir) and the tar keeps each file's mtime, so the server's next run reads the client's record and finds nothing pending. An errored file is never recorded and ships every run, as on a local run.

## fn prepare_moves
- Runs where the local run calls `global_updates_force`, so `--package-moves=n` and preview behave alike. Returns false for a `server:` vdb: the stand-in links that tree, and applying through the link would write it, also under `--pretend`. Stateless merges never write it either, so it is the administrator's to move.
- The binhost `PKGDIR` of the server is not moved by a remote run (`pretend/global_updates.rs` points it elsewhere); a local run on the server does that.

## fn link_user_config
- `_do_global_updates` rewrites `<root>/etc/portage`. Protected files only gain `._cfg` siblings, so the link matters when the client masks protection for them. Made only when moves are pending.

## fn check_moves_reach_vdb
- `portage_vdb::for_root` knows only `<root>/var/db/pkg`.
