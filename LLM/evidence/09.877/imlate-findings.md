# 09.877 — how the original `imlate` works

Status: Task 1 evidence for [plan 09.877](../../09.877-sestante-imlate-discovery.opus.md),
written 2026-12-05 on branch `backlog/877-imlate-discovery` (cut from `56cc7223`).
Task 2 adds the captures and the gap list.

Provenance: `app-portage/gentoolkit-0.8.2` (its VDB `CONTENTS` names the
package; `imlate.py:7` says `__version__ = "0.8.2"`), installed as
`/usr/bin/imlate` (a python-exec wrapper) over
`/usr/lib/python3.14/site-packages/gentoolkit/imlate/imlate.py` (535 lines).
The man page is `/usr/share/man/man1/imlate.1.xz`. Portage is `3.0.83`.
**Every `imlate.py:<line>` reference below is that installed file**, and every
claim about the original carries one. Nothing under `crates/sestante` was
changed; the port is only mentioned where the brief asks for a comparison.

## How it works

### `main` (393-531): options and validation

- The version string is `%prog 0.8.2` (`imlate.py:397`).
- `disable_interspersed_args()` (`imlate.py:399`) stops option parsing at the
  first positional argument, so `imlate pkg -m x86` treats `-m` and `x86` as
  package arguments, not options.
- Options and their source defaults (`imlate.py:401-479`):

  | Option | Source default | Line |
  |---|---|---|
  | `-f`, `--file FILE` | `stdout` | 401-410 |
  | `-m`, `--main ARCH` | `MAIN_ARCH` = `"auto"` | 411-420 |
  | `-t`, `--target ARCH` | `TARGET_ARCH` = `"auto"` | 421-430 |
  | `--mtime MTIME` (int, days) | `30` | 431-439 |
  | `-s`, `--stable` | `False` (store_true) | 442-449 |
  | `-k`, `--keyword` | `False` (store_true) | 450-457 |
  | `-M`, `--maintainer M` | `None` | 459-468 |
  | `-C`, `--category`, `--categories CATS` | `None` | 470-479 |

- Positional arguments become `USER_PKGS`; an empty list means no filter
  (`imlate.py:483-486`). The parser is destroyed afterwards, with a
  Python-2.4 fallback (`imlate.py:488-495`).
- The timestamp is computed **before** validation, with
  `strftime("%a %b %d %H:%M:%S %Z %Y", gmtime())` (`imlate.py:498`); the
  counters start at zero (`imlate.py:501-502`).
- `-m` and `-t` are checked against `portage.archlist`, and the literal
  `auto` is always accepted (`imlate.py:504-507`). A bad value raises
  `ValueError("invalid MAIN ARCH defined!")` or
  `ValueError("invalid TARGET ARCH defined!")` and dies with a traceback
  (`imlate.py:505,507`).
- `conf` receives the two arch names, the output file, `--mtime`, the category
  filter and the maintainer filter (`imlate.py:509-524`).
- `-s` and `-k` are both forced on **only when neither was given**
  (`imlate.py:515-520`); passing either one leaves the other off.
- The pipeline is `get_settings` → `get_packages` → `get_imlate` →
  `show_result` (`imlate.py:527-531`).

### `get_settings` (347-389): the configuration it builds

- It creates `portage.config(config_incrementals=portage.const.INCREMENTALS,
  local_config=False)` (`imlate.py:354-356`). `local_config=False` is
  Portage's "repoman" mode: the user's `/etc/portage` keywording and unmasking
  are not loaded, and `ACCEPT_LICENSE` is set to `"*"` so every license is
  accepted (`portage/package/ebuild/config.py:2732-2734`).
- `auto` is resolved here: main becomes the first word of the object's
  `ACCEPT_KEYWORDS` with `~` stripped, target becomes `~` plus that word
  (`imlate.py:358-363`). This is what turns the source defaults into, for
  example, `amd64` and `~amd64` (`imlate.py:10-16`).
- `-C` is split on commas, whitespace-trimmed, and each category must be in
  `mysettings.categories` (the `profiles/categories` it loaded); otherwise
  `ValueError("invalid category for -C switch '<cat>'")`
  (`imlate.py:366-373`). The list is then installed as the object's
  categories (`imlate.py:373`).
