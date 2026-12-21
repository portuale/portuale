# Merge-path safety gate: backlog 1074 (2026-12-21)

Build: portuale `main` at `cdb94986` plus the uncommitted #1074 change (release build, up to date). Bed image
`localhost/test-portuale:latest` with Portage 3.0.84-r1, run through the `l1-merge-gate.txt` list
(`sys-libs/glibc`, `app-shells/bash`), default `files` VDB backend. Files touched on the merge path:
`emerge_build/source_merge.rs` and `emerge_build/resume.rs` (the saved resume list gets one more key).

| Pass | Command | Report | Result |
|---|---|---|---|
| 1 (build and merge) | `l1-merge-from-binpkg.sh atomlists/l1-merge-gate.txt` | `logs/l1-20261221T204251Z/l1-report.txt` | merged 2/2, 0 hard, 0 unexplained, health 0 failures |
| 2 (re-merge over the running pair) | `L1_SKIP_BUILD=1 L1_CONSUME_REINSTALL=1` same script | `logs/l1-20261221T211615Z/l1-report.txt` | merged 2/2, 0 hard, 0 unexplained, health 0 failures |

Not run: the `sqlite` and `redb` VDB backends (`L1_PORTUALE_VDB=...`).
