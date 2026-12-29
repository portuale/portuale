# Split rpm packages, phase 1 — relations database and measurements: design

Status: **approved by the owner, 2026-12-29**. No code is written yet, and none
may be written before the implementation plan is approved:
`LLM/superpowers/plans/2026-12-29-xenodivisio-phase1.md`.
Backlog: no number allocated.

## 1. Context

Gentoo makes one binary package per ebuild. Fedora and Debian split the files
of one build into several packages (programs, libraries, development files,
documentation, debug symbols).

The long-term goal is a Gentoo system whose packages are built from ebuilds by
portuale, split, stored as rpm, and installed with `rpm` and `dnf5`.

Owner decisions, 2026-12-29:

| # | Decision |
|---|---|
| D1 | `rpm`/`dnf5` own the installed system. Portuale only builds packages, on a build machine. |
| D2 | The format is rpm. `rpm` and `createrepo_c` are in `::gentoo`, `dnf5` and `libsolv` in `::guru`. `apt` is in neither. Debian is used only as a source of data. `dnf5-5.3.0.0` does not compile with GCC 16.2.1 until `#include <cstring>` is added to eight plugins; installed on this host the same day. |
| D3 | Generic path rules decide the split. The database shows where they are wrong and proposes exceptions, which a person approves. |
| D4 | Out of the project for now: installing Fedora or Debian packages on Gentoo, and making packages for those distributions. |

Phases, each with its own design and plan:

1. **Relations database and measurements** (this document).
2. Split and build the rpm packages of `@system`.
3. `dnf5 --installroot` into an empty root. It succeeds when the system starts
   in a container and can be updated with `dnf5`. Kernel and boot loader are
   left out at first.

## 2. Goal of phase 1

Answer three questions with numbers, before any package is built:

- **Q1.** How often does a Gentoo package correspond to exactly one source
  package of Fedora or Debian?
- **Q2.** How often do generic path rules split files as Fedora or Debian do?
- **Q3.** How many `@system` packages run scripts at install or removal, and
  what do the scripts do?

Not in phase 1: rpm creation, dependency translation, slot naming, any change
to portuale, any change to an installed system.

## 3. Facts measured on 2026-12-29

| Fact | Value |
|---|---|
| Packages in `::gentoo` | about 19,450 |
| ... with a `remote-id` of type cpe, github, gitlab, pypi or sourceforge | about 10,960 |
| ... with more than one slot | about 320 |
| Packages installed on this host | 2,206 (604,582 files, 70,101 symlinks) |
| `emerge -ep --with-bdeps=n @system` on this host | 493 packages, all installed (109,200 files, 43,868 symlinks) |
| ... that install no file | 33 |
| ... with `pkg_{pre,post}{inst,rm}` | 199, of which 60 are `acct-*` |
| Fedora 45 `Everything/x86_64` | 75,855 binaries from 23,204 sources; 9.6 million file entries |
| Debian 13.8 `main/binary-amd64` | 68,829 binaries, 64,423 with a homepage |

The host uses a personal desktop profile, so its `@system` closure is larger
than that of a minimal system. The numbers size the work; phase 2 fixes the
final package list.

## 4. Where it lives

A new sibling repository, next to `ponte` and `portage-atlas`. Its name is
`xenodivisio`, chosen by the owner on 2026-12-29.

- Written in Rust, with the toolchain rule of `AGENTS.md`.
- Uses portuale's crates by path instead of new parsers: `portage-repo` for
  the md5-cache, `portage-vdb` for installed packages.
- Its tests are in its own repository, not in `pmtest`.

## 5. Data

### 5.1 Tables

SQLite. The database is **derived**: it can be deleted and rebuilt, and is not
committed.

| Table | Key | Other content |
|---|---|---|
| `gentoo` | repository, category, name, slot (no sub-slot) | upstream identifiers |
| `distro_source` | distribution, source name | upstream identifiers |
| `relation` | `gentoo`, `distro_source` | signals found, confidence, status |
| `distro_binary` | `distro_source`, release, binary name, architecture | version, section, class (§7) |
| `distro_file` | `distro_binary`, path | normalised path |
| `gentoo_image` | `gentoo`, version | USE, whether it is in the `@system` closure |
| `gentoo_file` | `gentoo_image`, path | type, normalised path |
| `snapshot` | source URL | date, checksum, release |

The first three are the owner's three tables. The relation is with the
**source** package: with binaries, almost every relation would be 1:n.

The release is on `distro_binary`, not on `distro_source`. This differs from
the outline approved in conversation: otherwise each new Fedora release would
lose every confirmed relation.

### 5.2 Decisions made by a person

