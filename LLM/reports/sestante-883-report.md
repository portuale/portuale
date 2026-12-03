# backlog 883 — sestante equery: backend agreement and `--json` consistency

Report date: 2026-12-03
Branch (both repos): `sestante/backlog-882-921`
Status: **NEEDS_CONTEXT** (no product code changed; see "OWNER QUESTION")

## 0. Why I stopped

The task's step 1 asks what the reference implementation prints *with and
without* `--json`, and the stop clause says to stop and report if "a module
has no JSON form in the original". I checked, and **gentoolkit's `equery` has
no `--json` option at all** — not globally and not in any module. The JSON mode
in sestante is sestante's own global option, not a gentoolkit behaviour. So
there is no original JSON shape to ground, and for `meta`, `depgraph` and
`has --package` there is not even an existing sestante shape to reuse. Defining
one would be inventing an output contract, which the task forbids.

Everything below is the evidence for that conclusion, plus what can be done
without inventing a shape.

## 1. Reference implementation: gentoolkit 0.8.2, `equery`

Installed source: `/usr/lib/python3.14/site-packages/gentoolkit/equery/`.
Version: `equery --version` → `equery (0.8.2) - Gentoo package query tool`;
`equery/__init__.py:10` `__version__ = "0.8.2"`.

### 1.1 The option tables contain no `--json`

- Global options: `equery/__init__.py:310-311`
  - `short_opts = "hqCNV"`
  - `long_opts = ("help", "quiet", "nocolor", "no-color", "no-pipe", "version", "debug")`
- `has`: `equery/has.py:148-149` `short_opts = "hiIpoF:"`;
  `long_opts = ("help", "installed", "exclude-installed", "portage-tree", "overlay-tree", "format=", "package=")`
- `hasuse`: `equery/hasuse.py:133-135` `short_opts = "hiIpoF:"`;
  `long_opts = ("help", "installed", "exclude-installed", "portage-tree", "overlay-tree", "format=")`
- `meta`: `equery/meta.py:527-534` `short_opts = "hdHklmrSuUx"`;
  `long_opts = ("help", "description", "keywords", "license", "maintainer", "reverse", "stablereq", "useflags", "upstream", "xml")`
- `depgraph`: `equery/depgraph.py:199-200` `short_opts = "hAMUl"`;
  `long_opts = ("help", "no-atom", "no-useflags", "no-mask", "depth=", "linear")`

`grep -n "json" /usr/lib/python3.14/site-packages/gentoolkit/equery/*.py`
returns nothing.

### 1.2 Host probes (exact output and exit code)

Run on 2026-12-03 with the host's gentoolkit 0.8.2:

| invocation | rc | stderr | stdout |
|---|---|---|---|
| `equery --json list sed` | 2 | `!!! Global option --json not recognized` | global usage |
| `equery has --json USE nls` | 2 | `!!! Module option --json not recognized` | `has` usage |
| `equery hasuse --json nls` | 2 | `!!! Module option --json not recognized` | `hasuse` usage |
| `equery meta --json sed` | 2 | `!!! Module option --json not recognized` | `meta` usage |
| `equery depgraph --json sed` | 2 | `!!! Module option --json not recognized` | `depgraph` usage |

So the original's behaviour "with `--json`" is uniformly: **usage error,
exit 2, no JSON**. Without `--json` each module prints its normal rows/report
(the text behaviour already documented per symbol in
`LLM/code-notes/sestante/applets/equery/{has,hasuse,meta,depgraph}.md`).

### 1.3 History check

The reference checkout at `/home/vivo/repo/PORTUALE/portuale/3rdparty/gentoo/proj/gentoolkit`
is `gentoolkit-0.8.1` (also `origin/master`). A search over all local history:

```
git -C 3rdparty/gentoo/proj/gentoolkit log --all --oneline -S'json' -- '*.py'
```

returns only one unrelated hit (`dependencies.py:231`, a comment about
`simdjson`). Upstream gentoolkit never had an equery JSON mode.

## 2. What sestante does today (reproduced)

