# crates/sestante/src/applets/enalyze.rs
gentoolkit's `enalyze` (#858), read only by owner decision. Parts: `enalyze/data.rs` (installed packages, system settings, flag and keyword analysis), `enalyze/print.rs` (text wrapping). Compared on the host (`NO_COLOR=1`, `--root /`, gentoolkit 0.8.2): `analyze keywords` (plain and `-v`) and `rebuild keywords -p` are byte identical; `analyze use` / `analyze packages` are identical except for the differences below. The host's `rebuild use -p` crashes, so that report is built from the source only.

## fn run
- Refused with exit 2 and "not implemented yet": `analyze pkguse` (owner decision: it works on the host's gentoolkit 0.8.2 with real data), `analyze unmask` (the original is a stub too), `analyze -p/--prefix`, `rebuild unmask`, keyword reports on a prefix system. `rebuild` without `-p/--pretend` says "writes files: not implemented yet" (the original saves `~/package.use.test` / `~/package.keywords.test`); every rebuild report is therefore pretend output.
- Global options (`-q -C -N -V -h`) are accepted anywhere, not only before the module name. `-q` works on analyze (the original rejects it after the module name). `-C -N` are accepted and ignored (no colour is ever printed).

## fn analyse
- IUSE comes from the current ebuild's md5-cache entry, like the original. Deliberate: when the tree has no such ebuild, or its cache entry is missing, the installed record's IUSE is used; the original then sees no flags at all (so its counts are lower for packages no longer in the tree, e.g. a vscode that was dropped).
- Forced and masked flags are dropped per package with `portage_repo::forced_or_masked_flags` (the original asks Portage's `usemask`/`useforce`); hidden `USE_EXPAND` and architecture names are dropped as in the original.

## fn analyse_keywords
- The `ACCEPT_KEYWORDS` line of `-v` is sorted, not in make.conf order. In `rebuild keywords -v` it is printed the same way (the original prints a Python list).
- The original lists each package's keyword as `ARCH`, `~ARCH` or, failing that, a guess from USE; the same rules are ported (`keyword_of`); `-ARCH` means "no keyword matched".

## fn rebuild_use
- The flag order inside one line is sorted (the original prints a Python set, so its order changes from run to run). The line width is 79 (a piped original uses the terminal width minus one); `analyze packages` defaults to 80 like the original option.

## fn wrap (print.rs)
- A port of Python's `TextWrapper` as the original uses it. A hyphen is not a break point: the host never breaks "virt-network" even though Python's default would.

## verification 2026-11-30 (#871)

Checked against gentoolkit 0.8.2 (`/usr/lib/python3.14/site-packages/gentoolkit/`,
`enalyze 0.8.2`) on the live host (`NO_COLOR=1`, ~2100 installed packages,
`ARCH=amd64`, `ACCEPT_KEYWORDS="amd64 ~amd64"`) and against the pinned fixture
tests in `crates/sestante/tests/enalyze.rs` (new: fallback, `-` IUSE default,
mismatch block, `-ARCH` row, rebuild-keywords entries, multi-slot atoms,
packages JSON).

| check | result |
|---|---|
| `analyze keywords` plain and `-v` | byte identical |
| `rebuild keywords -p` plain | byte identical |
| `rebuild keywords -p -v` | one known divergence, already noted above: space-joined `ACCEPT_KEYWORDS` vs the original's Python-list repr (the original splits before printing only in `rebuild.py`) |
| `analyze use` / `-u` / `-v` / `-P` / `analyze packages` plain+`-v` | identical except the IUSE-fallback decision: every original row's package list is a subset of the port's (verified per row incl. continuation lines), counts consistent |
| fallback scope on the live tree | 41 installed versions with flags in the port but none in the original, all 41 lacking an md5-cache entry for the exact installed version (e.g. `qemu-11.1.2-r1`, tree holds `-r2`; `vscode-1.144.0`, dropped from the tree); zero other differences |
| IUSE `+`/`-` defaults | PMS `IUSE` semantics hold (`+e` default-on, `-e` default-off beating system USE); pinned by `analyze_use_counts_each_flag` (`+b` default-on, so `-b` counts as a change) and `iuse_minus_default_beats_system_use` (`-e` beating system USE) |
| `rebuild use -p` | the original crashes (`AttributeError: property 'slot' of 'Atom' object has no setter`, `rebuild.py` builds `Atom("="+cpv)` then sets `.slot`); the port implements the source logic (`cpv_all_diff_use` + `_format_atoms`, incl. the `count > 1` slot rule, pinned) |
| state markers, counts, totals | `+`/`-`/`unset`, ` `/`~`/`-`, `default` vs `.......`, totals — match; mismatch `_____` block format matches (`\t cpv` lines) |
| `--json` | new surface, no original; one object per row, headers/totals omitted, pinned for all five reports |
| refused: `analyze pkguse` | decision confirmed, but the old rationale is wrong: Portage still records `PKGUSE` (102 non-empty files under `/var/db/pkg` on this host) and the original reports real data (`analyze pkguse`, exit 0). Refusal stands as an owner decision; the "no longer recorded" wording should not be repeated |
| refused: `analyze unmask`, `rebuild unmask` | decision confirmed: the original is a stub too (prints `!!! Sorry enalyze module and/or target is not implenented yet.` [sic], exit 0); the port refuses with exit 2 per the never-writes policy |
| refused: `analyze -p/--prefix` | decision confirmed: the original reads `-p` only in `analyse_keywords` and silently ignores it elsewhere, so the port is stricter and refuses it for every analyze target |
| refused: `rebuild` without `-p` | decision confirmed: the original writes `~/package.use.test` / `~/package.keywords.test`; the port never writes files, so every rebuild report must be `-p` |

Residues filed: none — no real defect found; every divergence is the
documented IUSE fallback or a confirmed refusal. #871 can go DONE once the
closer agrees the table above is the complete verification.

## json
- `--json` gives one JSON line per row: `analyze use` `{flag,state,default,count,packages}`, `analyze keywords` `{keyword,state,default,count,packages}`, `analyze packages` `{package,enabled,disabled,unset}`, rebuild `{package,use}` / `{package,keyword}`. Headers and totals are left out.