They live in a text file under version control, one line per decision:
Gentoo package, distribution, source name, `confirmed` or `rejected`, reason.

The import applies it last, so it always wins. A decision about a package that
no longer exists is reported, not dropped.

### 5.3 Sources

| Source | File | Gives |
|---|---|---|
| Fedora, latest stable | `primary.xml.zst` | binary to source (`rpm:sourcerpm`), URL |
| | `filelists.xml.zst` | files of each binary |
| Debian stable, `main` | `Packages.xz` | binary to source, homepage, section |
| | `Contents-amd64.gz`, `Contents-all.gz` | files of each binary |
| Gentoo | md5-cache, `metadata.xml` | slots, homepage, `remote-id` |
| | VDB of this host | files of each installed package |

Format details the import must handle:

- `primary.xml` and `filelists.xml` are found through `repomd.xml`; their
  names contain a checksum.
- `x86_64` and `noarch` are imported from Fedora, `i686` is skipped.
- In `Packages`, a missing `Source:` means that the source has the binary's
  name. `Source:` may carry a version in parentheses.
- In `Contents`, a path has no leading slash and may contain spaces; the owner
  is the last field and may list several packages separated by commas.

Local binary packages are not read: the VDB already holds the whole `@system`
closure, and this host has only 37 binary packages.

`.spec` files and `debian/rules` are not read: the first need macro expansion,
the second must be executed. The published file lists already give the result.

## 6. Finding relations

### 6.1 Signals

| Signal | Match |
|---|---|
| `upstream` | same forge project or same homepage, after normalising scheme, `www.`, trailing slash and `.git` |
| `name` | same name |
| `name-normalised` | same name without the ecosystem prefix or suffix (`python-foo`, `python3-foo`, `perl-Foo-Bar`, `libfoo-bar-perl`) |
| `files` | at least two distinctive normalised paths are shared, and they are at least half of those of the smaller package |

A path is distinctive when at most three source packages of that distribution
contain it.

One homepage may serve many packages (KDE, GStreamer, TeX). An upstream key
shared by more than five packages on either side is not a signal by itself.

For a slotted package, the slot is also tried in the name: `gcc` in slot `15`
matches `gcc-15` and `gcc15`. If a slotted name exists, that slot ignores other
sources that match only by `upstream`. If only the unslotted name exists, every
slot relates to it.

### 6.2 Confidence

| Confidence | Condition |
|---|---|
| high | `files`, or both `upstream` and one name signal |
| medium | only `upstream`, or only `name` |
| low | only `name-normalised` |

The status is `proposed`, `confirmed` or `rejected`. Only the file of §5.2
produces the last two. The program never confirms its own proposals.

The thresholds (two, half, three, five) are starting values. They may be tuned on
the hard cases of §9, never on the random sample.

## 7. Comparing the split

### 7.1 Path normalisation

Applied to both sides, only for comparison. The original path is kept.

| Difference | Normalised to |
|---|---|
| `/bin`, `/sbin`, `/usr/sbin` | `/usr/bin` |
| `/lib*`, `/usr/lib64`, `/usr/lib/x86_64-linux-gnu`, `/usr/lib` | one library token |
| library version (`libssl.so.4`, `libssl.so.3`) | version token |
| `python3.14/site-packages`, `python3/dist-packages` | one Python token; the Perl directories likewise |
| `.gz`, `.xz`, `.bz2`, `.zst` on man and info pages | removed |
| `/usr/share/doc/<name>-<version>` | `/usr/share/doc/<name>` |

- `libfoo.so` and `libfoo.so.1` stay different: the first is a development
  file.
- When a Gentoo package has a library file in both `lib64` and `lib`, the
  second is the 32-bit copy and is left out.
- `/usr/lib/.build-id` is ignored. Directories are not compared.

### 7.2 Rules, first version

First match wins.

| Class | Paths |
|---|---|
| `debug` | `/usr/lib/debug`, `/usr/src/debug` |
| `static` | `*.a` in a library directory |
| `devel` | `/usr/include`, unversioned `lib*.so` symlinks, `pkgconfig`, `cmake`, `aclocal`, man sections 2 and 3 |
| `libs` | `lib*.so.*` directly in a library directory |
| `doc` | `/usr/share/doc`, `/usr/share/gtk-doc` |
| `main` | everything else |

An unversioned `lib*.so` that is a regular file goes to `libs`: programs may
link to it at run time.

### 7.3 Class of a distribution's binary

- Debian: from `Section` (`libdevel`, `libs`, `doc`), then from the suffix
  (`-dev`, `-doc`).
- Fedora: from the suffix (`-devel`, `-libs`, `-static`, `-doc`).
- `main` if the binary has the name of the source, or if no binary has it and
  only one is left without a class (`python3-attr` from `python-attrs`).
