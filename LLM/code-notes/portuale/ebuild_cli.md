# crates/portuale/src/ebuild_cli.rs
The pure part of `ebuild`: parsing, `Route`, and the refusals made before any command runs (#863 S1).

## module
- The old all-or-nothing dispatch (`ebuild.rs`, before #863) printed `ebuild: dry run -- ...` and exited 0 as soon as ONE command of a list was not real, so `compile clean` ran nothing. Now the whole list is validated first and every command is real or refused by name.
- Refusal order (plan D9): option (`--version`, unrecognized), missing args, unknown command, refused command (`rpm`, `depend`, `cleanrm`), `config` exclusivity, `--skip-manifest` with `digest`/`manifest`; then, in `ebuild::run`, the unsupported-EAPI refusal, then the gates, then the commands.
- `rpm`: needs `rpmbuild` and a spec file; `package` is the binary path. `depend`: Portage's own `bin/ebuild` cannot run it (`doebuild.py:1134-1138` raises `TypeError`); `emerge --regen` writes metadata. `cleanrm`: Portage cleans `._unmerge_` scratch, which portuale's prerm/postrm/unmerge never create.
- `--version`: Portage prints its version; portuale's ebuild has none to report, so it is refused (rc 1).

## fn gate_applies
- Exemptions from the metadata/REQUIRED_USE gate: `clean cleanrm help digest manifest nofetch`; `fetch`/`fetchall` stay gated. Portage: doebuild.py:1116-1146, 1959-1963.

## fn command_needs_builddir
- Portage: `_doebuild_commands_without_builddir` (doebuild.py:786-795) plus `nofetch`. A separate list from `gate_applies` on purpose.

## fn eapi_gate_applies
- Portage raises `UnsupportedAPIException` in `doebuild_environment` (doebuild.py:599-602, exception.py:228-230; the old comment cited 565-572) for every command that reaches it; `unmerge` stays ungated so a package with a corrupt EAPI can still be removed.

## fn validate_commands
- `config` exclusivity: `bin/ebuild:216-220`. Reason: `config` configures an installed package, so combining it with build phases would run it before the install it needs.
