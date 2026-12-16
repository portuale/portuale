# Handoff: #864 S6c-3, the real-seed cell in the bed's VMs (updated 2026-12-14)

**State 2026-12-14: direct QEMU works and the cell runs up to stage1's emerge (twenty runs, the last stops on #1053; see `LLM/09.864-sestante-catalyst.opus.md` §14). The passages below that say the cell is "not written" or blocked on KVM are history.**

Read first: `LLM/09.864-sestante-catalyst.opus.md` §10 (what `--run` does), §11
(the cell design) and §13 (state today). This file is the state of the world, the
commands to try the VM stack alone, and the next steps.

## Where the code stands

- S0 to S6c-2 are done and on `main` (`catalyst --run` is e21e9a01). The tests of
  `cargo test --release -p sestante` are green. Nothing is pushed.
- Not verified anywhere yet: a real build with a seed, the SquashFS mount of
  `--setup`, the builder binary against a seed's glibc, stage2's `bootstrap.sh`
  with portuale's `emerge`. That is what S6c-3 is for.
- The cell script `pmtest/differential-test-bed/run/l6-catalyst-stages-vm.sh` is
  **not written**: it cannot be tried until a guest boots here.

## State of the host, 2026-12-13

Done and checked:

- The golden image is in `pmtest/differential-test-bed/vm/work/golden.qcow2` (built
  on another machine by the owner; 20 GiB virtual, backing file the local
  `base-di-amd64-cloudinit-20261129T170102Z.qcow2`, snapshot `golden`;
  `qemu-img check` finds no errors). The pin of that base is in `vm/pins.sh`.
- `libvirtd` runs, with `auth_unix_rw = "none"` in `/etc/libvirt/libvirtd.conf`
  (owner change; polkit does not exist in this container).
  `virsh -c qemu:///system list --all` answers; network `default` is active.
- `/etc/libvirt/qemu.conf` has `security_driver = "none"` and `remember_owner = 0`
  (owner change, for the `trusted.libvirt.security.dac` xattr error).

Blocking:

- **`/dev/kvm` is not usable by libvirt's QEMU.** Only the user `vivo` opens
  `/dev/kvm` and `/dev/nbd0`. The container's root (uid 0 mapped to host
  1000000; `uid_map` `0 1000000 500`) gets `Permission denied` even when the node is
  mode 666, so the cause is not the file mode. `sudo sh -c 'exec 3<>/dev/kvm'` and
  `sudo -u qemu sh -c 'exec 3<>/dev/kvm'` both fail; `qemu-system-x86_64 -accel kvm
  -machine q35 -display none -S` as `vivo` runs. A restart of `libvirtd` put the
  node back to mode 660, and the owner reports that something else in the
  container manager resets it.
- Symptoms in libvirt: `virsh -c qemu:///system domcapabilities --virttype kvm`
  prints `error: Unable to open /dev/kvm: Permission denied`, and `virt-install`
  warns `KVM acceleration not available, using 'qemu'` (software emulation: far too
  slow for hours of Gentoo builds).
- Last error seen before KVM, not rechecked after the `qemu.conf` change:
  `Unable to set XATTR trusted.libvirt.security.dac on
  /var/lib/libvirt/qemu/domain-N-<name>/master-key.aes: Operation not permitted`.

What the owner can still try, in this order:

1. Run QEMU as `vivo`: in `/etc/libvirt/qemu.conf` set `user = "vivo"`,
   `group = "users"`, `dynamic_ownership = 0`; `systemctl restart libvirtd`.
2. Make the container manager keep `/dev/kvm` and `/dev/nbd0` open to the
   container's root (a device rule or passing the nodes to uid 1000000), not only to
   `vivo`.
3. Run the cell on the machine where the image was built (the script is written
   to take every path from the environment, see below).

## Commands to try the VM stack alone (no catalyst)

Run them as the normal user `vivo`, from the pmtest checkout. `VM_WORK` points at the
directory that holds the golden image.

```
# 1. KVM and libvirt answer (both must print without error)
virsh -c qemu:///system domcapabilities --virttype kvm | head -3
virsh -c qemu:///system net-list --all

# 2. does QEMU open KVM as the user that libvirt will run it as?
timeout 5 qemu-system-x86_64 -accel kvm -machine q35 -display none -S -monitor none; echo rc=$?   # 124 = it ran

# 3. one throwaway guest on the golden image, label porttest-864-probe
cd /home/vivo/repo/PORTUALE/pmtest/differential-test-bed
export VM_WORK=$PWD/vm/work
. vm/vm-common.sh; . vm/vm-lib.sh
L=porttest-864-probe
ip=$(vm_run_boot $L)                       # overlay + seed ISO + virt-install + wait for ssh (up to 10 min)
vm_ssh "$ip" 'uname -r; nproc; free -g; df -h / /var/tmp; grep squashfs /proc/filesystems; which git tar2sqfs sqfs2tar rsync xz zstd tar'
vm_down $L "$VM_WORK/$L.qcow2"             # destroy, undefine, drop the overlay
rm -f "$VM_WORK/$L-seed.iso"
```

