# #1021 S0 — what `mrg --pretend --remote-*` does today

Capture: `sh LLM/evidence/02.1021/capture.sh <outdir>` (repo root, after
`cargo build --release`); output kept in `captures/`, provenance in
`captures/provenance.txt`. Scenario = `remote/tests/client_binary.rs`
`s8_pretend_installs_nothing` (local transport, one binary `dev-libs/binpkgrmpkg-1.0`
on a `file://` binhost), run as pretend and as a real run. Non-root, scratch
`ROOT`; the real runs merge into that scratch root only.

| Case | Command shape | rc | What it shows |
|---|---|---|---|
| A | `--pretend --getbinpkgonly`, binary atom | 0 | Plain local pretend rows. No `Remote preflight` line, nothing in `--remote-portuale-dir`. |
| B | same, no `--pretend` | 0 | `>>> Remote preflight localtest: ok`, `install-bin 0` (client binary installed), per-unit phases, `Remote summary`. |
| C / D | source-only atom `dev-libs/abk0a`, with `--getbinpkgonly` | 1 / 1 | Same error `there are no binary packages to satisfy` both ways: `--getbinpkgonly` already rejects it in the resolver, pretend or not. |
| E | `--pretend`, no `--getbinpkgonly`, source-only atom | 0 | Prints `[ebuild     U  ] dev-libs/abk0a-3`: a row the remote run cannot ship. |
| F | same, no `--pretend` | 2 | `mrg: remote execution requires --getbinpkgonly (no source build on client)`. |
| G | `--pretend`, server config without `binrepos.conf`, binary atom | 1 | `no binary packages to satisfy "dev-libs/binpkgrmpkg"`: the preview resolves against the server's config. |
| H | same, no `--pretend` | 0 | Merges: the real run pulls and resolves with the client's config (the binhost lives only there). |

Findings:

- The premise holds, in two forms. E/F: the preview prints a plan the real run refuses (exit 2). G/H: the
  preview can fail or differ because it never sees the client's `binrepos.conf`/USE/keywords.
- With `--getbinpkgonly` given (A, C) the preview of a source-only atom already fails like the real run,
  so the user-visible gap is mostly config placement, the missing `--getbinpkgonly` check, and the gates
  (preflight, ledger, vdb shadow), none of which pretend runs.
- Pretend does write a local binhost index cache under the scratch root
  (`root/var/cache/edb/binhost/...Packages`, case A). That is the server-side `--getbinpkg` refresh
  Portage does for `--pretend` too; S2 must not treat it as a client mutation.
- Files touched under the scratch root (each case starts from a fresh `root`): the two real merges (B, H) write 20
  files (VDB entry, counter, ledger, binhost index); the pretend runs write at most the binhost index (A, C).
- Harness traps found while capturing: the fixture `Packages` entry needs `MD5`/`SHA1` for a real run (the
  hermetic pretend test never needed them); a real run needs a writable binrepo `location`; the client
  binary dir and the scratch root must be reset between runs or `install-bin` and an installed package leak across cases.
- Not captured: preflight failure and ledger mismatch under `--pretend` (nothing to capture: they never run
  today). S3 pins them.
