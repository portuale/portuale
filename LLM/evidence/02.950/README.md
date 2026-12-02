# 02.950 S0 — mixed-view capture (live shape under `/var/tmp/950a`)

S0 only: no product code, no tests, no pmtest changes. Scratch root, cleaned
up after S1 reuses the recipe (kept until the coordinator reviews this file).

## Shape

Scratch configroot `/var/tmp/950a/cfg` = copy of the shared fixtures' `etc/`
+ `repo/` (16M), every other top-level fixture entry symlinked in (the b0b
recipe), plus four ad-hoc ebuilds in the `testrepo` copy (`s950*` — no
collision with the shared repo, checked 2026-12-02) with hand-written
`metadata/md5-cache` entries (b0b recipe):

- `dev-libs/s950consumer-1`: live `RDEPEND="dev-libs/s950provider"`.
- `dev-libs/s950provider-1`: live `RDEPEND="dev-libs/s950victim"`.
- `dev-libs/s950victim-1`: no deps.
- `dev-libs/s950blocker-2`: `RDEPEND="!dev-libs/s950victim"` (blocker owner).

Scratch root `/var/tmp/950a/root`: `world` = `dev-libs/s950consumer`;
vdb entries (all `CATEGORY=dev-libs`, `SLOT=0`, `EAPI=8`,
`repository=testrepo`, updates record seeded via conftest's
`seed_updates_record` incl. the scratch repo's `profiles/updates` dir):

- `s950consumer-1`: **no** `RDEPEND` file (stored snapshot predates the
  no-revbump live addition — the meson-python/ninja shape).
- `s950provider-1`: `RDEPEND=dev-libs/s950victim`.
- `s950victim-1`: no deps.

## Binary provenance (frozen main checkout, per brief)

- Path: `/home/vivo/repo/PORTUALE/portuale/target/release/portuale`
- mtime: `2026-12-02 20:08:26.804166414 +0000`
- `git -C /home/vivo/repo/PORTUALE/portuale rev-parse HEAD`:
  `2da5f27876a7528aee8f75ce867b566c6770ee43` (branch `main`,
  `status --porcelain` clean)
- Portage comparison: host `emerge`, `Portage 3.0.83
  (python 3.14.10-final-0, default/linux/amd64/23.0/desktop/plasma/systemd,
  gcc-16, glibc-2.44-r4, 6.18.65-serv x86_64)`, run with cwd =
  `/var/tmp/950a/cfg` (host Portage resolves repos.conf's relative
  `location = repo` against the cwd; portuale resolves it against
  `PORTAGE_CONFIGROOT`).

Common env: `PORTAGE_CONFIGROOT=/var/tmp/950a/cfg ROOT=/var/tmp/950a/root
DISTDIR=<fixtures>/distfiles CLEAN_DELAY=0`; portuale runs additionally
`PORTAGE_RUNNING_ROOT=/var/tmp/950a/root`, Portage runs with
`FEATURES="-news"` and no `PORTAGE_RUNNING_ROOT` override.
(`<fixtures>` =
`.../pmtest/fixtures` on branch `backlog/926-947-948-950-955-956-residui`.)

## 1. `portuale emerge --pretend --depclean --verbose` (rc=0)

(= `emerge --depclean -pv`: `-p`/`--pretend`, `-v`/`--verbose`.)
stdout verbatim (stderr empty):

```
 * Always study the list of packages to be cleaned for any obvious
 * mistakes. Packages that are part of the world set will always
 * be kept.  They can be manually added to this set with
 * `emerge --noreplace <atom>`.  Packages that are listed in
 * package.provided (see portage(5)) will be removed by
 * depclean, even if they are part of the world set.
 * 
 * As a safety measure, depclean will not remove any packages
 * unless *all* required dependencies have been resolved.  As a
 * consequence of this, it often becomes necessary to run 
 * `emerge --update --newuse --deep @world` prior to depclean.

Calculating dependencies ... done!
  dev-libs/s950consumer-1 pulled in by:
    @selected requires dev-libs/s950consumer

  dev-libs/s950provider-1 pulled in by:
    dev-libs/s950consumer-1 requires dev-libs/s950provider

  dev-libs/s950victim-1 pulled in by:
    dev-libs/s950provider-1 requires dev-libs/s950victim

>>> No packages selected for removal by depclean
Packages installed:   3
Packages in world:    1
Packages in system:   3
Required packages:    3
Number to remove:     0
```

Provider **kept**, `dev-libs/s950consumer-1` listed as its parent: the live
view (`InstalledMetaLayer::Effective`) sees the no-revbump `RDEPEND` addition.

## 2. Blocker-removal plan: `portuale emerge --pretend --verbose dev-libs/s950blocker` (rc=0)

stdout verbatim (stderr empty):

```
These are the packages that would be merged, in order:

Calculating dependencies ... done!
Dependency resolution took (backtrack: 0/20).

[ebuild  N     ] dev-libs/s950blocker-2::testrepo to /var/tmp/950a/root 0 KiB
[uninstall     ] dev-libs/s950provider-1::testrepo to /var/tmp/950a/root
[uninstall     ] dev-libs/s950victim-1::testrepo to /var/tmp/950a/root
[blocks b      ] dev-libs/s950victim ("dev-libs/s950victim" is soft blocking dev-libs/s950blocker-2)

Total: 1 package (1 new, 2 uninstalls), Size of downloads: 0 KiB
Conflict: 1 block (all satisfied)
```

Provider treated as **removable**: the plan unmerges it together with the
blocked victim. The keeps-check (`depclean_kept`) walks the vdb snapshot
(`Raw`), where nothing needs `s950provider`, so it lands in the cleanlist.

## 3. Portage comparison on the same root

`emerge --pretend --depclean --verbose` (rc=0), stdout from `Calculating`
verbatim (stderr = only the pre-existing fixture-layout `masters`/`repo_name`
warnings both managers also print on the shared fixtures):

```
Calculating dependencies ... done!
  dev-libs/s950consumer-1 pulled in by:
    @selected requires dev-libs/s950consumer

  dev-libs/s950provider-1 pulled in by:
    dev-libs/s950consumer-1 requires dev-libs/s950provider

  dev-libs/s950victim-1 pulled in by:
    dev-libs/s950provider-1 requires dev-libs/s950victim

>>> No packages selected for removal by depclean
Packages installed:   3
Packages in world:    1
Packages in system:   3
Required packages:    3
Number to remove:     0
```

`emerge --pretend --verbose dev-libs/s950blocker` (rc=1). stdout verbatim:

```

These are the packages that would be merged, in order:

Calculating dependencies ... done!
Dependency resolution took 4.84 s (backtrack: 0/20).

[ebuild  N     ] dev-libs/s950blocker-2::testrepo to /var/tmp/950a/root/ 0 KiB
[blocks B      ] dev-libs/s950victim ("dev-libs/s950victim" is soft blocking dev-libs/s950blocker-2)

Total: 1 package (1 new), Size of downloads: 0 KiB
Conflict: 1 block (1 unsatisfied)
```

stderr (minus fixture-layout warnings) verbatim:

```
 * Error: The above package list contains packages which cannot be
 * installed at the same time on the same system.

  (dev-libs/s950victim-1:0/0::testrepo, installed in '/var/tmp/950a/root/') pulled in by
    dev-libs/s950victim required by (dev-libs/s950provider-1:0/0::testrepo, installed in '/var/tmp/950a/root/') USE=""

  (dev-libs/s950blocker-2:0/0::testrepo, ebuild scheduled for merge to '/var/tmp/950a/root/') pulled in by
    dev-libs/s950blocker


For more information about Blocked Packages, please refer to the following
section of the Gentoo Linux x86 Handbook (architecture is irrelevant):

https://wiki.gentoo.org/wiki/Handbook:X86/Working/Portage#Blocked_packages
```

Portage refuses: the victim is required by the installed provider, which its
own `_calc_depclean` (with `FakeVartree._apply_dynamic_deps`) keeps.

## Divergence (answers the plan's STOP question)

The two views do **not** agree — do not STOP, S1/S2 are warranted:

| question | `--depclean` | keeps-check (`depclean_kept`) |
|---|---|---|
| is `s950provider` kept? | yes (live: consumer needs it) | no (snapshot: nothing needs it) |
| blocker plan outcome | — | unmerge provider+victim, rc=0 |
| Portage plan outcome | keeps provider | refuses (rc=1): victim still needed by kept provider |

Grounding: charter property 1 (the merge must not unmerge a package a
depclean keeps); Portage 3.0.83 only as comparison.

## Call-site table (portuale worktree @ `3fa1bb07`)

`solver_bridge` side (pubgrub):

- `crates/portage-repo/src/solver_bridge.rs:5444`
  `settle_removal_orphans(req, &mut result)` builds
  `RemovalOrphansArgs { root: &req.root, config: &req.config, seeds, entries }`
  (`:5453-5458`).
- In reach on `req: &ResolveRequest`: `dynamic_deps`
  (`resolve/request.rs:123`, default `true` at `:239`, `--nodeps` forces it
  off at the dispatch layer, `crates/portuale/src/pretend/resolve_plan.rs:284-286`)
  and `ignore_built_slot_operator_deps` (`resolve/request.rs:89`, default
  `false` at `:228`).
- `repos` is **not** in reach there: `resolve_pubgrub_at` (`:5769`) discovers
  them at `:5784` (`find_repos(&req.config_root)`) and the `LazyRepo` holding
  `lazy.repos` (`:5791`) never reaches `settle_removal_orphans` (called from
  `resolve_pubgrub_unstale`, `:5423`). S2 must thread `&lazy.repos` down
  (e.g. through `resolve_pubgrub_rounds`' return or a parameter).

`resolve/driver.rs` side (classic):

- `crates/portage-repo/src/resolve/driver.rs:61`
  `settle_removal_orphans(ctx: &ResolveCtx, …)` builds `RemovalOrphansArgs`
  at `:73-78` without the three fields.
- All three are in reach on `ctx`: `repos: Vec<RepoConfig>` (`ctx.rs:229`,
  filled from `find_repos(&req.config_root)` at `ctx.rs:430`, `:488`),
  `dynamic_deps` (`ctx.rs:223`, from `req.dynamic_deps` at `:484`),
  `ignore_built_slot_operator_deps` (`ctx.rs:212`, from
  `req.ignore_built_slot_operator_deps` at `:473`).

`portage-world` side (`crates/portage-world/src/blockers.rs`):

- `analyse_with_blockers`: `repos` = `find_repos_quiet(&opts.config_root)`
  at `:89`; `config` = `load_config(…)` at `:90`.
- `kept_by_depclean(&opts.root, &config, &seeds, …)` at `:135` and `:181`;
  `plan_removal_orphans(PlanRemovals { root, config, seeds, merged, walked,
  removed })` at `:150-157`.
- `dynamic_deps` / `ignore_built_slot_operator_deps` have **no source** in
  reach: `Options` (`lib.rs:505-528`) carries no such flags, and
  `portage_profile::Config` has no `dynamic_deps` field (only the CLI
  `--dynamic-deps` flag exists, default `y`,
  `crates/portuale/src/pretend/args.rs:232-235`, `:862`). Per the plan's
  default-sicuro, S2 reads the same CLI key (default `y`) at the
  `portage-world` call boundary and says so in the code note.

`depclean_cleanlist` itself already takes all three:
`DepcleanCleanlistArgs { repos: &'a [RepoConfig] (:520), dynamic_deps: bool
(:523), ignore_built_slot_operator_deps: bool (:526) }`
(`crates/portage-repo/src/depclean.rs:513`), filled from the CLI dispatch at
`crates/portuale/src/pretend/removal/depclean.rs:478-490` (and `:516-528`
for the lib-check recompute).

## Consumer side (plan open question)

`orphans_core` reads the consumer's recorded runtime deps from the vdb
(`recorded_runtime(root, consumer)`, `removal_orphans.rs:181`; also
`installed_blockers`, `:535`) via `recorded_runtime`
(`resolve/feedback/co_upgrade.rs:401`: vdb `RDEPEND`/`PDEPEND`/`IDEPEND` +
`USE`) — snapshot only, no live overlay on that half either.

On this shape no consumer-side difference is observable: the only
`wanted`-check runs against the recorded file, and the removed package
(`victim`) is genuinely needed by `provider` in both views; the gap is
entirely on the keeps half (whether `provider` counts as kept). The reverse
case — a live ebuild that *dropped* a dependency without a revbump, where
the recorded need still marks the consumer unmet — needs its own shape and
is **not** covered here: proposed residue, new backlog number **957**
(highest in use across tiers is 956; not filed — coordinator decides).
