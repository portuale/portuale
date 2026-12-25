---
name: portage-atlas
description: Use before fixing a backlog item filed as "portage-atlas comparison", and when you need the side-by-side Portage/Portuale scenarios behind it, a new comparison case, or the atlas of Portage functions with their forks, EAPI outcomes and Portuale counterparts (sibling repo ../portage-atlas).
---

# portage-atlas

A sibling repo, `../portage-atlas`: two SQLite databases (Portage and Portuale,
function by function) and scenarios that run both programs on the same case.
Its differences are comparisons, not verdicts: the charter still decides what is
correct (`portuale-oracle-probing`).

Commands below run from `../portage-atlas` unless they say otherwise. Read its
`README.md` once. Its path is relative to the portuale checkout; from a git
worktree give the absolute path.

## What must be there

| Need | For | If missing |
|---|---|---|
| `.venv` (`requirements.txt`) | `atlas.*` tools | see README |
| `atlas.db`, `portuale.db` (gitignored) | lookups | README, "Use" and "Portuale" |
| `.cache/src-<commit>/` (pinned Portage) | scenarios | README |
| unprivileged user namespaces (`unshare -rm`) | merge scenarios | cannot run them here |

Before looking anything up, check that the Portuale commit in `SOURCES.md` is
the one you are working on. If it is not, rebuild from `../portage-atlas` and
update `SOURCES.md`:

```
.venv/bin/python -m atlas.portuale ../portuale HEAD
```

It takes seconds and reads a commit, so uncommitted changes are left out.
Check `SOURCES.md` too before trusting a line number. The Portage database is
updated from `portage-atlas`, not from here: see its `UPDATING.md`.

## Look up a behaviour

```
.venv/bin/python -m atlas.ask func NAME       # forks, EAPI outcome, reason, calls, exits
.venv/bin/python -m atlas.ask callers NAME    # who calls it, under which condition
.venv/bin/python -m atlas.ask eapi 8 9        # forks that differ between two EAPIs
ATLAS_DB=portuale.db .venv/bin/python -m atlas.ask func NAME    # the Rust side
.venv/bin/python -m atlas.compare map NAME    # Portuale counterparts of a Portage function
.venv/bin/python -m atlas.compare missing lib/_emerge/   # nothing in Portuale points at these
.venv/bin/python -m atlas.compare coverage
.venv/bin/python -m atlas.compare scripts     # copied shell functions changed or dropped
```

- The **skeleton** (forks, calls, EAPI outcomes) is made by a program. The
  **reasons** are model-written: read the source before acting on one. A reason
  marked `code` was inferred; in samples some were wrong.
- "No counterpart" means no `// Portage:` comment or code note points at the
  function. It may be missing, unlabelled, or left out on purpose.
- Rust forks inside macro bodies are not seen.

## Work on a filed difference

Rows are numbered in `reports/portuale-compare-pilot.md`, which names each row's
case. `scenarios/backlog.tsv` maps each row to its backlog number (`-`: not
filed); `run.py --backlog 1397,1401-1403` selects rows by those numbers. After
filing new rows, add their numbers to that file, or send them to the session
that owns the repo. Check the title of the backlog entry anyway: a slip has
happened.

Build first, then copy the binaries, so that a later `cargo build` does not
change what is being run:

```
# from portuale
cargo build --release
mkdir -p "$B" && cp target/release/portuale target/release/sestante "$B"/
ln -sf portuale "$B"/emerge
# from ../portage-atlas
python3 -B scenarios/run.py --rows 173 "$B"/emerge
```

`B` is a private scratch directory. `present`: Portuale still behaves as
reported. `gone`: it no longer does. `unclear`: the run failed where the check
needs a result. Each row's line names its log and command, and `[run N]` marks
that command in `<case>.log`, which has both programs' output. The last line
names the log directory; `<case>.json` has the runs.

1. Before editing, confirm the row reads `present`.
2. Read the case in `scenarios/cases/` and its log. Note the configuration it
   runs under. A fix that acts only under a setting the case does not use leaves
   the row `present`: run or write a case with that setting.
3. Fix from the charter, PMS and Devmanual, not to make outputs equal. A row can
   read `gone` with behaviour that is still wrong, and a behaviour kept by owner
   decision keeps reading `present`: say so in the backlog entry.
4. Write the failing test in `../pmtest/pytests-contract-suite/` before the code.
   The scenario is not a contract test. Then the usual rules apply: AGENTS.md
   "Verification before done" (`LLM/tools/gate.sh`), the merge-path gate when the
   change touches it, `portuale-slice-delivery` for pairing and backlog close-out.
5. After a change to the resolver, merge or phases, also run every row and compare
   with the last run. It takes over ten minutes, so start it from portuale as a
   scope:

```
sh LLM/tools/scope/scoperun.sh atlas-rows "$B"/rows.log \
    sh -c 'cd ../portage-atlas && python3 -B scenarios/run.py "$1"' sh "$B"/emerge
```

`run.py` derives `ebuild`, `portageq` and `quickpkg` from the `emerge` path, with
`sestante` beside it.

## Write a new case

Put it in `scenarios/cases/`, run it from the repo root.

- Resolver only: `both.case(runs, **playground)` (`scenarios/both.py`).
- Real merges: `merge.merge_case(label, steps, ebuilds, ...)`
  (`scenarios/merge.py`): each side gets its own `ROOT`, configuration and
  `/var/tmp`, and files and installed database are compared after every step.
- `CMP_JSON=out.json` records the results `run.py` reads. To have a case checked,
  add a row to `CHECKS` in `scenarios/run.py`.

Traps met so far:

- Without `PYTHONPATH=.cache/src-<commit>/lib` a case imports the installed
  Portage. `run.py` sets it.
- Run one side's expectation against the other: a check that also holds for
  Portage proves no difference.
- A helper that exports `DISTDIR` (`g22_lib`) hides how `make.conf` is read.
- `If-Modified-Since` has one-second resolution: sleep between two publications
  of a binhost index.
- Expected noise: Portuale writes `/etc/ld.so.conf`, lacks some empty files under
  `/var/lib/portage`, orders `FEATURES` differently, and reads the host's
  `make.globals`.
- A case run by itself may need arguments; with none it can do nothing and still
  exit 0.

## Limits

- `portage-atlas` has its own history and is usually another session's checkout:
  read and run it, commit there only when the owner asks, apart from the
  portuale/pmtest pair.
- Portage is pinned in `atlas/build.py`; EAPI 5, 7, 8, 9, 10 are the ones that
  matter.
- Gentoo does not accept AI-assisted contributions (Council policy 2024-04-14):
  tell the owner before anything found here goes upstream.
