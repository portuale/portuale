# xenodivisio phase 1 — implementation plan

> **For agentic workers:** use superpowers:executing-plans or
> superpowers:subagent-driven-development, task by task. Steps use checkboxes.

Status: **approved by the owner, 2026-12-29; not started**. No code is written.
Work starts when the owner says so.

**Goal:** a program that relates Gentoo packages to Fedora and Debian source
packages, and measures how well generic path rules split files.

**Architecture:** one Rust binary, `xenodivisio`, with one SQLite database that
can be rebuilt at any time. Importers fill it, `relate` proposes relations,
reports read it. The rules are pure functions without I/O. Decisions made by a
person are text files under version control.

**Tech stack:** Rust 1.98.1, edition 2024; `rusqlite`, `quick-xml`, `clap`,
`flate2`, `zstd`, an xz decoder, `sha2`, `bzip2`; `curl` for downloads.

**Spec:** `LLM/superpowers/specs/2026-12-29-rpm-split-phase1-relations-design.md`
(§ numbers below refer to it).

## Read first

The spec, `docs/charter.md`, `AGENTS.md`. The plan is wrong if one of these no
longer holds:

- `portage_repo::parse_aux_entry(&str) -> HashMap<String, String>` and
  `portage_repo::split_pf(&str) -> Option<(String, String)>` are public;
- `portage_vdb::FilesDb::new(&Path)` and the `InstalledDb` methods `entries`,
  `aux_get` and `read_file` have the signatures used in Task 6;
- the VDB of this host is a file tree in `/var/db/pkg`.

## Global constraints

- Everything is in the new repository `/home/vivo/repo/PORTUALE/xenodivisio`.
  Portuale and `pmtest` are not modified.
- Rust 1.98.1. `edition = "2024"`, `rust-version = "1.98.1"`. `rusqlite` is
  `0.44` with `bundled`, the version portuale uses. For the other crates,
  `cargo add` and commit `Cargo.lock`.
- Only `fetch` uses the network. No request carries the user's name, address
  or host data; the client name is `xenodivisio`.
- Nothing downloaded is executed or installed. The program only reads
  `/var/db/pkg` and the Gentoo tree.
- Same input, same output: every query that feeds a report has `ORDER BY`.
- Comments and documents in plain English, as in portuale's `AGENTS.md`.
- One commit per task in `xenodivisio`, granted by the owner on 2026-12-29. No
  push.
- The tasks are done by Sonnet and Haiku agents (owner, 2026-12-29), as below.
  The coordinator reviews each result, runs the checks and commits.
- Each task ends with `cargo fmt --check`, `cargo clippy --release
  --all-targets` without warnings, and `cargo test --release`.

## Files

| File | Responsibility |
|---|---|
| `src/main.rs` | command line, error printing, exit status |
| `src/db.rs`, `src/schema.sql` | open the database, create the schema |
| `src/paths.rs` | path normalisation, classes, comparison (pure) |
| `src/names.rs` | upstream keys, ecosystem and slotted names (pure) |
| `src/fetch.rs` | downloads and checksums |
| `src/fedora.rs`, `src/debian.rs`, `src/gentoo.rs` | one importer each |
| `src/relate.rs`, `src/files.sql` | signals, confidence, decisions |
| `src/report/{cardinality,split,scripts}.rs` | one report each |
| `src/sample.rs` | lists to check by hand |
| `decisions/relations.tsv`, `decisions/scripts.tsv` | a person's decisions |
| `data/system-closure.txt` | the `@system` closure of this host |
| `tests/fixtures/` | small hand-written excerpts |
| `docs/phase1-results.md` | the results (Task 12) |

The database and the downloads go to `$XDG_DATA_HOME/xenodivisio`
(`~/.local/share/xenodivisio`), or to `--data-dir`. Not to `/tmp`, which is a
tmpfs on this host. Reserve 10 GB: about 15 million file rows are expected.

| Agent | Tasks | Why |
|---|---|---|
| Haiku | 2, 3, 7 | the code is in appendix B, or the task is small and closed |
| Sonnet | 1, 4, 5, 6, 8, 9, 10, 11 | parsers, SQL and reports need judgement |
| Sonnet, then the owner | 12 | the agent runs and prepares, the owner gives the verdicts |

Agents that work at the same time use separate worktrees. `Cargo.toml`,
`src/main.rs` and `src/db.rs` are shared: the coordinator merges them.

Order: Task 1, then 2-3 and 4-7 in any order, then 8, then 9-11 in any order,
then 12.

---

### Task 1: repository, command line and schema

**Files:** create `Cargo.toml`, `README.md`, `.gitignore` (`/target`),
`src/main.rs`, `src/db.rs`, `src/schema.sql`.

**Produces:**

```rust
// src/db.rs
pub fn open(path: &Path) -> anyhow::Result<rusqlite::Connection>;
```

Commands: `fetch`, `import {fedora|debian|gentoo}`, `relate`,
`report {cardinality|split|scripts}`, `sample`, with the global option
`--data-dir DIR`. A command that is not built yet does not appear in `--help`.

- [ ] **Step 1:** `git init xenodivisio`; `cargo init --name xenodivisio`; add
  the dependencies `anyhow`, `clap` (feature `derive`), `rusqlite`.
- [ ] **Step 2: failing test** in `src/db.rs`:

```rust
#[test]
fn opening_twice_keeps_the_data() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("x.db");
    open(&file).unwrap()
        .execute("INSERT INTO distro_source (distribution, name) VALUES ('fedora', 'zlib')", [])
        .unwrap();
    let n: i64 = open(&file).unwrap()
        .query_row("SELECT COUNT(*) FROM distro_source", [], |r| r.get(0)).unwrap();
    assert_eq!(n, 1);
}

#[test]
fn a_database_of_another_version_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("x.db");
    open(&file).unwrap().pragma_update(None, "user_version", 99).unwrap();
    let err = open(&file).unwrap_err().to_string();
    assert!(err.contains("version 99") && err.contains("delete"), "{err}");
}
```

