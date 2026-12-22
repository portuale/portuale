# PGO for the packages portuale builds

Status: design discussion, not approved (2026-12-22). No implementation planned for now; no backlog number filed.

This is about portuale applying Profile Guided Optimization to the packages it compiles. Building the `portuale` binary itself with PGO is a separate draft: [`pgo-portuale-build.md`](pgo-portuale-build.md).

## Goal

portuale builds the packages the user chooses with PGO, using a profile specific to each package, and creates that profile automatically.

## Decisions taken with the owner

- PGO is activated per package; the instructions live in `/etc/portage`.
- Training uses recipes and real use of the program. The package test suite is rejected.
- Collection from real use, and AutoFDO run by the user on their own machine, are options the user may choose.
- One portuale call does everything: build, profile, rebuild, install.
- Build time may grow a lot, above all for desktop applications or programs that must run in a virtual machine.
- No cross-compilation for now.
- A remote model is allowed, but using one outside the user's control is discouraged.
- The recipe library lives in a separate repository.

## Three modes

1. **Recipe:** instrumented build, portuale runs the recipe, rebuild with the profile, install the final result. The instrumented program never enters the live system: it runs from the install image, in a chroot or VM with its dependencies.
2. **Real use:** the instrumented program is installed; a later rebuild uses the collected profile.
3. **AutoFDO:** the user samples with `perf` and provides the profile; portuale converts it if needed and uses it.

The single call applies to mode 1. Modes 2 and 3 depend on use over time, so they are separate options.

## Recipes and the operation library

- Reusable operations (compress a corpus, run scripts, load pages, drive a graphical interface); each recipe combines them.
- Recipes in `/etc/portage` take precedence over the shipped ones.
- Idea to evaluate: structure the recipe repository like the Gentoo repository and overlays (category/package, several repositories with priorities).
- The profiled program runs unprivileged, isolated and without network by default. Desktop applications need a virtual display or a VM.

## A model with tool use (to evaluate)

Proposal: the model writes or fixes a recipe once, the user approves it, and builds replay it without the model. The alternative, a model driving the program at every build, is less reproducible.

## Reusing the sources (to evaluate)

Rerunning only the `src_*` functions is not enough while object files remain: `make` does not rebuild because flags changed, and flags are often fixed in `src_configure`. Idea: copy the work directory after `src_prepare`, then restart from that copy under the same paths. It may complicate things; a first version can start again from clean sources.

## Profiles

- Kept outside `/etc`, per package, version, USE and compiler.
- Several runs of the same build add up, so an existing profile can be improved. Reuse across versions is partial and secondary.
- In real-use mode, a profile writable by users influences a system binary: collect only with consent.
- Empty profile or failed recipe: normal build with a warning.

## BOLT and Propeller (to evaluate)

Both optimize code layout and can be added on top of PGO.

- **BOLT** rewrites the linked binary without recompiling, and accepts GCC binaries. It needs linking with `--emit-relocs`, and stripping afterwards. The profile comes from `perf` or from its own instrumentation, so it suits recipes.
- **Propeller** needs Clang and lld, basic-block sections, a `perf` profile (better with LBR) and a new link. It covers fewer packages.
- Proposal: try BOLT first on the packages of the experiment, measuring the gain added to PGO.

## First experiment

One compressor, one interpreter and one desktop application: are the flags accepted by the ebuild, how much does the recipe cover, how much extra time, what gain is measured.

## What the code does today

Read on 2026-12-22.

- A source build has three paths, each running the `install` chain: serial (`run_merge_with_hook`, `crates/portuale/src/ebuild_merge/mod.rs`), parallel (`build_source_attempt`, `crates/portuale/src/emerge_build/scheduler.rs`) and `--buildpkgonly` (`crates/portuale/src/emerge_build/buildpkgonly.rs`).
- The per-package phase environment is assembled in `entry_build_env` (`crates/portuale/src/emerge_build/entry_env.rs`).
- `clean` removes the build directory, so the profile must be kept outside it.
- `strip-flags` in `flag-o-matic.eclass` does not allow `-fprofile*`: an ebuild calling it drops the flags with no error. Every PGO build must check that a profile was produced.

## Parts to change

- The three build paths: call one function that runs the PGO cycle in place of the `install` chain.
- `entry_env.rs`: append the flags to the resolved ones, do not replace them.
- Sandbox: allow writing to the profile directory (how is to be checked).
- `build-info` (hence VDB and binpkg): record that the package was built with PGO.
- Status and log: show the instrumented, training and final stages.

## Parts to add (`crates/portuale/src/pgo/`)

- Reading the configuration in `/etc/portage`.
- Flags per compiler, and the profile check.
- Profile store.
- Recipe format and runner, with isolation.
- Reading the recipe repository.

