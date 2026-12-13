# QEMU direct probe (no guest started)

- Date: 2026-12-13T19:15:49-00:00
- Working dir: /var/tmp/b859/portuale (worktree)
- Bed dir: /var/tmp/b859/pmtest/differential-test-bed
- VM_WORK=/home/vivo/repo/PORTUALE/pmtest/differential-test-bed/vm/work
- User: uid=1000(vivo) gid=100(users) groups=100(users),556(jobserver),3(sys),4(adm),6(disk),10(wheel),27(video),250(portage)
- HEAD: 4272f4cfdb5448894cdb57067adf9e729fa45e72
- Worktree status (porcelain):
```
?? LLM/09.859-batch-859-864-1042.opus.md
?? LLM/evidence/09.864/
```

## 1. QEMU startup, no guest

```sh
timeout 5 qemu-system-x86_64 -accel kvm -machine q35 -display none -S -monitor none; echo rc=$?
```

```
qemu-system-x86_64: terminating on signal 15 from pid 708817 (timeout)
rc=124
```

## 2a. QEMU user netdev

```sh
qemu-system-x86_64 -netdev help | grep -w user
```

```
user
vhost-user
rc=0
```

## 2b. QEMU version

```sh
qemu-system-x86_64 -version
```

```
QEMU emulator version 10.2.3
Copyright (c) 2003-2025 Fabrice Bellard and the QEMU Project developers
rc=0
```

## 3a. golden.qcow2 check

```sh
qemu-img check $VM_WORK/golden.qcow2
```

```
No errors were found on the image.
44346/327680 = 13.53% allocated, 22.50% fragmented, 0.00% compressed clusters
Image end offset: 2907701248
rc=0
```

## 3b. golden.qcow2 info

```sh
qemu-img info $VM_WORK/golden.qcow2
```

```
image: /home/vivo/repo/PORTUALE/pmtest/differential-test-bed/vm/work/golden.qcow2
file format: qcow2
virtual size: 20 GiB (21474836480 bytes)
disk size: 929 MiB
cluster_size: 65536
backing file: /home/vivo/repo/PORTUALE/pmtest/differential-test-bed/vm/work/base-di-amd64-cloudinit-20261129T170102Z.qcow2
backing file format: qcow2
Snapshot list:
ID      TAG               VM_SIZE                DATE        VM_CLOCK     ICOUNT
1       golden                0 B 2026-12-13 08:59:08  0000:00:00.000          0
Format specific information:
    compat: 1.1
    compression type: zlib
    lazy refcounts: false
    refcount bits: 16
    corrupt: false
    extended l2: false
Child node '/file':
    filename: /home/vivo/repo/PORTUALE/pmtest/differential-test-bed/vm/work/golden.qcow2
    protocol type: file
    file length: 2.71 GiB (2907636224 bytes)
    disk size: 929 MiB
rc=0
```

## 3c. VM work dir listing

```sh
ls -la $VM_WORK
```

```
total 2113676
drwxr-xr-x 2 vivo users         12 13 dic 10.03 .
drwxr-xr-x 3 vivo users         12  1 dic 18.20 ..
-rw-r--r-- 1 vivo users 1207828480 13 dic 08.53 base-di-amd64-cloudinit-20261129T170102Z.qcow2
-rw-r--r-- 1 vivo users        696 13 dic 08.53 base-di-amd64-cloudinit-20261129T170102Z.qcow2.sha256
-rw-r--r-- 1 vivo users        391  1 dic 08.16 build-20261201T081617Z.log
-rw-r--r-- 1 vivo users       1398  1 dic 08.24 build-20261201T082358Z.log
-rw-r--r-- 1 vivo users        817 13 dic 08.36 build-20261213T083604Z.log
-rw-r--r-- 1 vivo users        798 13 dic 08.37 build-20261213T083716Z.log
-rw-r--r-- 1 vivo users      16886 13 dic 08.59 build-20261213T085126Z.log
-rw-r--r-- 1 vivo users     378880 13 dic 08.53 build-seed.iso
-rw-r--r-- 1 vivo users 2907635783 13 dic 08.59 golden.qcow2
-rw-r--r-- 1 vivo users        141 13 dic 08.59 golden.qcow2.sha256
rc=0
```

## 4. OVMF firmware files

```sh
ls -la /usr/share/edk2/OvmfX64/OVMF_CODE_4M.qcow2 /usr/share/edk2/OvmfX64/OVMF_VARS_4M.qcow2
```

```
-rw-r--r-- 1 root root 3674112 15 mag  2026 /usr/share/edk2/OvmfX64/OVMF_CODE_4M.qcow2
-rw-r--r-- 1 root root  561152 15 mag  2026 /usr/share/edk2/OvmfX64/OVMF_VARS_4M.qcow2
rc=0
```

## 5a. /dev/kvm

```sh
ls -l /dev/kvm; echo rc=$?
```

```
crw-rw---- 1 vivo nobody 10, 232 13 dic 19.15 /dev/kvm
rc=0
```

## 5b. /dev/kvm open

```sh
(exec 3<>/dev/kvm) && echo kvm-open-ok
```

```
kvm-open-ok
rc=0
```

## 5c. identity

