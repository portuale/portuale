# crates/sestante/src/applets/qfile.rs
`qfile` (#857, S1; `-o`/`-x` #879): the owner of a file, read from `CONTENTS`.

## fn find (#857)
- Grounded in a read of portage-utils 0.97.1 `qfile.c` (GPL-2; behaviour only, no code copied, portuale is MIT) and a byte comparison with the host's `qfile` 2026-11-29: `/bin/sed`, `-v`, `-S`, `-q`, `-F`, a bare name, `-d`, a directory, a missing file and `/usr/lib64/...` agree.
- An argument with a `/` is a path: made absolute against the current directory, `.` and `..` folded, symlinks **not** followed. It also tries the same file under the real path of its directory (`/usr/lib64/x` finds `/usr/lib/x`), as the original does; the original also compares `realpath` of each `CONTENTS` entry, which this port does not (a package that installed through a symlinked directory is still found through the directory spelling).
- A bare name matches the file name of any entry anywhere; directories only with `-d`. In the original `-d` also drops the directory test for arguments with a `/`; here it affects bare names only, which is what its help text says. Record if it matters.
- The name part is `cat/pn`, `cat/pf` with `-v`, plus `:slot` only with `-S`. `-F` takes the `qatom` placeholders (`%{CATEGORY}`, `%{CAT}`, ...) and then `: path` is appended. Since #921 a malformed format prints inline (`<BAD:VAR>`, a lone `%` dropped, an unterminated opener dropped) and exits 0, like `libq/atom.c atom_format_r` (`format.md` `## fn expand`).
- Exit 0 when some argument has an owner, 1 when none has. With `--orphans` the exit is inverted, see below.

## fn find — `--orphans` and `--exclude` (#879)
- Gap table for this slice (source: portage-utils 0.97.1 `qfile.c`):

  | flag | original semantics | here |
  | --- | --- | --- |
  | `-o`, `--orphans` | per argument, a query that no non-excluded package answered is printed as typed and makes the run exit 1 | done |
  | `-x`, `--exclude` | one atom (`[:slot]` narrows it), read at option time; that package is skipped before its `CONTENTS` is read | done |
  | `-P`, `--skip-plibreg` | skips the preserved-libs registry lookup | accepted, no-op: the registry scan is not implemented (pre-existing) |
  | `-R`, `--root-prefix` | arguments are already `$ROOT`-prefixed | accepted, no-op: always true here (arguments are install-relative) |

- `-o` does **not** scan the disk, whatever the help text ("List orphan files") suggests: `prepare_qfile_args` turns the same `<filename>...` arguments into a `basename`/`dirname` pair each, `qfile_cb` sets `non_orphans[i]` when some package matches one, and `qfile_main` afterwards prints the arguments whose flag stayed clear — `puts(argv[i])`, the text as typed, never a format, version or slot. This corrects the older line here that called `-o` a disk scan.
- Exit code: `qfile_main` clears `found` as soon as one orphan exists, so the run exits 1 when any argument is an orphan and 0 when none is; with `-q` nothing is printed and only the exit code says it. Our `find` returns `!stray` in that mode for the same inversion. The original `break`s out of the print loop after the first orphan under `-q`; only the exit code is observable, so not copied.
- Matching is the ordinary owner search of the mode: a path argument is matched by path (`/usr/share/man` is owned by its `dir` line, and a directory argument is never an orphan), a bare name by file name and only matches directories with `-d` (`qfile -o man` prints `man`, `qfile -o -d man` prints nothing). A bare name is therefore not "a file on the disk" either.
- `-x` is `atom_explode` + `atom_compare == EQUAL` in the original: category and name must match, a written version must equal `PF`, and a written `:slot` must equal `SLOT` (`strcmp` against the slot, so a `:slot/subslot` atom never excludes). Here it is `pkgmatch::matches(atom, pkg, true)`, the shared exact matcher, so the same atom shapes work; `::repo` is ignored by that matcher (the original compares `REPO` only when the atom has one).
- `--exclude` twice is `--exclude can only be used once.` at option time, as the original; exit 2 here rather than the original's 1, like every other option error in this port. An atom `Split::parse` refuses is `invalid atom A` (exit 2); the original's `atom_explode` accepts junk like `@@bad` and then excludes nothing, which hides the typo — deliberately not copied.
- Verified byte for byte (stdout, stderr and exit code) against the host's `qfile` 0.97.1 with `ROOT` on a hand-written VDB, 2026-12-01: 33 probe cases, 30 identical — owned file and symlink, orphan, `-q`, `-x` with and without `-o`, `:0`/`:1`/versioned/`=`/`>=` atoms, bare name, bare name + `-d`, directory path, `/` , two orphans, `-o -v -S -F` (format ignored), another package excluded, absent directory, `/sbin` through a symlink, a relative orphan path and `./bin/../bin/orphan`. The 3 that differ are a relative argument whose target is owned: the original prefixes `$ROOT` to `$PWD` again when `$PWD` is under `$ROOT`, so it warns and skips the item (or calls it an orphan) while this port resolves it (`## fn normalise`); that is the original's bug, so the expectation comes from `prepare_qfile_args`. `crates/sestante/tests/qfile.rs` pins the port's answers.
- `--json` is portuale's own mode (the original has none): `-o` writes `{"path":"<arg>","orphan":true}` per orphan, and `-q` does not silence it, as with a hit. Copied deliberately: the argument, not a normalised path.
- Residue: the preserved-libs registry check (`qfile_check_plibreg`) is not implemented, so `-P` stays a no-op and a file known only to `var/lib/portage/preserved_libs_registry` is reported as an orphan where the original would print `plib_registry` (and still exit 1). Note the original's own quirks there if it is ever ported: the `getline` stream is not rewound between arguments, and the quiet/verbose print order is swapped (`plib_registry` alone, then `plib_registry: file` under `-q`).

## fn is_excluded (#879)
- `exclude.is_some_and(|atom| pkgmatch::matches(atom, pkg, true))`; called with a loaded `Pkg` in `by_path` (after the atom the database indexed) and before reading `CONTENTS` in `by_name`, mirroring `qfile_cb`, which skips the package first and therefore never sets `non_orphans` for it. That skip-before-read order is what makes `-o -x cat/pkg` report the files it would orphan.

## fn write_orphan (#879)
- Text: `arg` exactly as typed, unless `-q` (then nothing). JSON: one object, `path` and `orphan:true`; the same shape decision as `write_hit` (JSON wins over `-q`).

## fn normalise (#857, #879)
- Relative arguments are resolved **inside** the installation: `$PWD` with the real `--root` prefix stripped, joined with the argument, folded. Portage: qfile.c, `prepare_qfile_args` builds `real_root + $PWD + "/" + arg` and then drops `real_root`, so the `CONTENTS` path is always `$PWD + arg` and the real root never leaks into it.
- This is why `.` and `..` are handled as paths (`find`'s `is_path`), not as bare file names: `prepare_qfile_args` records no basename for `.`, `..` or `/` and resolves the whole path instead. `qfile -o .` in a directory a package owns is not an orphan.
- The original doubles `$ROOT` when `$PWD` is already under it (`real_root + $PWD`), so the same case warns "Could not read real path" and skips the query there; that is a portage-utils bug, not copied, and the docstring in `crates/sestante/tests/qfile.rs` says the expectation comes from the source rather than a host capture.

## fn spellings (#857)
- Tries the path and, when its directory is reached through a symlink, the same file under the directory's real path. The directory lookup is `root.join(dirname)` and the alternative is rebuilt under `/`, so both spellings stay install-relative. `root` is canonicalised per call and falls back to itself when that fails (a missing root).

## `-V`/`--version` (#882)
- Answered with the sestante banner: `<applet> (sestante) <version>` on stdout, exit 0, stderr empty. The wording follows the convention `etc-update`, `dispatch-conf` and `eix` already use (`src/applets/etc_update.rs:59-61`, `src/applets/dispatch_conf.rs:156-162`, `src/applets/eix.rs:191-193`); the shared half is `args::write_version`, called after `-h` and before the unknown-option scan.
- Deliberate difference: portage-utils 0.97.1 prints its own `portage-utils-0.97.1` banner instead (`src/applets.h:150`, `src/main.c:180-204`, host probes 2026-12-03). sestante names itself and its own version rather than impersonating the original. Grounding and pinned rows: `qlist.md` `## -V/--version (all q* applets, #882)` and `crates/sestante/tests/q_version.rs`.
