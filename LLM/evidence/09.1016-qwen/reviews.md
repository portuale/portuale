# qwen4 second review per item (2026-12-06)

Model qwen4-35b-a3b-ud-iq4_xs. Verdicts below are the model's raw answer; the triage follows each.

## #1007

## Findings

**1. `crates/sestante/src/applets/cfgprotect.rs`, line ~259 — `install_keep` emits `file_changed` unconditionally, including when content is unchanged.**

`write_atomic` is called and then `file_changed(target)` fires regardless of whether `new_cfg` actually differs from the current `target`. The commit message states "A run that only discards an update reports nothing," but a run that *installs* an identical file (e.g. re-running dispatch-conf, or a merged file whose content matches the live config) will still emit a spurious `file_changed` event.

Failing scenario: user runs `dispatch-conf` twice without editing anything; the second run replaces each protected config with byte-identical content and reports N `file_changed` events for files that did not change. Downstream consumers (hooks, notifications, changelog generation) see phantom changes.

Fix: compare bytes before writing, or have `write_atomic` return whether the content actually changed, and gate the event on that.

---

**2. `crates/sestante/tests/file_changed_event.rs`, line ~156 — `protect_env` ignores its `root` parameter; test may read the real `/etc`.**

The helper now returns `("CONFIG_PROTECT", "/etc")` and discards `root` (`_root`). The comment says "directories are read below `--root`," but nothing in this diff shows that `--root` is actually passed to the run under test. If the test harness does not set `--root` to the scratch directory, `CONFIG_PROTECT=/etc` resolves to the host's real `/etc`, not the scratch root.

Failing scenario: the test runs on a machine where `/etc` exists and is writable (or where the test user lacks permission). The test either reads/writes real system config (side effects, flakiness) or fails with a permission error unrelated to the code under test. On a CI runner with a minimal `/etc`, the protected-file lookup finds nothing and the test passes vacuously — it cannot fail for the reason it claims to test.

Fix: either keep `root.join("etc")` in the env value, or assert that the test harness sets `--root` and add a guard that the scratch `/etc` exists before proceeding.

## #1008

no findings

