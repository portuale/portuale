# Backlog 912 — sestante `equery files -f conf`

Date: 2026-12-03
Repos: `portuale` @ `sestante/backlog-882-921` (worktree
`.worktrees/sestante/backlog-882-921/portuale`), `pmtest` @ same branch
(unmodified; nothing in the contract suite drives sestante).
No commit made, per the task brief.

## Premise check

Backlog 912 and plan `09.872` §4 R4 both say the rule is `obj` rows under
`CONFIG_PROTECT` minus `CONFIG_PROTECT_MASK` and that it needs the settings
layer, not just the VDB. Confirmed in the installed source, and the settings
layer turned out to be reachable read-only through an existing seam
(`useflags::profile_config`), so the "STOP with NEEDS_CONTEXT" branch was not
taken and no new layer was built.

## Grounding — gentoolkit 0.8.2

Installed source read (not guessed):
`/usr/lib/python3.14/site-packages/gentoolkit/equery/files.py`, host package
`app-portage/gentoolkit-0.8.2` (`equery --version` → `equery (0.8.2)`).

- `files.py:195-208` `filter_by_conf` — exact rule:
  - `conf_path = portage.settings["CONFIG_PROTECT"].split()`, each entry
    `os.path.normpath`ed into a tuple;
  - `conf_mask_path` likewise from `CONFIG_PROTECT_MASK`;
  - a row is kept iff `contents[path][0] == "obj"` **and**
    `path.startswith(conf_path)` **and not** `path.startswith(conf_mask_path)`.
  - `str.startswith(tuple)` is a raw string-prefix test: no path-component
    boundary (`/etc` also matches `/etcfoo`) and no glob; a mask prefix wins.
  - Only `obj` rows: `sym`, `dir`, `fif`, `dev` never match even inside a
    protected tree.
- `files.py:247-248` — the conf rule's result is merged into the same dict as
  the other rules, so `-f obj,conf` is a union (here "all objs").
- `files.py:308-310` — `--tree` sets `type_filter = None`, so every filter is
  dropped in tree mode (text only; the original has no JSON).
- `files.py:40-52` `FILTER_RULES`, `:287-293` short/long opts confirm `conf`
  is a first-class rule of `-f`, not a separate flag.
- Defaults come from Portage's `cnf/make.globals`: this repo's vendored copy
  has `CONFIG_PROTECT="/etc"` and `CONFIG_PROTECT_MASK="/etc/env.d"` at
  `cnf/make.globals:134-135`.

## The settings seam (read-only, existing)

- `crates/sestante/src/applets/equery/files.rs` calls
  `crate::applets::useflags::profile_config(root)` — the same seam already used
  by `equery vis`, `euse`, `eclean`, `enalyze`, `qwhich` and the emaint
  helpers.
- That calls `portage_profile::resolve_config` (`resolve/mod.rs:37`), which
  folds, in Portage order, the embedded `make.globals`
  (`resolve/scalar_layers.rs:154-181`), the profile chain
  (`:183-224`), `make.conf` (`:310+`) and the calling environment
  (`resolve/mod.rs:106` → `apply_env_layer`, which stacks
  `CONFIG_PROTECT`/`CONFIG_PROTECT_MASK` last, `env_layer.rs:152-160`).
- The lists are read with `Config::resolved_incremental` (`config.rs:350-360`)
  over the tracked `INCREMENTALS` (`incrementals.rs:8-14`), so `-*` clears and
  `-tok` removes, as Portage does.
- Read-only: `--root` is passed as both `config_root` and `eroot`; the code
  only reads files. Nothing writes to the VDB, configroot or host.

## Red → green

Red: two new integration tests in `crates/sestante/tests/equery_files.rs`
failed with exit 2 (the old "not implemented yet" answer); the old assertion
that pinned that behaviour was dropped from
`bad_rule_conf_and_missing_package` (renamed `bad_rule_and_missing_package`).

