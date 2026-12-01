# Handoff: #864 S6c-3, the real-seed cell in the bed's VMs (2026-12-01)

Read first: `LLM/09.864-sestante-catalyst.opus.md` §10 (what `--run` does) and §11
(the cell design). This file is only the state of the world and the next steps.

## Where the code stands

- portuale branch `sestante-bootstrap`: S0 to S6c-2 are done and committed
  (`catalyst --run` is e21e9a01; plan §11 is 128f3283). Tests of
  `cargo test --release -p sestante` are all green. Nothing is pushed.
- Not verified anywhere yet: a real build with a seed, the SquashFS mount of
  `--setup`, the builder binary against a seed's glibc, stage2's `bootstrap.sh`
  with portuale's `emerge`. That is what S6c-3 is for.

## Why the cell is not written

The cell needs the golden VM image, and `vm/make-image.sh` stopped at the
offline customize step:

    qemu-nbd: Failed to open /dev/nbd0: No such file or directory

The `nbd` kernel module is loaded on the host but the container has no
`/dev/nbd*` nodes. The owner restarts the container with the nodes passed in
(and `libvirtd` running) and then runs `vm/make-image.sh`. The script runs as a
normal user and uses `sudo` itself for nbd and mount; `nbd_dev` in
`vm/vm-common.sh` tries `modprobe nbd` and takes the first `/dev/nbdN` without
`/sys/block/nbdN/pid`.

## What was changed in pmtest on the way (branch `sestante-bootstrap`)

The pinned Gentoo image `20260913T163055Z` is gone from the mirror (Gentoo keeps
only the latest autobuilds), and `curl -sS` saved the 404 page as the image, so
the failure looked like a bad signature. Fixed in `differential-test-bed/vm/`:

- `pins.sh`: `IMAGE_TS=20261129T170102Z`,
  `DI_SHA256=f751c3b9a0a91ac21460ecec0f06d5d6c6bcc433945f130e17bbebcdd7f34abe`
  (from the clearsigned `.sha256`; the signature verifies with the Gentoo
  releng key 534E4209AB49EEE1C19D96162C44695DB9F6043D).
- `make-image.sh`: `curl -fsS`, so a 404 stops with an error.
- The bad files in `vm/work/` were deleted. If `make-image.sh` stops again,
  check that `vm/work/base-di-*.qcow2` is about 1.2 GB, not 2 KB.
- Owner rule: the pin changed, so L0 and L1 (container and VM) must be run once
  to re-validate it. The owner asked NOT to run them yet. Do that before relying
  on the new base for anything else.

## Next steps once `vm/work/` has the golden image

1. Ask the owner (still open): which seed (the stage3 tarball and profile; my
   proposal is stage3 amd64 openrc, profile `default/linux/amd64/23.0`), and
   whether to try stage2's `bootstrap.sh` with portuale's `emerge` (I advise yes;
   a failure is reported as the cell's result, not as a script error).
2. Write `pmtest/differential-test-bed/run/l6-catalyst-stages-vm.sh`, modelled on
   `run/l2-portuale-builder-vm.sh` (it uses `vm_overlay`, `vm_push_pm`,
   `vm_run_boot` from `vm/vm-lib.sh`; helpers `vm_ip`, `wait_for_ssh`, `vm_ssh`,
   `vm_define`, `vm_down` are in `vm/vm-common.sh`). Design in plan §11: one
   throwaway guest, push `portuale` and `sestante`, the seed and a catalyst tree
   (`/usr/share/catalyst`), then for stage1, stage2, stage3 in turn
   `sestante catalyst -f stageN.spec --run` and `--finish` (each stage is the
   next one's seed), pull back tarballs, `CONTENTS.gz`, `DIGESTS` and logs.
   Grade: every step exits 0; each tarball unpacks; stage3 has `/bin/bash`, a VDB
   and no builder in `/usr/local/bin`; the seed's `/usr/bin/emerge` replaced by
   ours starts. The specs come from catalyst 4.2.0 `examples/` (the sources are
   in the owner's `3rdparty`; `LLM/tools/catalyst/` has the compare scripts).
3. Run it through `sh LLM/tools/scope/scoperun.sh <slug> <log> <cmd>` after
   `sh LLM/tools/check-work-space.sh`. Expect many hours and tens of GB.
4. Commit pairing: the cell is a pmtest commit (first), then a portuale commit
   quoting its short sha, on branches of the same name (`sestante-bootstrap`).
   The glibc+bash merge-path gate applies to portuale as builder, so the cell's
   result also serves as that evidence for this use.
5. When S6c-3 is done: flip the plan's `Status:` header and the #864 entry in
   `LLM/backlog-tasks-sestante.md` in the same commit (AGENTS.md rule 11), and
   append a paragraph to `LLM/what-this-proves.md`.

## Standing rules for this work

Commits standalone unless the pairing rule applies; never push unless asked;
trailer `Co-Authored-By: Claude Sonnet 5.5 <noreply@anthropic.com>`; sestante
tests live in `crates/sestante/tests`, never in pmtest; never use `pgrep`/`ps`
for job liveness; answer the owner in Italian.
