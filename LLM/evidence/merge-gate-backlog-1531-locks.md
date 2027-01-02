# Merge-gate evidence: Portage's locks, owners and userfetch (#1531, #1532, #1535-#1537)

The branch changes the locks a merge and an unmerge hold, the owners and modes
of what is written, and who downloads distfiles. It touches the merge path
(`ebuild_merge/`, `emerge_getbinpkg.rs`, `ebuild_unmerge.rs`), so the gate
applies. Code at `3fed19f9c`, pmtest `88f787e`; the beds print `-dirty`
because only `LLM/` documents were uncommitted. Run from `../pmtest` with
`differential-test-bed/atomlists/l1-merge-gate.txt` (sys-libs/glibc and
app-shells/bash), once per `L1_PORTUALE_VDB` backend: first run, then
`L1_SKIP_BUILD=1 L1_CONSUME_REINSTALL=1` over the running pair.

- files: `l1-20270102T145547Z`, re-merge `l1-20270102T153138Z`.
- sqlite: `l1-20270102T153336Z`, re-merge `l1-20270102T160840Z`.
- redb: `l1-20270102T161035Z`, re-merge `l1-20270102T164450Z`.

All six: rc 0, merged_count 2 on both sides, 0 hard findings, 0 unexplained,
0 failures introduced in the installed state.

L0 resolver, `l0-20270102T164654Z`: 120 probes, UNEXPLAINED 0.

No run had Portage and portuale working on one system at the same time. The
locking is checked by the contract tests, not by these beds.
