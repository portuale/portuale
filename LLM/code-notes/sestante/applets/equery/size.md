# crates/sestante/src/applets/equery/size.rs
gentoolkit 0.8.2 `equery size`: file count and bytes of installed packages, from `CONTENTS` and the files on disk.
## fn run
Options `-b/--bytes`, `-f/--full-regex`, `-e/--exact-name` (warns that exact matching is the default, then continues, as in the original; one stderr line instead of two). Every CONTENTS entry that exists on disk (files, directories, symlinks) counts, hard links once per inode; the size is the lstat length. Quiet form `cpv: total(N), inaccessible(M), size(B)`, M = entries that could not be looked at.
Differences from gentoolkit: the ` * cpv` heading is printed right before its own totals (the original prints all headings first because of buffering); a size under 1 KiB prints as the bare number (the original's exact wording could not be checked on a package of that size); exit 1 when any query matched nothing.
