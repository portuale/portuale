# S0 — how the agent can detect that a job is in a merge

Plan: `LLM/02.993-agent-protocol-kill-input-events.opus.md`, Task 0.
Worktree: `/home/vivo/repo/PORTUALE/portuale-993`, branch
`backlog/993-agent-protocol`, base commit `344350d1`.
Probe: real `target/release/portuale emerge` runs on the pmtest fixture tree
with a pipe held by the probe; scratch roots under `/var/tmp/p993-probe`
(deleted after this note). No product code changed, no commit made.

**Outcome: STOP.** The candidate bracket (`phase preinst` / `phase prerm` ..
`pkg_done`) does not exist, and the unmerge/depclean path emits no event at
all, so a portuale job can be mid-removal while the event pipe is silent. The
recorded mechanism therefore cannot enforce owner decision 7 (“forced kill is
refused while the job is in a merge”) as written. The decisive evidence and
the question for the owner are in
[`STOP-merge-detection.md`](STOP-merge-detection.md). The rest of this file is
the evidence the plan asked for; Tasks 1–4 do not start.

## 1. Captures

Probe script: `/var/tmp/p993-probe/probe.py` and
`/var/tmp/p993-probe/depclean.py` (scratch, not committed). Each run gets a
fresh root copied from `pmtest/fixtures/var`, with
`PORTAGE_CONFIGROOT=pmtest/fixtures`, `ROOT=<scratch>/root`,
`PORTAGE_TMPDIR=<scratch>/tmp`, `DISTDIR=pmtest/fixtures/distfiles`, and
`PORTUALE_EVENT_FD` naming the write end of a pipe whose read end the probe
reads concurrently, timestamping every line. A 2 ms poller records when a
watched path first appears or disappears, so event order can be compared with
the real file/VDB writes.

### 1a. Source build (merge with `preinst` + `postinst` hooks)

```
argv: …/target/release/portuale emerge -1 --buildpkg dev-libs/binpkgphasepkg
root: /var/tmp/p993-probe/binpkg-src/root
rc: 0    (started 531208.075748, ended 531210.451893)

  1.9705 {"ev":"progress","phase":"order",…}
  1.9705 {"ev":"plan","entries":[{"category":"dev-libs","package":"binpkgphasepkg",…}]}
  1.9715 {"ev":"pkg_start","n":1,"of":1,"cpv":"dev-libs/binpkgphasepkg-1.0","kind":"source"}
  1.9875 {"ev":"phase","cpv":"dev-libs/binpkgphasepkg-1.0","phase":"setup"}
  2.0109 {"ev":"phase","cpv":"dev-libs/binpkgphasepkg-1.0","phase":"install"}
  2.3022 {"ev":"pkg_done","cpv":"dev-libs/binpkgphasepkg-1.0","ok":true,"duration_ms":330}

watched paths (time relative to started):
  2.2387 appeared: …/root/var/lib/binpkgphasepkg.phases      <- pkg_preinst wrote it
  2.2511 appeared: …/root/usr/share/binpkgphasepkg/payload.txt  <- files copied to ROOT
  2.2532 appeared: …/root/var/db/pkg/dev-libs/binpkgphasepkg-1.0/CONTENTS  <- VDB entry
```

The fixture's own hooks prove the ordering: `pkg_preinst` runs before a single
file is copied to `$ROOT` and `pkg_postinst` asserts the payload is already
merged (`fixtures/repo/dev-libs/binpkgphasepkg/binpkgphasepkg-1.0.ebuild`).

Observed bracket: there is **no `phase` event for `preinst` or `postinst`**.
The last event before the merge is `phase install` at 2.0109; then only
`pkg_done` at 2.3022. So `pkg_start`..`pkg_done` is the available bracket, and
it covers the whole build (1.9715 → 2.3022), not just the merge.

### 1b. Binary merge (same package, from the binpkg 1a produced)

