# PGO for the portuale binary itself

Status: draft, not approved (2026-12-22). No implementation planned for now; no backlog number filed.

This is about building `portuale` with Profile Guided Optimization. It is not about portuale applying PGO to the packages it builds.

**Goal:** a PGO-optimized release build of `portuale`, reproducible with one command, adopted only if the gain is measured.
**Approach:** a script with three phases (instrumented build, offline training, rebuild with the profile). Plain `cargo build --release` stays as it is.
**Tools:** `-Cprofile-generate` / `-Cprofile-use`, `llvm-profdata`, shell. `docs/performances-tuning.md` is the reference for measurements.

## Constraints

- No new dependency: `cargo-pgo` is installed on the development host, but a plain script is proposed.
- `llvm-profdata` must match the LLVM of `rustc` (22.1.8 on 2026-12-22; the first one in `PATH` was 23).
- `RUSTFLAGS` replaces the `rustflags` of `.cargo/config.toml`: for musl they must be repeated, or the static link is lost.
- The profile is not committed; it is regenerated at every build.

## Tasks

1. Baseline: 10 runs each of `emerge -puDN @world`, `-pv` of one atom and `--version`; median, spread, binary size.
2. Script `LLM/tools/pgo/build.sh`: the three phases, separate target directory; fails on an empty profile or an LLVM mismatch.
3. Training `LLM/tools/pgo/train.sh`: only `--pretend`, search and info commands on the `../pmtest` fixtures; no network, root or system writes.
4. Check the profile: resolver and parser have non-zero counters. `_exit`, `exec` and signals can lose a process's data.
5. Decide: repeat task 1 with the PGO binary, on a load different from the training. Proposed threshold: at least 15% on the resolver, else stop and record the result.
6. Gates: `LLM/tools/gate.sh`, then the suite and L0 on the PGO binary itself; test merge of glibc and bash.
7. musl (`musl/Containerfile`): same three phases in the Alpine builder, with the `llvm-profdata` of its LLVM; `musl/smoke_test.sh` passes.
8. Close-out: backlog entry, usage notes, before/after comparison.

## Open questions

- Scope: A) glibc host only, decide on musl later (recommended, task 7 deferred); B) host and musl together; C) also BOLT after PGO; D) first only `codegen-units=1` and fat LTO, which are simpler.
- Training load: fixtures (recommended, reproducible) or the real `@world` of the host (more representative, not reproducible).
