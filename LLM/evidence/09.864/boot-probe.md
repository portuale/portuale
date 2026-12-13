# C2 boot probe: one throwaway guest, VM_BACKEND=qemu (2026-12-13)

Guest label `porttest-864-probe` on `golden.qcow2` (overlay), started through
`scoperun.sh vm864probe`, torn down with `vm_down` by an EXIT trap. Boot to ssh
took well under the 10 minute stop rule (first poll answered). Two probes were
run (the second only to check the squashfs module).

## Answers

- Kernel: `6.18.65`, 4 vCPU, 7 GiB RAM (VM_VCPUS=4, VM_MEMORY_MB=8192), no swap.
- squashfs: NOT in `/proc/filesystems` at boot, but it is a module
  (`CONFIG_SQUASHFS=m`, XZ/ZSTD/ZLIB/LZ4/LZO on, `/lib/modules/6.18.65/kernel/fs/squashfs/squashfs.ko`)
  and `modprobe squashfs` exits 0 and then lists `squashfs`. Loop is `CONFIG_BLK_DEV_LOOP=m`
  (`/dev/loop-control` exists, `losetup -f --show` works, `loop.ko` present). Overlay is a module too.
  The cell must `modprobe squashfs loop` before `--setup`.
- Tools present: git, rsync, xz, zstd, tar, gpg, curl, unshare, chroot, mkfs.ext4,
  emerge (`/usr/bin/emerge`), Python 3.14.10.
- Tools MISSING: `tar2sqfs`, `sqfs2tar` (needed by `catalyst -s` and `--prepare`),
  `lbzip2`, `pixz`. `unsquashfs`/`mksquashfs` also absent.
- curl from the guest: `curl -sI https://distfiles.gentoo.org` -> `HTTP/2 200`.
- Free disk: `/dev/vda2` 20G, 4.7G used, 15G avail (one fs for `/` and `/var/tmp`).
  Only `vda` plus two cdroms (seed iso, 1 GiB sr1) are visible: too small for three
  chroots, hence the 80G scratch disk of the cell.
- Guest repos: `/var/db/repos/{buildovl,gentoo,porttest}`; `/usr/share/openpgp-keys/gentoo-release.asc`
  exists in the guest; `/usr/share/catalyst` does not exist.

## Consequences for C3

- `tar2sqfs`/`sqfs2tar` are installed in the guest by the cell (`emerge -1 app-arch/squashfs-tools-ng`
  needs the tree and a compile; or push the host's binaries if they are compatible, see the script).
  If neither works the golden image must change: residue, not edited here.
- The cell uses `compression_mode = xz` in the catalyst.conf (no lbzip2/pixz); `xz` is installed.

## Cleanup check

After `vm_down`: pid file, port file, overlay, vars and seed gone from `$VM_WORK`;
`ocgrep.sh vm864probe` and `ocgrep.sh vm864probeb` print `STOPPED`.
