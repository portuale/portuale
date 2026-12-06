# #1011 — what the crossdev overlay's missing md5-cache costs

Measured 2026-12-06 on the portuale container, `target/release/portuale` built
from branch `backlog/1007-1016-residues`, gentoo repository at
`/var/db/repos/gentoo` (`/.gentoo/repos/gentoo`, frozen per the owner).

## Setup (scratch, nothing under `/`)

```
S=<scratch>/m1011
mkdir -p $S/root/var/db/repos $S/cfg/etc/portage $S/dep
ln -s /var/db/repos/gentoo $S/root/var/db/repos/gentoo
sestante crossdev --root $S/root -t riscv64-unknown-linux-gnu --init-overlay
printf 'cross-riscv64-unknown-linux-gnu\n' > $S/root/var/db/repos/crossdev/profiles/categories
# the host's make.conf, make.profile, package.*, repos.conf copied from /.gentoo/etc/portage,
# plus repos.conf/crossdev.conf: location = $S/root/var/db/repos/crossdev, masters = gentoo
export PORTAGE_CONFIGROOT=$S/cfg ROOT=$S/root PORTAGE_DEPCACHEDIR=$S/dep
portuale emerge -p --nodeps --oneshot cross-riscv64-unknown-linux-gnu/binutils
```

`--pretend --nodeps` loads the metadata of the candidate versions and builds
nothing, so the number is the metadata cost alone. (A full build is minutes: a
percentage of it could never show a cost of seconds.) The overlay links
`cross-riscv64-unknown-linux-gnu/binutils` to the main tree's `sys-devel/binutils`,
which has 22 ebuild versions; one run reads all of them.

## Timings (wall seconds, three runs per arm)

| Arm | Runs | Median of the last two |
|---|---|---|
| (a) cold: `rm -rf $PORTAGE_DEPCACHEDIR/*` before each run, no md5-cache | 2.98, 2.97, 3.21 | 3.09 |
| (b) warm: second run onward, depcache filled | 0.51, 0.44, 0.41 | 0.43 |
| (c) seeded: `metadata/md5-cache/cross-…/binutils-<v>` for all 22 versions, depcache emptied | 0.42, 0.42, 0.45 | 0.44 |

Arm (c)'s entries are the 22 files the depend-phase provider wrote into the
depcache in arm (a), with one change: the depcache's `_eclasses_` triples
(`name`, directory, md5) became md5-cache pairs (`name`, md5). The run wrote no
depcache file, so the md5-cache was used.

## Decision rule and result

Rule (plan `LLM/03.1007-1016-residues.opus.md`, Task 4): keep the fallback if
(a − b) ≤ 2% of (a) or the cold penalty is under 2 s; otherwise file a residue
proposing cache writing and close #1011 as measured and deferred.

(a − b) = 2.66 s, which is 86% of (a) and more than 2 s, so the rule says
**file a residue**. Two facts the residue must carry:

- The cost is paid once per `(repository, ebuild)`, not per build: the provider
  writes Portage's flat depcache, and every run after the first reads it
  (arm b). A cold binutils is about 0.12 s per ebuild version, 22 versions.
  `sys-devel/gcc` and `sys-libs/glibc` have more versions.
- Arm (c) equals arm (b): an md5-cache written at `--init-overlay` time would
  move the same cost to init time (one depend phase per version, about 14 s for
  the four packages), not remove it. Copying the main tree's cache is only
  right for `binutils` and `linux-headers` (table below).

## The other three packages, cold (one run each, fresh depcache)

| Package | Ebuild versions read | Cold wall seconds |
|---|---|---|
| `cross-…/binutils` | 22 | 2.7–3.2 (arm a) |
| `cross-…/gcc` | 26 | 5.23 |
| `cross-…/glibc` | 22 | 3.21 |
| `cross-…/linux-headers` | 25 | 2.88 |

Whether the main tree's own `metadata/md5-cache` entries could stand in (the
overlay's symlinks point at the same ebuilds), comparing every field but
`_eclasses_` with the depend-phase output for the cross category:

| Package | Same as the main tree's entry | Differs |
|---|---|---|
| `binutils` | 22 | 0 |
| `linux-headers` | 25 | 0 |
| `gcc` | 0 | 26 |
| `glibc` | 0 | 22 |

The `gcc` and `glibc` ebuilds compute different `DEPEND` for a cross category
(for example `gcc-14.4.0` loses `elibc_glibc? ( sys-libs/glibc[cet(-)?] )`), so
copying the main tree's cache would be wrong for them. A cache for the overlay
has to come from the depend phase run with the cross category.

No product code changed.