```
argv: …/target/release/portuale emerge -1 --usepkgonly dev-libs/binpkgphasepkg
root: /var/tmp/p993-probe/binpkg-bin/root
rc: 0    (started 531210.519323, ended 531210.979060)

  0.3052 {"ev":"progress","phase":"order",…}
  0.3052 {"ev":"plan","entries":[{"…","package":"binpkgphasepkg",…,"source":"binary",…}]}
  0.3062 {"ev":"pkg_start","n":1,"of":1,"cpv":"dev-libs/binpkgphasepkg-1.0","kind":"binary"}
  0.4036 {"ev":"pkg_done","cpv":"dev-libs/binpkgphasepkg-1.0","ok":true,"duration_ms":97}

watched paths:
  0.3581 appeared: …/root/var/lib/binpkgphasepkg.phases
  0.3704 appeared: …/root/usr/share/binpkgphasepkg/payload.txt
  0.3704 appeared: …/root/var/db/pkg/dev-libs/binpkgphasepkg-1.0/CONTENTS
```

No `phase` event at all (no build phases). `pkg_start`..`pkg_done` here is the
merge, and it encloses `preinst`, the files-to-ROOT copy and the VDB write.

### 1c. Unmerge and `--depclean`

`emerge --unmerge` (after installing `dev-libs/binpkgrmpkg-2.0`, whose ebuild
defines `pkg_prerm`/`pkg_postrm`):

```
argv: …/target/release/portuale emerge --unmerge dev-libs/binpkgrmpkg
root: /var/tmp/p993-probe/unmerge/root
rc: 0    (started 531211.697432, ended 531216.811823)

--- events ---
(none)

hook log after the run:
  ['setup-2.0', 'preinst-2.0', 'postinst-2.0', 'prerm-2.0', 'postrm-2.0']
```

`emerge --depclean` on a minimal root holding one package absent from the
world file:

```
argv: …/target/release/portuale emerge --depclean
root: /var/tmp/p993-probe/depclean/root
rc: 0    (started 531299.399951, ended 531304.513412)

--- events ---
(none)

watched paths:
  5.0546 disappeared: …/root/usr/share/binpkgrmpkg/payload-2.0.txt
  5.0916 disappeared: …/root/var/db/pkg/dev-libs/binpkgrmpkg-2.0/CONTENTS
```

Both removal paths execute `pkg_prerm` → delete files → `pkg_postrm` → drop
the VDB entry (`crates/portuale/src/ebuild_unmerge.rs:1223` `run_unmerge`,
hooks at `:1246`/`:1278`; `--unmerge`/`--depclean` both reach
`crates/portuale/src/pretend/removal/unmerge.rs:619` `execute_unmerge`), and
neither emits one line on the event pipe.

### 1d. Does files-to-ROOT emit its own event?

No. The source copy is `merge_tree(MergeTreeArgs {..})` at
`crates/portuale/src/ebuild_merge/after_install.rs:208` (binary:
`ebuild_merge/from_binpkg.rs:453`), and neither it nor the VDB publish
(`after_install.rs:286`, `from_binpkg.rs:652`) calls `events::*`. In both
captures the only lines after `pkg_start` are build `phase` lines and the
final `pkg_done`; the payload/VDB appear with no corresponding event.

## 2. Why the candidate bracket is wrong

- `crate::events::phase` has exactly one call site for package phases:
  `crates/portuale/src/ebuild_phases/commands.rs:275`, inside the **source
  build** phase chain. Merge hooks are run by `ebuild_phases::run_single_phase`
  and emit nothing:
  - `preinst`: `crates/portuale/src/ebuild_merge/after_install.rs:180`
    (binary: `ebuild_merge/from_binpkg.rs:431` region, `run_hook("preinst")`)
  - `postinst`: `after_install.rs:367`
  - `prerm`: `ebuild_unmerge.rs:1246`
  - `postrm`: `ebuild_unmerge.rs:1278`