- [ ] **Step 3:** `cargo test --release db::` fails: `open` does not exist.
- [ ] **Step 4:** write `src/schema.sql` from appendix A and `open`: enable
  `foreign_keys`; when `user_version` is 0, create the schema and set it to 1
  in one transaction; any other value than 1 is an error that tells the user to
  delete the file and import again.
- [ ] **Step 5:** the tests pass. Commit: `Create the database and the command line`.

### Task 2: path rules (§7)

**Files:** create `src/paths.rs`.

**Produces** (appendix B has the full code, already compiled and tested as a
prototype on 2026-12-29):

```rust
pub enum Class { Main, Libs, Devel, Static, Doc, Debug, Component }
pub enum Outcome { Agree, Unsplit, Component, Differ, Unmatched }
pub enum Distribution { Fedora, Debian }
pub fn normalize(path: &str) -> Option<String>;               // None: ignored path
pub fn classify(norm: &str, is_symlink: bool) -> Class;       // the split rules
pub fn binary_classes(d: Distribution, source: &str, binaries: &[(&str, &str)]) -> Vec<Class>;
pub fn compare(rule: Class, found: &[Class], offered: &[Class]) -> Outcome;
```

- [ ] **Step 1:** copy the first four tests of appendix B. They fail to build.
- [ ] **Step 2:** copy the functions. Add `as_str` and `FromStr` to `Class`
  (lower-case names) and `as_str` to `Distribution`: the database stores them.
- [ ] **Step 3:** `cargo test --release paths::` passes. Commit: `Add the path
  rules and their comparison`.

A known limit to report, not to fix here: `libc.so` is a linker script, so a
regular file, and the rules put it in `libs`.

### Task 3: names and upstream keys (§6.1)

**Files:** create `src/names.rs`.

**Produces:** `upstream_key(url: &str) -> Option<String>` and
`ecosystem_name(name: &str) -> Option<String>` from appendix B, plus:

```rust
/// `github` + `openssl/openssl` -> `github:openssl/openssl`. Lower case.
/// `cpan-module` and `cpe` give `None`: they name a module or a vendor.
pub fn remote_id_key(kind: &str, value: &str) -> Option<String>;
/// Ecosystem name of a Gentoo package, from its category.
pub fn gentoo_ecosystem_name(category: &str, name: &str) -> Option<String>;
/// Names to try for a slot other than `0`: `gcc-15`, `gcc15`.
pub fn slotted_names(name: &str, slot: &str) -> Vec<String>;
```

- [ ] **Step 1: failing tests:** the test `keys` of appendix B, and:

```rust
#[test]
fn gentoo_names() {
    assert_eq!(remote_id_key("github", "OpenSSL/openssl").as_deref(), Some("github:openssl/openssl"));
    assert_eq!(remote_id_key("cpan-module", "JSON::XS"), None);
    assert_eq!(gentoo_ecosystem_name("dev-python", "attrs").as_deref(), Some("python:attrs"));
    assert_eq!(gentoo_ecosystem_name("dev-perl", "Foo-Bar").as_deref(), Some("perl:foo-bar"));
    assert_eq!(gentoo_ecosystem_name("sys-libs", "zlib"), None);
    assert_eq!(slotted_names("python", "3.14"), ["python-3.14", "python3.14"]);
    assert!(slotted_names("zlib", "0").is_empty());
}
```

- [ ] **Step 2:** implement. Categories: `dev-python` python; `dev-perl`,
  `perl-core` perl; `dev-ruby` ruby; `dev-haskell` haskell. Names are lower
  case with `_` turned into `-`, as in `ecosystem_name`.
- [ ] **Step 3:** tests pass. Commit: `Add upstream keys and name forms`.

### Task 4: Fedora importer (§5.3)

**Files:** create `src/fedora.rs`, `tests/fixtures/fedora/{primary,filelists}.xml`.

**Consumes:** `db::open`, `normalize`, `binary_classes`, `upstream_key`.
**Produces:**

```rust
pub fn import(db: &mut Connection, release: &str, primary: impl BufRead, filelists: impl BufRead)
    -> anyhow::Result<ImportCounts>;
/// `python3.14-3.14.7-1.fc45.src.rpm` -> `python3.14`
fn source_name(sourcerpm: &str) -> Option<&str>;
// src/db.rs, shared by the importers
pub struct ImportCounts { pub sources: u64, pub binaries: u64, pub files: u64 }
```

- [ ] **Step 1: fixtures.** `openssl` (`openssl`, `openssl-libs`,
  `openssl-devel`; the last also as `i686`), one `noarch` package, one `dir`
  entry, one path with `&amp;`, one `/usr/lib/.build-id` path.
- [ ] **Step 2: failing tests:** `source_name` cuts the last two `-` fields;
  the `i686` binary is absent; directories are absent; `&amp;` is `&`; the
  `.build-id` row has `norm` NULL; classes are main, libs, devel; a second
  import gives the same rows; a truncated `filelists` returns an error naming
  the file and leaves the rows of the previous import.
- [ ] **Step 3:** implement with the streaming reader of `quick-xml`, because
  `filelists.xml` is 840 MB unpacked. Pass 1 reads `name`, `arch`, `version`,
  `url` and `rpm:sourcerpm` from `primary`; classes are computed when all
  binaries of a source are known. Pass 2 matches `pkgid` and inserts files with
  one prepared statement. One transaction: delete the distribution's binaries
  first, keep the `distro_source` rows.
- [ ] **Step 4:** connect `import fedora --release 45`, reading `.zst` files.
  Tests pass. Commit: `Import the Fedora metadata`.

### Task 5: Debian importer (§5.3)

**Files:** create `src/debian.rs`,
`tests/fixtures/debian/{Packages,Contents-amd64,Contents-all}`.

**Produces:**

```rust
pub fn import(db: &mut Connection, release: &str, packages: impl BufRead,
    contents: Vec<Box<dyn BufRead>>) -> anyhow::Result<ImportCounts>;
/// Path and owners of one line: the owner field is the last one.
fn contents_line(line: &str) -> Option<(&str, Vec<&str>)>;
```

- [ ] **Step 1: failing tests** with lines taken from the real file:

