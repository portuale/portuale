---
name: portuale-fs-test-runs
description: Use when the owner points at a /Portuale/<timestamp> run directory, says an fs-test.sh run finished, or relays an automatic fs-check finding — comparing what Portage and portuale left on a real filesystem, deciding which differences matter, and tracing one to the code. Covers the run layout, the scripts that make it, and the reading order.
---

# Reading an `fs-test` run

`fs-test.sh` takes the `seed-desk` LXC container (on ZFS) back to one snapshot
(`@pre`), updates it once with Portage and once with portuale, and keeps the
logs and the filesystem diffs of both. It exists to catch what fixtures cannot:
a real installation that ends up worse (charter properties) after our update.

## Who runs what

- The scripts live in the sibling repo `../seed-desk-ci` (`fs-test.sh`,
  `fsrun-analyze.py`, `fsrun-plan-diff.py`, `fs-check.py`, `fs-test-remote.sh`;
  its `README.md` has the host setup). They run as root **on the host** (a timer
  fires about every 8 hours; the owner also starts one by hand, for example
  `./fs-test.sh --base <snapshot> --no-update`).
- **You never start a run.** Ask the owner for one, and suggest the exact
  command line. Do not edit `fs-test.sh` or the host scripts while a run is going
  (`portuale-agents-and-jobs`).
- The run directories are under `/Portuale/<timestamp>/` and are visible from this
  container. Read them; never delete or rewrite one. Quote them as evidence by
  full path (`/Portuale/<timestamp>/<container>/<file>`).
- The container itself is reachable with `ssh seed-desk` (root). Use it for a
  read-only probe, and `strace` is installed there. `/Portuale/bin/portuale` is
  the binary the run used. Its `/etc/portage` and `/var/lib/portage` are symlinks
  into `/.gentoo/`.

## What a run directory holds

One run can test several containers. The run directory holds what is common,
and each container has its own subdirectory, `<run>/<container>/` (for example
`<run>/seed-desk/`):

| At the run root | Meaning |
|---|---|
| `summary.md` | One outcome line per container. |
| `run.log` | Timeline of the whole run. |
| `repo-heads.txt` | The git HEAD of each repo (the Gentoo tree changes between runs); copied into each container directory. |

Runs made before this layout have the files below directly in the run root.

The files in `<run>/<container>/`:

| File | Meaning |
|---|---|
| `report.md` | Outcome table (rc, seconds, zfs diff lines), repo HEADs, tail of each log. |
| `analysis.md` | From `fsrun-analyze.py`: warning signals, packages added/removed, "only X removed" sections. Read this first. |
| `fs-check-report.md` | Only if `fs-check.py` found something to investigate: deterministic checks plus an optional local-LLM verdict. |
| `<pm>.plan/merge/depclean.emerge.log` | The emerge steps per package manager (`portage.*`, `portuale.*`), with `.rc` and `.secs`. |
| `<pm>.plan-tree`, `<pm>.depclean-plan` (`.emerge.log`) | `emerge -pt` of `@world` and `emerge -pv --depclean`, taken before any merge. |
| `portuale.plan-json.json`, `portuale.plan-debug.emerge.log` | `--json` plan (`required_by` per entry) and `--debug` resolver trace. |
| `portage.plan-only` | Marker: Portage only planned (`--portage-plan-only`), so it has no merge, diff or post-run state. |
| `<pm>.diff`, `<pm>.diff.filtered`, `only-<pm>.txt` | `zfs diff` against `@pre`; the "only" files are paths one side changed alone. |
| `state-pre`, `state-portage`, `state-portuale` | `installed.txt`, `world.txt`, `emerge-info.txt`, `repos_config.txt`, a `config+vdb-meta.tar.zst`. |
| `<pm>.zfs.zst`, `<pm>.send-size` | The incremental stream of each run. |

## Reading order

1. `summary.md` at the root, then per container `report.md` and
   `analysis.md`: return codes, seconds (a plan that is 10x slower is a
   finding), `backtrack` counters, `!!!` lines, depclean removed/required.
2. If `fs-check-report.md` exists, read what it flagged. The checker may explain
   a hard difference, never excuse one.
3. The section **"only portuale removed (Portage kept them)"** is the dangerous
   one: a depclean that removes what Portage keeps can break the system: the end state of a plan must be consistent, and
   only inside a single `emerge` run may it be temporarily inconsistent. Look at
   it before anything else.
4. `fsrun-plan-diff.py <run>` compares the plans line by line.
5. Paths outside `/usr`: they are where unintended writes show up (VDB files, files under
   `/root`, `/run`, work dirs, config memory). Compare `only-portuale.txt` against
   `only-portage.txt` and ask, for every extra path, which code wrote it and why.
6. For an installed package that differs, extract the state tarball into the
   scratchpad and diff the two VDB entries.

## Deciding what matters

Apply the charter, not Portage's output as such (`portuale-oracle-probing`). A
difference matters when the user is worse off: a removal that leaves unmet
dependencies, an unwritten or wrongly written VDB file that something reads, a
stray write into a user directory, a plan that fails or takes far longer. A
difference with no consumer (a file nothing reads, an ordering of equal
choices) is a note, not a bug. Before blaming either side, check that both
saw **identical effective options**: the container's `EMERGE_DEFAULT_OPTS`
carries `--getbinpkg`, which changes `bdeps` (`portuale-fixtures-and-captures`).

## From finding to fix

1. Quote the evidence paths, then find the writer in the code with `graft`
   (`graft ask`, `graft callers`).
2. Check what Portage does at that point (`portage-source-map`) as a hint.
3. Fix only what the user would feel. Prefer the smallest change; do not rewrite
   an identical file (`env-update`, config memory), do not create what Portage
   only repairs.
4. File anything not fixed with a free backlog number and the run path as
   `Evidence:`. If the fix touches the merge path, the glibc+bash gate applies
   (`portuale-ebuild-merge`).
5. A run that cannot be explained by the scripts' logs needs the owner: ask for
   the container state or a re-run, do not guess.
