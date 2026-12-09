# Research S0 — #1025 `--remote-list-installed` (read-only)

Branch `backlog/1022-1028-ponte`, tree at `d711ec83` + batch work. All paths relative to `/home/vivo/repo/PORTUALE/portuale` unless noted. No file was modified.

## 1. What `VdbShadow` / `load_vdb_shadow` carry, and how they read the client

- `crates/portuale/src/remote/binpkg_flow.rs:19-21`: `struct VdbShadow { owners: HashMap<String, (String, String)> }` — per **path**, the owning `(category, pf)`. Nothing else: no slot, no repository, no `BUILD_TIME`, no full package list (only packages that own an `obj`/`sym` path appear, and only as a `(cat, pf)` pair on the path entry).
- `binpkg_flow.rs:23-32` (`contents_owned_paths`): parses one VDB `CONTENTS` text into `obj`/`sym` paths (`dir` lines never gate).
- `binpkg_flow.rs:46-65` (`from_db(&dyn InstalledDb)`): for each `entries()` key reads **only** the file `CONTENTS` (`read_file(&key, "CONTENTS")`, `:52`), skips `-MERGING-` entries implicitly (never listed, see `portage-vdb` below). First owner of a path wins (`:59-62`).
- `binpkg_flow.rs:38-40` (`VdbShadow::load`): `<dir>/<cat>/<pf>/CONTENTS` two-level walk via `portage_vdb::FilesDb::open_vdb_dir`.
- `binpkg_flow.rs:129-143` (`load_vdb_shadow`): `ConfigPlacement::Server(path)` → direct read, **0 ssh calls** (`:134`); `Client(path)` → **one** `pull_dir(ctx, control, path, &tmp)` (`:139-141`), then `VdbShadow::load(&tmp)`. Header comment `binpkg_flow.rs:10-11` states the contract: "pulled once at plan start".
- `pull_dir` is exactly one ssh call: `crates/portuale/src/remote/ssh.rs:218-236` runs a single `run_raw_command` (`tar -c -C <remote_dir> .`, `ssh.rs:226-236`) piped into one local `tar -x`. One spawned ssh process = one multiplexed round trip (the TCP connection itself is shared via `ControlMaster`, `remote/mod.rs:5-11` doc).
- Consequence for the entry's "one round trip" demand: the planned reader must do all per-package field reads **after** that single pull (or inside a single `run_script_stdin` script, `ssh.rs:145-180`, also one spawn). `VdbShadow` as-is does **not** carry the listing fields; the code must be extended (new reads via the already-pulled `InstalledDb`, or one shell script printing one line per package — see §5 and OWNER QUESTION).

## 2. Which VDB files give the fields; confirmation on this host

Directory identity `<cat>/<pf>`:

- `crates/portage-vdb/src/lib.rs:147-150` (`entry_path`): `vdb.join(category).join(pf)`; `lib.rs:160-169` (`entries`, `categories`, `category_entries` listing order); `crates/portage-vdb/src/files.rs:50-55` (`open_vdb_dir`); `files.rs:451,486,506`: in-progress `-MERGING-<pf>` entries are never installed/listed.
- Host check: `/var/db/pkg/acct-group/adm-0-r3/` exists, i.e. `<cat>=acct-group`, `<pf>=adm-0-r3` from the directory name alone (plus `CATEGORY`/`PF` files inside as cross-check).

Field files (one file per package dir), all confirmed by `cat` on `/var/db/pkg/acct-group/adm-0-r3/` just now:

| Field | VDB file | Host content | Portage citation |
|---|---|---|---|
| `SLOT` (`slot` or `slot/subslot`) | `SLOT` | `0` | `3rdparty/portage/lib/portage/versions.py:448-454`: `slot.split("/")` → `slot`/`sub_slot` (EAPI slot-operator form); `dbapi/vartree.py:79-105` lists `SLOT` in the served field set (`:101`) |
| `repository` | `repository` | `gentoo` | `dbapi/vartree.py:103` (`"repository"` in `_METADATA_FILE_FIELDS`); `package/ebuild/config.py:2408` reads `metadata.get("repository")` |
| `BUILD_TIME` | `BUILD_TIME` | `1778884578` (epoch seconds) | `package/ebuild/doebuild.py:2762-2768` writes `int(time.time())` to `<build_info_dir>/BUILD_TIME`; `dbapi/vartree.py:83` and `dbapi/bintree.py:76,98,540,596` list/consume `BUILD_TIME` |
| (cross-checks) | `CATEGORY` / `PF` | `acct-group` / `adm-0-r3` | same per-file layout; `portage-vdb` `EntryKey{category, pf}` |