- It forces `PORTDIR_OVERLAY=""` on that object (`imlate.py:376`), rebuilds the
  trees, and hands the new settings to the porttree and its dbapi
  (`imlate.py:377-380`).
- The database is then pinned to the **main repository only**:
  `portdb.dbapi.porttrees = [portage.portdb.porttree_root]`
  (`imlate.py:381`). Note the right-hand side is the *global* `portage.portdb`
  built from the process environment at import time, not `mysettings`.
- `conf["PORTDIR"]` is read from the global `portage.settings`
  (`imlate.py:386`), and the pinned portdb goes into `conf`
  (`imlate.py:387`). All later reads go through that dbapi.

### `get_packages` (193-239): who is visible on the target

- It sets `ACCEPT_KEYWORDS="-* <TARGET>"` on the portdb's settings
  (`imlate.py:196-198`), then walks every `cp` in the database
  (`imlate.py:200`).
- `USER_PKGS` narrows by exact `category/package` or bare package name
  (`imlate.py:204-206`).
- `-M` narrows by `metadata.xml`: `is_maintainer` reads the `maintainer/email`
  elements (`imlate.py:137-164`) and accepts an address equal to, or starting
  with, any comma-separated part of the argument; `None` accepts everything
  (`imlate.py:167-188`). The file read is `<PORTDIR>/<cp>/metadata.xml`
  (`imlate.py:209-213`).
- `match(cp)` returns the versions the target can see under that
  `ACCEPT_KEYWORDS` (`imlate.py:215`). They are grouped by the **full `SLOT`
  string, sub-slot included** (`imlate.py:217-221`), and `best()` keeps the
  newest of each group (`imlate.py:223-224`).
- Versions are stored without the revision when it is `r0`, otherwise as
  `version-rN` (`imlate.py:227-237`). The result is `cat → pkg → [versions]`
  (`imlate.py:229-237`) and is what `get_imlate` walks.

### `get_imlate` (245-341): who is late on the main arch

- It switches the same dbapi to `ACCEPT_KEYWORDS="-* <MAIN>"`
  (`imlate.py:246-248`) and derives `stable = MAIN` without `~`,
  `testing = "~"+stable`, `exclude = "-"+stable` (`imlate.py:250-253`).
- For each version it builds the CPV (`imlate.py:273`) and the absolute ebuild
  path for the mtime test from `conf["PORTDIR"]` (`imlate.py:276-277`), reads
  `KEYWORDS` (`imlate.py:279`) and the `SLOT` label (`imlate.py:282`). The
  label is `":"+SLOT`, and only the exact string `:0` is removed
  (`imlate.py:283-284`): `SLOT=0/1` prints `:0/1`, `SLOT=1/2` prints `:1/2`.
- Keyword classification (`imlate.py:268-271,290-301`) walks the **sorted**
  keyword list and stops at the first stable, `-arch` or `~arch` entry:
  `stable` → type 2, `-stable` → 3, `~stable` → 1; `-*` only records type 4
  and keeps going, so a later `~arch`/`arch` overrides it. Type 0 means no
  keyword that names MAIN at all.
- Versions are dropped when they are stable or `-arch` on MAIN
  (`imlate.py:304-305`), and when they are `-*` with no MAIN keyword
  (`imlate.py:308-309`).
- A `~arch` version is a *stable candidate* only when the ebuild file is old
  enough: `mtime = int((time() - stat(abs_pkg).st_mtime) / 60/60/24)`, and
  `mtime < conf["MTIME"]` skips (`imlate.py:312-315`). The division truncates
  to whole days and the comparison is strict: at `--mtime 30` a file 29.9
  days old gives 29 and is skipped, a file 30.1 days old gives 30 and is
  kept, and exactly 30.0 days is kept too.
- "Our version" is `best(match("cat/pkg:SLOT"))` under `-* MAIN`
  (`imlate.py:318-320`), formatted with `-rN` when present
  (`imlate.py:321-327`). If it exists and `vercmp(our_ver, vr) >= 0`, the
  version is skipped (`imlate.py:330-332`): only strictly newer versions are
  listed.
