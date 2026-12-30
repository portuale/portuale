# #1476, lazy conversion in the pubgrub engine: analysis (2026-12-29)

Read from the code and from the profile in `NOTES.txt`. Nothing was run for
this note.

## What happens today

`new_with_seeds` (engine) takes every package from a queue, calls
`versions_for`, and converts **every** version: desired USE, the five
dependency classes, REQUIRED_USE. The queue grows from those converted
dependencies. Then three whole-graph passes run: find missing packages, drop
their dependencies, propagate `needs_unmask`.

In portuale, `versions_for` calls `desired_use` per version, which computes and
keeps the effective USE set of that version. portuale also builds a new
provider on each `||` override round (`solver_bridge/solve.rs`, the `loop`).

About 17k versions are converted. The solver asks the dependencies of about
2000.

## What it could save

Heap at peak was 2408 MB.

| Share | Today | With lazy conversion |
|---|---|---|
| engine `VersionData` (`by_class` + `merged`) | 491 MB | about 60 MB |
| effective USE sets (portuale) | 789 MB | about 95 MB, if only conversion asks for them |
| use.mask / use.force sets (portuale) | 341 MB | less, not known how much |
| parsed dependency trees (portuale `LazyRepo`) | 352 MB | unchanged |

The "with" column is the share times 2000/17000. It is an estimate, not a
measurement: visibility checks may ask for the USE or mask sets of candidates
that are never converted.

**#1475 overlaps.** Sharing identical sets attacks the same 1130 MB inside
portuale, with no engine change. After it, what is left for #1476 is mainly the
engine's own data: about 430 MB (18 % of the heap), plus whatever the sets
still cost.

Wall time (32 s) may improve, since each override round converts everything
again. The number of rounds on `@world` was not measured.

## What the engine would need

1. Split the repository trait: a cheap listing (version, slot, `needs_unmask`,
   `live`, installed-only) and a per-version dependency call.
2. Keep the repository inside the provider and fill `packages` on demand.
   `get_dependencies` takes `&self` and `package_data` returns references, so
   this needs cells with stable addresses, not a plain `RefCell<HashMap>`.
   Virtual choice nodes appear during conversion too.
3. Replace the whole-graph passes: "does this package exist" must be answered
   by the listing; the `||` siblings used in dropped-dependency messages are
   local to the choice; `needs_unmask` propagation needs a lazy form or an
   eager path used only under autounmask.
4. Check the readers after the solve (`graph.rs`, `validate.rs`,
   `post_solve.rs`) for any that look at versions never converted. Not checked.

This is a redesign of construction, not a local patch.

## Where upstream stands

The registry crate portuale pins is 0.9.0. The local checkout
`3rdparty/portage-cli` (`930d90d7`, 2026-11-15) still converts eagerly, and its
construction has moved on (installed-only versions, `installed_for`, a slot map
built inside). A request must be written against upstream HEAD, and portuale
would have to move to the next release.

## Recommendation

1. Do #1475 first and measure.
2. Ask upstream only if the engine's share still matters then. The small
   `merged` patch beside this file (-155 MB on `-uDN @world`, plans identical,
   crate tests passed) is ready and costs upstream far less to take.
3. Keep #1476 open and waiting on upstream. No fork in portuale.

## Draft request for upstream (not sent)

> **Convert dependencies on demand in `PortageDependencyProvider`**
>
> Construction converts every version of every reachable package. On a desktop
> Gentoo system with `-uDN @world` that is about 17 000 converted versions,
> while the solver asks for the dependencies of about 2 000. In our profile the
> per-version data of the provider is 491 MB of a 2.4 GB heap, and the data our
> repository must compute to answer `versions_for` (USE sets) adds more.
>
> Would you accept a change that splits `PackageRepository` into a cheap
> version listing and a per-version dependency query, with the provider filling
> versions when the solver first asks? The whole-graph passes (missing
> dependencies, `needs_unmask`) would need a lazy form.
>
> Separately, a smaller patch: `VersionData` stores each dependency set twice
> (`merged` and `by_class`). Building `merged` on demand saved 155 MB of peak
> RSS with identical results.

## Measured after #1475 (2026-12-30)

Host `ABI_X86=64 -puDN @world --solver=pubgrub`, peak RSS 1.56 GB (three
runs: 1.57, 1.56, 1.56 GB), down from 2.65 GB. The default solver peaks at
0.54 GB. How much of the 1.56 GB is the engine's was not profiled again.