```rust
#[test]
fn reads_contents_lines() {
    assert_eq!(contents_line("etc/shellinabox/options-available/00+Black on White.css web/shellinabox"),
        Some(("etc/shellinabox/options-available/00+Black on White.css", vec!["shellinabox"])));
    assert_eq!(contents_line("boot/System.map-6.12        kernel/linux-image-a,kernel/linux-image-b"),
        Some(("boot/System.map-6.12", vec!["linux-image-a", "linux-image-b"])));
}
```

  And on the fixtures: a missing `Source:` uses the package name; `Source: 0ad
  (0.27.0-2)` gives `0ad`; `libssl3t64` has class libs from its section;
  `python3-attr` of `python-attrs` has class main; a file with two owners gives
  two rows; an owner absent from `Packages` is counted and skipped; a second
  import changes nothing.
- [ ] **Step 2:** implement in one transaction, as Task 4. The owner is the text
  after the last `/` of each comma-separated item. `gzip` for `Contents`, `xz`
  for `Packages`.
- [ ] **Step 3:** connect `import debian --release 13.8`. Tests pass. Commit:
  `Import the Debian metadata`.

### Task 6: Gentoo importer (§5.3)

**Files:** create `src/gentoo.rs`, `data/system-closure.txt`,
`tests/fixtures/gentoo/` (a two-package tree and a two-package VDB).

**Produces:**

```rust
pub struct Inputs<'a> { pub repo: &'a Path, pub root: &'a Path, pub system: &'a str }
pub fn import(db: &mut Connection, inputs: &Inputs) -> anyhow::Result<ImportCounts>;
/// The installed package a closure line names, with or without a build id.
fn resolve_line<'a>(line: &str, installed: &'a BTreeSet<String>) -> Option<&'a str>;
```

- [ ] **Step 1:** write the closure list. The command prints one
  `category/pf` per line, some with a build id at the end:

```sh
emerge -ep --with-bdeps=n @system | sed -nE 's/^\[[^]]*\] *([^: ]+).*/\1/p' \
  | LC_ALL=C sort -u > data/system-closure.txt
wc -l < data/system-closure.txt    # 493 on 2026-12-29; it may have moved
```

- [ ] **Step 2: failing tests:**

```rust
#[test]
fn a_build_id_is_removed_only_when_needed() {
    let installed = BTreeSet::from(["sys-apps/a-1.0".to_string(), "sys-apps/b-2-1".to_string()]);
    assert_eq!(resolve_line("sys-apps/a-1.0-1", &installed), Some("sys-apps/a-1.0"));
    assert_eq!(resolve_line("sys-apps/b-2-1", &installed), Some("sys-apps/b-2-1"));
    assert_eq!(resolve_line("sys-apps/c-1", &installed), None);
}
```

  And on the fixtures: slot `0/3` is stored as `0`; two versions in one slot
  give one `gentoo` row; `HOMEPAGE` with two addresses and one `remote-id` give
  three upstream keys; `sym` rows have `is_symlink` 1; directories are absent;
  a closure line that matches nothing is an error that lists the line.
- [ ] **Step 3:** implement. Tree: read every `metadata/md5-cache/*/*` with
  `parse_aux_entry` and `split_pf`, and `metadata.xml` for `remote-id`. VDB:
  `FilesDb::new(root)`, `entries()`, `aux_get` for `SLOT`, `repository`, `USE`
  and `DEFINED_PHASES`, `read_file(key, "CONTENTS")` with
  `portage_vdb::parse_line`. An installed package whose version or slot left
  the tree still gets its `gentoo` row.
- [ ] **Step 4:** connect `import gentoo --repo DIR --root / --system FILE`.
  Tests pass. Commit: `Import the Gentoo tree and the installed packages`.

### Task 7: downloads (§8)

**Files:** create `src/fetch.rs`.

**Produces:**

```rust
/// Name and SHA-256 of `primary` and `filelists`, from `repomd.xml`.
fn repomd_files(xml: &str) -> anyhow::Result<Vec<(String, String)>>;
/// SHA-256 of `path`, from the `SHA256:` part of a `Release` file.
fn release_sha256(release: &str, path: &str) -> Option<String>;
pub fn verify(file: &Path, sha256: &str) -> anyhow::Result<()>;
```

- [ ] **Step 1: failing tests:** `repomd_files` picks `primary` and `filelists`,
  not `primary_db` or `primary_zck`; `release_sha256` ignores the `MD5Sum:`
  part, which lists the same paths; `verify` on a wrong file names the file and
  both checksums.
- [ ] **Step 2:** implement `fetch --fedora 45 --debian stable`. Addresses:
  `https://dl.fedoraproject.org/pub/fedora/linux/releases/<N>/Everything/x86_64/os/`
  and `https://deb.debian.org/debian/dists/stable/`. Run `curl --fail
  --location --silent --show-error --user-agent xenodivisio --output
  FILE.part`, verify, then rename. A file that is present and verified is not
  downloaded again. Record each one in `snapshot`, with the `Version:` field of
  `Release` as the Debian release.
- [ ] **Step 3:** tests pass; no test uses the network. Commit: `Download and
  verify the distribution metadata`.

### Task 8: relations (§5.2, §6)

**Files:** create `src/relate.rs`, `src/files.sql` (appendix A),
`decisions/relations.tsv`.

**Consumes:** the tables, Task 3. **Produces:**

```rust
pub struct Signals { pub upstream: bool, pub name: bool, pub ecosystem: bool, pub files: bool }
pub enum Confidence { High, Medium, Low }
pub fn confidence(s: Signals) -> Option<Confidence>;
pub fn relate(db: &mut Connection, decisions: &str) -> anyhow::Result<RelateCounts>;
pub struct RelateCounts { pub high: u64, pub medium: u64, pub low: u64,
    pub confirmed: u64, pub rejected: u64, pub stale: Vec<String> }
```

Decision line, separated by tabs: `category/name:slot` (or `:*` for every
slot), distribution, source, `confirmed` or `rejected`, reason.

- [ ] **Step 1: failing tests:**