```sh
id
```

```
uid=1000(vivo) gid=100(users) groups=100(users),556(jobserver),3(sys),4(adm),6(disk),10(wheel),27(video),250(portage)
rc=0
```

## 6a. check-work-space.sh

```sh
cd /var/tmp/b859/portuale && sh LLM/tools/check-work-space.sh
```

```
mount         total     free    use threshold
/tmp          62.8G    61.3G    97% ok
/var/tmp      48.0G    40.8G    84% ok

inodes (sanity floor 200000; the run-size guard is --require-inodes):
mount           total       free    use threshold
/tmp          1048576     721119    68% ok
/var/tmp   10737418240 10735952706    99% ok
rc=0
```

## 6b. df

```sh
df -h /tmp /var/tmp $VM_WORK
```

```
Filesystem             Size  Used Avail Use% Mounted on
tmpfs                   63G  1.5G   62G   3% /tmp
tmp-portage             48G  7.3G   41G  16% /var/tmp
P304/scratch/portuale  602G  185G  417G  31% /home
rc=0
```

## 7. helper programs

```sh
which swtpm virtiofsd tar2sqfs sqfs2tar git rsync gpg curl
```

```
which: no virtiofsd in (/home/vivo/.bun/bin:/home/vivo/.opencode/bin:/usr/local/sbin:/usr/local/bin:/usr/bin:/opt/bin:/usr/lib/llvm/23/bin:/usr/lib/llvm/22/bin:/usr/lib/llvm/21/bin:/etc/eselect/wine/bin:/var/lib/snapd/snap/bin:/home/vivo/.cargo/bin:/home/vivo/.local/bin:/home/vivo/.npm-global/bin)
/usr/bin/swtpm
/usr/bin/tar2sqfs
/usr/bin/sqfs2tar
/usr/bin/git
/usr/bin/rsync
/usr/bin/gpg
/usr/bin/curl
rc=1
```

## 8a. pins.sh lines 1-40

```sh
sed -n 1,40p /home/vivo/repo/PORTUALE/pmtest/differential-test-bed/vm/pins.sh
```

```
#!/bin/bash
# Pins for the VM test-bed image (differential-test-bed/vm/).
# Source, don't execute. Re-pin alongside create-container.bash's own
# LAST_COMMIT block and the L0_PORTAGE_PIN default in run/l0-resolver.sh.

# Official Gentoo disk image this bed is built on (spike/REPORT.md).
# The timestamp is a first-class pin like DATESTART: re-validate
# (L0 + L1, container and VM) on every bump.
IMAGE_TS=20261129T170102Z
DI_BASE_URL=https://distfiles.gentoo.org/releases/amd64/autobuilds/${IMAGE_TS}
DI_FILE=di-amd64-cloudinit-${IMAGE_TS}.qcow2
# sha256 of the image (from the clearsigned .sha256 file, verified
# against the Gentoo releng key at download time).
DI_SHA256=f751c3b9a0a91ac21460ecec0f06d5d6c6bcc433945f130e17bbebcdd7f34abe

# In-guest repo pins: same commits the container bed tests against.
declare -a VM_REPOS=( gentoo buildovl )
declare -A VM_LAST_COMMIT=(
  [gentoo]="11c58b7af1df0fbc3e9f2560a82c4355231967a6"
  [buildovl]="3b1df68114f4c486520864338b1b6a42efcaec7e"
)
VM_REPOS_SHALLOW_SINCE=2026-08-23T15:30:57Z
VM_REPO_URL_gentoo=https://github.com/gentoo-mirror/gentoo.git
VM_REPO_URL_buildovl=https://github.com/vivo75/buildovl.git

# The portage version portuale mirrors (baked into the golden image;
# in-container.sh still honours L0_SKIP_PORTAGE_UPGRADE per run).
VM_PORTAGE_PIN=3.0.83-r1

# Throwaway VM shape (slice 2 runs one domain per PM; L3 pairs run two).
VM_VCPUS=4
VM_MEMORY_MB=8192
VM_NET=default
VM_SSH_USER=root
# Public key installed as guest root's authorized_keys (test-only NAT).
VM_SSH_PUBKEY=${VM_SSH_PUBKEY:-$HOME/.ssh/id_ed25519.pub}
rc=0
```

## 8b. VM shape grep

```sh
grep -nE 'VM_(MEMORY_MB|VCPUS|NET|SSH_USER|SSH_PUBKEY)=' /var/tmp/b859/pmtest/differential-test-bed/vm/*.sh
```

```
/var/tmp/b859/pmtest/differential-test-bed/vm/pins.sh:31:VM_VCPUS=4
/var/tmp/b859/pmtest/differential-test-bed/vm/pins.sh:32:VM_MEMORY_MB=8192
/var/tmp/b859/pmtest/differential-test-bed/vm/pins.sh:33:VM_NET=default
/var/tmp/b859/pmtest/differential-test-bed/vm/pins.sh:34:VM_SSH_USER=root
/var/tmp/b859/pmtest/differential-test-bed/vm/pins.sh:36:VM_SSH_PUBKEY=${VM_SSH_PUBKEY:-$HOME/.ssh/id_ed25519.pub}
rc=0
```
