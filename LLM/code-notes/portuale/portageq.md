# crates/portuale/src/portageq.rs
The commands of Portage's `bin/portageq` over the installed-package database, the repository config and the resolved config stack.

## module
- Feature feat#157, backlog #305 S6.2 (`has_version`, `best_version`), #862 (every other command). Portage's `bin/portageq` is a Python program that reads `var/db/pkg` directly, so on a database-backed ROOT it cannot see the installed packages; this applet answers the same questions from the database behind `portage_vdb`. Every user-facing command of `bin/portageq` is dispatched (`every_portageq_command_is_dispatched`), `pquery` included (its `--repo` option is #953).
- Behaviour contract: `LLM/evidence/305-s6-portageq.md` ("Rules the native implementation must follow", rules 1-10), taken from Portage's `bin/portageq:80-203` and `:1408-1425`. Design: `docs/vdb_to_db.md` §10.
- Matching reuses the resolver's own installed-package matcher (`portage_repo::best_installed_match`, the `best_installed_matching` core); there is no second matcher here. Matching details: slot, sub-slot, version operators, `::repo`, USE deps against the installed `USE`.
- Backend wiring: `PORTUALE_VDB_ROOT` (also exported by `mrg`) names the ROOT the database belongs to; the database is registered only for that root (`has_version -b` asks about BROOT `/` while ROOT is a chroot, and that other root keeps the files layout). Without `PORTUALE_VDB_ROOT` the database is used for whatever <eroot> is given (a hand-set environment names the backend explicitly).
- redb (S6.3, owner question Q5): Portage's `ebuild-ipc` pattern (`vdb_ipc.rs`). When the backend is redb, the <eroot> is the database's root and `PORTUALE_VDB_IPC` is set, every installed-package lookup goes to the parent: the match (`best_installed_match`) and `dep_expand`'s category lookup. Everything else -- rules 1-10, the strict parse, the EAPI QA notice, USE-conditional evaluation, the implicit IUSE from the config, the output and exit codes -- stays here, in one place for every backend. A pipe that cannot be reached, or an `err` reply, is exit 4 (never 1: that would read as "not installed"). The parent answers from its last committed state: during `pkg_preinst` the old instance, until the new one is published. Files and sqlite never use the pipe (they open the database directly, read-only); redb without the variable keeps S5.4's behaviour except for the S3 pointer: it reads directly when nobody holds the file, follows `<redb path>.ipc` under the trust rules when somebody does (see `installed.md` `fn open_redb_readonly`), and only then exits 4 naming the missing variable.

## command families
- Where each command lives, with the `bin/portageq` definition it follows (line numbers of Portage 3.0.83): `has_version` :122 and `best_version` :167 (`run_query` here); installed database, `installed.rs`: `mass_best_version` :206, `metadata` :252, `contents` :283, `owners` :309, `match` :638, `expand_virtual` :687, `list_preserved_libs` :1047; visibility, `visible.rs`: `best_visible` :504, `mass_best_visible` :595, `all_best_visible` :620; configuration, `config.rs`: `is_protected` :390, `filter_protected` :441, `vdb_path` :722, `gentoo_mirrors` :734, `config_protect` :784, `config_protect_mask` :792, `pkgdir` :815, `distdir` :823, `colormap` :831, `envvar` :839; repositories, `repos.rs`: `repositories_configuration` :744 and `repos_config` :760, `portdir` :769, `portdir_overlay` :800, `get_repos` :886, `master_repositories` :905 and `master_repos` :928, `get_repo_path` :938, `available_eclasses` :958, `eclass_path` :980, `license_path` :1010; observability, `jobs.rs` and `monitor.rs`: `jobs` :222.
- Each family's file has its own code note under `LLM/code-notes/portuale/portageq/`, with the decisions (owner answers, Portage quirks not copied) that the comments leave out.

## const COMMANDS
- Backlog #862 S0. The 35 user-facing commands are the module-level `def`s of `bin/portageq` taking `argv`, `_argv` or `pquery`'s parsed options, minus `usage` and `main` (`portageq:1276-1293` builds the list by introspection; the accidental ones, `signal_interrupt`, `debug_signal`, `uses_configroot`, are not copied). `uses_eroot` rows check that the first argument is a directory when one follows the command (`portageq:1468-1475`); `envvar`, `jobs`, `vdb_path`, `gentoo_mirrors`, `portdir`, `portdir_overlay`, `config_protect`, `config_protect_mask`, `pkgdir`, `distdir`, `colormap`, `pquery` take no `<eroot>`.
- `uses_configroot` (`portageq:1495-1502`): the six repo commands `get_repos`, `master_repositories`, `master_repos`, `get_repo_path`, `repositories_configuration`, `repos_config` read the repos.conf of their `<eroot>` argument, not `PORTAGE_CONFIGROOT`. `available_eclasses`, `eclass_path`, `license_path` do not.
- `--version` prints `portuale <version> (portageq-compatible)`, not Portage's text (owner question, safe default taken). An unknown name is `unknown command: <name> (see --help)`, rc 1 -- except a first word that parses as an atom, which runs `pquery` (Portage's `cmd is None` fallback; `pquery.rs`).
- Tests in `portageq/tests/mod.rs` (module `command_tests`) build scratch roots (`scratch`, `mini_tree`) instead of editing the shared fixtures: a CONTENTS or a preserved-libs registry in the shared root would change every `--pretend` notice. No pmtest half.