```rust
#[test]
fn confidence_follows_the_table() {
    let s = |upstream, name, ecosystem, files| confidence(Signals { upstream, name, ecosystem, files });
    assert_eq!(s(false, false, false, true), Some(Confidence::High));
    assert_eq!(s(true, true, false, false), Some(Confidence::High));
    assert_eq!(s(true, false, true, false), Some(Confidence::High));
    assert_eq!(s(true, false, false, false), Some(Confidence::Medium));
    assert_eq!(s(false, true, false, false), Some(Confidence::Medium));
    assert_eq!(s(false, false, true, false), Some(Confidence::Low));
    assert_eq!(s(false, false, false, false), None);
}
```

  And on a database filled by the test:
  - files: the data and the result of appendix A;
  - an upstream key held by six sources gives no signal, by five it does;
  - `gcc` slots 15 and 16 with sources `gcc-15` and `gcc-16` sharing one
    upstream give two relations, not four;
  - `foo` slots 1 and 2 with only the source `foo` give two relations;
  - a `rejected` line wins over a high proposal;
  - a `confirmed` line without a proposal creates the relation, confidence
    `manual`;
  - a line about a missing package is in `stale` and is not an error; a
    malformed line is an error with its line number;
  - `relate` twice gives the same rows.
- [ ] **Step 2:** implement in one transaction: delete all relations, insert the
  proposals, apply the decisions.
- [ ] **Step 3:** tests pass. Commit: `Propose relations and apply decisions`.

### Task 9: cardinality report and samples (§8, §9)

**Files:** create `src/report/mod.rs`, `src/report/cardinality.rs`,
`src/sample.rs`.

**Produces:**

```rust
pub struct Cardinality { pub one_one: u64, pub one_n: u64, pub n_one: u64, pub m_n: u64, pub none: u64 }
/// Counts Gentoo nodes by the shape of their connected group.
pub fn cardinality(gentoo: &[i64], edges: &[(i64, i64)]) -> Cardinality;
/// The `n` keys with the smallest SHA-256 of `seed` + key.
pub fn pick(keys: &[String], seed: &str, n: usize) -> Vec<String>;
```

- [ ] **Step 1: failing tests:**

```rust
#[test]
fn counts_gentoo_packages_by_group_shape() {
    // 1-10; 2-20, 2-21; 3-30, 4-30; 5-50, 5-51, 6-51; 7 alone
    let edges = [(1, 10), (2, 20), (2, 21), (3, 30), (4, 30), (5, 50), (5, 51), (6, 51)];
    let c = cardinality(&[1, 2, 3, 4, 5, 6, 7], &edges);
    assert_eq!((c.one_one, c.one_n, c.n_one, c.m_n, c.none), (1, 1, 2, 2, 1));
}

#[test]
fn a_sample_depends_only_on_seed_and_keys() {
    let keys: Vec<String> = (0..50).map(|i| format!("a/p{i}")).collect();
    let mut reversed = keys.clone();
    reversed.reverse();
    assert_eq!(pick(&keys, "s", 10), pick(&reversed, "s", 10));
    assert_ne!(pick(&keys, "s", 10), pick(&keys, "t", 10));
}
```

- [ ] **Step 2:** `report cardinality`: a Markdown table per distribution, for
  whole tree and `@system`, by package and by package and slot. It uses high,
  medium and confirmed relations; the number of low ones is on its own line.
  Then the ten largest groups with their members.
- [ ] **Step 3:** `sample --seed TEXT --out DIR` writes three TSV files:
  `proposed.tsv` (100 high or medium relations), `missing.tsv` (50 packages
  without a relation), `hard.tsv` (every relation of the ten packages of §9).
  Columns: package, slot, distribution, source, signals, confidence, both
  homepages, number of shared files, and an empty `verdict` for the owner.
- [ ] **Step 4:** tests pass. Commit: `Report cardinality and draw samples`.

### Task 10: split report (§7.4, §8)

**Files:** create `src/report/split.rs`.

**Consumes:** `classify`, `compare`, the relations.

- [ ] **Step 1: failing tests** on a database filled by the test, one Gentoo
  package related to one source per distribution:
  - `/usr/lib64/libx.so.1` in Fedora `x` with no `x-libs`: unsplit; in Debian
    `libx1`: agree; "either" counts it once, as agree;
  - `/usr/lib/libx.so.1` is skipped when `/usr/lib64/libx.so.1` exists;
  - a debug file is counted apart, with no outcome;
  - a file of a package without a relation: unmatched;
  - a rejected or low relation is not used;
  - agreement = agree / (agree + differ + component); with no compared file it
    prints `n/a`.
- [ ] **Step 2:** `report split [--tsv FILE]`: for `@system` and for all
  installed packages, one row per outcome with the columns Fedora, Debian, both
  and either, then the agreement, then the 40 directories with most `differ`
  and `component` files. `--tsv` writes one row per file: package, path, rule
  class, distribution, binary, its class, outcome.
- [ ] **Step 3:** tests pass. Commit: `Compare the split with Fedora and Debian`.

### Task 11: script report (§8)

**Files:** create `src/report/scripts.rs`, `decisions/scripts.tsv`.

**Produces:**

```rust
/// First word of each line of the functions, following calls to functions
/// that `env` defines. Sorted. Shell keywords are left out.
pub fn called(env: &str, function: &str) -> BTreeSet<String>;
```

Line of `decisions/scripts.tsv`: package, group (`accounts`, `caches`,
`alternatives`, `messages`, `migration`, `other`), note.

- [ ] **Step 1: failing test.** The text has the layout of a real
  `environment.bz2`:

```rust
#[test]
fn follows_functions_of_the_environment() {
    let env = "pkg_postinst () \n{ \n    if use gui; then\n        xdg_cache;\n    fi;\n    eselect vi update\n}\n\
               xdg_cache () \n{ \n    gtk-update-icon-cache -q\n}\nother () \n{ \n    rm x\n}\n";
    let got: Vec<String> = called(env, "pkg_postinst").into_iter().collect();
    assert_eq!(got, ["eselect", "gtk-update-icon-cache", "use", "xdg_cache"]);
}
```

  Also: a function that calls itself ends; a package without a group is printed
  under `not assigned`; an unknown group is an error with its line number.
