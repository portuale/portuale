# Charter

## What portuale is

`portuale` is a package manager for Gentoo, written in Rust. It started as a
reimplementation of Portage's `emerge` and `ebuild`; `mrg` was added later
as a second front end with the same role as `emerge` and extra features and
options. Both resolve dependencies, fetch sources, run the ebuild phases
(with a real `bash` or the embedded `brush` shell), merge and unmerge files,
and handle binary packages in the xpak and gpkg formats.

`mrg` is not bound to `emerge`. It may use its own solver (or several),
and shares crates and code with `emerge` where that helps.

## Relation to Portage

Portage is where portuale comes from, and it remains a teacher: we keep
watching how it evolves and learn from it, with a pragmatic eye.
It is no longer a goal and no longer the oracle.

- Portuale is not a fork and does not try to replace Portage. We hope Portage
  is maintained for a long time and kept in good health.
- `portuale emerge` keeps the same options, with the same meaning and
  intentions. It may differ from Portage in the order it builds packages
  and in the messages it shows the user.
- Matching Portage bug for bug became too expensive, because portuale does
  not use the same algorithm. We do not copy Portage's bugs or accidents.
- Changes made in portuale may not be portable back to Portage.
- We keep helping Portage where we can, for example with the `pmtest` suite.

## What counts as correct

Behaviour is derived from the Package Manager Specification (PMS) and the
EAPIs, and from the Gentoo Devmanual. Where those are silent, the owner decides.

The main goal is a healthy Linux installation. Concretely, a plan or a
finished merge must satisfy these properties, and we want each of them
checked by a program:

1. **Dependencies hold.** Every package that stays installed has its runtime
   and post-merge dependencies satisfied, except for abandoned packages
   (below). No blocker is violated, no `REQUIRED_USE` is broken, no slot
   holds two packages.
   The state at the end of a plan must hold these properties. It may be
   inconsistent only inside one single `emerge` run, never after it. When
   an upgrade would leave an installed package with an unmet runtime
   dependency, and that package is not reinstalled or updated by the same
   plan, the provider is **held** and the plan names the consumer. The hold
   is the only option, even when the user asked for the upgrade: the user
   removes the consumer if they want the upgrade (owner, 2026-11-28).
   **An abandoned package never holds anything.** A package is abandoned
   when `emerge --depclean` would remove it once the plan is done: neither
   `@world`, nor the base sets (`@system`, `@profile`), nor the packages
   requested in this run need it, directly or through other packages. It
   does not matter whether this plan abandons it or it already was. The
   upgrade goes on, and the plan names the package, the dependency it loses
   and `emerge --depclean`. This includes packages installed with
   `--oneshot`: to protect one, add it to `@world`. The rule is the same for
   every solver (owner, 2026-12-28).
2. **Order is legal.** Build-time dependencies are installed before the
   package that needs them to build; runtime dependencies are present by the
   end.
   2a. **Cycles are not forbidden.** Some dependency loops cannot be
   serialized (A needs B and B needs A, or longer loops). The ordering
   rule above applies literally: a build dependency must be installed
   before the package that needs it to build; a runtime dependency
   need only be present by the end. A cycle no order satisfies must
   be reported, not papered over — never by building a package twice
   with an identical environment. Two reduced-USE rebuilds are
   recognised. One is the bootstrap: a first build with a reduced USE
   whose result the plan discards, and a last build with the declared
   USE (see backlog #753); on the owner's pair the recognised shape is
   `USE="-useboh" otherpkg` (temporary), then `pkgnew`, then `otherpkg`
   with the declared USE (definitive). The other is the explicit
   `--cycle-break=y` transient build, which is marked in the merge list
   and followed by the requested build; it never changes the USE of the
   final build and is never recorded in the world file.
   2b. **Order changes the result when building from source.** With
   `--usepkg=n --getbinpkg=n`, a package built earlier is used to compile the
   next ones (for example `sys-devel/gcc` compiles `dev-libs/libusb`), so
   installing one before or after another changes the binaries that come out.
   `--jobs` above 1 (usually 2 or 4) is common, so the order rule must also
   hold when builds overlap (owner, 2026-11-10).
3. **Packages are as new as possible.** Each package ends at the best
   visible version that fits the constraints of all the others.
   This holds slot by slot: if a slot of an installed package has a newer
   version, that version stays selected as well (owner, 2026-11-28).
4. **Removal does not break running programs.** The user may remove a package
   even when that leaves other packages with unsatisfied dependencies;
   portuale warns, but does not forbid it. What it must do, as Portage does,
   is keep the shared libraries (`.so` files) that remaining programs still
   link against, by preserving them temporarily, so those programs keep
   working until they are rebuilt.
5. **Messages help.** Every error names the cause (which package, which atom,
   which flag) and says at least one thing the user can do about it.

**Reproducibility.** A system rebuilt from a stage3 with only the
configuration and the `@world` file should end up as the current one. An
installed package whose ebuild is gone cannot be rebuilt that way, so
portuale prefers plans that bring the system back to a reproducible state.
This is not absolute: it never justifies breaking the running system. Where
reproducibility and the running system pull apart, the case is decided on its
own (owner, 2026-12-30).

Until such checks exist for a behaviour, code that merely copies Portage stays.
It is removed gradually, once a check shows that doing without it is at least
as good.

## How the code must look

Almost all of the code is written by LLMs. It must still be readable by humans,
because a project other people cannot review and enjoy would only ever work on
one machine.

- Comments and documentation are in international English. The `LLM/` folder
  is the exception and is left to the LLMs.
- Functions have a clear, well-defined behaviour and are small enough to hold
  in the head.
- A change that improves features and also shrinks the code (tests excluded)
  is worth more than one that adds the same features by only adding code.

## Open points

- The `pmtest` pins and the harvested corpus record what Portage printed.
  They are useful as a regression and comparison tool, no longer as a
  statement of what is right.
