# What sestante does and does not do

`sestante` is the crate of Gentoo helper tools (the `portage-utils`, `gentoolkit`,
`eix`, `emaint` family) built next to portuale. This page says where its
perimeter is. The per-tool triage, with the reasons, is
`LLM/09.861-sestante-heavy-tools-triage.opus.md`; the owner's decisions below are
dated, and a later decision wins.

## Rules

- **Query applets are read-only**, and a test proves it. They never write to the
  system.
- **A tool whose main purpose is to change the system may write** (`emaint`,
  `quickpkg`, `etc-update`, `eclean`, `euse -E/-D/-P`, `ekeyword`, `ebump`,
  `qcheck -u`; owner, 2026-11-29). Each is its own item with its own plan and the
  merge-path safety review. It goes through the VDB write interface, never by
  hand-written files, and defaults to a dry run where the original has one.
- Tools worth reading for behaviour are read from their source; their code is not
  copied (GPL).

## In and out

| Tool | Decision (owner, 2026-11-30) |
|---|---|
| `env-update` | In. sestante has its own implementation (`/etc/env.d` to `profile.env`, `ld.so.conf`, the ldconfig run). It rewrites a file only when the content changes. |
| `eselect profile` | In, as the `profile` applet (owner, 2026-12-07): `show`, `list`, `set`. No other eselect module. |
| `freeze` | In, sestante's own (owner, 2026-12-31). Reads the installed packages and writes `package.*` files below `--output` only. See [`sestante-freeze.md`](sestante-freeze.md). |
| `overlay-prune` | In, sestante's own (owner, 2026-12-31). Deletes only in the secondary repository, and only with `--delete` or `--ask`. See [`sestante-overlay-prune.md`](sestante-overlay-prune.md). |
| `ebuild` | Out. It belongs to portuale (`crates/portuale/src/ebuild.rs`). |
| `eselect` | Out apart from `profile`: depends on bash and is very modular. |
| `/etc/make.*` (legacy files) | Out. `/etc/portage/make.conf` is not out of scope. |
| `catalyst`, `crossdev`, `emirrordist`, `mirrorselect` | In, low priority. Start with the read-only or dry-run subset; writes only with an explicit flag. `crossdev` prints the plan by default; `--execute` builds the cross toolchain into a given root by calling `portuale` (a live `/` needs an extra flag), `--clean` removes it, `--check` reports its health and `--spec` reads a toolchain spec file. |

## Where things are decided

A new tool or a change of perimeter is a backlog item with a plan
(`LLM/09.86*-sestante-*.opus.md`). Tests for sestante live in
`crates/sestante/tests`, not in pmtest.