- [ ] **Step 2:** implement. A function runs from `name () ` to the first line
  that is exactly `}`. After `if`, `!`, `while`, `&&` and `||` the next word
  counts. This is a help for the reader, not a shell parser. The file is read
  with `read_file(key, "environment.bz2")`.
- [ ] **Step 3:** `report scripts`: for `@system`, the number of packages by
  phase and by group, then one row per package. `acct-group` and `acct-user`
  packages are in `accounts` without a line in the file.
- [ ] **Step 4:** tests pass. Commit: `Report the install and removal scripts`.

### Task 12: measurements and results (§9, §10)

**Files:** create `docs/phase1-results.md`; fill `decisions/*.tsv`.

- [ ] **Step 1:** check that the data directory has 10 GB free, then:

```sh
X=target/release/xenodivisio
$X fetch --fedora 45 --debian stable
$X import fedora --release 45
$X import debian --release 13.8
$X import gentoo --repo /.gentoo/repos/gentoo --root / --system data/system-closure.txt
$X relate
```

  Run the imports in a named scope (`LLM/tools/scope/scoperun.sh` in portuale).
  Compare the counts with §3 of the spec: 23,204 Fedora sources, 2,206
  installed packages. Explain every difference. If an import takes more than
  ten minutes, measure before changing anything.
- [ ] **Step 2:** run `relate` and the reports twice: the output is identical.
- [ ] **Step 3:** tune the thresholds on `hard.tsv` only. Write each change and
  its reason in the results.
- [ ] **Step 4:** only now `sample --seed phase1`. An agent may add evidence to
  the rows; **the owner fills `verdict`**. Wrong rows become `rejected`
  decisions. The error rate is the one of the first sample: do not draw another
  after correcting.
- [ ] **Step 5:** assign a group to the `@system` packages with scripts (139
  besides `acct-*` on 2026-12-29). The owner reviews the group `other`.
- [ ] **Step 6:** write `docs/phase1-results.md`: date, releases, closure size,
  the three reports, the error rate with its 95% interval, the rate of missed
  relations, the known limits, and this table:

| Measure | Limit | Result |
|---|---|---|
| Wrong proposals with high confidence | at most 5% | |
| `@system` files that agree with Fedora or Debian | at least 90% | |
| `@system` packages with scripts, by group | all assigned, few in `other` | |

- [ ] **Step 7:** stop. The owner decides whether phase 2 starts. Then set the
  `Status` of this plan and of the spec.

The sample of 100 mixes high and medium confidence, while the limit is for high
only. Report the two apart; if fewer than 60 rows are high, draw more high rows
with seed `phase1-high` before the owner starts checking.

## Review focus

- A decision is never lost or overridden by an import or by `relate`.
- A failed import leaves the previous data readable.
- The comparison never counts a file twice in "either".
- The percentages state what they leave out: unsplit, unmatched, debug, 32-bit.
- Nothing is written outside the repository and the data directory.

## Appendix A: schema and shared-files query

Run with `sqlite3` on 2026-12-29. `src/schema.sql`:

```sql
CREATE TABLE snapshot (
  url TEXT PRIMARY KEY, distribution TEXT NOT NULL, release TEXT NOT NULL,
  sha256 TEXT NOT NULL, fetched TEXT NOT NULL);
CREATE TABLE gentoo (
  id INTEGER PRIMARY KEY, repository TEXT NOT NULL, category TEXT NOT NULL,
  name TEXT NOT NULL, slot TEXT NOT NULL,
  UNIQUE (repository, category, name, slot));
CREATE TABLE gentoo_upstream (
  gentoo_id INTEGER NOT NULL REFERENCES gentoo ON DELETE CASCADE,
  key TEXT NOT NULL, PRIMARY KEY (gentoo_id, key)) WITHOUT ROWID;
CREATE TABLE gentoo_image (
  id INTEGER PRIMARY KEY, gentoo_id INTEGER NOT NULL REFERENCES gentoo ON DELETE CASCADE,
  pf TEXT NOT NULL, use_flags TEXT NOT NULL, phases TEXT NOT NULL,
  in_system INTEGER NOT NULL, UNIQUE (gentoo_id, pf));
CREATE TABLE gentoo_file (
  image_id INTEGER NOT NULL REFERENCES gentoo_image ON DELETE CASCADE,
  path TEXT NOT NULL, is_symlink INTEGER NOT NULL, norm TEXT);
CREATE TABLE distro_source (
  id INTEGER PRIMARY KEY, distribution TEXT NOT NULL, name TEXT NOT NULL,
  UNIQUE (distribution, name));
CREATE TABLE distro_upstream (
  source_id INTEGER NOT NULL REFERENCES distro_source ON DELETE CASCADE,
  key TEXT NOT NULL, PRIMARY KEY (source_id, key)) WITHOUT ROWID;
CREATE TABLE distro_binary (
  id INTEGER PRIMARY KEY, source_id INTEGER NOT NULL REFERENCES distro_source ON DELETE CASCADE,
  release TEXT NOT NULL, name TEXT NOT NULL, arch TEXT NOT NULL,
  version TEXT NOT NULL, section TEXT NOT NULL, class TEXT NOT NULL,
  UNIQUE (source_id, release, name, arch));
CREATE TABLE distro_file (
  binary_id INTEGER NOT NULL REFERENCES distro_binary ON DELETE CASCADE,
  path TEXT NOT NULL, norm TEXT);
CREATE TABLE relation (
  gentoo_id INTEGER NOT NULL REFERENCES gentoo ON DELETE CASCADE,
  source_id INTEGER NOT NULL REFERENCES distro_source ON DELETE CASCADE,
  signals TEXT NOT NULL,
  confidence TEXT NOT NULL CHECK (confidence IN ('high','medium','low','manual')),
  status TEXT NOT NULL CHECK (status IN ('proposed','confirmed','rejected')),
  PRIMARY KEY (gentoo_id, source_id)) WITHOUT ROWID;
```

`src/files.sql` (the last statement returns the pairs with the `files` signal):

