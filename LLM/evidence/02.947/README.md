# 02.947 S0 — strict Manifest verification per entry class

Method (2026-12-01, host Portage 3.0.83): thick scratch repo `repo947`
(`repo-name = repo947`, one EAPI 8 ebuild + `files/p.patch` (AUX) +
`metadata.xml` (MISC) + a DIST file present in scratch DISTDIR). Baseline
Manifest via host `ebuild digest` (`baseline.Manifest.txt`). Four independent
copies, each minus one entry class; command `ebuild <ebuild> setup` with
default host FEATURES (strict on — `host-features-default.txt`) on SCRATCH
DISTDIR/TMPDIR. Non-strict contrasts use incremental `FEATURES="-strict"`
(env FEATURES MERGES with make.conf — a full replacement list without a
`-strict` token does NOT disable strict; probed via `emerge --info`).

## Results (message + rc; full transcripts in this dir)

| variant (strict)       | rc | message |
|------------------------|----|---------|
| missing EBUILD entry   | 1  | ` * Missing digest for '<abspath-to-ebuild>'` (EOutput eerror, stderr) |
| missing AUX entry (file on disk) | 1 | `!!! A file is not listed in the Manifest: '<pkgdir>/files/p.patch'` |
| missing MISC entry (`metadata.xml` on disk) | 0 | NO complaint — phase runs clean |
| missing DIST entry (file in DISTDIR) | 1 | `!!! Fetched file: s-evidence-1.0.tar.gz VERIFY FAILED!` / `!!! Reason: Insufficient data for checksum verification` / `!!! Got: (empty)` / `!!! Expected: BLAKE2B BLAKE2S MD5 RMD160 SHA1 SHA256 SHA3_256 SHA3_512 SHA512 WHIRLPOOL` |

Non-strict (`FEATURES="-strict"`): noEBUILD and noAUX both rc 0 with the
same text as warnings (`!!! A file is not listed in the Manifest: ...` from
digestcheck's pkgdir/filesdir walks); noDIST still rc 1 with the identical
fetch failure (fetch path ignores strict).

## Recorded oracle fact: the EXACT predicate (what S1 needs)

Missing-entry failures are **presence** failures, but presence is only half
the predicate — when the entry EXISTS, Portage fully re-verifies content:

1. **Pre-check** (`doebuild.py:1001-1040`, strict + thick + not
   digest/manifest/help): `mf.checkFileHashes("EBUILD", basename)` —
   a missing entry raises **KeyError on the dict lookup** (no hashing
   attempted) → `Missing digest for '<myebuild>'`, doebuild returns 1.
2. **`digestcheck`** (`digestcheck.py`, always runs for porttree):
   - strict block: `checkTypeHashes` for EBUILD/AUX/MISC **present** entries
     (a class with zero entries is skipped: `if mf.fhashdict.get("AUX")` —
     hence no `checking auxfile` line in the noAUX run);
   - per-SRC_URI-file loop (unconditional): `mf.findFile(f)` None →
     `Missing digest` — unreachable for DIST in practice because...
3. **Fetch runs BEFORE digestcheck** (`doebuild.py:1400-1449`): with the DIST
   entry deleted, `dist_digests` is empty → `fetch.py:1235-1248` finds no
   verifiable hash type → `VERIFY FAILED / Insufficient data` (`Expected:` =
   all `get_valid_checksum_keys()`), rc 1, in strict AND non-strict.
4. **No walk covers MISC files on disk**: only `files/` is walked
   (`digestcheck.py:137-167`). A `metadata.xml` with no entry is silently
   fine (rc 0) even under strict — S1 must NOT invent a MISC-missing error.
5. **`checkFileHashes`** (`manifest.py:669-689`): entry present →
   `verify_all` full content re-hash (`DigestException` on mismatch,
   `FileNotFound` when the listed file is gone); entry missing → KeyError.
   So S1's `check_tree_digests` must implement **presence (KeyError→fail)
   + full re-hash (mismatch→fail)** exactly — not presence-only.