- The package events are emitted at:
  - `pkg_start`: `emerge_build/source_merge.rs:457` (source) and
    `emerge_getbinpkg.rs:1487` (binary); the build loops also emit it at
    `emerge_build/scheduler.rs:68` and `emerge_build/buildpkgonly.rs:128`.
  - `pkg_done`: `emerge_build/source_merge.rs:231` and
    `emerge_build/status.rs:705` (`ObservedRun::finish`), which is after the
    merge (and after `postinst`).
- A merge therefore has a reliable **end** (`pkg_done` after the merge) but no
  event at its **start**. `pkg_start`..`pkg_done` is a package *work* bracket:
  for a binary merge it is the merge, for a source build it is the build plus
  the merge (minutes for a real package).
- The VDB has a real merge marker: `-MERGING-<pf>` is created before
  `preinst` (`after_install.rs:177` → `ebuild_merge/vdb_entry.rs:10`) and
  published after the files-to-ROOT copy and the replace-loop
  (`after_install.rs:286` → `vdb_entry.rs:129`). It is not usable by the
  agent: it exists only inside a `$ROOT` the agent does not know (the job's
  environment is the service's, and `RunRequest` carries no `ROOT`), it ends
  before `postinst`, and **unmerge/depclean never create it**. It is also not
  a per-job signal: a stale `-MERGING-<pf>` from a killed merge is wiped by
  the next merge (`vdb_entry.rs:5`).

## 3. Agent plumbing the mechanism would need (verified)

None of this exists today; line numbers are the insertion points.

- **Pipe per job.** `attempt` creates the PTY and spawns at
  `crates/portuale-agent/src/runner.rs:1029` (spawn at `:1039`). A
  `pipe2(O_CLOEXEC)` would be created there; the read end would live in
  `State` (`runner.rs:112-123`, beside `master` at `:117` and `emulator` at
  `:120`), and the write end would be handed to the spawn. There is no
  `pipe2`/`dup2` use in `crates/portuale-agent/src` today.
- **Fixed fd through `pre_exec`.** `pty::spawn_in_new_session`
  (`crates/portuale-agent/src/pty.rs:68`) installs the one `pre_exec`
  closure at `:79` (`setsid` at `:80`, `TIOCSCTTY`). The write end must be
  `dup2`'d there to a fixed number **above 2** (the sink rejects 0/1/2,
  `crates/portage-util/src/event.rs:66-68`); `dup2` clears `FD_CLOEXEC`, so
  the descriptor survives the `exec` of the wrapper. This closure is the only
  child-side hook in the agent.
- **Env.** `wrapper_command` (`runner.rs:1102-1133`) builds the wrapper argv
  and currently sets only `TERM` (`:1131`). It must add
  `.env("PORTUALE_EVENT_FD", <n>)` for both `JobScope::None` and
  `JobScope::Systemd` (`systemd-run --scope`, `runner.rs:1116-1128`). A real
  check of the scope path was run here:
  `systemd-run --user --scope --quiet --collect --unit=p993-fdtest -- python3
  -c 'os.write(100, …)'` received both the environment variable and fd 100
  (`b'scope-env fd-ok'`), so scope mode does pass both. (`RunRequest.env_allow`
  only *names* variables from the agent's own env, `job.rs:76-78`; it cannot
  carry a per-job fd.)
- **Wrapper must not close it.** `job_exec::execute` (`job_exec.rs:27`)
  builds `Command::new(program)` at `:36` with the inherited environment and
  never closes descriptors; its own `pre_exec` (`:42-52`) only sets the
  process group and terminal, so the fd and variable reach the command.
- **The command consumes it.** `EventSink::from_env`
  (`crates/portage-util/src/event.rs:61`) removes `PORTUALE_EVENT_FD` at
  `:64`, sets `FD_CLOEXEC` at `:75` and `O_NONBLOCK` at `:80`. No ebuild
  phase or helper inherits it.
