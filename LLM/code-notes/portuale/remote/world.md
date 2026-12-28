# crates/portuale/src/remote/world.rs
The client's world files on a remote install (#1170).

## module
- Owner, 2026-12-23: the client's world is recorded exactly as a local `emerge` records it.
- No rules of its own. The server runs `world_recorder` / `record_world_after_merge` / the deferred arm of `show_nothing_to_merge` on the stand-in `ROOT` (a copy of the client's world, after package moves), and the lines that appeared are added on the client by `__helper record-world`, through `add_world_atoms` and `update_world_sets_file`. The client has no repositories, which `world_file_additions` needs for the slot rule.
- `--remote-vdb=server:`: the world files are the client's own either way (`place_client_root` pulls them from the client), so they are written there.
- `--remote-binpkg` has no atoms and records nothing.

## struct ClientWorld
- `record` mirrors `finish_failed_merge`: the whole plan and the sets after a success; only the merged entries (and the sets) when something failed but something merged; nothing otherwise.
- `known` is read before any recording; `send` is idempotent, so a per-package send that failed is retried at the end of the run.

## fn unit_merged
- Portage `Scheduler._world_atom`, per merged package. Called before the server ledger write: the package is on the client even if the ledger fails.
- A failed `pkg_postinst` records nothing and makes the run exit 1, as locally.

## fn ship_pending_moves
- Empty-plan path: installs the client binary when needed, and calls `carry_out_moves` before the world favorites are sent.
