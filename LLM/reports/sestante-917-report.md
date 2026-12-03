# Backlog 917 — sestante `qmerge` plan: owner decision (no code)

Date: 2026-12-03 (date +%F at close-out)
Branch: `sestante/backlog-882-921`
Status: **WITHDRAWN (owner decision 2026-12-03; was: OPEN)**

## Decision

The owner answered "No, non serve": `qmerge` is not wanted in sestante.
`emerge --usepkgonly` already merges binpkgs through the same
`merge_binpkg` code, so an interactive `qmerge` (sets, `best_version`,
`[N/U/D/R/?]` rows, prompt, `-p`/`-s`/`-u`, `-f`/`-F` binhost) would duplicate
a covered path for a live-system write the project does not need.

## Consequences

- No plan written, no code, no tests, no fixtures. Nothing to revert.
- The `qmerge`/`quickpkg` merge-path items (#915, #916, #918, #919, and the
  #859 writers) are unaffected by this decision and stay open.
- Backlog entry 917 is flipped to WITHDRAWN in the close-out commit with this
  one-sentence reason; no new residue number (nothing was started, nothing
  is left behind).