Built binary: `target/debug/sestante` (stale only in the sense of the tree's
uncommitted #882 edits; equery code is unchanged). Probe VDB: one
`sys-apps/sed-4.10-r1` and one `app-text/flpsed-0.7.3` under a scratch
`--root`, `IUSE`/`USE`/`LICENSE`/`CONTENTS`/`SLOT`/`repository`/`EAPI` written.

### 2.1 `has` / `hasuse`: rows are already JSON, but headings leak

`list::row_with` already emits `{"location","mask","cpv","slot","repo"}` when
`Output::Json` (`crates/sestante/src/applets/equery/list.rs:225-232`), and
`has`/`hasuse` call it. In the normal piped case (`quiet` is forced when stdout
is not a terminal, `equery/mod.rs:79`) the output is pure JSON:

```
$ sestante equery --root=R --json has USE nls
{"location":"I--","mask":"  ","cpv":"sys-apps/sed-4.10-r1","slot":"0","repo":"gentoo"}
```

Two real leaks remain:

1. With `-N` (force verbose) the heading and blank separators are printed even
   in JSON mode (`has.rs:126,129`, `hasuse.rs:56,59`; the shared `heading` at
   `list.rs:116-120` tests only `eq.quiet`):

   ```
   $ sestante equery --root=R --json -N hasuse nls
    * Searching for USE flag nls ...
   {"location":"I--",...}
   {"location":"I--",...}
   ```

   The same leak exists for `equery list` (`list.rs:317,320`), which the
   backlog entry does not name.

2. `has --package ATOM VAR` without a word prints the raw variable text, not
   JSON, even in JSON mode (`has.rs:96-108`):

   ```
   $ sestante equery --root=R --json has --package sed LICENSE
   GPL-3+
   ```

### 2.2 `meta` / `depgraph`: explicit refusals

```
$ sestante equery --root=R --json meta sed
equery meta: --json is not supported by this module
[rc=2]
$ sestante equery --root=R --json depgraph sed
equery depgraph: --json is not supported by this module
[rc=2]
```

Source: `meta.rs:57-59`, `depgraph.rs:77-79`. Both refusals are already
documented as deliberate differences in
`LLM/code-notes/sestante/applets/equery/meta.md:13` and
`.../depgraph.md:12` ("`--json` is refused.").

## 3. Why sestante's JSON cannot be "grounded in the original"

`--json` is a sestante-wide option, not a gentoolkit option:

- `crates/sestante/src/common.rs:8-14` defines `Output::{Text, Json}`, with
  `Json` documented as "One JSON object per result line";
- `common.rs:66` consumes the global `--json` before the applet runs;
- the project has explicitly added JSON where the reference tool has none:
  `LLM/code-notes/sestante/applets/qfile.md:27` — "`--json` is portuale's own
  mode (the original has none)";
  `LLM/code-notes/sestante/applets/enalyze.md:41` — "new surface, no original;
  one object per row, headers/totals omitted".

Existing equery JSON shapes to build on:

- list-style row: `list.rs:225-232` (`location`, `mask`, `cpv`, `slot`, `repo`);
- files/belongs: `files.rs:259-270`, `belongs.rs:233-237`;
- check: `check.rs:87-97`;
- depends: `depends.rs:229-236`;
- size: `size.rs:114-116`;
- uses: `uses.rs:197-202`;
- which: `which.rs:64-67`;
- the sibling `epkginfo` (sestante's `equery meta`) already has a report object:
  `epkginfo.rs:308-361` (`package`, `maintainers`, `remote_ids`, `homepage`,
  `description`, `license`, `location`, `versions:[{version,slot,keywords}]`).

That gives a natural proposal for `meta` but not for `depgraph` or
`has --package`: those last two have no existing shape anywhere in the crate,
so choosing their fields/containers would be a new contract.

## 4. Ready without inventing anything (on approval)

- **Backend-agreement test.** Mirror the q\* pattern
  (`crates/sestante/tests/applets.rs:216-248`, `:405-442`, `:621-657`): build a
  Files VDB, `portage_vdb::copy_all` it into SQLite and redb, then run the
  installed-package equery modules (`list`, `has`, `hasuse`, `belongs`,
  `files`, `size`, `depends`, `check`; `uses`/`which`/`meta`/`depgraph` also
  read the tree, so they are out of scope for a pure VDB comparison) with
  `--vdb` and compare `(rc, stdout, stderr)` with the files backend. This is
  the same invariant the q\* tests assert and needs no new output shape.
- **`--json` purity for `has`/`hasuse` (and `list`)**: suppress the verbose
  heading and blank separators when `Output::Json`, e.g. a small
  `Eq::verbose()` helper used by `heading` and the query loops. Existing row
  JSON stays byte-identical. This removes text from the JSON stream without
  inventing a shape.
- **`has --package --json`**: still needs a decision (see below).

## 5. Proposed shapes (owner sign-off required; do not implement blind)

These are options, not a claim about gentoolkit.

**Option A (recommended if JSON is wanted everywhere):**
- `has`/`hasuse`: keep `list::row_with` rows; headings/blank lines suppressed.
- `has --package VAR`: one object, e.g. `{"var":"LICENSE","value":"GPL-3+"}`
  (the text form collapses whitespace; `value` would be the same string).
- `meta`: reuse the `epkginfo` object (`epkginfo.rs:308-361`) for the default
  report; the one-part flags add only their field(s), or the object is filtered
  to the requested parts. Needs a decision on `-x` (raw XML as a JSON string)
  and `-S` (stablereq cc lists).
- `depgraph`: one object per node, e.g.
  `{"query":"sed","depth":0,"cpv":"sys-apps/sed-4.10-r1","atom":null,"mask":null,"use_flags":null}`
  (null when `-A/-M/-U` dropped the field), plus the same object for every
  child row. Needs a decision on whether `-l` counters are a field.

**Option B (conservative):** only the two "ready" items above; leave
`meta`/`depgraph` refused and reword the notes/backlog instead of adding a new
contract.

**Option C:** `meta`/`depgraph` emit one report object per query
(`{"package":..., "maintainers":[...], ...}` / `{"package":..., "rows":[...]}`)
rather than one object per row. Choose if downstream consumers prefer
documents.

## 6. Files changed

None. The tree was left exactly as received (including the uncommitted #882
`q* -V` work and the modified code notes). Scratch directories under
`/var/tmp/s883-probe` and `/var/tmp/s883b` were removed.

## 7. Commands run and results

```
equery --version
  -> equery (0.8.2) - Gentoo package query tool

grep -n json .../gentoolkit/equery/*.py
  -> no matches

git -C 3rdparty/gentoo/proj/gentoolkit log --all --oneline -S'json' -- '*.py'
  -> only dependencies.py:231 (simdjson comment), unrelated

equery --json list sed                  -> rc 2, "Global option --json not recognized"
equery has --json USE nls               -> rc 2, "Module option --json not recognized"
equery hasuse --json nls                -> rc 2, "Module option --json not recognized"
equery meta --json sed                  -> rc 2, "Module option --json not recognized"
equery depgraph --json sed              -> rc 2, "Module option --json not recognized"

target/debug/sestante equery --root=R --json has USE nls
  -> pure JSON rows
target/debug/sestante equery --root=R --json -N hasuse nls
  -> heading + JSON rows (leak)
target/debug/sestante equery --root=R --json has --package sed LICENSE
  -> "GPL-3+" (text leak)
target/debug/sestante equery --root=R --json meta sed
  -> "equery meta: --json is not supported by this module", rc 2
target/debug/sestante equery --root=R --json depgraph sed
  -> "equery depgraph: --json is not supported by this module", rc 2

cargo fmt --check
  -> clean

cargo test -p sestante --test equery_list --test equery_files \
           --test equery_depends --test equery_tree
  -> equery_depends 8 passed; equery_files 12 passed;
     equery_list 8 passed; equery_tree 6 passed
```

`cargo clippy --release --all-targets` was **not** re-run: no product code
changed. (The tree also carries the uncommitted #882 edits, so a clippy run
would report on work that is not mine.)

## 8. Inconsistencies found

1. Backlog 883 assumes the reference `equery` has a `--json` form ("refuse
   `--json` instead of honouring it"). gentoolkit 0.8.2 has no `--json`
   anywhere, at any history point.
2. The code notes already record `meta`/`depgraph` refusing `--json` as an
   intentional difference (`meta.md:13`, `depgraph.md:12`); honouring it
   reverses a documented decision, so it needs an owner decision rather than a
   mechanical fix.
3. The "has/hasuse ignore `--json`" symptom is narrower than the entry says:
   the row payload is already JSON; only the verbose heading/blank separators
   and `has --package` leak text. `equery list` has the same heading leak and is
   not named in the entry.

## OWNER QUESTION

1. `--json` for `equery meta`/`depgraph`: which shape (Option A, B or C in
   §5), or keep the deliberate refusal? There is no reference shape; the
   choice defines a new sestante contract.
2. `equery has --package VAR --json`: which object (`{"var","value"}`), or is
   this mode not part of the JSON contract?
3. Should `equery list`'s identical `-N --json` heading leak be fixed in the
   same slice, even though the backlog names only `has`/`hasuse`?
4. For the backend-agreement test, is the intended set the installed/VDB-only
   modules (`list`, `has`, `hasuse`, `belongs`, `files`, `size`, `depends`,
   `check`), excluding the tree-reading ones (`meta`, `depgraph`, `uses`,
   `which`)?

Status: NEEDS_CONTEXT
