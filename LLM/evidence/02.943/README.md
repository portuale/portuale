# 02.943 S0 — gemato `create` equivalence baseline

`before.txt` holds the full outputs (rc + stdout + Manifest bytes, `.gz`
entries decompressed) of the release `sestante` binary
(`MAIN/target/release/sestante`, md5 `33c796ded273ec3719a8a43ac0ba56ee`,
built from the same commit as this worktree) run against replica trees of the
existing test fixture `repo_tree()` in `crates/sestante/tests/gemato.rs:319`.

## Covered `create` paths (same invocations the tests use)

1. `create -p default -H SHA512` — flat top Manifest, DATA lines incl.
   `distfiles/big` (default profile has no IGNORE), no nested Manifests.
2. `create -p ebuild -H "BLAKE2B SHA512"` — nested `Manifest.gz` per dir,
   top Manifest with `IGNORE distfiles/local/lost+found/packages` +
   `MANIFEST <dir>/Manifest.gz` lines; nested entries use `DATA` with
   relative names (`DATA files/p.patch`, `DATA foo-1.ebuild`).
3. `create -p old-ebuild -H "BLAKE2B SHA512"` — plain (uncompressed)
   per-package `Manifest` with `EBUILD`/`MISC`/`AUX` entry types.
4. `create -p ebuild` (default hashes) — same shape as (2).
5. DIST-keeping: pre-seeded `DIST foo-1.tar.xz 7 BLAKE2B aa SHA512 bb` in
   `app/foo/Manifest` survives `create -p ebuild` verbatim; `verify -k`
   afterwards: `15 files checked`, rc 0.
6. `update -p ebuild` after change (ebuild edited, ebuild added, patch
   removed, new package dir): verify-before rc 1 with 5 precise problems
   (unlisted files, missing file, both-hash mismatches); update writes 4,
   leaves 5 unchanged, hashes 9; verify-after rc 0, `17 files checked`.
7. `hash -H SHA512 /dev/null` (`DATA /dev/null 0 SHA512 cf83e...`) and a
   create→create determinism re-run (`md5sum -c` OK → DETERMINISTIC).

## Recorded oracle fact (what S1 needs)

No format surprise: S0 shows the writer's exact bytes per profile
(compressed vs plain, IGNORE set, DATA-vs-typed entries, DIST preservation,
update add/remove semantics). S1's shared-writer switch must reproduce
these bytes exactly; any whitespace/sort/trailing-newline diff fails the
comparison against this file. Gzip members themselves are NOT pinned here
(mtime-sensitive); only decompressed text is.