Full host listing (`ls`): `BINPKGMD5 BUILD_ID BUILD_TIME CATEGORY CBUILD CFLAGS CHOST CONTENTS COUNTER CXXFLAGS DEFINED_PHASES DESCRIPTION EAPI FEATURES INHERITED INSTALL_MASK IUSE IUSE_EFFECTIVE KEYWORDS LDFLAGS PF REPO_REVISIONS SIZE SLOT USE adm-0-r3.ebuild environment.bz2 repository`. Absent here: no `subslot` in `SLOT` (plain `0`), so the reader must render `"0"` (or `"0/0"` — OWNER QUESTION; runbook T example shows `"slot":"0/1"`, i.e. preserve the raw file text including any `/subslot`).

## 3. Where a new `--remote-*` option is declared; refusal mechanism to copy

Declaration — two places, both required:

- `crates/portuale/src/mrg.rs:74` (`OPTIONS` table); remote block `mrg.rs:889-1111`: `remote_hostname` (`:893-902`), `remote_user`, `remote_port`, `remote_key_file`, `remote_timeout`, `remote_ssh_args`, `remote_strict_host_key_checking` (choices `accept-new|yes|no`, `:954-962`), `remote_max_clock_skew`, `remote_root`, `remote_workdir`, `remote_transport` (choices `ssh|local`, `:993-1002`), `remote_binpkg` (`:1003-1012`, `Kind::Value`), `remote_config_protect`, `remote_config_protect_mask`, `remote_etc_portage` (`:1033-...`), `remote_vdb` (`:1043-...`), `remote_edb`, `remote_ledger_dir`, `remote_require_ledger_match` (Flag), `remote_portuale_binary`, `remote_portuale_dir`. New flag goes here: `Opt { id: "remote_list_installed", long: "--remote-list-installed", kind: Kind::Flag, … }`.
- `crates/portuale/src/remote/mod.rs:252-275` (`REMOTE_OPTION_IDS`, OPTIONS-table order): every `remote_*` id except `remote_hostname`; `check_remote` (`mod.rs:292-300`) refuses any listed id without `--remote-hostname` (`--<long> requires --remote-hostname`). The new id **must** be added here or the option silently does nothing in local mode.

Refusal guards to copy (all `eprintln!` + `ExitCode::from(2)`, usage-error convention; clap-level errors also exit 2, `mrg.rs:1523-1527`):

- `--remote-binpkg` + atoms: `crates/portuale/src/remote/plan.rs:11-15` (`mrg: --remote-binpkg cannot be combined with target atoms`).
- Action + `--remote-hostname`: `plan.rs:77-82` via `mrg::action_selected` (`mrg.rs:1198-1203`, over `ACTION_IDS`, `mrg.rs:56-70`) → `mrg: --remote-hostname cannot be combined with --<action> (remote runs install, not actions)`.
- `--getbinpkgonly` enforcement: `plan.rs:67-70` (exit 2, names the flag); `--buildpkgonly` refused with remote: `plan.rs:71-76`.
- `--json` gate: `mrg.rs:1464-1471` refuses `--json` except with `--check-world`/`--plan-world`/preflight-only; preflight-only shape `mrg.rs:1437-1442` (hostname + no atoms + no `remote_binpkg` + no `--pretend`). Owner decision 2026-12-08 (runbook §4 item 5): `--remote-list-installed` alone always prints JSON, **no `--json` needed** — so the new branch in `run_remote_cli` (`plan.rs:9-26`) must emit JSON without touching the `mrg.rs:1464` gate, and its refusals (atoms / `--remote-binpkg` / actions) mirror the `plan.rs:11-15` + `plan.rs:67-82` message shapes, each naming the combination and exiting 2.

## 4. How `--remote-vdb=server:<path>` is read (reuse for the server-side tree)

- Parse: `ConfigPlacement::parse` (`remote/mod.rs:123-131`, `server:<path>|client:<path>`), wired for `--remote-vdb` at `mod.rs:339-342` (default `client:<root>/var/db/pkg`); `--remote-edb` deliberately `server:`-only (`mod.rs:343-356`).
- Read: `load_vdb_shadow` `binpkg_flow.rs:129-143` — `Server(path)` arm (`:133-134`) reads the tree directly off the server filesystem (`VdbShadow::load` → `FilesDb::open_vdb_dir`, `files.rs:50-55`) with zero ssh traffic; stateless-merge note printed at `plan.rs:220-223`.
- So the `--remote-vdb=server:<tmp>` test case reuses the identical path: point `ConfigPlacement::Server` at the scratch tree and run the same `InstalledDb` reads (`entries` + `read_file`/`aux_get`, `portage-vdb/src/lib.rs:160-199`). No new transport code needed for the server-side case.