- A stable candidate is added only when `conf["STABLE"]`; a type-0 (no keyword
  for MAIN) version is a *keyword candidate*, labelled by prefixing the package
  name with `~`, and added only when `conf["KEYWORD"]`
  (`imlate.py:334-339`). The counters count what is added
  (`imlate.py:336,338`).

### `show_result` and its helpers (52-134)

- `_add_ent` appends the version and then "our version" to
  `imlate[cat][pkg]`, so each package's list is a flat pair list
  (`imlate.py:52-61`).
- `_fill` right-pads with spaces to a width (`imlate.py:64-67`).
- Column widths start at `-1` and grow only from data rows: package label
  (`cat/pkg`, with `:SLOT` and the `~` already in the key) and "our version"
  (`imlate.py:75-82`). They are **not** widened to fit the headings, so with
  no "our version" anywhere the helper line glues
  `category/package[:SLOT])` to `our version` and then `best version`
  (`imlate.py:85-89`); a short package column does the same.
- The output stream is stdout, stderr, or a file opened for writing
  (`imlate.py:93-98`); a non-stdout stream is closed at the end
  (`imlate.py:133-134`).
- The header counts what was selected: "N Stable and M Keyword(~)", or one of
  the two (`imlate.py:100-110`), then prints `Generated on: <timestamp>`, a
  `=` rule as long as the header, the header, another rule, a blank line, the
  helper line and a `-` rule as long as the helper (`imlate.py:112-119`).
- Rows are printed sorted by category then package, as
  `<padded cat/pkg><padded our version><best version>`
  (`imlate.py:121-131`). The key already carries the `~` for keyword
  candidates (`imlate.py:335,339`), so `pkg` and `~pkg` are two rows, with
  `~pkg` sorting after the plain name.

## The man page

`/usr/share/man/man1/imlate.1.xz` (dated March 2017) lists `--version`,
`-h/--help`, `-f FILE` (default `stdout`), `-m ARCH` (default `amd64`),
`-t ARCH` (default `x86`), `--mtime` (default 30), `-s/--stable`,
`-k/--keyword`, `-M MAINTAINER` and `-C CATEGORIES` (default `none`), and
documents `-s` and `-k` as each defaulting to `True`.

It disagrees with the source in two places:

- **Arch defaults.** The man page says `-m` defaults to `amd64` and `-t` to
  `x86`; the source defines both as `auto` (`imlate.py:10-11`), resolved from
  the first `ACCEPT_KEYWORDS` word (`imlate.py:358-363`). The man page's
  `amd64`/`x86` are only the example on this host. The port follows the man
  page by the owner's decision (code note, `fn late`), so this is a decided
  difference, not a port bug.
- **`-s`/`-k` defaults.** The man page prints `[default: True]` for each, but
  the option defaults are `False` (`imlate.py:442-457`); both become true only
  when neither is passed (`imlate.py:515-520`). The effective default is the
  same; the per-option default in `--help` output is not.

## The host original is broken on Portage 3.0.83

The installed original cannot run on this host. On 2026-12-05, with the live
tree and a package argument (never a whole-tree walk),

```
imlate -m amd64 -t x86 app-portage/gentoolkit
```

died before printing a report, with this traceback (python-exec wrapper
`/usr/lib/python-exec/python3.14/imlate`):

```
Traceback (most recent call last):
  File "/usr/lib/python-exec/python3.14/imlate", line 37, in <module>
    imlate.main()
    ~~~~~~~~~~~^^
  File "/usr/lib/python3.14/site-packages/gentoolkit/imlate/imlate.py", line 527, in main
    conf = get_settings(conf)
  File "/usr/lib/python3.14/site-packages/gentoolkit/imlate/imlate.py", line 381, in get_settings
    portdb.dbapi.porttrees = [portage.portdb.porttree_root]
                              ^^^^^^^^^^^^^^^^^^^^^^^^^^^^
  File "/usr/lib/python3.14/site-packages/portage/proxy/objectproxy.py", line 22, in __getattribute__
    return getattr(result, attr)
AttributeError: 'portdbapi' object has no attribute 'porttree_root'
```

