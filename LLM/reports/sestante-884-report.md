# Backlog 884 — sestante test docstrings must name the behaviour source

Date: 2026-12-03
Repos: `portuale` @ `sestante/backlog-882-921`; `pmtest` untouched (no
contract-suite change: nothing there drives sestante).
Scope: documentation only. No product code, no fixture, no backlog file and no
plan was edited, and no merge-path code was touched.

## 0. Scope decision

Backlog 884 says "the S0–S5 tests in `crates/sestante/tests/`", while the task's
step 1 says "every test in `crates/sestante/tests/`". Those differ by about 400
tests in 41 later-slice files (catalyst, emaint, gemato, equery tree, …). Asked
the owner; the answer was the backlog entry's scope plus the new file:

- `tests/applets.rs` — the S0–S3 test file (plan §3 table)
- `tests/qlop.rs`, `tests/genlop.rs` — S4
- `tests/host.rs` — S5
- `tests/q_version.rs` — the new #882 file, named in the brief

Later-slice test files were left untouched. 58 tests in these five files; 48
lacked a behaviour source before this slice.

## 1. Audit before the change

Per test, "has a source" means a preceding `///` that names the original (with
its version) or the plan/charter/code-note decision. `genlop.rs` already cited
genlop 0.30.12 in 10 tests; the rest did not.

| File | Tests | Lacked a source | State before |
|---|---:|---:|---|
| `tests/applets.rs` | 19 | 19 | no per-test docstrings at all |
| `tests/qlop.rs` | 8 | 8 | no per-test docstrings at all |
| `tests/genlop.rs` | 27 | 17 | 13 with no doc; 4 with a doc but no source; 10 already cited genlop 0.30.12 |
| `tests/host.rs` | 1 | 1 | one `//` why-comment, no source |
| `tests/q_version.rs` | 3 | 3 | module doc had the source, no per-test doc |
| **Total** | **58** | **48** | |

No test had to be left uncited: every behaviour in these five files is grounded
in the tree or in the original's source. There is no OWNER QUESTION.

## 2. Sources used

- portage-utils **0.97.1**: `/var/cache/distfiles/portage-utils-0.97.1.tar.xz`,
  extracted read-only to `/tmp/opencode/sestante-884/src` (removed below).
  Line numbers below are from that tarball. The host binaries are the same
  version (`qlist --version` → `portage-utils-0.97.1`).
- genlop **0.30.12**: `/var/cache/distfiles/genlop-0.30.12.tar.xz`, same
  extraction. Host `/usr/bin/genlop` is 0.30.12.
- Sestante-only behaviour (`--json`, `--vdb`/`--root`, multicall dispatch,
  read-only proof, `--host`, `--date`): plan
  `LLM/09.857-sestante-multicall.opus.md` §1–§4 and the per-applet code notes
  under `LLM/code-notes/sestante/`, never invented.
- Exit-code and refusal differences: plan §2 (usage/I/O is 2) and the code
  notes named in the docstring.

## 3. Files changed

All paths below are relative to the worktree root.

### `crates/sestante/tests/applets.rs`

Module doc now says the q* behaviour comes from portage-utils 0.97.1 and the
VDB format, with sestante-only options from plan §1–§3. Added one `///` to each
of the 19 tests, naming the exact source:

- `qlist_lists_installed_packages_and_their_files` — `qlist.c:426-476`,
  `qlist_cb:348-424`, `:484-512`
- `debug_trees_are_hidden_unless_asked_for` — `qlist.c:394-399`, `:35`
- `exit_codes_follow_the_originals_and_usage_errors_are_two` —
  `qlist.c:547-548`; plan §2 and §4 for the 2 and the `-k`/`-t` stubs
- `json_has_one_object_per_line` — plan §2 (sestante-only)
- `qatom_needs_no_database` — `qatom.c:37-122`; plan §2 and `qatom.md`
- `a_symlink_name_selects_the_applet` — plan §1.1 (multicall)
- `every_backend_gives_the_same_answers` — plan §3 S0 and §4
- `a_missing_database_is_an_error_and_is_not_created` — plan §2
- `the_database_is_not_changed_by_a_read` — plan §2
- `qfile_finds_owners_by_path_and_by_name` — `qfile.c:481-619`,
  `qfile_cb:159-326`, `:590-605`
- `qfile_follows_a_symlinked_directory_in_the_argument` — `qfile.c:416-438`,
  `:242-248`
- `qsize_counts_hard_links_once_and_reports_units` — `qsize.c:103-185`,
  `:219-224`, `:265-282`
- `quse_lists_installed_packages_that_have_a_flag` — `quse.c:739-748`,
  `:424-655`, `:676-688`; plan §4 for substring matching
- `qwhich_prints_where_the_installed_entry_is` — `qwhich.c:221-227`,
  `:197-198`, `:109-113`; `qwhich.md`
- `the_new_applets_agree_on_every_backend` — plan §3 S1 and §2
- `qdepends_shows_forward_and_reverse_dependencies` — `qdepends.c:318-464`,
  `:340-357`; PMS for the five dependency types; plan §2 for `--json`
- `qgrep_searches_the_installed_ebuilds` — `qgrep.c:435-658`, `:378-433`
- `qcheck_reports_missing_changed_and_good_files` — `qcheck.c:427-504`,
  `:74-425`
- `the_s2_applets_agree_on_every_backend` — plan §3 S2 and §2

### `crates/sestante/tests/qlop.rs`

