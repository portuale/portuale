# Sestante 887 — dispatch-conf merge scratch, stale cleanup and SELinux label

Branch: `sestante/backlog-882-921` (portuale and pmtest). Date: 2026-12-03.
No commit was made. pmtest was not touched.

## Grounding (Portage 3.0.83, `sys-apps/portage`)

Read from `/usr/lib/python-exec/python3.14/dispatch-conf` (the installed
Portage 3.0.83 script; `emerge --version` confirms 3.0.83), not guessed:

| Fact | Lines |
|---|---|
| Scratch is a per-session **directory** `/tmp/dispatch-conf.<random>`, created after `os.umask(0o077)` and before the old mask is restored, so the directory is 0700; the merge output created inside it keeps the process umask. | 66-85 |
| `atexit` removes the scratch directory (`shutil.rmtree`). | 89-93 |
| The merge command writes `SCRATCH_DIR + "/" + basename(current)`. | 398 |
| The result is copied to `mrgconf`, the scratch file removed, then `chmod`/`chown` to the update's `ST_MODE`/`ST_UID`/`ST_GID`. | 409-413 |
| `copy_selinux_label(conf["current"], mrgconf)` runs only when `"selinux" in portage.settings.features`. | 414-415 |
| `copy_selinux_label`: `os.getxattr(curconf, "security.selinux")`; `ENOTSUP` returns silently, any other error warns and returns; a non-empty label is `os.setxattr`-ed onto `newconf`, a write error warns; never fatal. | 452-475 |
| The later replacement is `os.rename(newconf, curconf)`, which carries the label to the installed file. | 487 |

The original therefore has *no* next-run stale sweep: a hard kill leaves the
`/tmp` directory until tmpfiles removes it. The 0700 property belongs to the
directory, not to the file inside it.

## Per-item decisions

### 1. Merge scratch mode — IN SCOPE, kept as 0600

The original makes the scratch **directory** 0700 so no other user can read the
in-progress merge; the file itself is created with the process umask. Sestante's
scratch is the `.sestante-tmp` sibling that the merge command writes, so the
equivalent protection is on that file: `run_merge` now runs the template through
`sh -c` prefixed with `umask 077;`, and the merge tool's output is 0600 while it
is written (a 0700 file would be meaningless: no execute bit). The existing
`rename` + `chmod` to the update's mode is unchanged, so the finished `._mrg`
still takes the update's mode/owner.

### 2. Stale `.sestante-tmp` cleanup — IN SCOPE, cleaned with the merged file

The original deletes its scratch at exit only; there is no next-run sweep to
port. Sestante already removes the scratch on every in-session failure path; the
gap is the hard-kill case (and a failed rename). `remove_mrg`, which already runs
for every zap/install/previously-merged/frozen drop of a merged file, now also
removes `cfgprotect::tmp_path(mrg)` (`<mrg>.sestante-tmp`), and a failed rename
removes the scratch before returning. An update left pending forever keeps its
stale scratch, exactly like the original's stale `/tmp` directory. No whole-tree
scan was added.

### 3. SELinux label — IN SCOPE, best effort, data-driven

The original copies `security.selinux` from the current file to the merged file
when `FEATURES=selinux`; the following `rename` keeps it on the installed file.
Sestante does not read `FEATURES`, so the gate is replaced by the data: if the
current file actually carries a label, copy it; if not, do nothing. This is
equivalent on SELinux hosts (files have labels) and a no-op elsewhere, and it
avoids probing on a system where no label exists. The copy is done:

- `run_merge`: current → `mrg`, after the rename/chmod/chown, matching the
  original call site;
- `replace_one` for a merged install: the current file's label is read before
  the atomic rewrite and re-applied to the target after it, because
  `install_keep` creates a new inode whereas the original's `rename` keeps the
  old one.

Failure modes mirror the source's non-fatal intent: `ENODATA`, `ENOTSUP`,
`EPERM` and `ENOENT` on read mean "nothing to copy" and are silent (the probe is
unconditional, so warning on every merge on a non-SELinux host would be noise);
other read errors and any write error go to `err` and never abort; an empty
label is not copied (`if label:` in the original). A plain `u` on the update
copies nothing, matching the original's `rename` of the update (the update's
label wins; here the atomic write gets the directory's policy label).

No sub-item needed `NEEDS_CONTEXT`.

## Files changed

