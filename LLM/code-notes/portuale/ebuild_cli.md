# crates/portuale/src/ebuild_cli.rs
The pure part of `ebuild`: parsing, `Route`, and the refusals made before any command runs (#863 S1).

## module
- The old all-or-nothing dispatch (`ebuild.rs`, before #863) printed `ebuild: dry run -- ...` and exited 0 as soon as ONE command of a list was not real, so `compile clean` ran nothing. Now the whole list is validated first and every command is real or refused by name.
- Refusal order (plan D9): option (`--version`, unrecognized), missing args, unknown command, refused command (`rpm`, `depend`, `cleanrm`), `config` exclusivity, `--skip-manifest` with `digest`/`manifest`; then, in `ebuild::run`, the unsupported-EAPI refusal, then the gates, then the commands.
- `rpm`: needs `rpmbuild` and a spec file; `package` is the binary path. `depend`: Portage's own `bin/ebuild` cannot run it (`doebuild.py:1134-1138` raises `TypeError`); `emerge --regen` writes metadata. `cleanrm`: portuale refuses it and offers `clean`; Portage's cleanrm clears the `._unmerge_` scratch directory that prerm/postrm/unmerge use (portuale now creates it too, backlog #1360).
- `--version`: Portage prints its version; portuale's ebuild has none to report, so it is refused (rc 1).

## fn gate_applies
- Exemptions from the metadata/REQUIRED_USE gate: `clean cleanrm help digest manifest nofetch`; `fetch`/`fetchall` stay gated. Portage: doebuild.py:1116-1146, 1959-1963.

## fn command_needs_builddir
- Portage: `_doebuild_commands_without_builddir` (doebuild.py:786-795) plus `nofetch`. A separate list from `gate_applies` on purpose.

## fn eapi_gate_applies
- Portage raises `UnsupportedAPIException` in `doebuild_environment` (doebuild.py:599-602, exception.py:228-230; the old comment cited 565-572) for every command that reaches it; `unmerge` stays ungated so a package with a corrupt EAPI can still be removed.

## fn validate_commands
- `config` exclusivity: `bin/ebuild:216-220`. Reason: `config` configures an installed package, so combining it with build phases would run it before the install it needs.

## fn prepend_default_opts
- Applies `EBUILD_DEFAULT_OPTS` before `parse_cli` runs on the result (#949 S1; `ebuild::run` wires it, `--help` is checked after prepending so a variable-held `--help` fires, as Portage's second parse would). Env-unset path is byte-identical: an empty variable returns the argv unchanged.
- The flag decision reads the raw argv only, so a variable-held `--ignore-default-opts` cannot self-suppress; variable-held `--version` is filtered (Portage checks it between its two parses, so it never fires from the variable). Single prepend + single parse, never recursive. Upstream ground: fetched `bin/ebuild` (gentoo/portage master): first `parse_known_args(sys.argv[1:])`, version check, then `parse_known_args(default_opts + sys.argv[1:])` with `shlex.split`.
- No new dependency for the split: `Cargo.toml` is outside this slice's owned files, so the POSIX word-split is inline (`split_default_opts`) instead of the `shlex` crate.
- Beyond-S0 call, pinned by `default_opts_help_inside_variable_fires`: a variable-held `--help`/`-h` fires (checked on the combined argv, as Portage's second parse would); the test mirrors `ebuild::wants_help`.

## fn split_default_opts
- POSIX shell words: blanks separate; single quotes literal; double quotes and backslash escape (`$`, `` ` ``, `"`, `\`, newline stay escaped, other backslashes literal); trailing backslash and unterminated quotes consume the rest (Portage would traceback there; the stray token then fails the normal D9 refusal order instead).
