# crates/sestante/src/applets/eix.rs
`eix`: searches the index written by `eix-update` (or by the real `eix-update`: both are read).

## fn tests
A pattern ends a test; the field options (`-s -S -A -C -H -L`) and match options (`-r --regex-case -e -z -b --end`) before it belong to it, and the next test starts afresh. A package must pass every test (the real eix ANDs them unless `-o` is used: `eix -S Programmable -s ^bash-completion`, `eix a b` finds nothing when no name has both). `-I` is a global filter. `-a -o -! ( )`, `-y`, `-f`, `-p`, `-x`, `-v`, `--xml` and the dependency, slot and set tests answer "is not implemented yet".

## fn recommends
`[U]` (upgrade), `[?]` (step back), both as `[U?]` in normal mode, `[I]` otherwise. Rules found by comparing with eix on a copy of the host's installed database:
- a slot with an installed version: its best version newer than the newest installed one is an upgrade, older is a step back;
- when only a testing version is on offer in a slot, that is always a step back, whatever the numbers;
- a slot with no installed version counts as an upgrade when its best version is stable and newer than everything installed;
- an installed slot with no version on offer is a step back and compact shows `-> ??`.
The `->` list is the best version of every slot, stable ones only unless no slot has one.

## fn load_installed
Installed versions come from `ReadDb` (`USE`, `IUSE`, `BUILD_TIME`, `RESTRICT`, `PROPERTIES`, `repository`). The `[?]` after an installed version means its repository is not one of the index's repositories (eix: the overlay of the installed package is unknown).

## Deliberate differences
See `eixview.md`. Also: multiple installed versions share one line in the normal form (as the original) and one per line with `-l`; `--format` knows only `<category> <name> <description> <homepage> <licenses>` and `\n \t`.