## 5. Cost on a 300-package client

- Planned read (client placement): **1 ssh call** — the single `pull_dir` (`ssh.rs:226-236`, one `run_raw_command` spawn); all 300 × (`SLOT`, `repository`, `BUILD_TIME`) reads then happen locally via `FilesDb`. Server placement: **0 ssh calls**. A one-script alternative (single `bash -s` loop over 300 dirs via `run_script_stdin`, `ssh.rs:145-180`) is likewise 1 spawn. Either design meets "one round trip"; per-package ssh (300 spawns) would violate the entry and must not be written.
- How a test proves "1": **no hook exists today**. `grep -rn 'AtomicUsize|call_count|counting' crates/portuale/src/remote/tests/` returns nothing; the local transport (`ssh.rs:151-170`) spawns one local `bash -s` per `run_script_stdin` call and one local command per `run_raw_command`, but neither counts. A counting assertion needs a test-only counter in `ssh.rs` (file **not** in the item's list) or an `ssh`-on-`PATH` wrapper (works only for the `Ssh` transport, not `local`). → OWNER QUESTION.

## 6. Class interaction (#1022 N4) — decided from the code

Today's passing word set (`crates/portuale-agent-proto/src/validate.rs`):

- Admitted longs: `MRG_OPTIONS`, `validate.rs:589-700` = `--getbinpkgonly` + 19 `remote_*` longs (`--remote-hostname`, `--remote-user`, `--remote-port`, `--remote-key-file`, `--remote-timeout`, `--remote-ssh-args`, `--remote-strict-host-key-checking`, `--remote-max-clock-skew`, `--remote-root`, `--remote-workdir`, `--remote-transport`, `--remote-binpkg`, `--remote-config-protect`, `--remote-config-protect-mask`, `--remote-etc-portage`, `--remote-vdb`, `--remote-edb`, `--remote-ledger-dir`, `--remote-require-ledger-match`, `--remote-portuale-binary`, `--remote-portuale-dir`). `--remote-list-installed` is absent → today refused `REASON_NOT_ALLOWED` (`validate_mrg`, `:734-737`). Pinned-set test required by runbook item 4 will fail until the table gains the row.
- `mrg --remote-hostname=H --remote-list-installed` (no `--getbinpkgonly`) is refused at index 0 with `needs --getbinpkgonly` (`validate.rs:776-782`, `REASON_GETBINPKGONLY` `:204`).
- Positionals: allowed iff atom-or-set for `JobClass::Mrg` (`check_positional`, `:430-437`; `Mrg` shares the `Update` arm). The listing takes no atoms (entry: refused with atoms), so the validator must refuse positionals when the flag is present — a per-flag rule, since the class arm alone admits them.
- `user_extra` (words the user typed after the agent's): cannot carry `MRG_CHANGES_COMMAND` words (`:702-710`: `--remote-hostname`, `--remote-transport`, `--remote-binpkg`, `--vdb-backend`, `--vdb-path`, `--future-options`) else `changes the command` (`:729-733`).
- Program words: `split_program` (`crates/portuale-agent/src/auth.rs:307-329`) admits `mrg` (`:320-321`) and `portuale mrg` (`:322-326`) from `bin_dir`, like `emerge`.

Recommendation: **(b) — class gains an exception for `--remote-list-installed`**. Reasoning from the code: the `--getbinpkgonly` requirement exists to force binary-only *install* resolve (`plan.rs:67-70`; validator `:776-782`); the listing installs nothing, writes no ledger/`PKGDIR`/client state (runbook item-5 checklist: "reads only"), so forcing an install-semantics flag onto a read is dishonest and would thread a meaningless flag through `run_remote_cli`. (a) is cheaper but semantically wrong; (c) surrenders ponte usability for a read-only query. Concretely: add the flag row to `MRG_OPTIONS`, require `--remote-hostname`, refuse positionals + `--remote-binpkg` + actions with it, add `--remote-list-installed` to `MRG_CHANGES_COMMAND` (it changes what runs — read vs install — same reason `--remote-binpkg` is listed, `:702-710`), keep the pinned-set test listing the new long.

## 7. Phantom doc rows — confirmed

- `grep -n 'remote-keep-workdir|remote-jobs' docs/remote-merge.md` → `:285` (prose: "removed per unit unless `--remote-keep-workdir`"), `:368` (table row `--remote-keep-workdir` Flag), `:376` (table row `--remote-jobs` Value `1`), plus `:461` ("when `--remote-jobs` grows") and `:546` ("`--remote-jobs` still sequential (knob reserved)").
- `grep -n 'remote-keep-workdir|remote-jobs|remote_keep|remote_jobs' crates/portuale/src/mrg.rs` → **no matches**: neither exists in `OPTIONS`. Advertised but unimplemented — phantom.
- #1025's docs step (runbook item 5: "The option-table entry, `docs/remote-merge.md` (a short section…)") edits exactly the option-table area (`docs/remote-merge.md:353-386`), so it is the right place to delete rows `:368` and `:376` and fix the `:285` prose. `:461`/`:546` are historical prose, not table rows — decide keep-vs-delete there (suggest: leave `:546` slice-history note, reword `:461` to not imply a flag).

## OWNER QUESTION

1. Reader implementation: extend `VdbShadow::from_db`-style `InstalledDb` reads (`entries` + `read_file`/`aux_get` for `SLOT`/`repository`/`BUILD_TIME`) over the once-pulled tree, or one client-side shell script (`run_script_stdin`, one spawn) printing one line per package? The former reuses `load_vdb_shadow`/`pull_dir` untouched; the latter adds a script but keeps field parsing in one place. (Code-conventions: reuse existing parsers either way.)
2. Counting hook for the "1 connection" test: `ssh.rs` is outside the item's file list (`binpkg_flow.rs`, `mrg.rs`, `plan.rs`). May the implementation add a `#[cfg(test)]` call counter in `ssh.rs`, or should the test count differently (e.g. `Ssh` transport with a wrapper `ssh` on `PATH`)?
3. Missing-field rendering: `portage-vdb` `aux_get` serves invalid `SLOT` as `"0"` and missing fields as `""` (`portage-vdb/src/lib.rs:181-185`). Runbook T pins `"repository":null` when missing and `"slot":"0/1"` from raw text. Confirm: missing `SLOT` → `"0"` (never null)? missing `BUILD_TIME` → `null` (not `0`)?

`LLM/evidence/02.1022-1028/1025/research.md`

## Manager decisions 2026-12-08 (gate the phase-T tests)

1. Reader: extend `InstalledDb` reads (`entries` + `read_file`/`aux_get`) over
   the once-pulled tree (reuses `load_vdb_shadow`/`pull_dir` untouched).
   No new client-side script.
2. Counting hook: AUTHORIZED — one `#[cfg(test)]` call counter in
   `crates/portuale/src/remote/ssh.rs` (test-only, file list extended by this
   decision). The "1 connection" test asserts the counter.
3. Missing fields: missing `SLOT` → `"0"`; missing `repository` → `null`;
   missing/unparseable `BUILD_TIME` → `null`.
4. Agent class: option (b) — `MRG_OPTIONS` gains `--remote-list-installed`;
   `--remote-hostname` required with it; positionals, `--remote-binpkg` and
   actions refused with it; `--remote-list-installed` added to
   `MRG_CHANGES_COMMAND`; the #1022 pinned-set test is extended with the new
   long. File list extended: `crates/portuale-agent-proto/src/validate.rs`
   (+ its tests). `--getbinpkgonly` NOT required with the listing flag.
5. Phantom rows `--remote-keep-workdir` (`:368`) and `--remote-jobs` (`:376`)
   deleted in #1025's docs step; `:285` prose fixed; `:461` reworded to not
   imply a flag; `:546` slice-history left.

## Manager answers to phase-T OWNER QUESTIONs (2026-12-08, before phase C)

1. Pin order: CONFIRMED — `MRG_OPTIONS` row goes last in the remote block
   (after `--remote-portuale-dir`); add the long to `MRG_CHANGES_COMMAND`.
2. Listing + `--getbinpkgonly`: ACCEPT (unnecessary, not forbidden).
3. Refusal strings CONFIRMED as written (mirror `plan.rs` shapes, exit 2):
   `mrg: --remote-list-installed cannot be combined with target atoms`,
   `... with --remote-binpkg`, `... with --status (remote runs install,
   not actions)`.
4. `serde_json` moves to `[dependencies]` for the production JSON printer
   (Cargo.toml edit authorized — mechanical consequence of the decision that
   the listing always prints JSON).