- `crates/sestante/src/applets/cfgprotect.rs`
  - new `pub(super) fn tmp_path(dest)` (`<dest>.sestante-tmp`), also used by
    `write_atomic`; the merge scratch, its cleanup and the atomic writer now
    share one name.
- `crates/sestante/src/applets/dispatch_conf.rs`
  - `run_merge`: `cfgprotect::tmp_path`, `umask 077;` prefix, scratch removed on
    a failed rename, current-file label copied to `mrg`.
  - `remove_mrg`: removes the scratch sibling too.
  - `replace_one`: re-applies the current file's label after a merged install.
  - new `read_xattr`/`write_xattr`, `read_label`/`write_label`, `SELINUX`.
  - `Ctx`/`Io` bundles keep every function at five arguments or fewer (clippy
    `too_many_arguments`), so the warning stream is threaded without warnings.
  - unit test `xattr_copy_round_trips_a_settable_attribute` for the shared xattr
    path (`user.` attribute; `security.selinux` needs CAP_SYS_ADMIN).
- `crates/sestante/tests/etc_update.rs`
  - `mtree_at`, extracted from `mtree`, so a test can build the same tree on a
    filesystem that can hold `security.selinux`.
  - three new tests (below).
- `crates/sestante/Cargo.toml`, `Cargo.lock`: `libc = "0.2"` (already a
  workspace dependency elsewhere) for `getxattr`/`setxattr`.
- `LLM/code-notes/sestante/applets/dispatch_conf.md`: new `#887` section with
  the citations, decisions, failure modes and test names.
- `LLM/reports/sestante-887-report.md` (this file).

Backlog files and plans were not edited. No `pkill`/`pgrep`/`ps`, no `/dev/shm`,
no live-system writes; all tests used scratch `--root` trees.

## Tests pinned

| Test | Pins | Citation |
|---|---|---|
| `dispatch_ask_merge_scratch_is_private` (`tests/etc_update.rs:760`) | the merge stub records `stat -c '%a' "$1"` while writing; the scratch is `600`. Before: the tool's default 0644 under umask 022. | `dispatch-conf` 3.0.83 lines 66-85 |
| `dispatch_ask_zap_removes_a_stale_merge_scratch` (`:793`) | a pre-placed `._mrg0000_f.sestante-tmp` is gone after `z`. Before: `remove_mrg` removed only `._mrg*`. | lines 89-93 (cleanup at the end of a session; here at the end of the update) |
| `dispatch_ask_merge_copies_the_security_label` (`:811`) | runs the built binary through `sudo -n` (setting `security.selinux` needs CAP_SYS_ADMIN): after `mq` the `._mrg` keeps `system_u:object_r:etc_t:s0`; after `mu` the installed target keeps it. Skips without `sudo -n`, skips if the filesystem refuses the label (the test builds its tree in the system temp dir because the target dir is ZFS here and refuses it). | `copy_selinux_label` lines 452-475, call at 414-415, `rename` at 487 |
| `applets::dispatch_conf::tests::xattr_copy_round_trips_a_settable_attribute` (`src/applets/dispatch_conf.rs:843`) | the shared xattr read/write/copy path on a settable `user.*` attribute (the real `security.selinux` cannot be set without privilege). | supporting the same helper |

The label test ran, not skipped, on this host: `sudo -n` works and `/tmp`
(tmpfs) accepts `security.selinux`; the run produced no "skipped" message and
left no scratch trees.

## Commands and results

```
cargo fmt --check                                          # ok
cargo clippy --release -p sestante --all-targets           # 0 warnings
cargo test -p sestante --lib                               # 163 passed
cargo test -p sestante --test etc_update                   # 45 passed
cargo test --release -p sestante --test etc_update         # 45 passed
cargo test --release -p sestante --test etc_update \
  dispatch_ask_merge_copies_the_security_label -- --nocapture   # ok, not skipped
```

No L0/L1 bed: this is the config-file walk, not the package merge path; all
writes were to scratch `--root` trees only.

## Notes / inconsistencies

- The backlog title says "merge scratch 0700"; the source's 0700 is the scratch
  **directory**, while the file created inside it is umask-created. The port has
  no scratch directory, so the property was translated to a 0600 scratch file
  and the code note records the distinction.
- The original's label copy is `FEATURES=selinux`-gated; this applet does not
  read `FEATURES`, so the gate became data-driven (copy only when a label
  exists). Recorded as a deliberate difference in the code note.

Status: DONE