```sql
CREATE TEMP TABLE gp AS
  SELECT DISTINCT i.gentoo_id, f.norm FROM gentoo_file f
  JOIN gentoo_image i ON i.id = f.image_id WHERE f.norm IS NOT NULL;
CREATE TEMP TABLE dp AS
  SELECT DISTINCT s.distribution, b.source_id, f.norm FROM distro_file f
  JOIN distro_binary b ON b.id = f.binary_id
  JOIN distro_source s ON s.id = b.source_id WHERE f.norm IS NOT NULL;
CREATE TEMP TABLE common AS
  SELECT distribution, norm FROM dp GROUP BY distribution, norm HAVING COUNT(*) > 3;
CREATE INDEX temp.common_i ON common (distribution, norm);
DELETE FROM dp WHERE EXISTS (SELECT 1 FROM common c
  WHERE c.distribution = dp.distribution AND c.norm = dp.norm);
CREATE INDEX temp.dp_i ON dp (norm);
CREATE TEMP TABLE d_size AS SELECT source_id, COUNT(*) n FROM dp GROUP BY source_id;
CREATE TEMP TABLE g_size AS
  SELECT d.distribution, gp.gentoo_id, COUNT(*) n
  FROM (SELECT DISTINCT distribution FROM distro_source) d CROSS JOIN gp
  WHERE NOT EXISTS (SELECT 1 FROM common c
    WHERE c.distribution = d.distribution AND c.norm = gp.norm)
  GROUP BY d.distribution, gp.gentoo_id;
SELECT gp.gentoo_id, dp.source_id, COUNT(*) AS shared
  FROM gp JOIN dp ON dp.norm = gp.norm
  JOIN d_size d ON d.source_id = dp.source_id
  JOIN g_size g ON g.gentoo_id = gp.gentoo_id AND g.distribution = dp.distribution
  GROUP BY gp.gentoo_id, dp.source_id
  HAVING shared >= 2 AND shared * 2 >= MIN(d.n, g.n)
  ORDER BY 1, 2;
```

Test data. Expected result: `1|1|2` and `1|7|2`. `README` is in five Fedora sources, so it is
not distinctive; `partial` shares 2 of 5 files; `one` shares a single file.

```sql
INSERT INTO gentoo VALUES(1,'g','a','zlib','0'),(2,'g','a','big','0'),(3,'g','a','one','0');
INSERT INTO gentoo_image VALUES(1,1,'zlib-1','','',1),(2,2,'big-1','','',1),(3,3,'one-1','','',1);
INSERT INTO gentoo_file VALUES(1,'x',0,'z1'),(1,'x',0,'z2'),(1,'x',0,'README'),(2,'x',0,'b1'),(2,'x',0,'b2'),(2,'x',0,'b3'),(2,'x',0,'b4'),(2,'x',0,'b5'),(3,'x',0,'o1');
INSERT INTO distro_source VALUES(1,'fedora','zlib'),(2,'fedora','partial'),(3,'fedora','p3'),(4,'fedora','p4'),(5,'fedora','p5'),(6,'fedora','one'),(7,'debian','zlib');
INSERT INTO distro_binary SELECT id,id,'45',name,'x86_64','1','','main' FROM distro_source;
INSERT INTO distro_file VALUES(1,'x','z1'),(1,'x','z2'),(1,'x','README'),(2,'x','b1'),(2,'x','b2'),(2,'x','q1'),(2,'x','q2'),(2,'x','q3'),(2,'x','README'),(3,'x','README'),(4,'x','README'),(5,'x','README'),(6,'x','o1'),(7,'x','z1'),(7,'x','z2');
```

## Appendix B: path and name functions

Prototype compiled with `rustc` 1.98.1; its five tests pass (2026-12-29). `Class`,
`Outcome`, `Distribution` and the path functions go to `src/paths.rs`; `upstream_key`,
`ecosystem_name` and the test `keys` to `src/names.rs`.

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Class {
    Main,
    Libs,
    Devel,
    Static,
    Doc,
    Debug,
    Component,
}

fn is_version_start(s: &str) -> bool {
    s.starts_with(|c: char| c.is_ascii_digit())
}

/// `openssl-4.1.1-r2` -> `openssl`; unchanged without `-<digit>`.
fn strip_version(name: &str) -> &str {
    name.match_indices('-')
        .find(|(i, _)| is_version_start(&name[i + 1..]))
        .map_or(name, |(i, _)| &name[..i])
}

pub fn normalize(path: &str) -> Option<String> {
    let mut p = path.trim_start_matches('/').to_string();
    if ["bin/", "sbin/", "lib/", "lib32/", "lib64/"]
        .iter()
        .any(|t| p.starts_with(t))
    {
        p.insert_str(0, "usr/");
    }
    if p.starts_with("usr/lib/.build-id/") {
        return None;
    }
    if let Some(rest) = p.strip_prefix("usr/sbin/") {
        return Some(format!("usr/bin/{rest}"));
    }
    for dir in ["usr/lib/x86_64-linux-gnu/", "usr/lib64/", "usr/lib/"] {
        if let Some(rest) = p.strip_prefix(dir) {
            return Some(normalize_lib(rest));
        }
    }
    if let Some(rest) = p.strip_prefix("usr/share/perl5/") {
        return Some(normalize_perl(rest));
    }
    if let Some(rest) = p.strip_prefix("usr/share/doc/") {
        let (dir, file) = rest.split_once('/').unwrap_or((rest, ""));
        return Some(format!("usr/share/doc/{}/{file}", strip_version(dir)));
    }
    if p.starts_with("usr/share/man/") || p.starts_with("usr/share/info/") {
        for ext in [".gz", ".xz", ".bz2", ".zst"] {
            if let Some(stem) = p.strip_suffix(ext) {
                return Some(stem.to_string());
            }
        }
    }
    Some(p)
}

