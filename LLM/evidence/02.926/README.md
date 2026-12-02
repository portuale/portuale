# Evidence for backlog #926: the nine installed-DB `portageq` commands under a held redb

S0 record: `before.txt` (operator shell, `PORTUALE_VDB_IPC` unset, `Busy` path).
Do not rewrite it; this file adds S0b (setting 1) and the S2a inventory.

## S0b — setting 1: a child of a running `mrg` (`PORTUALE_VDB_IPC` set)

Capture: `before-child.txt` (all nine commands, rc 4, the `open_for_query`
`Lookup::Parent` message). Method, provenance (frozen binary
`/home/vivo/repo/PORTUALE/portuale/target/release/portuale`, main `2da5f278`,
mtime 2026-12-02 20:08:26 +0000), and the honest first-attempt failure are
recorded in that file's header. The merge itself exited 0.

### Child-program survey (plan S0b step 2)

Method: `grep -rn portageq` over `/usr/share/eselect/modules`, the text
scripts in `/usr/bin`, and `/usr/lib/python-exec` on this host (2026-12-02),
plus a bonus sweep of the fixture ebuild corpus (`fixtures/repo`,
`--include='*.ebuild'`) for direct `portageq` calls from phases.

Result: **no program in the surveyed locations calls any of the nine
commands.** The hits that do exist all miss the installed-DB path:

- `eselect` (`profile.eselect:35,44`): only `get_repos` / `get_repo_path`
  (repository commands; they never touch `InstalledDb`).
- `/usr/bin/revdep-rebuild.sh:1023`: `portageq best_visible "$PORTAGE_ROOT" ...`
  with the default `ebuild` pkgtype (`best_visible` only calls
  `open_for_query` for the `installed` pkgtype, `visible.rs:164-168`), and it
  does not run under `mrg` anyway.
- `/usr/bin/{binutils,eread,euse,gcc}-config`, `genlop`, `perl-cleaner`,
  `etc-update`, `emerge-webrsync`: only `portageq envvar ...`
  (resolved configuration; no `InstalledDb`).
- `/usr/lib/python-exec/python3.14/portageq`: the python-exec wrapper for
  Portage's own `bin/portageq` (a different database; not a caller).
- Fixture ebuilds: zero references to `portageq` at all (so no phase calls
  the binary directly in the corpus either).

Reading: setting 1 has a proven mechanism (any phase-spawned binary inherits
`PORTUALE_VDB_IPC` and reaches the refusal, as the probe demonstrates) but no
currently observed caller of the nine commands. That is the plan's own
"what would make this plan wrong" flag for the setting-1 half (STOP for
setting 1, report, keep setting 2): an owner ruling is needed before Part B
wires setting 1 (S2b step 3).

## S2a — inventory: `InstalledDb` methods the nine commands reach

Read 2026-12-02 from this worktree's source (`crates/portuale/src/portageq/`,
`crates/portage-repo/src/installed.rs`, `resolve/graph_lookup.rs`,
`license.rs`, `crates/portage-vdb/src/lib.rs`). Every command starts with
`open_for_query` → `setup_backend` (registers the exported DB) → the normal
code, which reads through `portage_vdb::for_root(root)`. `Ctx::load`
(`visible.rs`) and the `implicit_iuse` closure (`pretend::load_repos_and_config`)
touch only repos/profile config, never `InstalledDb`. `paths`/`spellings`
are free functions, not trait methods.

| command | `InstalledDb` methods reached (all read-only, one request each) |
|---|---|
| `match` | `categories`, `category_entries`, `category_generation`, `aux_get` — via `installed_matches` (`categories` + per-category `category_entries`; per `(cat,pn)` `installed_refs` → `installed_candidates` → `category_generation` + `category_entries` + `vdb_aux_get(SLOT)` → `aux_get`, and `installed_pkg_repo` → `vdb_aux_get("repository")` → `aux_get`); `cpv_admits_use` → `installed_entry_satisfies_use` → `vdb_aux_get(IUSE, USE)` → `aux_get` |
| `mass_best_version` | `categories`, `category_entries`, `category_generation`, `aux_get` — via `installed_matches` (same chain as `match`, no USE filtering) |
| `expand_virtual` | `categories`, `category_entries`, `category_generation`, `aux_get` — via `installed_matches` (also in `satisfied`/`pick`) plus direct `db.aux_get(RDEPEND)` and `db.aux_get(USE)` in `expand` |
| `metadata` (`installed`) | `has_entry`, `aux_get` — direct (`installed.rs:268-275`); non-23 keys also go through `db.aux_get`, never `read_file` |
| `contents` | `has_entry`, `read_file` (file `CONTENTS`) — direct (`installed.rs:342-351`) |
| `owners` | `owners` (always); `read_file_all("CONTENTS")` only when a basename (non-`/`-containing) argument is given (`installed.rs:416`) |
| `list_preserved_libs` | `preserved_libs` — direct (`installed.rs:457-459`) |
| `best_visible` (`installed`) | `categories`, `category_entries`, `category_generation`, `aux_get` — via `installed_matches`, `installed_license_accepted` (`vdb_aux_get(LICENSE, USE)`), `installed_entry_satisfies_use` (`vdb_aux_get(IUSE, USE)`) |
| `mass_best_visible` (`installed`) | same as `best_visible` (`installed`), per atom |

Union reached: `categories`, `category_entries`, `category_generation`,
`has_entry`, `aux_get`, `read_file`, `read_file_all`, `owners`,
`preserved_libs`.

Against the plan's expected set
(`entries`, `categories`, `category_entries`, `has_entry`, `aux_get`,
`read_file`, `owners`, `preserved_libs`, `generation`, `kind`):
confirmed 7 of 10; **not reached by any of the nine: `entries`,
`generation`, `kind`** (their only callers are `all_installed_packages`,
the `libc_provider_cps`/generation-fingerprint memos, and
`indexed_reverse_dependents` — none on the nine commands' paths);
**additionally reached but not expected: `category_generation`** (via
`installed_candidates` memo validation) **and `read_file_all`** (via
`owners`' basename branch).

No STOP: every reached method is a single read-only request (bounded
`aux_get`/`has_entry`/`read_file`/`owners`/`preserved_libs` and small
listings); nothing needs `snapshot`, nobody uses `generation` as a cache
key on these paths, and no write method is reachable. The plan's worry
(S2a finds a method that cannot be answered read-only over one request)
does not materialise.
