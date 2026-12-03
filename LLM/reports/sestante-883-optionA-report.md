# backlog 883 — Option A: honour `--json` everywhere in `equery`

Report date: 2026-12-03
Branch (both repos): `sestante/backlog-882-921`
Status: **DONE**

This follows the owner's 2026-12-03 decision for **Option A** in
`LLM/reports/sestante-883-report.md` §5. Only `crates/sestante/src/applets/equery/**`,
the equery test files in `crates/sestante/tests/`, and
`LLM/code-notes/sestante/applets/equery/**` were touched.

## 0. Grounding

`--json` is sestante's own output mode, not a gentoolkit option. gentoolkit
0.8.2 has no `--json` in any `equery` module: global options
`equery/__init__.py:310-311`, `has` `has.py:148-149`, `hasuse`
`hasuse.py:133-135`, `meta` `meta.py:527-534`, `depgraph`
`depgraph.py:199-200` (installed source,
`/usr/lib/python3.14/site-packages/gentoolkit/equery/`). So "honour `--json`"
means: emit sestante-shaped JSON instead of refusing or leaking text — it does
not mean matching a reference JSON form.

The shared shape is `crates/sestante/src/common.rs:8-13` ("one JSON object per
result line"). For `meta` the reused object is the sibling `epkginfo` report at
`crates/sestante/src/applets/epkginfo.rs:308-361`.

## 1. Per-module outcome

| module | before | now |
|---|---|---|
| `has` | rows already JSON; `-N --json` leaked the `* Searching for` heading and the blank separator between words; `--package VAR` leaked raw text | pure JSON rows; `--package` emits `{"var":...,"value":...}` |
| `hasuse` | rows already JSON; `-N --json` leaked the heading and the blank separator between flags | pure JSON rows |
| `meta` | `--json` refused (exit 2) | one report object per package; part flags filter to their fields |
| `depgraph` | `--json` refused (exit 2) | one object per node (root and children) |
| `list`, `list -p/-o` | rows already JSON; same heading/blank leak through the shared `heading` helper | fixed by the same `Eq::verbose()` gate |
| backend agreement | none | new test over `files`/SQLite/redb |

`has`/`hasuse`/`list`/`list_tree` all route their heading and blank separators
through the new `Eq::verbose()` (`equery/mod.rs:35`): `!quiet && output == Text`.
Text output is byte-identical to before; JSON now contains only result objects.

## 2. Sub-decisions and rationale

### `-x` (`meta`): raw XML as a JSON string

`-x --json` returns one object with the raw `metadata.xml` in an `xml` string
field: `{"package":"cat/pn","xml":"<pkgmetadata>…"}`. The text form of `-x` is
exactly those bytes (`meta.rs:215-217`), and a JSON string is the only faithful
representation of arbitrary XML; the field name is the flag name. No new object
shape is invented beyond that one string field.

### `-S` (`meta`): stablereq cc lists as an array

`-S --json` returns `{"package":…,"stablereq":[{"version":…,"slot":…,"ccs":[…]}]}`.
The text form is one `pv:slot: cc,cc` line per version (`meta.rs:218-224`) built
from `stablereq_ccs` (`meta.rs:387`, arch→mail table `STABLE_CC` at
`meta.rs:369`, from gentoolkit `meta.py` `STABLEREQ_arches`). The array mirrors
the text rows; `ccs` is a list because it is a list.

### `-l` (`depgraph`): no field

`-l` only swaps the text tree decoration for `[ n]` counters
(`depgraph.rs:250-254`). Every JSON object already carries `depth`, so `-l`
adds no field and `-l --json` is byte-identical to the default. Rationale:
`-l` is a text-layout switch; duplicating `depth` as a counter field would add
no information.

### `-u` and `-U` (`meta`): two extra clarifications

The `epkginfo` object has no use-flag or upstream-line field. Option A's
"part flags add/filter only their field(s)" was applied as:

- `-u` adds `use_flags:[{"name":…,"description":…}]` from the package's
  `metadata.xml`; this is a direct mapping of the text rows (`meta.rs` `use_flags`).
- `-U` adds `remote_ids` + `homepage`, the upstream fields the `epkginfo` object
  carries. The upstream maintainer / changelog / docs / bugs-to lines have no
  field in that object, so `-U --json` is deliberately narrower than the text;
  recorded in `meta.md`. This is a known limitation, not a silent drop.

### `atom`/`use_flags`/`mask` nulls (`depgraph`)

`atom` is the cleaned atom the text column prints (`shown`,
`depgraph.rs:287`); `use_flags` is the atom's `[...]` dependency tokens as an
array (`use_deps`, `depgraph.rs:275`). Root rows carry `atom` and `use_flags`
as null. A field is null only when `-A`/`-M`/`-U` drops it or the node has no
such data. Quiet is a text-layout rule and no longer nulls JSON fields, so
`-q --json` and `-N --json` agree.

## 3. Files changed

Product:

- `crates/sestante/src/applets/equery/mod.rs` — `Eq::verbose()`.
- `crates/sestante/src/applets/equery/list.rs` — `heading` uses `verbose`;
  blank separator uses `verbose`.
- `crates/sestante/src/applets/equery/list_tree.rs` — blank separator uses
  `verbose`.
- `crates/sestante/src/applets/equery/hasuse.rs` — blank separator uses
  `verbose`.
- `crates/sestante/src/applets/equery/has.rs` — blank separator uses `verbose`;
  `show` emits `{"var","value"}` in JSON.
- `crates/sestante/src/applets/equery/meta.rs` — removed the refusal; added
  `best()` and `report_json()`.
- `crates/sestante/src/applets/equery/depgraph.rs` — removed the refusal;
  `Walk` carries the query and JSON mode; `row` builds the node object;
  `use_deps()`.

Tests:

- `crates/sestante/tests/equery_list.rs` — JSON purity + `has --package`.
- `crates/sestante/tests/equery_tree.rs` — `meta` JSON (default and part flags),
  `depgraph` JSON.
- `crates/sestante/tests/equery_backends.rs` — new backend-agreement test.

Code notes:

- `LLM/code-notes/sestante/applets/equery/{has,hasuse,list,meta,depgraph,mod}.md`
  reworded: the old "`--json` is refused" difference is replaced by the new
  contract and its citations. (`belongs/check/depends/files/size/uses/vis/which`
  were already modified in the received tree and were not touched.)

No backlog file and no plan was edited.

## 4. Tests pinned

- `json_mode_has_no_headings_or_blank_lines` (`equery_list.rs:186`):
  `-N --json list dev-lang/*` is exactly two objects; `-N --json hasuse nls ssl`
  is four objects with no blank separator; `-N --json has LICENSE GPL-3+` is one
  row object.
- `has_package_json_is_one_object` (`equery_list.rs:209`):
  `{"var":"LICENSE","value":"GPL-3+"}` and the same `value` string the text form
  prints for `CFLAGS`.
- `meta_json_is_the_epkginfo_object` (`equery_tree.rs:248`): full default object
  (`package`, `maintainers`, `remote_ids`, `homepage`, `description`, `license`,
  `location`, `versions`) — shape from `epkginfo.rs:308-361`; no `--json` in
  gentoolkit 0.8.2 `meta.py:527-534`.
- `meta_json_part_flags_keep_only_their_fields` (`equery_tree.rs:297`): `-m`,
  `-l`, `-d`, `-k`, `-u`, `-U`, `-S`, `-x` each keep `package` plus their own
  fields.
- `depgraph_json_is_one_object_per_node` (`equery_tree.rs:359`): root and child
  objects; `-A -M -U` nulls the three fields; `-l` is a no-op; `--depth=2`
  reaches depth 2.
- `every_equery_backend_gives_the_same_answers` (`equery_backends.rs:58`): 11
  cases across `list`, `has`, `hasuse`, `belongs`, `files`, `size`, `depends`,
  `check`, plus JSON rows, compared on `files` vs `sqlite` vs `redb` by
  `(rc, stdout, stderr)`. Mirrors the q\* pattern (`tests/applets.rs:245-277`,
  `:461-498`, `:692-729`).

## 5. Commands and results

```
cargo fmt --check
  -> clean

cargo clippy --release --all-targets
  -> 0 warnings

cargo test -p sestante --lib applets::equery
  -> 16 passed

cargo test -p sestante --test equery_list --test equery_tree \
           --test equery_files --test equery_depends --test equery_backends
  -> equery_backends 1 passed
     equery_list     10 passed
     equery_files    12 passed
     equery_depends   8 passed
     equery_tree      9 passed

python3 LLM/tools/code_notes_index.py --check
  -> LLM/code-notes/INDEX.md: up to date
```

## 6. Inconsistencies found

1. The #883 entry says `has`/`hasuse` "ignore `--json`"; the row payload was
   already JSON, and the leak was only the verbose heading/blank separators
   (plus `has --package`). The same shared `heading` also leaked for
   `equery list`/`list -p`, which the entry does not name.
2. The old code notes recorded the `meta`/`depgraph` refusal as an intentional
   difference. Option A reverses that deliberately; the notes now say so.
3. `epkginfo`'s object folds upstream maintainer e-mails into `maintainers`
   because its reader does not strip `<upstream>`
   (`crates/portage-repo/src/maintainers.rs:40-42`), while `meta` keeps package
   and upstream maintainers apart. `equery meta --json` uses `meta`'s own
   package-maintainer list so it matches its text report; the `-U` part carries
   the upstream ids/homepage.

Status: DONE
