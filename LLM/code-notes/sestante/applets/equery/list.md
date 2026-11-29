# crates/sestante/src/applets/equery/list.rs

## fn run
- Installed packages only, read from the VDB. Row: `[I--] [  ] cpv:slot` (the slot is the raw `SLOT`, sub-slot included, as the original shows it); quiet form: `cpv`. The location is always `I--` and the mask column always two spaces: without the tree nothing else can be known.
- Refused with exit 2 ("needs the repository tree and is not implemented yet"): `-p -o -m -I -b`. `@sets` are refused too (they need the profile).
- Accepted: `-d` (cps with more than one installed version, so two slots of one cp count), `-f` regex, `-F`, `-e -i --all --installed` (ignored). A bare name is exact (`query::select`).
- Query stops at the first query without a match (exit 1, error on stderr), like the original.

## fn expand
- `string.Template` rules: `$name`, `${name}`, `$$`; an unknown name stays literal. `$mask2` and `$keywords` are always empty (the tree has them), `$location` is `I--`, `$mask` is two spaces. `$revision` is empty when the version has none.

## Intentional differences from gentoolkit 0.8.2
- `[I--]` instead of `[IP-]`/`[I-O]`, `[  ]` instead of `[??]`/`[M ]`: no tree.
- Sorted output, deterministic; a no-match exit is 1 also in quiet mode (the original: 3).
- `-d` with nothing duplicated exits 1 (the original: 0, header only).
- The heading of an atom query names the atom as written (the original prints a name/category split).
- The error line is written after the heading, in stream order; the original's stderr line comes first only because of buffering.
- A blank line between queries only in the verbose form.