- `component` otherwise, for example a plugin package.

### 7.4 Result for each file

| Result | Meaning |
|---|---|
| `agree` | same class |
| `unsplit` | the distribution does not split that class for this source, so there is nothing to compare |
| `component` | the distribution puts the file in a component: candidate for an exception |
| `differ` | different class: candidate for an exception or a better rule |
| `unmatched` | the file is not in the related source, or there is no relation |

The `debug` class is counted, not compared: both distributions publish debug
packages in a separate archive that is not imported.

## 8. Commands and reports

| Command | Does |
|---|---|
| `fetch` | downloads the files of §5.3 and checks them against the checksums in `repomd.xml` or `Release`. The only command that uses the network. |
| `import` | fills the tables from the downloaded files, the tree and the VDB |
| `relate` | recomputes the proposals, then applies the decisions |
| `report` | prints the measurements below |
| `sample` | writes the list to check by hand (§9), from a given seed |

- A checksum failure or a file that cannot be parsed stops the command, names
  the file, and leaves the previous data in place. Each import is one
  transaction.
- Checksums detect damage, not forgery. This is enough for measurements;
  nothing downloaded is installed or executed.
- The same input gives the same output, byte for byte.
- Requests carry a generic client name and no data about the host.

**Report 1, cardinality (Q1).** Per distribution, for the whole tree and for
the `@system` closure: 1:1, 1:n, n:1, m:n, none. The figure is computed on
groups of connected relations, with high and medium confidence plus confirmed;
low is shown apart. It is given both by package and by package and slot,
because several slots related to one source would otherwise look like n:1.
The largest groups are listed: one wrong relation can join unrelated packages.

**Report 2, split (Q2).** For the `@system` closure and for all installed
packages: files per result of §7.4, against Fedora, Debian, both and either,
with the paths that differ most often.

**Report 3, scripts (Q3).** The `@system` packages with
`pkg_{pre,post}{inst,rm}`, by phase and by the functions they call. A person
assigns each to one group:

| Group | Expected solution in phase 2 |
|---|---|
| users and groups (`acct-*`) | sysusers files |
| caches (icons, MIME, schemas, `ldconfig`) | rpm file triggers |
| alternatives and `eselect` | to be designed |
| messages only | dropped or turned into documentation |
| migration from an older version | case by case |
| other | case by case |

## 9. Verification

**Relations.** Without a manual check the percentages mean little.

- 100 proposals with high or medium confidence, drawn at random: gives the
  rate of wrong proposals.
- 50 packages without a relation, drawn at random: gives the rate of missed
  ones.
- Hard cases, always checked and reported apart: `gcc`, `glibc`, `python`,
  `openssl`, `util-linux`, `llvm`, `perl`, `zlib`, `systemd`, `ncurses`.

An agent may prepare the evidence for each row; the owner decides. With 100
rows, 5 errors mean a true rate between about 2% and 11%, so results near a
limit need a larger sample.

**Program.** Tests use small hand-written excerpts of each format, without
network:

- each format detail of §5.3;
- each normalisation of §7.1 and each rule of §7.2, with one path that must
  match and one that must not;
- each cardinality, on a graph of a few packages;
- a second import keeps the decisions and changes nothing else.

## 10. When phase 1 is finished

The three reports exist, the samples are checked, and the owner decides whether
to start phase 2. Limits approved by the owner:

| Measure | Go on if | Otherwise |
|---|---|---|
| Wrong proposals, high confidence | at most 5% | improve the signals |
| Compared `@system` files (`agree`, `differ`, `component`) that agree with at least one distribution | at least 90% | improve the rules |
| `@system` packages with scripts | all in a group, and "other" is small enough to handle one by one | reconsider D1: the final system may need part of portuale |

A low share of 1:1 relations does not stop the project: by D3 the rules also
cover packages without a relation.

## 11. Effects on portuale

None in phase 1. Before phase 2 the owner must decide on two texts:

- `LLM/scope-backlog.md` lists "RPM binary packages" as not in scope;
- `docs/charter.md` names only xpak and gpkg as binary formats.

## 12. Owner answers, 2026-12-29

1. The repository is named `xenodivisio`.
2. The limits of §10 are approved.
3. The sample is this host's `@system` closure. A minimal profile is not
   measured in phase 1.

## 13. Questions left to phase 2

- How `RDEPEND` entries that do not come from a SONAME are translated,
  including conditions on USE.
- How slots and USE appear in rpm names and metadata.
- How to get unstripped files, so that rpm can extract debug symbols. This
  host builds with `splitdebug`.
- How to replace `virtual/package-manager`, which is in `@system`.
