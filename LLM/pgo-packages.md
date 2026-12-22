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

## Open question

- Real use: does the user start the rebuild (recommended), or does it happen at the next update?