Green: `files.rs` now resolves the live lists once per run and filters rows in
`fits`. Docstrings cite `gentoolkit 0.8.2, equery/files.py:195-208` (and
`:308-310` for the tree case).

## Files changed

Product (`portuale`):

- `crates/sestante/src/applets/equery/files.rs`
  - `ConfPaths` + `ConfPaths::under`: reads `CONFIG_PROTECT` /
    `CONFIG_PROTECT_MASK` through `profile_config`, `normpath`s each entry,
    `covers()` implements the protect-and-not-mask prefix test.
  - `normpath`: POSIX lexical normaliser (repeated `/`, `.`, `..`, trailing
    `/`); needed because a `/srv/cfg/` protect entry must become `/srv/cfg`
    for the prefix test, matching `os.path.normpath`.
  - `tree_wins`: `--tree` in text output, shared by `run` and `show` (JSON
    keeps filters).
  - `Filters` struct + `fits(rule, line, &Filters)`: the three non-row inputs
    (`holders`, `$PATH`, `ConfPaths`) travel together, so the signature stays
    three arguments.
  - `Job.conf: Option<ConfPaths>`; built only when the `conf` rule can apply.
  - Removed the `-f conf` refusal.
- `crates/sestante/src/applets/equery/mod.rs`: removed the now-unused
  `todo()` helper (its only caller was the `conf` refusal). The `Eq::verbose`
  hunk in this file is pre-existing uncommitted work, not part of this slice.
- `crates/sestante/tests/equery_files.rs`: `conf_root` fixture (a repo so the
  cascade loads, `make.conf` with protect/mask additions, one package with
  rows inside, outside and masked), plus
  `conf_filter_is_obj_under_protect_minus_mask`,
  `conf_filter_follows_incremental_clearing`, and unit tests for `normpath`
  and `covers`.

Docs: `LLM/code-notes/sestante/applets/equery/files.md` rewritten for the new
symbols and the exact rule; `LLM/code-notes/sestante/applets/equery/mod.md`
lost the `## fn todo` section. `python3 LLM/tools/code_notes_index.py --check`
says the INDEX is up to date.

## Verification

- `cargo fmt --check` — clean.
- `cargo clippy --release --all-targets` (whole workspace) — finished with 0
  warnings (`/tmp/opencode/sestante912-clippy.log`).
- `cargo test --release -p sestante --test equery_files --lib` — 14/14
  integration + 168/168 lib.
- Full `cargo test --release -p sestante` — every suite green (no failures).
- Host parity probe (read-only, `equery files -f conf` on `/`, gentoolkit
  0.8.2 vs `target/release/sestante`) — byte-identical output for
  `sys-apps/baselayout`, `app-admin/eselect`, `net-misc/openssh`,
  `app-shells/bash`, `app-misc/ca-certificates`,
  `app-alternatives/lex`, `app-portage/gentoolkit`, `app-office/libreoffice`.
  The last group exercises masking: `/etc/env.d/98ca-certificates`,
  `/etc/env.d/99gentoolkit-env` and `/etc/revdep-rebuild/99revdep-rebuild`
  are excluded on both sides (the host mask even carries a trailing-slash
  `/etc/php/.../ext-active/` entry, which `normpath` folds).

## Concerns / leftovers for the coordinator

1. `LLM/what-this-proves.md:740` still lists `files -f conf` among residues
   #909–#914. I did not edit it (task said code note only, no backlog/plan
   edits); the close-out scribe should update it.
2. Intentional parity quirks, documented in the code note: raw string-prefix
   matching (`/etc` matches `/etcfoo`), and an unreadable/unanchorable
   configuration (no repository for `find_repos`) protects nothing, whereas
   gentoolkit always has `portage.settings`. On a real root both are
   identical, as the probe above shows.
3. `-f conf` previously exited 2; it now exits 0 with rows. Any pinned output
   outside this repo that expected the refusal would need a repin; nothing in
   `pmtest` drives sestante.

Status: DONE
