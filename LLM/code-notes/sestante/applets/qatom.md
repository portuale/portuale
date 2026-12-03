# crates/sestante/src/applets/qatom.rs
`qatom` (#857, S0): splits atoms, needs no database.

Written for #857 S0 (split, `-p`, `-F`, `--json`), completed by #879 with
`-c`, `-s` and `-l`. Behaviour is taken from portage-utils 0.97.1:
`qatom.c` (`qatom_main`), `libq/atom.c` (`atom_compare_flg`,
`atom_format_r`) and `libq/tree.c` (`tree_match_atom`).

## -F (%{X} / %[X]) (#857)
- `%{X}` prints `<unset>` for a missing part, `%[X]` prints nothing. `%{PR}` is `r0` when the version has no revision (PMS: PR is `r0` then), `%[PR]` only a written revision; the default format therefore prints `3.12.1` followed by an empty column. Host `qatom` 2026-11-29 behaves the same, and all five probe atoms are byte-identical in the default format and with `-p`.
- The placeholder code now lives in `crates/sestante/src/applets/format.rs`; the facts above did not change with the move.
- Not copied: `qatom 'cat/@@bad'` prints `cat @@bad <unset>` and exits 0 on the host. Here an atom with characters outside the PMS sets is an error, exit 2.

## fn compare (#879)
- `-c` and `-s` are `atom_compare_flg(data, query, ATOM_COMP_DEFAULT)`; the
  word between the atoms is the `booga` table `{ "!!!", "!=", "==", ">", "<" }`
  indexed by the result (`ERROR`, `NOT_EQUAL`, `EQUAL`, `NEWER`, `OLDER`).
  `-s` always compares as typed; `-c` swaps the pair unless
  `atomc->blocker || atomc->pfx_op || atomc->sfx_op ||
  (atomc->CATEGORY == NULL && the first atom is plain)`, then flips
  `NEWER`/`OLDER` — so the printed order is always the typed one.
- A slot the query writes must match, and a sub-slot only counts when the
  query writes one (`:0/5` does not match `:0` even though PMS 7.2 says the
  implicit sub-slot is the slot — portage-utils compares the written shapes).
  A query `::repo` only matches an atom that writes the same repo.
- Category and name must match; with a blocker a mismatch falls through and a
  blocker whose query has no version is `==` (host: `qatom -c '!foo/bar'
  'baz/bar'` prints `==`). A blocker turns the operator into its opposite,
  and `=`/`~`/no operator into "nothing satisfies it".
- Versions use `portage_versions::vercmp` (PMS 3.3). The revision is compared
  only when the versions are equal, because the original returns from the
  version loop as soon as one differs. `~` ignores the revision; an atom
  without a version is `==` to one that has it (`data->PV || query->PV`).
- `=…*` (`ATOM_OP_STAR`) is `fn glob_rel`: the query's numeric components are
  a prefix of the data's, the data having more numbers is ignored when the
  query stops there, and a suffix the query writes without a number matches
  any number (`_alpha*` matches `_alpha1`). A written `-rN*` still has to
  match exactly, which is what the original does too.
- Two atoms are compared per pair; an odd count is refused before any output
  with the original's `err()` text and exit 1. A bad atom is exit 2 here
  (the host's parser is lenient), and the good pairs of the same run still
  print.

## struct Lookup (#879)
- `-l` is `tree_match_atom(tree, atom, TREE_MATCH_DEFAULT)` over every ebuild
  of every configured repository: `virtual/` and `acct-*` are included, the
  query's version, operator and slot filter it, and a query `::repo` matches
  nothing (an ebuild atom carries no repo).
- The original prepends each match while walking repositories, categories
  ascending and versions newest-first, so the output is repositories in
  reverse, categories in reverse, and the versions of one category oldest
  first. The ebuild atom is rebuilt from `category/pf`, and its `SLOT` is read
  from `metadata/md5-cache` only when the query writes a slot.
- The prefix is the query atom as written (`atom_to_string`), dropped by
  `-q`. Nothing matching prints nothing and still exits 0, as in the
  original; a root without `repos.conf` is exit 2 with the reason.
- `%{SUBSLOT}` prints `<unset>` where the host prints the slot: the split
  model keeps a sub-slot only when it is written (`:3.13` vs `:3.13/3.13`),
  the same as the split path, and `format.rs` decides what to print.

## Verified (#879, 2026-12-01)
- `-c` and `-s` over 33 atoms × 33 pairs × 2 modes: no difference from host
  `qatom` 0.97.1.
- `-l` on the host's real tree, 13 queries × 3 formats (`-q`, default,
  `-F '%{CATEGORY}|…'`): byte-identical.
- `crates/sestante/tests/qatom.rs` (13 tests) and the module's unit tests.

## `-V`/`--version` (#882)
- Answered with the sestante banner: `<applet> (sestante) <version>` on stdout, exit 0, stderr empty. The wording follows the convention `etc-update`, `dispatch-conf` and `eix` already use (`src/applets/etc_update.rs:59-61`, `src/applets/dispatch_conf.rs:156-162`, `src/applets/eix.rs:191-193`); the shared half is `args::write_version`, called after `-h` and before the unknown-option scan.
- Deliberate difference: portage-utils 0.97.1 prints its own `portage-utils-0.97.1` banner instead (`src/applets.h:150`, `src/main.c:180-204`, host probes 2026-12-03). sestante names itself and its own version rather than impersonating the original. Grounding and pinned rows: `qlist.md` `## -V/--version (all q* applets, #882)` and `crates/sestante/tests/q_version.rs`.