## Atomic steps

Each step has its own test and can be merged alone.

1. Manual trial with `package.env` on one compressor: flags accepted, `.gcda` written, gain. No code.
2. One build function used by the three paths, with no change of behaviour.
3. Configuration: which packages and which recipe.
4. GCC generate and use flags, profile directory and sandbox.
5. Two-build cycle from clean sources, with a user-given script as the recipe.
6. Fallback to a normal build, and the empty-profile check.
7. Record in `build-info`.
8. Recipe isolation: unprivileged user, no network, later a chroot.
9. Operation library and recipe repository.
10. Later, one at a time: Clang, Rust, real use, AutoFDO, BOLT, model, source reuse, VM and graphical interface.

Steps 1-6 give a first working PGO. Step 1 may change everything after it.

## Trial: zstd by hand (2026-12-22)

`app-arch/zstd-1.5.7-r1`, three builds with Portage `ebuild ... clean install`, nothing merged. The extra flags were given as environment `CFLAGS`/`CXXFLAGS`/`LDFLAGS` on top of the host's (`-O2 -march=znver3 -flto`), not through `package.env`. Generate: `-fprofile-generate=DIR -fprofile-update=atomic -fprofile-partial-training`; use: `-fprofile-use=DIR -fprofile-partial-training`; `SANDBOX_WRITE=DIR`. Training: compress and decompress a tar of the Gentoo eclasses at levels 1, 3, 9 and 19.

- The flags reached the compiler, the profile was written and used (the library differs, code is 2% larger). No sandbox violation was seen in the build logs.
- The `.gcda` file names contain the full object path, so both builds need the same build directory.
- The 32-bit ABI was built too, although `ABI_X86=64` was set in the environment. It was not trained: 31 of the 42 `-Wmissing-profile` warnings are 32-bit objects. A recipe must run each ABI, or accept that only one is optimized.
- **No measurable gain.** CPU time on a 71 MB input different from the training one, medians, two runs of the benchmark: level 3 +1.7% and +6.2%, level 12 -3.1% and -1.7%, decompression -2.5% and -4.6%. Level 12 was not trained. The host was loaded (load average 14-26), so this needs a repeat on an idle machine before it says anything about zstd.
- Consequence for the design: PGO does not pay off by itself. Each recipe needs a way to measure the gain.

## Census of the Gentoo repository (2026-12-22)

Packages with at least one ebuild matching, out of 19628 category/package directories. The counts come from `grep`, so they are approximate.

| Pattern | Packages |
|---|---|
| calls `strip-flags` (drops `-fprofile*`) | 50 |
| calls any flag filter or replace function | 685 |
| inherits `flag-o-matic` | 1688 |
| inherits a cmake or meson eclass | 2349 |
| inherits `cargo` | 258 |
| inherits `go-module` | 285 |

- Own PGO support (`use pgo` / `usex pgo`): xz-utils, bash, python, swi-prolog, thunderbird, svt-av1, binutils, binutils-hppa64, firefox; gcc through `toolchain.eclass`.
- How they train: test suite (xz-utils, bash, python); an upstream target (svt-av1, swi-prolog, gcc bootstrap); the program under a virtual display (firefox, thunderbird, with `virtx`/`virtwl`), which is prior art for graphical recipes.
- For the first version, environment flags plus the profile check are enough. Rust and Go packages need their own mechanism.

## Two example recipes (sketches, not implemented)

A recipe is a shell script. portuale sets `PGO_IMAGE` (the install image of the instrumented build) and `PGO_WORK` (a scratch directory). The `pgo_*` functions are the operation library.

Command line, `app-arch/zstd`:

```sh
pgo_corpus text binary --out "${PGO_WORK}/in"      # shipped corpora
for level in 1 3 6 12 19; do
    pgo_run zstd -q -f -"${level}" "${PGO_WORK}/in" -o "${PGO_WORK}/c"
    pgo_run zstd -q -f -d "${PGO_WORK}/c" -o "${PGO_WORK}/out"
done
```

Graphical, `app-editors/mousepad`:

```sh
pgo_corpus text --out "${PGO_WORK}/big.txt"
pgo_display start                                  # virtual display
pgo_gui_launch mousepad "${PGO_WORK}/big.txt"
pgo_gui_wait_window mousepad
pgo_gui_keys ctrl+End ctrl+Home ctrl+a ctrl+c ctrl+v ctrl+s
pgo_gui_close                                      # a normal exit writes the profile
pgo_display stop
```

`pgo_run` uses the program and libraries of `PGO_IMAGE` for every ABI it is asked for. A recipe must end the program normally: a killed process may write no profile.

## Open question

- Real use: does the user start the rebuild (recommended), or does it happen at the next update?