- **Reader thread and per-job set.** A dedicated thread reads the pipe and
  parses one JSON object per line (`format_event` shape; emit sites are
  `crates/portuale/src/events.rs:155` `pkg_start`, `:161` `phase`, `:177`
  `pkg_done`). It would update a `HashSet<cpv>` held next to the job, under
  its own lock, never the runner lock (`runner.rs:112`). A closed pipe leaves
  the last known set.
- **Adopted job.** `run_adopted` (`runner.rs:875`) recovers a job started by a
  previous agent from `pty.raw`/the stored master; it has no event pipe and
  the old read end died with the old process. The merge state is **Unknown**.
  Under `Systemd` the scope can still be killed, but that says nothing about
  the merge.
- **Sestante job.** `crates/sestante/src/lib.rs:31` installs
  `EventSink::from_env()`, which *removes* the variable, and sestante emits
  only `file_changed` (`crates/sestante/src/events.rs:27`). Its own children
  never see `PORTUALE_EVENT_FD`, so a merge that sestante might trigger is
  invisible: **Unknown**.
- **Program list the agent can actually receive.** `split_program`
  (`crates/portuale-agent/src/auth.rs:197-231`) admits `emerge`,
  `portuale emerge`, `sestante revdep-rebuild`, `sestante qcheck`,
  `revdep-rebuild` and `qcheck`. `mrg` is not admitted today; the rule below
  still names it, as the plan asks, so a future admission does not open the
  hole.

## 4. State rule

The plan's proposed rule keyed on “has an event pipe” is not sufficient: a
job can have a healthy pipe and still emit nothing while it removes packages
(1c). The corrected rule that the evidence supports is:

| State | Condition | Kill |
|---|---|---|
| `InMerge` | a cpv is between `pkg_start` and `pkg_done` (only bracket the events offer) | refused |
| `NotInMerge` | a merger program's pipe is open **and** at least one `pkg_done` was seen, with no later `pkg_start` for any cpv | allowed |
| `Unknown` | no pipe (adopted), no package event ever seen (unmerge/depclean, pretend, resolve, sync, a silent program), or any other program that never writes `pkg_*` | refused for a merger program, allowed otherwise |

Merger programs (a job that can write `$ROOT`): `emerge`, `portuale emerge`,
`mrg`, `portuale mrg`, `sestante` (and its `revdep-rebuild`/`qcheck`
applets), `revdep-rebuild`. Every other program (for example `qcheck` alone,
or a test `sh`) is `NotInMerge` when its pipe cannot produce `pkg_*` events.

Two problems remain and are why this task stops rather than committing:

1. **`InMerge` is too wide for source builds.** It is `pkg_start`..
   `pkg_done`, which includes the whole build (1a: 1.97→2.30 for a trivial
   package). A forced kill is the tool for a hung build; refusing it for the
   entire build defeats #993. Tightening it to “last phase event ..
   `pkg_done`” relies on `phase install` being the last build phase and on
   nothing else happening after it, which is a heuristic, not a marker.
2. **unmerge/depclean are invisible.** Their pipe is silent for the whole
   run (1c), so the corrected rule must call an empty stream `Unknown` and
   refuse; that is safe but means a hung unmerge/depclean can only be
   cancelled, never force-killed. This is a narrower loss than a half-removed
   package, but it is a product decision.

The owner should choose one of: (a) accept the coarse
`pkg_start`..`pkg_done` window and the empty-stream `Unknown` rule; (b) use
“last build `phase` .. `pkg_done`” plus the empty-stream `Unknown` rule; or
(c) add explicit merge/unmerge boundary events (`merge_start`/`merge_done`,
or `phase preinst`/`prerm` emissions) so the agent has a real marker. Option
(c) is the only one that detects the actual merge start; it changes the
events of #983 and needs an owner decision.