`vm_define` sends the `virt-install` output to `/dev/null`; to see its error run the
same `virt-install --connect qemu:///system ...` line by hand (the arguments are in
`vm/vm-common.sh`, function `vm_define`). A guest left over after a failure:
`virsh -c qemu:///system destroy <name>; virsh -c qemu:///system undefine <name> --nvram`.
Start long runs through `sh LLM/tools/scope/scoperun.sh <slug> <log> <cmd>`.

Things the probe should answer, because the cell design depends on them: is
`squashfs` in the guest kernel (`--setup` mounts the snapshot with it), are `git`,
`tar2sqfs`/`sqfs2tar` and `rsync` installed (`catalyst -s` and `--prepare` call
them), does the guest reach `distfiles.gentoo.org`, and how much free disk there is.

## What the cell needs (decided 2026-12-13)

Owner answers 2026-12-13: the seed is the stage3 amd64 **openrc** tarball with profile
`default/linux/amd64/23.0`; stage2 **does** try `bootstrap.sh` with portuale's
`emerge`, and a failure is the cell's result, not a script error.

Design, from plan §11 plus what was found:

- One throwaway guest on `vm_overlay`. The golden disk is 20 GiB: too small for the
  seed, three chroots, packages and tarballs (tens of GB). Attach a second
  virtio disk (`qemu-img create -f qcow2 scratch.qcow2 80G`, `virsh attach-disk
  ... --targetbus virtio --subdriver qcow2`), `mkfs.ext4` it in the guest and mount
  it as the `storedir`.
- Seed: on the host, read
  `https://distfiles.gentoo.org/releases/amd64/autobuilds/latest-stage3-amd64-openrc.txt`
  (clearsigned: verify with the Gentoo releng key) and download the tarball once
  into a host cache; push it to `<storedir>/builds/...` under the name that
  `source_subpath` expects.
- The share of catalyst 4.2.0 (`arch/*.toml`, and the example specs) comes from
  `/.gentoo/cache/distfiles/catalyst-4.2.0.tar.bz2` (the sources are GPL-2: take
  files as test input only). Push `arch/` to `/usr/share/catalyst/arch`.
- The snapshot: `sestante catalyst -s <treeish> --repo-uri <uri>` in the guest
  (needs `git` and `tar2sqfs`), or push a prebuilt snapshot.
- Push `portuale` and `sestante` (`vm_push_pm` pushes only `$PM_EMERGE`; the script
  pushes both) and run, for stage1, stage2, stage3 in turn:
  `sestante catalyst -f stageN.spec --run --builder-dir <dir>` then `--finish`.
  Each stage is the next one's seed. Pull back the tarballs, `CONTENTS.gz`,
  `DIGESTS` and the logs.
- Grade: every step exits 0; each tarball unpacks; stage3 has `/bin/bash`, a VDB and
  no builder in `/usr/local/bin`; the seed's `/usr/bin/emerge` replaced by ours
  starts. The glibc+bash merge-path gate applies to portuale as builder, so a
  green run is also that evidence.
- Use frozen copies of the binaries (profile `portuale-bed`, see the memory note
  `bed-frozen-binary-profile`) so that other sessions can rebuild `target/release`
  during the many hours of the run.
- Worktrees: a worktree does not hold `vm/work/`. Set `VM_WORK` to the main
  checkout's directory, as in the commands above. `graft` does not work in a
  worktree.

## State after the closing runs (2026-12-16)

The item is done (plan 09.864 §14.3). To rerun the cell, these are needed and live
on tmpfs (a container restart wipes them):

- `CELL_PORTAGE_CONFDIR`: releng's stage config plus a reference to `app-alternatives/ninja`
  (the pinned releng config lacks it).
- `CELL_EXTRA_DISTFILES`: `portage-3.0.81.3.tar.bz2` and `nano-9.1.tar.xz`; the mirrors no
  longer carry the first and the guest cannot download the second.
- `CELL_PRESEED_BUILDS`: a directory of `stageN-amd64-cell.tar.xz*`, with `CELL_STAGES=3`
  to run stage3 alone; add `CELL_SKIP_RUN=1` to only grade the tarballs there.
- `CELL_DIAG_TIMEOUT` and `CELL_LOO` for the failure diagnostics. The diagnostic reads
  `/var/log/portuale/*.log`, because `build.log` is an absolute symlink.
- A full run of 1, 2 and 3 takes about 3.5 hours and was not done as one run.

## Closing the item

When S6c-3 is done: flip the plan's `Status:` header and the #864 entry in
`LLM/backlog-tasks-sestante.md` in the same commit, and append a paragraph to
`LLM/what-this-proves.md`. Pairing: the cell is a pmtest commit first, then a
portuale commit quoting its short sha; same branch name in both; no push unless asked.
Also owed: the new pin of the base image (`vm/pins.sh`) needs L0 and L1 (container and
VM) run once to re-validate it; the owner asked not to run them before.

Single run (2026-12-16): l6full1, `CELL_STAGES="1 2 3"`, no preseed, 0 FAIL, about 3.5 hours; the earlier note that no one run covered all three stages no longer holds.

## Standing rules for this work

Commits standalone unless the pairing rule applies; never push unless asked;
trailer `Co-Authored-By: <actual model name>`; sestante tests live in
`crates/sestante/tests`, never in pmtest; never use `pgrep`/`ps` for job liveness;
answer the owner in Italian.
