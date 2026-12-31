# Merge-gate evidence: backlog/open-1515

The merge-path change checked here is the removal of the unmerge scratch copy
after an upgrade (`ebuild_merge/after_install.rs`, commit 930908111, already on
main). Run from `../pmtest` at portuale c41632c6c with
`differential-test-bed/atomlists/l1-merge-gate.txt` (sys-libs/glibc and
app-shells/bash), each VDB backend as a first merge and a re-merge
(`L1_CONSUME_REINSTALL=1`). Every run: rc 0, merged_count 2 on both sides,
hard 0, UNEXPLAINED 0, payload diffs 0, health 0 failures introduced.

- files: `l1-20261231T000133Z`, re-merge `l1-20261231T001021Z`
- sqlite: `l1-20261231T001907Z`, re-merge `l1-20261231T002754Z`
- redb: `l1-20261231T003643Z`, re-merge `l1-20261231T004533Z`

The bed warned that `/.gentoo/repos` differs from `repo-pins.txt`.
