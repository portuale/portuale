# crates/sestante/src/applets/enalyze.rs
gentoolkit's `enalyze` (#858), read only by owner decision. Parts: `enalyze/data.rs` (installed packages, system settings, flag and keyword analysis), `enalyze/print.rs` (text wrapping). Compared on the host (`NO_COLOR=1`, `--root /`, gentoolkit 0.8.2): `analyze keywords` (plain and `-v`) and `rebuild keywords -p` are byte identical; `analyze use` / `analyze packages` are identical except for the differences below. The host's `rebuild use -p` crashes, so that report is built from the source only.

## fn run
- Refused with exit 2 and "not implemented yet": `analyze pkguse` (Portage no longer records PKGUSE), `analyze unmask` (the original is a stub too), `analyze -p/--prefix`, `rebuild unmask`, keyword reports on a prefix system. `rebuild` without `-p/--pretend` says "writes files: not implemented yet" (the original saves `~/package.use.test`); every rebuild report is therefore pretend output.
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

## json
- `--json` gives one JSON line per row: `analyze use` `{flag,state,default,count,packages}`, `analyze keywords` `{keyword,state,default,count,packages}`, `analyze packages` `{package,enabled,disabled,unset}`, rebuild `{package,use}` / `{package,keyword}`. Headers and totals are left out.
