# Merge-path safety gate: branch backlog/atlas-1225-split-emerge-oc (2026-12-28)

Pure-move splits touched the merge path in `crates/portuale/src/ebuild_merge/` (`from_binpkg.rs`, `after_install.rs`), `crates/portuale/src/emerge_build/scheduler.rs` and `crates/portuale/src/emerge_getbinpkg.rs`.

Run from `../pmtest` against the release binary built from this branch (`PMTEST_NO_BUILD=1`), reusing the cached `sys-libs/glibc` and `app-shells/bash` binpkgs and forcing the re-merge over the running pair:

```
L1_SKIP_BUILD=1 L1_CONSUME_REINSTALL=1 \
  differential-test-bed/run/l1-merge-from-binpkg.sh \
  differential-test-bed/atomlists/l1-merge-gate.txt
```

| Pass | Report | sys-libs/glibc and app-shells/bash |
|---|---|---|
| re-merge (`L1_CONSUME_REINSTALL=1`) | `pmtest/differential-test-bed/logs/l1-20261228T104857Z/l1-report.txt` | Portage and portuale each merged 2 packages (`merge_rc 0`); 0 hard findings, 0 unexplained; health of the installed state: 0 failure(s) introduced by the merge |

The run exited 0. Default `files` VDB backend only; the `sqlite` and `redb` variants were not run.