## const EX_INTERNAL
- `phase-helpers.sh` reports it as `unexpected portageq exit code`.

## const USAGE
- Backlog #1437. `--help` lists each command with its argument signature and the pquery options; `-h`/`--help` anywhere in argv prints it and exits 0 before dispatch, like Portage's `parse_known_args` (`bin/portageq:1426-1445`). `pquery --help` therefore prints usage instead of becoming an atom. The text is portuale's own (the owner decision on `--version` style), not a copy of Portage's docstrings.

## fn dep_expand_with
- Backlog #1411. Extracted the bare-name expansion from `dep_expand` so `match` (installed categories) and `best_visible` (per pkgtype: installed vardb, repo candidates, binary index, Portage `cpv_expand`) can reuse the same Portage `dep_expand.py` replacement rule without a second implementation. The lookup closure returns the categories holding the bare package name; `None`/empty keeps `null/<pn>` so the query matches nothing.

## fn run_query
- Rule 1 (insufficient parameters), rule 3 (strictness), rule 4 (strict invalid atom), rule 5 (QA notice), rule 2 (USE-conditional evaluation), rule 6 (`dep_expand` fall-through), rule 7 (matcher), rule 8 (`has_version` exit), rule 9 (`best_version` output) -- see the evidence doc.
- The <eroot>-is-a-directory check moved to `check_eroot`, run from the dispatch table (Portage's `uses_eroot`, portageq:1469-1475).

## fn setup_backend
- Backlog #318: follows make.conf's `PORTUALE_VDB_BACKEND` / `PORTUALE_VDB_PATH`, as the applets do, so every tool reads the database `emerge` writes; phases never pay for config resolution when a value is exported.

## fn eapi_number
- Portage `_get_eapi_attrs` (eapi.py:48) returns the permissive set for a missing/unsupported EAPI.

## fn eapi_has_repo_deps
- False for every numbered EAPI, true for the permissive set.

## fn eapi_violation
- EAPI-aware atom validation (Portage `Atom(..., eapi=)`): ports the error Portage's `Atom(raw, allow_repo=..., eapi=eapi)` raises (dep/__init__.py:2090-2150). Pre-EAPI-5 slot grammar rejects the atom outright in Portage (`InvalidAtom(self._string)`).

## fn eqawarn
- QA notices: Portage `elog("eqawarn", ...)` (`elog("eqawarn", lines)`, portageq:1408-1425). Portage's portageq runs `bash -c "source '$PORTAGE_BIN_PATH/isolated-functions.sh' ; eqawarn '<line>' ; ..."`, so the notice goes through the ebuild's own elog machinery (log file, `PORTAGE_ELOG_*`). Do the same when `PORTAGE_BIN_PATH` names a directory holding `isolated-functions.sh`. Otherwise (no phase environment) print ` * <line>` on stderr. The plain-text ` * <line>` on stderr is the plain-text form of `eqawarn`'s output.

## fn dep_expand
- Ports `portage/dbapi/dep_expand.py` (the fall-through path) and `cpv_expand`: what `vardb.match()` does to a string the strict `Atom()` parse rejected: a missing `=` prefix is allowed (`cat/pkg-1.0`), a bare name expands to the one installed category, none installed leaves `null/<pn>` which matches nothing.
- Rule 6's divergence: Portage's `best_version` dies with a traceback on an invalid atom; same exit code here with the ERROR line instead.
- `AmbiguousPackageName` is uncaught under Portage too (exit 1).

## tests
- Each test's expected value comes from Portage, per the evidence captures in `LLM/evidence/305-s6-portageq.md`: `found_and_not_found` (captures 1, 2), `versioned_atoms` (3), `slot_atoms` (4), `repo_atoms` (14), `use_deps_against_installed_use` (5, 6), `use_conditionals_follow_the_environment_use` (7, 8), `strict_invalid_atom_exits_2` (10), `best_version_prints_the_highest_match` (11, 13), `best_version_no_match_prints_an_empty_line` (12), `insufficient_parameters` (15), `non_strict_bare_names_expand` (9). The rule number in each docstring is the pin to the contract's rules 1-10.
- The two sqlite/files backends must agree (S6.2 acceptance).
- `use_deps_against_installed_use`: Portage `_match_use`; the dropped conditional's flag must still be installed `IUSE` because Portage checks the unevaluated atom's `.required`.
- `strict_eapi_only_invalid_warns_and_still_matches` (rules 3 and 5): strict, the atom parses without an EAPI but is invalid for `EAPI`: a QA notice, and the atom still matches. With no `PORTAGE_BIN_PATH` the notice is ` * QA Notice: ...` on stderr.
- `non_strict_bare_names_expand`: Portage `dep_expand` / `cpv_expand`.
- `unknown_command_and_bad_eroot`: Portage's `Not a directory` usage error.
- `matches_portageq_on_the_fixture_root`: compares against Portage's own `bin/portageq` from the `3rdparty/portage` checkout.
