---
name: portuale-host-environment
description: Use when running portuale tests, builds or beds on this host and something depends on the machine itself — a fetch needs the distfiles mirror, a run fails with ENOSPC or "could not create numbered dir", sudo or root-only checks are needed, a program is missing, or a temp directory has to be placed or cleaned.
---

# The host: mirror, temp space, sudo, tools

The checkout runs in an LXC user container as `vivo` (uid 1000). Plain
`cargo build` here is the owner's required way to build; do not look for the
container with `podman` or `lxc` from inside.

## Fetching: the distfiles proxy

The owner runs a caching mirror on this host. Any run that fetches must use it:

```
IP=$(ip -j -4 -o addr show eth0 | jq -r '.[0].addr_info[0].local')
export GENTOO_MIRRORS="http://$IP:8080"
```

Use `jq` for the address (it is on every owner machine). The bed runners forward
`GENTOO_MIRRORS` themselves and rewrite the host IP to
`host.containers.internal` for the guest, because a rootless-podman guest sees
the host's own IP and would hit itself. Put the export in every brief that
fetches.

## Temp space: where, how much, how to clean

- `/var/tmp` is a tmpfs (about 40 GB) that **shares RAM with `/tmp` and
  `/dev/shm`**. Never write to `/dev/shm` unless using shared memory. Clean
  `/var/tmp` as soon as the scratch content is finished: leftovers cost memory.
- `/tmp` is a tmpfs with a fixed **inode** cap (1 048 576), independent of its
  byte cap. Keep every suite basetemp under `/var/tmp`.
- `sh LLM/tools/check-work-space.sh` before a run that writes a lot (rules in
  `portuale-tests-harness`).
- **Symptom of inode exhaustion:** unrelated sandbox/namespace/brush tests fail,
  or `OSError: could not create numbered dir with prefix pytest- in
  /tmp/pytest-of-vivo`. Check `df -i /tmp` before debugging any failure that
  looks unrelated to the diff. Old `pytest-N` and `garbage-*` dirs under
  `/tmp/pytest-of-vivo` hold root-owned files, so only `sudo rm -rf` frees them.
- The suite and the binary also leave top-level `/tmp` entries (`portuale*`,
  `emerge*`, `portage*`, `ebuild*`, `eselect*`, `mrg_*`, `resume*`, `ask_*`,
  `tmp_???????`, ...). Remove only ones older than 30 minutes
  (`find /tmp -maxdepth 1 -mmin +30 ... -exec rm -rf {} +`), which spares
  running work. Exhausting `/tmp` also kills Claude's own Bash tool.
- Delete **finished** scratch dirs only, never one a live run uses
  (`ocgrep.sh` decides). If the standard basetemp is held by someone else's run,
  pick another with `PMTEST_BASETEMP`.

## sudo and root

- Passwordless `sudo` is always on **inside this container**. Do not use it
  outside it (the host, other machines or containers) without the owner's
  permission; ask first and name the command.
- Do not write off a root-dependent behaviour as "never testable here". Write
  it to work as root, gate the test on `geteuid() == 0` (skip, not fail), and
  run the compiled test binary under `sudo` for real.
- `VAR=x sudo cmd` loses `VAR` (env_reset). Use `sudo --preserve-env=VAR cmd`
  (or `-E`), with options before `-su <user>`.
- Root-owned scratch from container-root processes carries shifted host uids
  (the idmap maps 0-499 to 1000000+), hence `sudo` to delete it.

## Programs

If a task would be easier with a program that is not installed, **ask the
owner to install it**: do not `emerge`, `cargo install` or `pip install`, and do
not silently build a workaround. Name the program and its use in one line, check
`command -v` first, and for comparison tools whose source you may read for
behaviour ask for the source tarball too (read-only, never copied).

Installed on 2026-10-29: `perf`, `strace`, `ltrace`, `gdb`, `rr`, `valgrind`,
`hyperfine`, `difft`, `shellcheck`, `bpftrace`, `pkgcheck`, `pkgdev`, `rg`, `jq`,
`samply`, `fd`, `cargo-nextest`, `cargo-llvm-cov`, `cargo-machete`,
`cargo-flamegraph`. Missing: `heaptrack`, `delta`, `cargo-udeps`. Re-check with
`command -v` before relying on one. Use them instead of ad-hoc work: `rr` for a
merge-order pick, `hyperfine` for before/after timing, `cargo nextest` to
compare failures by name, `cargo llvm-cov` for uncovered branches, `shellcheck`
on bed scripts. Never `strace` a whole update.
