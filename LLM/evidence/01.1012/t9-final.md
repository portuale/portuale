# 01.1012 T9 final run (2026-12-13)

Scratch root `/var/tmp/sweep1020` (profile `default/linux/amd64/23.0`, host gentoo tree symlinked
at `var/db/repos/gentoo`, `repos.conf`, `make.conf` with `DISTDIR` and `PORTAGE_TMPDIR`), run through
`scoperun.sh` as `sestante crossdev -t riscv64-unknown-linux-gnu --init-overlay --execute --root <root>`.
The last run resumed from the progress marker (binutils, linux-headers, libc-headers, gcc-stage1, libc
already done by earlier runs on the same root); it built `gcc-stage2` and exited 0.
Log of that last run: [`t9-final-run.log.gz`](t9-final-run.log.gz).

Five gaps found after #1020's first fix, each fixed in `crates/sestante/src/applets/crossdev/`:

1. Root-absolute tool links (`<root>/usr/bin/<tuple>-as` and the links below it) are rewritten as
   relative links inside the root (`relink_absolute_tools`).
2. gcc's configure looks the target assembler up on `PATH`: each step now gets `<root>/usr/bin` first
   on `PATH`.
3. The target binutils' `RUNPATH` names the host's `/usr/lib64/binutils/<tuple>/<version>`: each step
   gets the root's copy on `LD_LIBRARY_PATH` (`binutils_library_path`).
4. The compiler looks for `as` and `ld` in `<root>/usr/<tuple>/bin`, where `binutils-config` does
   not put them for a cross target: `link_tools_into_target_bin` links them there.
5. The profile's `multilib` USE made gcc-stage2 build ilp32 libgcc variants whose libc headers were
   never installed (`gnu/stubs-ilp32.h`): the gcc env file now adds `--disable-multilib` on a scratch
   root (single-ABI targets only).

Oracle (backlog #1020): a riscv64 hello-world compiled with `<root>/usr/bin/riscv64-unknown-linux-gnu-gcc`
(with `PATH=<root>/usr/bin:$PATH` and `LD_LIBRARY_PATH` on the root's binutils directory):

```
hello: ELF 64-bit LSB pie executable, UCB RISC-V, RVC, double-float ABI, version 1 (SYSV), dynamically linked, interpreter /lib/ld-linux-riscv64-lp64d.so.1
riscv64-unknown-linux-gnu        # -dumpmachine
```

Not done: `--check`, and a single uninterrupted run from an empty root (the steps ran over several
runs while the fixes were found). Items 1 to 5 above each have a unit test except the `PATH` change.
