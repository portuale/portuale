# Sestante 888 — dispatch-conf resume an existing merged file, frozen report only on a zap

Branch: `sestante/backlog-882-921` (portuale and pmtest). Date: 2026-12-03.
No commit was made. pmtest was not touched.

## Grounding (Portage 3.0.83, `sys-apps/portage`)

Read from `/usr/lib/python-exec/python3.14/dispatch-conf` and
`/usr/lib/python3.14/site-packages/portage/dispatch_conf.py` (the installed
Portage 3.0.83; the host's `dispatch-conf` header dates 2025), not guessed:

| Fact | Lines |
|---|---|
| The interactive loop starts every target from `newconf = conf["new"]` and then, `if os.path.exists(mrgconf): newconf = mrgconf`. A `._mrgNNNN_` left by an earlier session is therefore what `t`/`l`/`u`/`e`/`m` operate on; nothing re-reads or verifies its content there. | `dispatch-conf` 346-349 |
| Before prompting, the pre-pass `f(conf)` calls `file_archive`/`rcs_archive` for every target with `mrgconf` as an argument. | 229-241 |
| `portage.dispatch_conf.file_archive` writes `diff3 -mE current <archive>.dist new > mrgconf` whenever `<archive>.dist` exists and current/new are regular files, i.e. it **regenerates** an existing merged file; it returns the `diff3` status. | `dispatch_conf.py` 329-386 (diff3 at 380-382) |
| After the archive step an existing `mrgconf` is unlinked when `mrgfail` is non-zero (a conflicting `diff3`) or when `diff(new, mrgconf)` is empty; otherwise it becomes `newconf`. With no `.dist`, `file_archive` returns `0` before any diff3, so the existing merged file is trusted as-is. | `dispatch-conf` 246-253 |
| `massage` drops the merged file of an older update when a newer `._cfg` for the same target supersedes it. | 527-529 |
| The frozen auto-zap report prints only when the `auto_zapped` list is non-empty; a configured frozen path with no pending update adds nothing to it. | 300-311, 442-448 |

## Per-item decisions

### 1. Pre-existing `._mrgNNNN_` — resume as-is, drop one that repeats the update

**Decision: trust as-is.** This matches the original's interactive loop, and the
alternative is worse for the administrator:

- Regenerating is not a re-verification of the file: it is the archive
  pre-pass's automatic three-way `diff3` against `<archive>.dist`
  (`dispatch_conf.py` 380-382). This port does not run that pre-pass in
  interactive mode (the pre-apply question is backlog #889), and a silent
  regeneration would overwrite exactly the hand edits an administrator makes
  with `e` on the merged file. `m` remains available to redo the merge on
  demand.
- The resumed file is always shown as a diff against the current file before
  `u` installs it, so nothing is installed unseen; `.dist` keeps the
  distributed update bytes, never the merged ones (existing `replace_one`
  behaviour).
- One cheap check from the original is kept: a merged file byte-identical to
  the update carries no merge and is dropped before the first prompt (the
  original's `len(diff(new, mrgconf)) == 0` rule). That also keeps the prompt
  honest — it would otherwise present a "merge" that is only the new file.

The gap this closes: before the change the walk never resumed a merged file at
all (`newconf` started from the update); the file was reachable only after
pressing `t`. The backlog wording "trusted as-is by toggle/look/use" describes
those three answers, not the walk's starting point, which the original takes
from the merged file — see "Notes / inconsistencies".

`--auto` is unchanged: `process` reads only the update and never resumes a
merged file. The original's pre-pass could auto-install a merge on a
whitespace/CVS/unmodified match against `newconf`; that is the same pre-apply
gap on the auto side and belongs with #889, not with resuming.

### 2. Frozen report silent when nothing was zapped — already correct, now pinned

`run` fills `frozen` only after a successful `zap_all` and prints the block only
when the list is non-empty, which is the original's condition. No code change
was needed; a test now pins that (a) a configured frozen path with no update
beside a normal pending target produces no report and no `'/etc/pinned'` line,
and (b) a frozen path alone with nothing pending exits 1 with empty stdout.

No half of this item needed `NEEDS_CONTEXT`: both halves are decidable from the
installed 3.0.83 source.

## Files changed

- `crates/sestante/src/applets/dispatch_conf.rs`
  - new `fn resume(update, mrg) -> PathBuf`: returns the merged sibling when it
    is a regular file differing from the update, drops it when identical, and
    falls back to the update otherwise.
  - `ask_target`: `newconf` now starts from `resume(...)` instead of the update;
    the comment above it names the resumed file.
- `crates/sestante/tests/etc_update.rs` — three new tests (below).
- `LLM/code-notes/sestante/applets/dispatch_conf.md` — new `#888` section with
  the citations, the decision and the pinned tests.
- `LLM/reports/sestante-888-report.md` (this file).

Backlog files and plans were not edited. No `pkill`/`pgrep`/`ps`, no `/dev/shm`,
no live-system writes; all runs used scratch `--root` trees.

## Tests pinned

| Test | Pins | Citation |
|---|---|---|
| `dispatch_ask_resumes_an_existing_merged_file` (`tests/etc_update.rs:777`) | with `._mrg0000_f` = `kept-merge`, `u` installs the merged bytes, drops update and merged file, and writes `.dist` from the update (`new`). Before: the first diff showed `+++ /etc/._cfg0000_f` and `u` installed `new`. | `dispatch-conf` 3.0.83 lines 346-349 |
| `dispatch_ask_drops_a_merged_file_that_repeats_the_update` (`:797`) | `._mrg0000_f` = `new` is gone after `q` at the first prompt, the walk shows the update, and the update stays. Before: the merged file survived a quit. | lines 246-253 |
| `dispatch_frozen_report_is_silent_when_nothing_was_zapped` (`:662`) | frozen path with no update beside a pending normal target: no "automatically zapped", no `'/etc/pinned'`; frozen path alone with nothing pending: exit 1, empty stdout. | lines 300-311, 442-448 |

## Commands and results

```
cargo fmt --check                                          # ok
cargo clippy --release --all-targets                       # 0 warnings
cargo test -p sestante --test etc_update                   # 48 passed (red before the change: the two resume tests failed)
cargo test --release -p sestante                           # every sestante test binary green
```

No L0/L1 bed: this is the config-file walk, not the package merge path; all
writes were to scratch `--root` trees only.

## Notes / inconsistencies

- The backlog entry says a pre-existing merged file is "trusted as-is by
  toggle/look/use". In the code before this slice that was true for those three
  answers but the walk did **not** start from the merged file the way the
  original does; the slice fixes the starting point and keeps those three
  answers' trust semantics. Recorded in the code note.
- The original's regeneration of an existing merged file is a side effect of its
  archive pre-pass (`diff3` against `.dist`), not a check on the file; it is
  therefore not adopted, and the archiving/pre-apply differences remain the
  documented deliberate ones (#889 covers interactive pre-apply).
- The original also drops a superseded update's merged file in `massage` when a
  newer `._cfg` exists; this port walks all versions in number order by design,
  so that cleanup does not apply here. Unchanged by this slice.

Status: DONE
