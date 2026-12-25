# Merge gate, backlog/open-1222

2026-12-23, binary built from portuale `26370aeaf`, pmtest `2b27b71`.
`l1-merge-from-binpkg.sh` with `atomlists/l1-merge-gate.txt` (sys-libs/glibc,
app-shells/bash), on a frozen copy of the binary.

| VDB backend | first merge | re-merge (`L1_CONSUME_REINSTALL=1`) |
|---|---|---|
| files | rc 0 | rc 0 |
| sqlite | rc 0 | rc 0 |
| redb | rc 0 | rc 0 |

Last cell: merged 2/2 on both sides, 0 hard, 0 unexplained, 0 payload diffs,
0 health failures introduced.

## Second run, 2026-12-23

Binary built from portuale `b1c86c253` (after the remote removal and world
items), pmtest `test_1170` commit. Same two atoms, same six cells (files,
sqlite, redb; first merge and re-merge): all rc 0, gate rc 0. The later
commit `dea3c4fca` adds a read-only ledger listing and touches no merge code.

## Third run, 2026-12-23

Binary built from portuale `202b907ec` plus the uncommitted #1176 change
(blockers refuse a run that printed no list; `--keep-going` drops blocker
owners). Same two atoms, same six cells (files, sqlite, redb; first merge and
re-merge): all rc 0, 0 hard, 0 unexplained.

## Fourth run, 2026-12-23

Binary built from portuale `98c03c990` plus the uncommitted #1181/#1182
change (a failed `[uninstall]` row is reported and fails the run;
`emerge_build/failure.rs`), pmtest `89e2293`. Same two atoms, same six cells
(files, sqlite, redb; first merge and re-merge): all rc 0, merged 2/2 on both
sides, 0 hard, 0 payload diffs, 0 health failures introduced.

## Fifth run, 2026-12-24

Binary built from portuale `02d8050d3` plus the uncommitted #1194/#1195/#1196
changes (`--resume` installs the saved binary build; `emerge_getbinpkg.rs`,
`emerge_build/`, `mtimedb.rs`), pmtest with the new `test_1194`/`1195`/`1196`
files. Same two atoms from the existing pkgcache (`L1_SKIP_BUILD=1`), same six
cells (files, sqlite, redb; first merge and re-merge): all rc 0, merged 2/2 on
both sides, 0 hard, 0 unexplained, 0 payload diffs, 0 health failures
introduced.

## Sixth run, 2026-12-24

Binary built from portuale `56a26b5c3` plus the uncommitted #1205 change
(env-update renames a temporary over its generated files; `env_update.rs`, run
after every merge). pmtest `c3980e7`. Same two atoms from the existing pkgcache
(`L1_SKIP_BUILD=1`), same six cells (files, sqlite, redb; first merge and
re-merge): all rc 0, merged 2/2 on both sides, 0 hard, 0 unexplained, 0 payload
diffs, 0 health failures introduced.

## Seventh run, 2026-12-24

Binary built from portuale `707acaece` plus the uncommitted #1206 change
(env-update writes nothing outside `ROOT`; `env_update.rs`). pmtest `c3980e7`.
Same two atoms from the existing pkgcache (`L1_SKIP_BUILD=1`), same six cells
(files, sqlite, redb; first merge and re-merge): all rc 0, merged 2/2 on both
sides, 0 hard, 0 unexplained, 0 health failures introduced, no "not writing"
warning.

## Eighth run, 2026-12-24

Binary built from portuale `ce150ef29` plus the uncommitted #1201 change (a
binary build the index names is that file or none; `emerge_getbinpkg.rs`).
pmtest `54fdcfb`. Same two atoms from the existing pkgcache (`L1_SKIP_BUILD=1`),
same six cells (files, sqlite, redb; first merge and re-merge): all rc 0, merged
2/2 on both sides, 0 hard, 0 unexplained, 0 payload diffs, 0 health failures
introduced.

## Ninth run, 2026-12-25

Binary built from portuale `450175dec` plus the uncommitted #1378 change
(`binpkg-ignore-signature` reaches a `PORTAGE_BINHOST` host, and the refusal
of an unsigned package says how to accept it; `emerge_getbinpkg.rs`,
`binrepo.rs`, `resolve/mod.rs`). pmtest `ed76a96` plus the new #1378 test.
`sys-libs/glibc` and `app-shells/bash`, six cells (files, sqlite, redb; first
merge and re-merge): all rc 0. L0 resolver bed: 120 probes, 0 unexplained,
0 portuale invariant violations.