fn normalize_lib(rest: &str) -> String {
    if let Some(perl) = rest.strip_prefix("perl5/") {
        return normalize_perl(perl);
    }
    if let Some((dir, tail)) = rest.split_once('/')
        && dir.strip_prefix("python").is_some_and(is_version_start)
    {
        for site in ["site-packages/", "dist-packages/"] {
            if let Some(t) = tail.strip_prefix(site) {
                return format!("LIB/PYSITE/{t}");
            }
        }
        return format!("LIB/PYTHON/{tail}");
    }
    let start = rest.rfind('/').map_or(0, |i| i + 1);
    if rest[start..].starts_with("lib")
        && let Some(i) = rest[start..].find(".so.")
        && is_version_start(&rest[start + i + 4..])
    {
        return format!("LIB/{}.so.VER", &rest[..start + i]);
    }
    format!("LIB/{rest}")
}

fn normalize_perl(rest: &str) -> String {
    let mut parts: Vec<&str> = rest.split('/').collect();
    while parts.len() > 1
        && (parts[0] == "vendor_perl" || is_version_start(parts[0]) || parts[0].contains("-linux"))
    {
        parts.remove(0);
    }
    format!("PERL/{}", parts.join("/"))
}

pub fn classify(norm: &str, is_symlink: bool) -> Class {
    let lib = norm.strip_prefix("LIB/");
    let file = norm.rsplit('/').next().unwrap_or(norm);
    let man_dev =
        norm.starts_with("usr/share/man/") && norm.split('/').any(|d| matches!(d, "man2" | "man3"));
    if norm.starts_with("LIB/debug/") || norm.starts_with("usr/src/debug/") {
        Class::Debug
    } else if lib.is_some() && file.ends_with(".a") {
        Class::Static
    } else if man_dev
        || [
            "usr/include/",
            "LIB/pkgconfig/",
            "usr/share/pkgconfig/",
            "LIB/cmake/",
            "usr/share/cmake/",
            "usr/share/aclocal/",
        ]
        .iter()
        .any(|d| norm.starts_with(d))
    {
        Class::Devel
    } else if lib
        .is_some_and(|l| !l.contains('/') && l.starts_with("lib") && l.ends_with(".so.VER"))
    {
        Class::Libs
    } else if lib.is_some_and(|l| !l.contains('/') && l.starts_with("lib") && l.ends_with(".so")) {
        if is_symlink {
            Class::Devel
        } else {
            Class::Libs
        }
    } else if norm.starts_with("usr/share/doc/") || norm.starts_with("usr/share/gtk-doc/") {
        Class::Doc
    } else {
        Class::Main
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Distribution {
    Fedora,
    Debian,
}

/// `binaries` are all `(name, section)` of one source; same order out.
pub fn binary_classes(d: Distribution, source: &str, binaries: &[(&str, &str)]) -> Vec<Class> {
    let mut classes: Vec<Class> = binaries
        .iter()
        .map(|&(name, section)| match (d, section) {
            (Distribution::Debian, "libdevel") => Class::Devel,
            (Distribution::Debian, "libs") => Class::Libs,
            (Distribution::Debian, "doc") => Class::Doc,
            (Distribution::Debian, "debug") => Class::Debug,
            _ if name == source => Class::Main,
            _ if name.ends_with("-devel") || name.ends_with("-dev") => Class::Devel,
            _ if name.ends_with("-static") => Class::Static,
            _ if name.ends_with("-libs") => Class::Libs,
            _ if name.ends_with("-doc") => Class::Doc,
            _ => Class::Component,
        })
        .collect();
    if !classes.contains(&Class::Main) {
        let mut left = classes.iter_mut().filter(|c| **c == Class::Component);
        if let (Some(only), None) = (left.next(), left.next()) {
            *only = Class::Main;
        }
    }
    classes
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Outcome {
    Agree,
    Unsplit,
    Component,
    Differ,
    Unmatched,
}

/// `found`: classes of the related binaries that hold the file.
/// `offered`: classes of every binary of the related sources.
pub fn compare(rule: Class, found: &[Class], offered: &[Class]) -> Outcome {
    if found.is_empty() {
        Outcome::Unmatched
    } else if found.contains(&rule) {
        Outcome::Agree
    } else if found.contains(&Class::Main) && !offered.contains(&rule) {
        Outcome::Unsplit
    } else if found.contains(&Class::Component) {
        Outcome::Component
    } else {
        Outcome::Differ
    }
}

pub fn upstream_key(url: &str) -> Option<String> {
    let u = url.trim().to_ascii_lowercase();
    let u = u.split_once("://").map_or(u.as_str(), |(_, r)| r);
    let u = u.split(['?', '#']).next()?.trim_end_matches('/');
    let u = u.strip_prefix("www.").unwrap_or(u);
    let u = u.strip_suffix(".git").unwrap_or(u);
    if u.is_empty() {
        return None;
    }
    let seg: Vec<&str> = u.split('/').collect();
    Some(match seg.as_slice() {
        ["github.com", o, r, ..] => format!("github:{o}/{r}"),
        ["gitlab.com", o, r, ..] => format!("gitlab:{o}/{r}"),
        ["pypi.org" | "pypi.python.org", "project" | "pypi", n, ..] => format!("pypi:{n}"),
        ["metacpan.org", "release" | "dist", n, ..] => format!("cpan:{n}"),
        ["sourceforge.net", "projects" | "p", n, ..] => format!("sourceforge:{n}"),
        [h, ..] if h.ends_with(".sourceforge.net") => {
            format!("sourceforge:{}", h.trim_end_matches(".sourceforge.net"))
        }
        _ => format!("home:{u}"),
    })
}

/// `ecosystem:name`, or `None` for a plain name.
pub fn ecosystem_name(name: &str) -> Option<String> {
    let n = name.to_ascii_lowercase().replace('_', "-");
    if let Some(m) = n.strip_prefix("lib").and_then(|r| r.strip_suffix("-perl")) {
        return Some(format!("perl:{m}"));
    }
    for (prefix, eco) in [
        ("python3-", "python"),
        ("python-", "python"),
        ("perl-", "perl"),
        ("rubygem-", "ruby"),
        ("ruby-", "ruby"),
        ("ghc-", "haskell"),
        ("haskell-", "haskell"),
        ("r-cran-", "r"),
    ] {
        if let Some(m) = n.strip_prefix(prefix) {
            return Some(format!("{eco}:{m}"));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn normalizes_paths() {
        for (input, want) in [
            ("/bin/ls", Some("usr/bin/ls")),
            ("usr/sbin/fdisk", Some("usr/bin/fdisk")),
            ("/usr/lib64/libssl.so.4", Some("LIB/libssl.so.VER")),
            (
                "usr/lib/x86_64-linux-gnu/libssl.so.3",
                Some("LIB/libssl.so.VER"),
            ),
            ("/usr/lib64/libssl.so", Some("LIB/libssl.so")),
            (
                "/lib/systemd/system/a.service",
                Some("LIB/systemd/system/a.service"),
            ),
            (
                "/usr/lib/python3.14/site-packages/attr/__init__.py",
                Some("LIB/PYSITE/attr/__init__.py"),
            ),
            (
                "usr/lib/python3/dist-packages/attr/__init__.py",
                Some("LIB/PYSITE/attr/__init__.py"),
            ),
            ("/usr/lib/python3.14/os.py", Some("LIB/PYTHON/os.py")),
            (
                "/usr/lib64/perl5/vendor_perl/5.44/x86_64-linux/JSON/XS.pm",
                Some("PERL/JSON/XS.pm"),
            ),
            (
                "usr/lib/x86_64-linux-gnu/perl5/5.40/JSON/XS.pm",
                Some("PERL/JSON/XS.pm"),
            ),
            ("usr/share/perl5/JSON.pm", Some("PERL/JSON.pm")),
            (
                "/usr/share/man/man1/openssl.1ossl.xz",
                Some("usr/share/man/man1/openssl.1ossl"),
            ),
            (
                "/usr/share/doc/openssl-4.1.1-r2/README.md",
                Some("usr/share/doc/openssl/README.md"),
            ),
            (
                "usr/share/doc/bash-completion/README",
                Some("usr/share/doc/bash-completion/README"),
            ),
            (
                "etc/a/00+Black on White.css",
                Some("etc/a/00+Black on White.css"),
            ),
            ("/usr/lib/.build-id/ae/7919", None),
            (
                "/usr/lib/debug/usr/bin/ls.debug",
                Some("LIB/debug/usr/bin/ls.debug"),
            ),
        ] {
            assert_eq!(normalize(input).as_deref(), want, "{input}");
        }
    }
    #[test]
    fn classifies_paths() {
        for (path, link, want) in [
            ("/usr/lib/debug/usr/bin/ls.debug", false, Class::Debug),
            ("/usr/lib64/libz.a", false, Class::Static),
            ("/usr/include/zlib.h", false, Class::Devel),
            ("/usr/lib64/libz.so", true, Class::Devel),
            ("/usr/lib64/libbfd-2.45.so", false, Class::Libs),
            ("/usr/lib64/libz.so.1", true, Class::Libs),
            ("/usr/lib64/gconv/libJIS.so", false, Class::Main),
            ("/usr/lib64/pkgconfig/zlib.pc", false, Class::Devel),
            ("/usr/share/man/man3/zlib.3.xz", false, Class::Devel),
            ("/usr/share/man/it/man3/x.3.xz", false, Class::Devel),
            ("/usr/share/man/man1/ls.1.xz", false, Class::Main),
            ("/usr/share/doc/zlib-1.3/README", false, Class::Doc),
            ("/usr/bin/ls", false, Class::Main),
        ] {
            assert_eq!(classify(&normalize(path).unwrap(), link), want, "{path}");
        }
    }
    #[test]
    fn classifies_binaries() {
        use Class::*;
        assert_eq!(
            binary_classes(
                Distribution::Fedora,
                "openssl",
                &[
                    ("openssl", ""),
                    ("openssl-libs", ""),
                    ("openssl-devel", ""),
                    ("openssl-perl", "")
                ]
            ),
            [Main, Libs, Devel, Component]
        );
        assert_eq!(
            binary_classes(
                Distribution::Debian,
                "zlib",
                &[
                    ("zlib1g", "libs"),
                    ("zlib1g-dev", "libdevel"),
                    ("minizip", "utils")
                ]
            ),
            [Libs, Devel, Main]
        );
        assert_eq!(
            binary_classes(
                Distribution::Debian,
                "python-attrs",
                &[("python3-attr", "python"), ("python-attr-doc", "doc")]
            ),
            [Main, Doc]
        );
        assert_eq!(
            binary_classes(Distribution::Fedora, "x", &[("x-a", ""), ("x-b", "")]),
            [Component, Component]
        );
    }
    #[test]
    fn compares() {
        use Class::*;
        assert_eq!(compare(Libs, &[], &[Main]), Outcome::Unmatched);
        assert_eq!(
            compare(Libs, &[Component, Libs], &[Libs, Component]),
            Outcome::Agree
        );
        assert_eq!(compare(Libs, &[Main], &[Main, Devel]), Outcome::Unsplit);
        assert_eq!(
            compare(Main, &[Component], &[Main, Component]),
            Outcome::Component
        );
        assert_eq!(compare(Main, &[Libs], &[Main, Libs]), Outcome::Differ);
        assert_eq!(compare(Libs, &[Main], &[Main, Libs]), Outcome::Differ);
    }
    #[test]
    fn keys() {
        for (u, w) in [
            (
                "https://github.com/OpenSSL/openssl.git",
                "github:openssl/openssl",
            ),
            (
                "http://www.gnu.org/software/bash/",
                "home:gnu.org/software/bash",
            ),
            ("https://pypi.org/project/attrs/", "pypi:attrs"),
            ("https://metacpan.org/release/JSON-XS", "cpan:json-xs"),
            ("http://expat.sourceforge.net/", "sourceforge:expat"),
        ] {
            assert_eq!(upstream_key(u).as_deref(), Some(w));
        }
        for (n, w) in [
            ("python3-foo_bar", Some("python:foo-bar")),
            ("perl-Foo-Bar", Some("perl:foo-bar")),
            ("libfoo-bar-perl", Some("perl:foo-bar")),
            ("rubygem-rake", Some("ruby:rake")),
            ("openssl", None),
        ] {
            assert_eq!(ecosystem_name(n).as_deref(), w);
        }
    }
}
```
