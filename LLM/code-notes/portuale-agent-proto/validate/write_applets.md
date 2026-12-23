# portuale-agent-proto/src/validate/write_applets.rs

## module write_applets
- #1121, ponte request P41. The owner accepts the root risk of `euse` and `eclean` (2026-12-22). Path options (`eix-update -o`, `eclean -e`), redirections (`--root`, `--vdb`, `--host`), `--json`, help and version are not admitted.
- `eclean` does not exist as an applet in sestante; only `eclean-pkg` and `eclean-dist`. Both delete without `-p`. sestante's `eclean` reads no `/etc/eclean/*.exclude`, so with `-e` refused an agent job cannot exclude anything.
- Not admitted although the applet parses them: `-D`/`--destructive` (spellings of `--deep`), `-C`/`--nocolor`, `-i`/`--ignore-failure`.

## fn validate
- `euse` needs exactly one mode, exactly one package and at least one flag. Without `-p` the applet writes `make.conf`. `sestante euse` keeps the last mode and the last `-p`, so repeats are refused to keep the argv unambiguous.
- Flags: the request allowed "at most one leading `-`". The applet scans `-name` as bundled short options (`sestante/src/applets/args.rs`), so such a word would be an option (`-i`, `-a`, `-V`, ...), not a flag, and it is refused. Disabling is `-D` with the plain flag. Owner decision whether to change the applet.
- Uppercase flags (for example `l10n_pt-BR`) are outside the requested pattern and are refused.
- The `-p` value is checked as an atom (`check_positional`): no sets, paths or whitespace, so it cannot add a line to `package.use`.
