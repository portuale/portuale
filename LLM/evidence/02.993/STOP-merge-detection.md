# STOP — S0 cannot detect an in-progress merge from the event pipe

Plan: `LLM/02.993-agent-protocol-kill-input-events.opus.md`, Task 0, Step 4.
Base `344350d1`; full captures and plumbing are in
[`s0-merge-detection.md`](s0-merge-detection.md). Tasks 1–4 have not started.

## What was seen (verbatim)

### The claimed `preinst` phase event does not exist

Source build with `pkg_preinst`/`pkg_postinst` hooks
(`emerge -1 --buildpkg dev-libs/binpkgphasepkg`, root
`/var/tmp/p993-probe/binpkg-src/root`):

```
  1.9705 {"ev":"plan","entries":[{"category":"dev-libs","package":"binpkgphasepkg",…}]}
  1.9715 {"ev":"pkg_start","n":1,"of":1,"cpv":"dev-libs/binpkgphasepkg-1.0","kind":"source"}
  1.9875 {"ev":"phase","cpv":"dev-libs/binpkgphasepkg-1.0","phase":"setup"}
  2.0109 {"ev":"phase","cpv":"dev-libs/binpkgphasepkg-1.0","phase":"install"}
  2.3022 {"ev":"pkg_done","cpv":"dev-libs/binpkgphasepkg-1.0","ok":true,"duration_ms":330}
```

`pkg_preinst` ran at 2.2387 (it wrote `var/lib/binpkgphasepkg.phases`), the
payload was copied to `usr/share/binpkgphasepkg/payload.txt` at 2.2511 and the
VDB entry created at 2.2532 — **all after the last event and before
`pkg_done`**. There is no `phase preinst` line, and no event marks the start
of the merge. The only `events::phase` call site for package phases is
`crates/portuale/src/ebuild_phases/commands.rs:275`, in the source build
chain; the merge hooks go through `run_single_phase`
(`after_install.rs:180`, `:367`; `ebuild_unmerge.rs:1246`, `:1278`) and emit
nothing.

### An unmerge/depclean is completely silent while it removes files

```
argv: …/portuale emerge --unmerge dev-libs/binpkgrmpkg
rc: 0
--- events ---
(none)

hook log after: ['setup-2.0', 'preinst-2.0', 'postinst-2.0', 'prerm-2.0', 'postrm-2.0']
```

```
argv: …/portuale emerge --depclean
rc: 0
--- events ---
(none)
5.0546 disappeared: …/root/usr/share/binpkgrmpkg/payload-2.0.txt
5.0916 disappeared: …/root/var/db/pkg/dev-libs/binpkgrmpkg-2.0/CONTENTS
```

Both paths run `pkg_prerm` → delete files → `pkg_postrm` → drop the VDB entry
(`ebuild_unmerge.rs:1223`, hooks `:1246`/`:1278`; entry point
`pretend/removal/unmerge.rs:619`), and write nothing to `PORTUALE_EVENT_FD`.

## Why this is a STOP, not a rule

The plan's mechanism was “between the `phase` event `preinst` (or `prerm`) of
a cpv and its `pkg_done`”. That event does not exist. What does exist is
`pkg_start`..`pkg_done`: the end of the merge is marked, the start is not.
For a binary package that window happens to be the merge; for a source package
it is the whole build plus the merge (here 1.97→2.30 for a trivial package,
and minutes for a real one). A forced kill is precisely the tool for a hung
build, so refusing it for the whole build defeats #993.

The empty stream of an unmerge/depclean also breaks the proposed state rule:
the job has a healthy pipe, so the plan would call the empty set
`NotInMerge` and allow a forced kill while `pkg_prerm` and the file deletion
run — the half-removed package owner decision 7 exists to prevent. Treating
an empty stream as `Unknown` fixes removal but makes every pretend/resolve
job and every hung unmerge unforceable (only `cancel`).

The VDB `-MERGING-<pf>` marker is not a rescue: it is created before
`preinst` and published after the copy (`after_install.rs:177` →
`vdb_entry.rs:10`, `after_install.rs:286` → `vdb_entry.rs:129`), but it ends
before `postinst`, unmerge never creates it, and the agent does not know the
job's `$ROOT` (a `RunRequest` has no `ROOT`; the job's environment is the
service's).

## Question for the owner

Which rule should Task 1 implement?

- **(a) Coarse but simple:** `InMerge` = a cpv between `pkg_start` and
  `pkg_done`; `NotInMerge` = at least one `pkg_done` seen and no later
  `pkg_start`; `Unknown` = no pipe, no package event ever, or a non-merger
  program. Consequence: forced kill refused for the whole source build;
  unmerge/depclean are `Unknown` (refused).
- **(b) Tighter, heuristic:** `InMerge` = since the last build `phase` event
  for the cpv .. `pkg_done`; `NotInMerge` during the build before that; same
  `Unknown` rule. Consequence: a hung build can be force-killed; the window
  still starts at the last phase (usually `install`) and includes the
  post-install QA and any wait for a merge slot; relies on `install` being
  the last emitted phase.
- **(c) Real marker:** add explicit merge/unmerge boundary events
  (`merge_start`/`merge_done`, or emit `phase preinst`/`prerm`) and use them.
  Consequence: a small product change to the #983 event vocabulary, and the
  only option that detects the actual merge start; Task 1's tests can then
  write the real line.

If the answer is (a) or (b), Task 1's `kill_during_merge_is_refused` test must
write a `pkg_start` + `phase install` (a), or a `phase install` (b), instead
of the fictional `phase preinst` line in the plan. If (c), the event change
is its own slice before Task 1.

## Resolution (2026-12-05)

The owner chose **(c)**: add real merge/unmerge boundary events and use them.
Task 1 is preceded by a small slice that emits `merge_start {cpv}` before the
first file or VDB write and `merge_done {cpv}` after the merge (and the
unmerge, `prerm`..`postrm` and the VDB removal), with unit and contract pins.
The agent then tracks the cpvs between the two events; an empty stream with a
healthy pipe stays `Unknown`, so an unmerge cannot be force-killed
half-way. The plan's fictional `phase preinst` line is not used.