The added block is guarded correctly (`!opts.fetchonly`), emits once before `print_json`, and `entries_json` borrows `display_entries` (it's reused afterward, so no move). The `has_sink()` guard mirrors the text path. Nothing here is a demonstrable correctness, race, security, or error-handling defect from the snippet alone.

One thing I could not verify without the surrounding code: whether `crate::progress::has_sink()` is actually true during a `--json` run. If JSON mode suppresses the progress sink, this guard would make the new emission a no-op and the fix wouldn't work. That's a question about the paired behavior, not a defect visible in this diff.

## #1013

**1. `crates/portage-binpkg/src/tests/manifest.rs`, line ~52 — test asserts an error message the diff never produces**

The new test asserts `err.contains("carries no supported checksum")`, but the only new error introduced is `Error::IncompleteDigests`, whose `Display` is `"{path}: incomplete digests: {algos}"`. No code in this diff emits "carries no supported checksum". Either the test fails (the assertion never matches), or it passes against a pre-existing parser check that is unrelated to the change under review — in which case it does not exercise `digests_usable` at all and cannot fail for the reason the backlog item requires. Either way the test does not validate the new behavior it claims to.

**2. `crates/portage-fetch/src/lib.rs`, `digests_usable` vs `verify_digests` — inconsistent "usable" predicate**

`digests_usable` defines usable as `canonical_manifest_hash(algo).is_some() && ManifestHasher::new(c).is_some()`. But `verify_digests`'s verification loop only gates on `canonical_manifest_hash(algo).is_some()` (the `else { continue; }` branch). If `canonical_manifest_hash` returns `Some` for a name whose `ManifestHasher::new` is `None` (algorithm not compiled into this build), `digests_usable` will refuse the distfile while `verify_digests` would have skipped it and returned `Ok`. The two functions disagree on what "usable" means, so the pre-download check in `fetch.rs` can reject a file that the actual verification path would accept.

**3. `crates/portuale/src/fetch.rs`, line ~546 — check runs before the distfile lock, allowing a TOCTOU window**

`digests_usable` is called before `PortageLockfile::acquire_new_lockfile`. The comment justifies this ("so no good file is renamed aside"), but it means the Manifest digests are read and validated without holding the lock. If another process updates the `Manifest` between this check and the subsequent `verify_digests` call (which re-reads digests), the pre-check result is stale. The check should either be inside the lock or the digests should be captured once and reused, rather than validated twice from potentially different states.

## #1014

Three findings.

**1. `crates/portuale-agent/src/runner.rs`, `read_events` (~line 1170): `Err(_) => return` silently drops the event reader.**

Any read error other than `Interrupted` (e.g. `BrokenPipe`, `ConnectionReset`, or an I/O error on the pipe) causes the thread to exit without publishing anything and without logging. The merge watch also stops observing, so the job may hang or produce a wrong merge state, and subscribers get no `Raw` lines and no indication that event delivery stopped. The old code had the same silent exit for `watch.observe`, but now there is a second consumer that also silently loses data. At minimum, log the error or propagate it so the job is marked failed.

**2. `crates/portuale-agent/src/events.rs`, `publish` (~line 85): the or-pattern `let (JobEvent::State { job, .. } | JobEvent::Raw { job, .. }) = event else { return; };` silently drops every other `JobEvent` variant.**

This is correct for the current enum, but it is a latent trap: any future variant that carries a `job` field (or a new variant that should be forwarded) will be silently ignored with no compiler warning because the `else` branch just returns. More concretely, if `JobEvent::Lagged` ever needs to be published through this path (it currently isn't, but the variant exists), it will be dropped. A `match` with an explicit `_ => return` arm would make the intent visible and force a review when new variants are added.

**3. `crates/portuale-agent/tests/runner.rs`, `a_raw_flood_cuts_a_slow_subscriber` (~line 1060): the test can pass without exercising the lag path.**

The test submits a job that writes 100 lines, then polls `runner.get` until `Done`, then drains `events.blocking_recv()` looking for `Lagged`. The problem is that the subscription queue is 64 slots, but the job may finish and the runner may publish the `Done` state event *before* the reader thread has forwarded all 100 raw lines (the reader thread and the job-completion path race). If the job completes quickly and the state events fill the remaining queue slots, the subscription may be cut by a `State` event rather than a `Raw` event, or the raw lines may never all be published before the subscription is dropped. The test asserts only that *some* `Lagged` arrives, not that it was caused by the raw flood specifically. A more reliable test would use a subscriber that is confirmed to have received zero events before the flood, and would assert that the lag count or the number of received `Raw` events before the cut is consistent with the queue size.

## #1015

Two real defects:

**1. `crates/portuale-agent/src/runner.rs`, `adopted_wrapper` (the `words.next()? == shared.executable` check)**

`shared.executable` is the agent binary path used to spawn the wrapper, but the wrapper's `argv[0]` is whatever the *spawner* passed, which need not be that path. In the test helper `adopted_running_job` the wrapper is launched via `sleeping_script(&dir, "portuale")` (a shell script), so the agent process's `argv[0]` is the script path, not `env!("CARGO_BIN_EXE_portuale-agent")`. The equality check then fails, `adopted_wrapper` returns `None`, and the kill is still refused.

Failing scenario: `kill_with_unknown_merge_state_follows_the_rule` — the new assertion `runner.kill(&job).unwrap()` panics with `JobNotRunning` because the re-resolved wrapper is `None`. The test cannot pass as written (or, if it does pass only because the helper happens to exec the binary directly, the production path where the wrapper is launched through a wrapper script/symlink is silently broken).

**2. `crates/portuale-agent/tests/runner.rs`, `adopted_running_job` (the new `JobMeta::load`/`save` block)**

The record is loaded and rewritten immediately after `spawn_in_new_session`, with no synchronization against the wrapper writing its own `status.json`/meta. This is a race: if the wrapper has not yet written the record, `JobMeta::load(&job_dir).unwrap()` panics; if it writes after the test's `save`, the test's `wrapper_pid` is clobbered. Either way the test is flaky and, in the foreign-pid case, can silently adopt the real child pid instead of the foreign one, making `an_adopted_kill_refuses_a_foreign_pid` unable to fail for the intended reason.

Fix: wait for the record to exist (or have the helper write it deterministically) before overwriting `wrapper_pid`, and make the `argv[0]` comparison robust (compare the resolved executable, or match on the `job-exec <dir>` suffix rather than requiring an exact `argv[0]` path).

## #1016

## Findings

### 1. `crates/portuale-agent/src/runner.rs` — `runs_config_update` misses the `sestante` applet case when invoked via a wrapper

**Line:** ~2033 (`runs_config_update`)

**Why:** The function only checks `argv[0]`'s basename for `"sestante"` and then `argv[1]` for the applet name. But `split_program` in `auth.rs` also admits the applet when `argv[0]` is the applet directly (e.g. `/usr/bin/etc-update`). The `first => is_applet(first)` arm handles that, so far so good. However, the `sestante` branch only inspects `argv[1]`. If `sestante` is ever invoked with a leading flag (e.g. `sestante --some-flag dispatch-conf …`), or if the argv layout differs from what `split_program` expects, the editor is not forced. More concretely: `split_program` returns `("dispatch-conf", 2)` for `sestante dispatch-conf …`, meaning the validated argv starts at index 2, but `wrapper_command` receives the *original* argv. If any caller passes the already-stripped argv (index 2 onward) to `wrapper_command`, `argv[0]` would be `"dispatch-conf"` and `argv[1]` would be the first option — the `first` arm would match, so that case is actually fine. The real gap is a `sestante` invocation where the applet is not at index 1.

**Failing scenario:** `sestante --verbose dispatch-conf --auto` — `argv[1]` is `"--verbose"`, `is_applet` returns false, editor is not forced, and `dispatch-conf`'s interactive menu can spawn a root shell.

---

### 2. `crates/portuale-agent/tests/runner.rs` — second half of `a_config_update_job_cannot_open_an_editor` cannot fail meaningfully

**Line:** ~858 (`let other = editor_probe(&dir, "bash", &out);`)

**Why:** The test writes a script named `bash` into the test directory and submits it. The agent's `split_program` will refuse `bash` (it is not in the allowlist), so the job will be rejected before `wrapper_command` is ever called. The probe script never runs, `out` is never written, and `fs::read_to_string(&out).unwrap()` panics — or if a stale `out` from the first half exists, the `assert_ne!` passes vacuously. Either way the test does not actually verify that a non-config-update job keeps the agent's environment.

**Failing scenario:** The test passes (or panics on missing file) without ever exercising the "other program keeps the agent's environment" path. The negative control is dead.

---

### 3. `crates/portuale-agent-proto/src/validate.rs` — `--automode` value check is hardcoded to one applet's option name

**Line:** ~845 (`if option.long == "--automode" && …`)

**Why:** The value-validation check inside `validate_config_update` is gated on `option.long == "--automode"`. This is correct today because only `ETC_UPDATE_OPTIONS` contains `--automode`, but the

## #1009

## Findings

### 1. `Vis::load_repository_only` — `Path::starts_with` is a component prefix, not a string prefix

**File:** `crates/sestante/src/applets/equery/vis.rs`, lines ~65–90 (the `load_repository_only` body)

**Why:** `Path::starts_with` matches whole path components, so `root.join("etc/portage")` will not match a path like `root.join("etc/portage-foo")`. That is actually correct behaviour for the stated intent, but the real defect is the opposite: the filter removes entries whose file path *starts with* the user directory, which is fine, but it does **not** remove entries that come from a *symlinked* or *canonicalised* path that resolves to the same file. More concretely, `package_mask_files` / `package_unmask_files` store the path as the profile resolver saw it. If `common.root` is a symlink (common on Gentoo: `/etc/portage` → `/usr/etc/portage`, or a bind-mount), the stored paths may be the canonical form while `root.join("etc/portage")` is the symlinked form, so `starts_with` fails and the user masks survive — silently defeating the whole point of the function.

**Failing scenario:** `PORTAGE_ROOT` (or `common.root`) is a symlink to the real tree. A user `package.mask` under the real `etc/portage` is recorded with the canonical path. `load_repository_only` filters on the symlinked path, the retain matches nothing, the user mask is still applied, and `imlate` prints fewer rows than the original. The test only passes because the test harness uses a plain `TempDir` with no symlinks.

**Fix:** canonicalise both sides before comparing, or filter on the resolver's own "is this a user file" flag rather than re-deriving it from the path.

---

### 2. `resolve_archs` — `-t auto` ignores an explicit `-m` that is itself `auto`-resolved from a *testing-only* ACCEPT_KEYWORDS

**File:** `crates/sestante/src/applets/imlate.rs`, `resolve_archs`, lines ~289–308

**Why:** When `accept` contains only testing keywords (e.g. `ACCEPT_KEYWORDS="~arm64"`), `auto_main` becomes `"arm64"` and `main_testing` is set to `false` because `main` no longer starts with `~`. The original gentoolkit `imlate` with `-m auto` on a testing-only ACCEPT_KEYWORDS keeps the tilde and treats testing as "ours". Here the tilde is stripped unconditionally and `main_testing` is derived from the *original* `-m` string (`main.starts_with('~')`), which is `"auto"`, so `main_testing` is `false`.

**Failing scenario:** `ACCEPT_KEYWORDS="~arm64"`, `imlate -m auto -t auto`. The tree has `=cat-a/late-1` keyworded `~arm64` only. The original reports it as stable-on-main (no late row). The port reports `main_testing: false`, so the testing keyword is not counted as ours, and the ebuild shows up as a late/keyword candidate — wrong output.

**Fix:** when `auto_main


## Triage (2026-12-06, checked against the code)

No finding led to a code change.

- **#1007 f1 (identical bytes still emit):** kept as designed. `install_keep` is the write; a run that only discards or keeps reports nothing, and dispatch-conf's trivially-same auto-discard never reaches it. **f2 (`protect_env` ignores root):** rejected; `CONFIG_PROTECT` is an absolute path that the engine joins below `--root`, which is why the old relative-looking value found nothing.
- **#1008:** no findings.
- **#1013 f1 (test wording):** known; the gpkg parser already refuses with "carries no supported checksum", the test pins that. **f2 (predicate mismatch):** rejected; all ten names `canonical_manifest_hash` returns have a `ManifestHasher`. **f3 (TOCTOU):** rejected; the digests are the in-memory Manifest values passed through, nothing is re-read.
- **#1014 f1 (`Err(_) => return`):** same behaviour as before for the merge watch; not a regression. **f2 (or-pattern):** style, kept. **f3 (flood test race):** the cut is by the 64-slot queue, and any `Lagged` in that run can only come from the flood; kept.
- **#1015 f1 (argv[0]):** rejected; the wrapper is spawned by the agent with its own executable, and the passing kill test exercises it. **f2 (helper race):** rejected; the helper writes the record before the child is spawned, nothing else writes it.
- **#1016 f1 (`sestante --verbose dispatch-conf`):** rejected; `split_program` refuses any `sestante` argv whose second word is not an allowlisted applet. **f2 (dead negative control):** rejected; a stale `out` equals the forced value, so `assert_ne!` would fail, not pass. f3 was cut off by the token limit.
- **#1009 f1 (symlinked root):** rejected; both sides come from the same `root.join`, never canonicalised. **f2 (`-m auto` testing-only):** rejected; it is the documented gentoolkit rule in `resolve_archs`.
