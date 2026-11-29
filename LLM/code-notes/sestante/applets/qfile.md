# crates/sestante/src/applets/qfile.rs
`qfile` (#857, S1): the owner of a file, read from `CONTENTS`.

## fn find (#857)
- Grounded in a read of portage-utils 0.97.1 `qfile.c` (GPL-2; behaviour only, no code copied, portuale is MIT) and a byte comparison with the host's `qfile` 2026-11-29: `/bin/sed`, `-v`, `-S`, `-q`, `-F`, a bare name, `-d`, a directory, a missing file and `/usr/lib64/...` agree.
- An argument with a `/` is a path: made absolute against the current directory, `.` and `..` folded, symlinks **not** followed. It also tries the same file under the real path of its directory (`/usr/lib64/x` finds `/usr/lib/x`), as the original does; the original also compares `realpath` of each `CONTENTS` entry, which this port does not (a package that installed through a symlinked directory is still found through the directory spelling).
- A bare name matches the file name of any entry anywhere; directories only with `-d`. In the original `-d` also drops the directory test for arguments with a `/`; here it affects bare names only, which is what its help text says. Record if it matters.
- The name part is `cat/pn`, `cat/pf` with `-v`, plus `:slot` only with `-S`. `-F` takes the `qatom` placeholders (`%{CATEGORY}`, `%{CAT}`, ...) and then `: path` is appended.
- Exit 0 when some argument has an owner, 1 when none has. Not yet: `-o` (orphans, scans the disk) and `-x`.