Module doc names portage-utils 0.97.1 `qlop.c` and the 300k-line host probe.
Added one `///` to each of the 8 tests:

- `machine_times_and_elapsed` — `qlop.c:1598-1614`, `do_emerge_log:409-1366`
- `default_is_the_last_run_with_sync_and_unfinished_merges_absent` —
  `qlop.c:1671-1692`
- `human_end_time_quiet_and_unmerges` — `qlop.c:1598-1614`, `:409-1366`
- `average_summary_and_prediction` — `qlop.c:1610-1612`, `:1704-1708`
- `date_window_and_options_that_clash` — `qlop.c:1618-1627`, `:1717-1740`
- `emerge_view_shows_new_upgrade_and_removal` — `qlop.c:1603-1607`; `qlop.md`
  `fn merge_status`
- `refuses_running_and_reports_a_missing_log` — `qlop.md` `fn run` (the `-r`
  stub and the exit-2 log error are deliberate)
- `json_lines` — plan §2 (sestante-only)

### `crates/sestante/tests/genlop.rs`

Module doc names genlop 0.30.12 and says `--json` is sestante's own. Added or
merged one `///` into each of the 17 tests that lacked a source; the 10 that
already cited genlop 0.30.12 were left as they were:

- `a_name_lists_its_merges_and_times` — `genlop:1170-1225`, `print_gtime:419-453`
- `a_name_is_exact_and_case_does_not_matter_unless_capital_s` —
  `genlop:455-544` `gen_regexp`
- `a_category_and_a_full_version_narrow_the_match` — `genlop:504-530`
- `a_plus_in_a_name_is_literal` — `genlop:873` (only `+` is escaped); `genlop.md`
  `fn Matcher::new`
- `zero_merge_time_is_a_log_error` — `genlop:1207-1219`
- `search_uses_a_regular_expression` — `genlop:455-544`; `genlop.md` `fn run`
- `list_shows_merges_and_unmerge_adds_the_unmerges_in_time_order` —
  `genlop:1174-1200`
- `rsync_lists_syncs_and_git_pulls` — `genlop:995-1030`
- `dates_limit_the_history` — `genlop.md` `fn run` (`--date` is sestante's own)
- `json_lines` — plan §2
- `the_log_defaults_to_the_one_under_the_root` — `genlop:87-92`; `genlop.md`
  `fn run`
- `unknown_options_and_missing_targets_fail_with_two` — plan §2; `genlop.md`
  `fn run`
- `quiet_is_parsed_and_changes_nothing` — `genlop:303` (obsolete online query)
- `pretend_json_lines`, `current_json_lines`, `info_json_lines` — plan §2 and
  the matching `genlop.md` `show_*` function
- `a_name_with_a_dash_and_a_version_is_split_at_the_first_dash_digit` —
  `genlop:514-525`; `genlop.md` `fn Matcher::new`

### `crates/sestante/tests/host.rs`

Module doc now says `--host` is sestante's own (plan §2) and the never-fall-back
rule is the owner decision in `host.md`. The single test
`the_remote_answer_is_relayed_and_failures_never_fall_back` got a `///` naming
plan §1.4/§2 and `host.md`.

### `crates/sestante/tests/q_version.rs`

The module doc already carried the full source (`applets.h:127-128,150`,
`main.c:180-204`, portage-utils 0.97.1); each of the 3 tests now has its own
`///` naming the relevant lines:

- `every_q_applet_refuses_the_version_request` — `applets.h:127-128,150`,
  `main.c:180-204`
- `a_clustered_short_flag_that_contains_v_is_refused` — `applets.h:148-150`
- `a_version_flag_read_as_another_options_value_is_not_a_request` —
  `qlist.c:470`

## 4. One comment-hygiene fix in the touched file

`genlop.rs` had a pre-existing `// Backlog #876:` comment above the `-c`/`-i`/`-p`
helpers. The rule is that backlog numbers never appear in code comments, and
#876 is already recorded in `LLM/code-notes/sestante/applets/genlop.md`. The
prefix was dropped, keeping the prose (behaviour source, determinism rules).
This is the only added line in the diff that is not a `///` or `//!` line, and
it is still a plain comment. No code line changed.

## 5. Commands and results

- `date +%F` → `2026-12-03`.
- `cargo fmt --check` → clean.
- `cargo test -p sestante --test applets --test qlop --test genlop --test host
  --test q_version` → `applets` 19 passed, `genlop` 27 passed, `host` 1 passed,
  `q_version` 3 passed, `qlop` 8 passed; 0 failed (58 total).
- `cargo test -p sestante --tests` → every test target `ok`, 0 failed anywhere
  (the 162 crate unit tests included).
- Diff check: `git diff -U0 -- crates/sestante/tests/{applets,qlop,genlop,host}.rs`
  adds only `///`/`//!`/blank lines plus the one `//` prose line above; all
  removed lines are old doc one-liners and that one `// Backlog #876` prefix.

Not run, and why: `cargo clippy` (no product code changed; the touched files
are test targets and compiled cleanly), workspace `cargo test --release`,
pmtest, L0/L1 (no product, fixture, resolver or merge-path change). No
`PORTUALE_CORPUS_BLESS` was set.

Temporary source extraction and the edit script under
`/tmp/opencode/sestante-884/` were removed after the run.

## 6. Tests left uncited

None. Every one of the 58 tests in the five in-scope files now names a
behaviour source; no OWNER QUESTION is needed.

Status: DONE