`porttree_root` was removed from Portage's `portdbapi`; `imlate.py:381` still
reads it. The failure is unconditional, for every invocation, before any
option's effect is felt.

## The patched oracle

The oracle is a **scratch copy, never committed** (gentoolkit is GPL-2, and the
port must not carry it). It changes only the dead attribute:

```
sed 's/portage\.portdb\.porttree_root/portage.portdb.porttrees[0]/' \
  /usr/lib/python3.14/site-packages/gentoolkit/imlate/imlate.py \
  > <scratch>/imlate_patched.py
```

Run it against a scratch root (the repo must be at `<root>/var/db/repos/gentoo`,
or pass its path as `PORTDIR`):

```
PORTDIR=<scratch>/var/db/repos/gentoo PORTAGE_CONFIGROOT=<scratch> \
  python3 -I <scratch>/imlate_patched.py -m amd64 -t x86
```

**Settings caveat.** `imlate` builds `portage.config(local_config=False)`
without a `config_root` (`imlate.py:354-356`), so that object does **not**
follow `PORTAGE_CONFIGROOT`. With `PORTDIR` pointed at the scratch repo it
still reads the host's `/etc/portage/make.profile`, whose parent chain is
resolved against `PORTDIR`, so parsing fails and the object ends with no
profile at all. Observed beside the run (`python3 -I -c` probe with the same
environment):

```
profiles = ()
archlist = ['amd64', '~amd64', 'arm', '~arm', 'x86', '~x86']
```

`profiles` is empty; `portage.archlist` here comes from the scratch repo's
`profiles/arch.list` (because `PORTDIR` is in the environment at import), not
from the host. Each capture must record what the original's own settings
actually held, since they are not the scratch root's settings.

A scratch repository for the oracle must also be readable by Portage: a
metadata cache entry needs a real `_md5_` of the ebuild. Without one, Portage
falls back to running the ebuild's metadata phase, which exited 1 in this
smoke setup, so `aux_get`/`match` saw nothing; with the `_md5_` entry in place
they worked. The ebuild body must still carry the metadata too.

Smoke run made while checking this recipe, 2026-12-05, scratch repo with
`cat-a/old-1` (`KEYWORDS="amd64 x86"`) and `cat-a/old-2`
(`KEYWORDS="~amd64 x86"`), both 60 days old, md5-cache entries with `_md5_`:

```
$ PORTDIR=/tmp/opencode/877-oracle/var/db/repos/gentoo \
    PORTAGE_CONFIGROOT=/tmp/opencode/877-oracle \
    python3 -I /tmp/opencode/877-oracle/imlate_patched.py -m amd64 -t x86
Generated on: Sat Dec 05 16:16:37 GMT 2026
============================================================
1 Stable and 0 Keyword(~) candidates for 'gentoo' on 'amd64'
============================================================

category/package[:SLOT])our versionbest version
-----------------------------------------------
cat-a/old 1 2
```

That confirms three things the note records: the recipe runs, `%Z` prints
`GMT` under `gmtime()` (`imlate.py:498`), and the helper line really does run
together when no row has an "our version" (the two columns are sized from the
data, `imlate.py:75-82`).

## Captures (Task 2)

The patched oracle (the scratch copy described above: gentoolkit 0.8.2,
Portage 3.0.83, one-line patch, never committed) ran on 2026-12-05 against the
scratch trees that `crates/sestante/tests/imlate.rs` builds. Every ebuild
carries its metadata in the body and a cache entry with a real `_md5_`
(`oracle_ebuild`); Portage re-sources an ebuild whose cache entry has no valid
`_md5_`, and the port reads the cache directly.

The original's own settings, probed beside every scratch run: `profiles = ()`
(the host's `/etc/portage/make.profile` cannot be parsed against the scratch
repo), `portage.archlist` is the scratch `profiles/arch.list` plus each name's
`~` form, `mysettings['ACCEPT_KEYWORDS']` is `None`, and
`mysettings.categories` is the host's category set plus the case's
`profiles/categories`, so `cp_all()` still finds the case's categories. On the
live tree the same probe gives the host profile chain and
`ACCEPT_KEYWORDS = 'amd64 ~amd64'`, matching `emerge --info`.

