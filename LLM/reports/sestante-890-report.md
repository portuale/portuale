# Backlog 890 — sestante dispatch-conf: test gaps

Date: 2026-12-03
Branch: `sestante/backlog-882-921` (portuale and pmtest; no commit made)
Grounding: Portage 3.0.83 `dispatch-conf` at
`/usr/lib/python-exec/python3.14/dispatch-conf`, read 2026-12-03, plus the
existing `dispatch_conf.rs` / code note.

## Per-gap outcome

1. **Log refusal ordering beyond the symlink escape — pinned, one product change.**
   The original opens (and truncates) `log-file` at session start (`grind`
   lines 128-136) before the scan and before `f` archives anything (lines
   229-241). This port opened the log inside `replace_one` only *after*
   `archive_write`, so a refused log still left the archive directory and copy
   behind. The open/validation now runs before the archive write. New test
   `dispatch_log_refusal_precedes_the_archive` uses a `var/log` **parent**
   symlink that escapes the root (the existing test only covered a symlinked
   final component) and asserts exit 2 with the target, update, archive and
   outside tree untouched. Red before the change (archive existed), green
   after.

2. **Bad merge template (wrong `%s` count) — pinned, test-only.**
   The original formats `merge` with exactly three values (`grind` line 401).
   `run_merge` already reports `bad merge command (want three %s: output, old,
   new)` and re-prompts. Test `dispatch_ask_bad_merge_template_asks_again`
   (two `%s`, then `z`) sees two prompts and no merge, update or `._mrg` file.

3. **`--json` silence of the frozen report — pinned, test-only.**
   `run` gates the human block on `!as_json`; Portage has no `--json`, so the
   behaviour source is sestante's JSON-lines contract (`common.rs`). Test
   `dispatch_json_omits_the_frozen_report` (frozen zap plus a pending target)
   asserts every stdout line is one JSON object and the block and quoted path
   never appear.

4. **`t` with no merged file — pinned, test-only.**
   The original only switches when `mrgconf` exists (`grind` lines 389-394),
   otherwise the loop repeats. Test
   `dispatch_ask_toggle_without_merge_is_a_no_op` sees two prompts, no
   `._mrg` file, and the following `u` installs the update.

5. **An editor-deleted update — pinned, test-only.**
   The original runs the editor and continues the loop (`grind` lines
   421-425), so a deleted file makes the next diff fail; this port treats it
   as zapped (deliberate difference already recorded in the note). Test
   `dispatch_ask_editor_deleted_update_is_zapped` deletes the update in the
   editor, sees it dropped with the target unchanged, and the walk continues
   to the next target.

6. **`--list` with frozen targets — pinned, test-only.**
   Plain `--list` never writes, frozen included (the frozen branch needs
   `--auto` or a keyboard); the original has no `--list`, so the source is
   sestante's `--list` contract. Test
   `dispatch_list_leaves_frozen_targets_alone` lists both targets as pending,
   prints no report, and leaves the tree byte-identical.

7. **`EDITOR` process-environment hardening — implemented and pinned.**
   `tests/etc_update.rs` now has `EditorVar`: it takes a process-wide
   `Mutex`, saves the previous `EDITOR`, points it at the script, and restores
   the previous value on `Drop` (including during unwind), so a failed
   assertion cannot leak the variable into a parallel test. Both editor tests
   (`dispatch_ask_edit_then_use`,
   `dispatch_ask_editor_deleted_update_is_zapped`) use it, and
   `dispatch_editor_guard_restores_after_a_panic` catches a panic inside the
   guard and checks the variable is no longer the script.

No gap was already pinned or not applicable. Seven tests added (55 in the
binary, up from 48 before the new tests were written), one product change.

## Files changed

- `crates/sestante/src/applets/dispatch_conf.rs` — in `replace_one`, open the
  log (and so run its confinement checks) before `archive_write`; the install,
  log append and `.dist` write stay after it. Doc comment unchanged.
- `crates/sestante/tests/etc_update.rs` — seven new tests, `EDITOR_LOCK` /
  `EditorVar` guard, and `dispatch_ask_edit_then_use` switched to the guard.
- `LLM/code-notes/sestante/applets/dispatch_conf.md` — two new sections
  (`fn replace_one` log ordering; the #890 gap list). No new notes file, so
  `code_notes_index.py` was not needed.

## Commands and results

- `cargo test -p sestante --test etc_update -- dispatch_log_refusal_precedes_the_archive`
  — red first (`!archive.exists()` failed), green after the product change.
- `cargo test -p sestante --test etc_update -- dispatch_` — 42 passed, 0
  failed (debug).
- `cargo fmt` then `cargo fmt --check` — clean.
- `cargo clippy --release --all-targets -p sestante` — 0 warnings.
- `cargo test --release -p sestante --test etc_update` — 55 passed, 0 failed.
- `cargo test --release -p sestante --lib dispatch_conf` — 1 passed.
- `sh LLM/tools/check-work-space.sh` before the runs — `/tmp` 99% free,
  `/var/tmp` 92% free, inodes fine.

No live-system writes, no L0/L1 bed; every test uses a scratch `--root`.
No commit, branch switch or push was made.

Status: DONE
