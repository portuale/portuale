# 02.948 S0 — `FEATURES=digest` runs `digestgen` before the phase

Method (2026-12-01, host Portage 3.0.83): thick scratch repo `repo948`,
baseline Manifest via host `ebuild digest` (`baseline.Manifest.txt`). Three
independent copies; command `FEATURES=digest ebuild <ebuild> setup`
(`digest` merges incrementally over default host FEATURES — strict and
`assume-digests` stay on) plus the plan's literal `compile` once. SCRATCH
DISTDIR/TMPDIR; host `/etc/portage` untouched. (Note: this sandbox HAS
network; the stale-DIST case triggered a real refetch attempt with 404s —
an honest oracle transcript, kept verbatim.)

## Files in this dir

- `stale-dist-setup.txt` — distfile bytes changed, size kept (17): rc 1,
  Manifest byte-identical after.
- `stale-ebuild-setup.txt` — ebuild 175 → 191 bytes: rc 0, EBUILD line
  refreshed (new size + hashes quoted before/after at the end of the file).
- `new-aux-setup.txt` — new `files/new.patch`, no entry: rc 0, `AUX
  new.patch 15 ...` added.
- `new-aux-compile.txt` — plan's literal `compile` on the now-complete
  tree: digestgen hook fires again (`>>> Creating Manifest`), digestcheck
  passes, then the UNPACK phase fails (rc 1) because the scratch distfile
  is not a real tarball — a phase failure, NOT a Manifest failure.

## Recorded oracle fact: WRITE (refresh), not verify-only (what S1 needs)

`FEATURES=digest` calls `digestgen()` unconditionally before the phase
(`doebuild.py:1463-1466`; return value ignored) and then continues through
`digestcheck` to the phase:

- **Tree files (EBUILD/AUX/MISC) are recomputed from disk**: a changed
  ebuild and a new AUX file both get fresh entries written (Manifest diff
  in the files above). New files are picked up; changed ones refreshed.
- **DIST entries are kept under `assume-digests`** (default on):
  `mf.create(assumeDistHashesSometimes=True, assumeDistHashesAlways=...)`
  (`digestgen.py` → `manifest.py:476-563`): same-size content change is
  ASSUMED, so `FEATURES=digest` does NOT repair a stale DIST entry — the
  Manifest stays byte-identical and the failure surfaces later at fetch
  (`fetch.py:1235-1248`, "Insufficient data..."), exactly as the
  stale-DIST transcript shows (including the refetch attempt and the
  `._checksum_failure_` rename).
- **Hook output**: digestgen always prints `>>> Creating Manifest for
  <pkgdir>` even when the rewrite is a no-op (atomic-write skip inside
  `Manifest.write`, `manifest.py:292-348`); the line is therefore NOT proof
  of a change — S1 tests must diff bytes/mtime, not grep output.