The saved stdout is in `crates/sestante/tests/data/imlate/<case>.original.txt`,
with the `Generated on:` line removed. The tests compare rows: `original_rows()`
puts a stand-in timestamp line back so the shared `rows()` drops the seven
header lines and collapses whitespace. A decided difference asserts the port's
rows and quotes the original's; a bug is `#[ignore]`d and asserts the
original's.

### Gap list

| # | Hypothesis | Capture: argv, original rows, port rows | Verdict |
|---|---|---|---|
| 1 | Defaults and `auto` | Live tree, read-only, `imlate -m auto app-portage/gentoolkit`; host `ACCEPT_KEYWORDS = amd64 ~amd64`. Original: main `amd64`, target `~amd64`, rows `<none>` (`0 Stable and 0 Keyword(~) candidates for 'gentoo' on 'amd64'`). Port: `-m auto` exits 2, `imlate: invalid MAIN ARCH defined!` | defaults are decided as `amd64`/`x86`; the owner's 2026-12-05 answer accepts `auto`, so the refusal is a **bug** to fix. Test `imlate_auto_is_a_decided_difference` pins today's refusal until its slice flips it |
| 2 | Arch whitelist | `unused_arch`, `-m sparc -t x86`: original `cat-a/~nokw 1`; port `cat-a/~nokw 1`. `main_testing`, `-m ~amd64 -t x86`: original exits 0, rows `<none>`; port exits 2, `imlate: invalid MAIN ARCH defined!` | same for an arch in `arch.list` that no ebuild uses; **bug** for `~MAIN`. Tests `imlate_unused_arch_matches_the_original`, `imlate_main_testing_matches_the_original` (`bug: main-arch-testing`) |
| 3 | Invalid arch | `bad_arch`, `-m mips -t x86`: original exits 1 with a `ValueError("invalid MAIN ARCH defined!")` traceback and empty stdout; port exits 2 with `imlate: invalid MAIN ARCH defined!` | decided difference (a message instead of a traceback). Test `imlate_bad_arch_is_a_decided_difference` |
| 4 | Visibility and configuration | `masks`, `-m amd64 -t x86`: original `cat-a/plain 1 2`, `cat-a/user-masked 1 2`; port `cat-a/plain 1 2`. The repository mask hides `repo-masked-2` in both; only the port honours `<root>/etc/portage/package.mask` | **bug** (owner parity decision of 2026-12-05: the port must ignore the user mask). `imlate_masks_is_a_decided_difference` and the user half of `masked_versions_are_left_out_by_the_repository_and_the_user` pin the old behaviour until the slice flips them |
| 5 | Repositories | `overlay` (main `gentoo` plus `overlay`), `-m amd64 -t x86`: original rows `<none>`; port `cat-b/over 1` | decided difference (the port reads every configured repository). Test `imlate_overlay_is_a_decided_difference` |
| 6 | Slot and sub-slot | `slots`: original and port both `cat-a/slotted:1 1 2`. `subslot`, same argv: original `cat-a/sub:1/2 1`, `cat-a/sub:1/3 2`, `cat-a/zero:0/1 1`; port `cat-a/sub:1 2`, `cat-a/zero 1` | same for plain slots; **bug** for sub-slots. Tests `imlate_slots_matches_the_original`, `imlate_subslot_matches_the_original` (`bug: subslot-groups`) |
| 7 | "Our version" | `slots` and `masks` give the same "our version" under `-m amd64`; `main_testing` shows the original counting the `~amd64` version as ours (hence no row) | same under a plain `-m`; the `~MAIN` part is the arch-whitelist bug above. Test `imlate_slots_matches_the_original` |
| 8 | The mtime test | `mtime_boundary`, 29.9 and 30.1 days old, `-m amd64 -t x86`: original `cat-a/ripe 1`; port `cat-a/ripe 1`; the 29.9-day `cat-a/young` is dropped by both | same. Test `imlate_mtime_boundary_matches_the_original` |
| 9 | Output | `header` (no row has an "our version"), `-m amd64 -t x86`: original helper `category/package[:SLOT])our versionbest version`; port `category/package[:SLOT]) our version best version`; both start `Generated on: ... GMT ...` | decided difference (column widths; the header text and the timestamp agree). Test `imlate_header_columns_are_a_decided_difference` |
| 10 | `-C` validation | `empty_category`, `-C cat-empty -m amd64 -t x86` with `cat-empty` in `profiles/categories` and no ebuild: original exits 0, rows `<none>`; port exits 2, `imlate: invalid category for -C switch 'cat-empty'` | **bug**. Test `imlate_empty_category_matches_the_original` (`bug: empty-category`) |

