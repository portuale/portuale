# 01.1012 T9 clean run (2026-12-13)

Plan Task 4 steps 2 and 3. Root `/var/tmp/clean1012`, empty at the start: profile `default/linux/amd64/23.0`,
`repos.conf/gentoo.conf`, host gentoo tree symlinked, `make.conf` with `DISTDIR`, `PORTAGE_TMPDIR` and no sandboxes.
Binary: `target/release/sestante` built from main `3f5b2259`.

Command (no `--with-headers`, so the implication is proved), through `scoperun.sh`:

```
sestante crossdev -t riscv64-unknown-linux-gnu --init-overlay --execute --root /var/tmp/clean1012
```

1. First attempt as the normal user ([`t9-clean-run1-nonroot.log.gz`](t9-clean-run1-nonroot.log.gz)): binutils, linux-headers,
   libc-headers built; `gcc-stage1` failed at install, `toolchain.eclass` does `chown -R 0:0 "${D}${LIBPATH}"`, which needs
   root. This is the host's rule, not a crossdev bug: a scratch root of this kind is built as root, as the original does.
2. Second attempt with `sudo` ([`t9-clean-run.log.gz`](t9-clean-run.log.gz)): resumed from the progress marker and ran
   gcc-stage1, libc, gcc-stage2 to rc 0 with no further fix.

Result:

- glibc configure: `--host=riscv64-unknown-linux-gnu` and `--with-headers=/var/tmp/clean1012/usr/riscv64-unknown-linux-gnu/usr/include`
  (inside the root). The three `--host=x86_64-pc-linux-gnu` lines are the host-role packages (binutils, gcc).
- `sestante crossdev -t riscv64-unknown-linux-gnu --check --root /var/tmp/clean1012`: every line `ok`
  (binutils-2.47, linux-headers-7.1, gcc-16.2.1_p20260926, glibc-2.44-r4, the `lp64d` links, `-dumpmachine`).
- Hello-world with `--sysroot=<root>/usr/riscv64-unknown-linux-gnu`, `PATH=<root>/usr/bin:$PATH` and
  `LD_LIBRARY_PATH=<root>/usr/lib64/binutils/riscv64-unknown-linux-gnu/2.47`:
  `ELF 64-bit LSB pie executable, UCB RISC-V, RVC, double-float ABI, ... interpreter /lib/ld-linux-riscv64-lp64d.so.1`.

Not done: the run was split in two by the privilege, not by a bug. The #880 T9 re-run record
(`LLM/evidence/09.880/t9-run.md`, plan Task 5 step 2) is left to the #880 session.
