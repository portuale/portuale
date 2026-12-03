# Backlog 886 — sestante `dispatch-conf`: `log-file` truncate/`.old` decision

Date: 2026-12-03
Branch (both repos): `sestante/backlog-882-921`
Scope: one Rust test, one doc-comment sentence and the `dispatch_conf` code
note. No product behaviour changed (the decision is to keep the current
append), no backlog file or plan was edited, and no commit was made.

## 1. Decision

**Keep the append.** Portuale's `log-file` stays append-only: a session never
truncates it, never copies it to `.old`, and never touches it at session start.
This is a deliberate difference from the original, now pinned by a test.

Rationale:

- The original's rotation is destructive by design: every session overwrites
  the single `.old` slot, so after the next run only the immediately previous
  session survives. Appending cannot lose an entry.
- The charter says a difference from Portage matters only if the user is worse
  off. The only thing the user loses here is a per-session reset; the file
  still records every change, and bounding it is the administrator's
  log-rotation job (nothing in `dispatch-conf` offers rotation beyond one
  `.old` slot anyway). Truncation, by contrast, loses data on every run.
- `.old` is not part of the documented interface: the man page
  (`dispatch-conf(1)`, Portage 3.0.83) documents neither the key nor the
  rotation; only the shipped `dispatch-conf.conf` comment calls it a
  "Per-session log file". So no user-visible contract is broken by dropping
  the `.old` copy.
- The current code already did this, and the `dispatch_conf` note already
  recorded it as a deliberate difference; #886 asked for the explicit decision
  and the pin, which this slice supplies.

Explicitly given up: the log is not reset per session (entries from older runs
stay, with no session separator), and no `.old` copy exists. If the owner later
wants per-session separation without destruction, a session header line is the
natural next step; that is a new decision, not a port of the truncation.

## 2. Grounding: what the original does

Sources, both Portage 3.0.83, read 2026-12-03:

- `3rdparty/portage/bin/dispatch-conf` (`git describe` = `portage-3.0.83`),
  `dispatch.grind`, lines 128-136.
- Host install `/usr/lib/python-exec/python3.14/dispatch-conf`, same lines
  (identical text).
- Appends during a session: `dispatch.replace`, same file, lines 479-482.
- `portage/dispatch_conf.py` (`read_config`, lines 112-162) for how the key
  arrives.

At session start, before scanning any target directory (`grind` lines
123-136 run before the config-path loop at line 159):

```python
if "log-file" in self.options:
    if os.path.isfile(self.options["log-file"]):
        shutil.copy(self.options["log-file"], self.options["log-file"] + ".old")
    if os.path.isfile(self.options["log-file"]) or not os.path.exists(
        self.options["log-file"]
    ):
        old_umask = os.umask(0o077)
        open(self.options["log-file"], "w").close()  # Truncate it
        os.umask(old_umask)
```

Order and effects:

1. Only when the key is present. A commented-out `#log-file=...` means no log
   at all.
2. If it is a regular file, `shutil.copy` writes `log-file.old` first (an
   existing `.old` is overwritten; `shutil.copy` also copies the permission
   bits).
3. Then truncate with `open(..., "w")` under umask 077: an existing file is
   emptied in place (its mode kept), a missing one is created mode 0600.
4. This happens even when nothing is pending, so a no-op session still leaves
   an empty log and the previous session as `.old`.
5. During the session, `replace()` appends `diff(curconf, newconf)` output
   plus a newline (lines 479-482) — a bare `diff -Nu` body, no `---`/`+++`
   header.

Failure modes of the original: a failed copy or truncate raises an uncaught
`OSError` and aborts the run (after `read_config` has created the archive
directory and after the pre-session hooks); a dangling symlink counts as "does
not exist", so `open("w")` creates the symlink target outside the root; a
symlink to a regular file is truncated through; a directory or FIFO is neither
copied nor truncated (a directory then makes the append fail).

Portuale's `open_log` (`crates/sestante/src/applets/dispatch_conf.rs`) already
refuses a symlinked final component and a parent that canonicalises outside the
root, creates the file mode 0600, and opens it `append`; `replace_one` calls it
only when a replacement actually happens.

## 3. Files changed

| File | Change |
|---|---|
| `crates/sestante/tests/etc_update.rs` | New test `dispatch_auto_appends_to_the_log_across_sessions` with a doc comment stating the decision and the original's behaviour. |
| `crates/sestante/src/applets/dispatch_conf.rs` | One sentence added to the `open_log` doc comment: the log is never truncated or rotated. No logic change. |
| `LLM/code-notes/sestante/applets/dispatch_conf.md` | New section `## fn open_log, fn replace_one: the log is append-only (#886)` with the `file:line` grounding, failure modes and the decision; the two older "residue 886" mentions now point at it. |
| `LLM/reports/sestante-886-report.md` | This report. |

No new code-notes file was added, so `LLM/tools/code_notes_index.py` was not
needed; the note's line-2 summary (the only part the index reads) is unchanged.
`fact_coverage.py` was not needed either: the only comment edit adds a fact, it
removes none.

## 4. The pin

`dispatch_auto_appends_to_the_log_across_sessions`
(`crates/sestante/tests/etc_update.rs`), citation in its doc comment:

> Portage: dispatch-conf (3.0.83), `dispatch.grind`: a regular `log-file` is
> copied to `log-file.old` and then truncated at session start.

The test prepares a root with `replace-unmodified=yes` and
`log-file=/var/log/dc.log`, runs `dispatch-conf --auto` twice (one replacement
each time), then a third time with nothing pending. It asserts:

1. both runs exit 0 and install their update;
2. the log contains two `--- /etc/real` blocks, with both `+one` and `+two`;
3. `var/log/dc.log.old` does not exist;
4. the pending-free run exits 1, leaves the log bytes unchanged and creates no
   `.old`.

Under the original's rotate-and-truncate these assertions would fail: the
second session would leave one entry and a `.old` file, and the third run
would empty the log. That makes the test the guard against porting the
truncation by accident. Because the decision is to keep the existing append,
the test is green on the unchanged logic (the "red" case is the rejected
alternative, not the current tree).

## 5. Commands and results

Run in `/home/vivo/repo/PORTUALE/.worktrees/sestante/backlog-882-921/portuale`:

```
sh LLM/tools/check-work-space.sh
    /tmp 62.8G free (99%), /var/tmp 44.6G free (92%): ok

cargo fmt --check
    FMT_OK (exit 0)

cargo test --release -p sestante --test etc_update dispatch_auto_appends_to_the_log_across_sessions
    1 passed; 0 failed

cargo test --release -p sestante --test etc_update
    42 passed; 0 failed

sh LLM/tools/scope/scoperun.sh s886-clippy /tmp/opencode/s886-clippy.log cargo clippy --release --all-targets
    Finished `release` profile, no warning lines; then re-run in the foreground
    for the exit code: CLIPPY_RC=0
```

The first attempt at the test failed for a test-setup reason, not the
behaviour: `replace-unmodified` only fires when the archived `.dist` exists
(portuale compares the current file with `<archive>/<path>.dist`), so the test
now seeds `etc/config-archive/etc/real.dist` exactly as the existing
`dispatch_auto_writes_log_file` does.

Status: DONE
