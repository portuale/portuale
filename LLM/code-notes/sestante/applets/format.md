# crates/sestante/src/applets/format.rs
The `-F` format strings of the q* applets (#857).

## fn value (#857)
`%{X}` prints the part or `<unset>`; `%[X]` prints the part or nothing. Since S2 the bracket form of `CATEGORY` ends in a slash (`%[CATEGORY]%[PN]` gives `sys-apps/sed`, and just `sed` when the atom has no category), as the host's `qatom -F` and `qdepends -F` do; the brace form has no slash. Found when `qdepends -F '%[CATEGORY]%[PN]'` printed `sys-appssed`.

## fn value — empty name, USE, unknown names (#921)
- An empty name is the category, the portage-utils 0.97.1 `libq/atom.c` `atom_format_r` quirk: it picks a keyword by prefix (`strncmp` with the written length), so a zero-length name matches `CATEGORY` first (host probe 2026-12-03: `qlist -I -F 'x%{}y'` prints `xsys-appsy`).
- `%{USE}` is `<unset>` and `%[USE]` nothing: `Split` carries no use dependencies, and upstream prints `<unset>` when `atom->usedeps` is null.
- An unknown name prints `<BAD:name>` in both bracket forms (`atom.c:1211`), not an error; the host prints `<BAD:NOPE>` for `%{NOPE}` and `%[NOPE]` alike (probes 2026-12-03).

## fn expand (#857, #921)
`%{X}` is replaced by the part or `<unset>`; `%[X]` by the part or nothing.
- Malformed text follows host probes 2026-12-03 of `qatom`, `qlist`, `qfile`, `qsize` and `qdepends` over hand-written VDBs, and `libq/atom.c:1096-1219`: a `%` that starts no placeholder is dropped, an unknown name is `<BAD:X>` inline, and an unterminated `%{`/`%[` loses its opener while the rest stays literal. Exit stays 0; the old error path (exit 2) is gone.
- Two deliberate differences, because the original's loop leaves `p` on the literal segment instead of advancing to `fmt` (`atom.c:1218`): upstream re-emits the literal before a lone `%` once per character (`abc%` prints `abcbcc`) and drops one keyword character after an unterminated opener (`%{PN` prints `N`). Sestante drops the `%` once and keeps the keyword text (`abc%` prints `abc`, `%{PN` prints `PN`).
- `qlist` used to carry its own `expand_format`; it now builds a `Split` from the installed package and calls this expander, so every `-F` applet shares one implementation. `quse` keeps its local `expand`: it also implements the `connected` separator rule (`%[REPO]`, `%[SLOT]`, `%[SUBSLOT]`) and prefix matching, which this one does not.
- Residue: upstream matches a keyword by prefix, so `%{SL}` is `SLOT` there and `%{BUILDID}` works; here only the full names and the `CAT` alias match, and `%{SL}` prints `<BAD:SL>`. Not in this slice, which covered unknown names, a lone `%` and an unterminated opener.