Supporting captures, all `-m amd64 -t x86` and all **same** (both sides
`<none>`): `stable_both` (a package stable on both arches is never late),
`star_keyword` (`-* x86` without a MAIN keyword is dropped), and `minus_amd64`
(`-amd64` is dropped). They confirm the keyword classification that
hypotheses 2 and 7 rely on.

The ignored set is exactly the three `bug` rows: `bug: main-arch-testing`,
`bug: subslot-groups`, `bug: empty-category`. `cargo test --release -p
sestante --test imlate` passes with those three ignored; `-- --ignored` makes
exactly those three fail.

## What matters

Owner answers of 2026-12-05, given after the captures:

1. Fix all three bugs: accept every `portage.archlist` name and its `~` form
   for `-m` (`-m ~amd64`); group and label by the full `SLOT` including
   sub-slots (`:1/2`, `:0/1`); validate `-C` against `profiles/categories` so a
   category with no ebuild is accepted.
2. Accept `-m/-t auto`, resolving main and target from `ACCEPT_KEYWORDS` like
   the original. The defaults stay `amd64`/`x86` (the earlier decision).
3. User-mask parity with the original: the port must ignore
   `<root>/etc/portage/package.mask`, as gentoolkit's `local_config=False`
   does. This turns the user-mask test into a bug slice.

### Bugs to fix

- **`-m ~amd64`** (`bug: main-arch-testing`): a maintainer used to the
  original's archlist (which carries each `~` form) gets `invalid MAIN ARCH
  defined!`; likely for anyone copying an original invocation; small fix
  (accept the `~` form, strip it for classification, keep the `~MAIN` "our
  version" rule).
- **Sub-slots** (`bug: subslot-groups`): a maintainer asking "what is late on
  amd64" loses the older sub-slot's candidate and sees `:1` instead of
  `:1/2`/`:0/1`; likely whenever a package uses sub-slots; medium fix (key and
  label by the full `SLOT`, and stop treating only the exact `0` as empty).
- **`-C` with an ebuild-less category** (`bug: empty-category`): a script or
  maintainer selecting a category listed in `profiles/categories` gets exit 2
  instead of an empty report; rare (needs a category present in the file with
  no ebuilds); small fix (validate against the repositories'
  `profiles/categories`).
- **User `package.mask`** (owner answer 3): a user who masked a package still
  gets it in the port's report; common for anyone using `package.mask`;
  small-to-medium fix, but it touches visibility, so Task 4 must name every
  `Vis` caller and its tests.
- **`-m/-t auto`** (owner answer 2): a user passing `auto` gets exit 2; likely
  for anyone copying the original's default; small-to-medium fix (resolve main
  and target from the profile and `ACCEPT_KEYWORDS`, defaulting to
  `amd64`/`x86` when unset).

The three `#[ignore]`d bug tests plus the user-mask test
(`imlate_masks_is_a_decided_difference`, and the user half of
`masked_versions_are_left_out_by_the_repository_and_the_user`) are the
follow-up fix slices; accepting `auto` flips
`imlate_auto_is_a_decided_difference` in its own slice. Task 4 writes that
plan.

### Decided differences (not worse off)

- **Invalid arch** (hypothesis 3): the port prints one line and exits 2 where
  the original raises a `ValueError` traceback and exits 1; a message is
  kinder, so no user is worse off.
- **Repositories** (hypothesis 5): the port reads every repository in
  `repos.conf`, so an overlay package is reported instead of silently missed;
  more useful, not worse.
- **Column widths** (hypothesis 9): the port pads the helper line to the
  headings where the original's columns run together; the header text, the
  timestamp and the row order agree, so the difference is cosmetic.
