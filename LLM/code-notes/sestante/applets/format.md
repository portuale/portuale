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
- `qlist` used to carry its own `expand_format`; it now builds a `Split` from the installed package and calls this expander, so every `-F` applet shares one implementation. `quse` keeps its local `expand`: it also implements the `connected` separator rule (`%[REPO]`, `%[SLOT]`, `%[SUBSLOT]`), which this one does not.

## fn value — keyword prefixes and BUILDID (#965)
Grounding: portage-utils 0.97.1 `libq/atom.c` `atom_format_r` (`:1055-1230`), read 2026-12-03; host probes saved in `LLM/evidence/09.889/t19-capture.txt`.
- The written name matches when it is a **prefix** of a canonical keyword, checked in the canonical order (`KEYWORDS`: `CATEGORY, P, PN, PV, PVR, PF, PR, SLOT, SUBSLOT, REPO, pfx, sfx, USE, BUILDID`); the order picks the winner on a tie, so `%{P}` is `P` and `%{PR}` is `PR`. A name longer than every canonical (`%{SLOTX}`) is `<BAD:SLOTX>`. The empty name is a prefix of `CATEGORY`, which keeps the `%{}` quirk.
- `BUILDID` is canonical, never `<BAD:BUILDID>`: the brace form prints the id (`0` when the atom carries none), the bracket form prints `~N` only when `N > 0` (`atom.c:1175-1186`). `Split` gained `pub build_id: u64`, default 0; `qlist -k` fills it from the `Packages` entry so `-F '%{BUILDID}'` and the default `-v` row (`PF` + `~BUILDID`) show it.
- `quse` still has its own expander (the `connected` separator rule above); its prefix behaviour is separate and not changed here.
