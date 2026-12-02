---
name: portuale-fixtures-and-captures
description: Use when adding a fixture ebuild, trusting a green or red contract-suite result, blessing corpus drift, speeding up a slow test, or comparing a portuale run with a Portage probe and the two disagree. Lists the traps that made a green test meaningless or a drift look like a regression.
---

# Fixtures and captures: traps that fooled earlier work

`portuale-tests-harness` says how the suite is organised; this skill is the list
of ways it has lied.

## Fixtures

- **Every ebuild fixture needs a real md5-cache entry.** A committed
  `metadata/md5-cache` entry carries the real md5 of its ebuild; the old
  31-zero placeholder is stale for Portage. Guard:
  `test_committed_fixture_md5_cache_entries_match_their_ebuilds` in pmtest
  `tests/test_fixture_caches.py`; audit with `scripts/md5_cache_audit.py`.
  Generate entries with `egencache --update` in the test container, not with
  portuale.
- **Two `_eclasses_` formats.** The repo's pregenerated cache stores pairs
  (`name<TAB>md5`); the writable depcachedir stores triples
  (`name<TAB>path<TAB>md5`). A pair-only parser rejects every valid depcache
  entry that inherits an eclass.
- **Validate the raw file text**, not the parsed map: dependency strings are
  rewritten on read.
- **A fixture must isolate the new behaviour.** If the test passes without it,
  it proves nothing. The fixture profile sets `USE="foo"` in
  `profiles/base/make.defaults`: mirror it in a ResolverPlayground
  `make.conf`, or the playground shows the mirror image of the container.

## Reading a suite result

- **Pretend tests have polluted `fixtures/`** before: a real merge into the
  shared fixture root left `world` modified and filled `var/db/pkg` entries, so
  later tests saw "reinstall". Before trusting a result, `git status fixtures/`;
  `git clean -fdq fixtures/ && git checkout fixtures/` if dirty. Compare
  failing test **names** against a clean `main` run, never counts: a branch run
  on dirty fixtures once showed 75 failures that were not regressions.
- **Unrelated failures after several suite runs** are inode exhaustion until
  `df -i /tmp` says otherwise (`portuale-host-environment`).
- **A green test that compares two runs proves nothing if both fail alike.**
  `test_metamorphic.py` passed for a long time because `shutil.copytree`
  without `symlinks=True` broke `make.profile`, so both runs printed the same
  error. When shrinking or trusting a slow test: assert the runs' return code,
  then mutate the transform and watch the test fail.
- **A lint test that scans zero files** passes vacuously.

## Corpus drift and the matcher

- Drift on a test you did not touch is first a matcher or harness suspicion.
  Replay both invocations by hand, outside pytest, and compare with the stored
  entry **before** `PORTUALE_CORPUS_BLESS=1`. Blessing a wrong drift
  permanently corrupts the corpus.
- The corpus matcher once always matched the *first* entry with equal args and
  env, so two calls in one test with identical args collapsed onto entry `#0`.
  Calls are now matched per identical args+env by occurrence index. Suspect the
  matcher when two calls of one test share args.
- A bless rides in pmtest's own commit, after you have read the drift.

## Comparing with Portage

- **Same effective options on both sides.** This host's `emerge` runs with
  `--getbinpkg=y` from `EMERGE_DEFAULT_OPTS`, which implies `--usepkg`, so
  `bdeps` is not enabled and Portage **ignores built packages' DEPEND and
  BDEPEND**. With `--ignore-default-opts` it does update them. Probe both
  binaries with identical options (pass `--ignore-default-opts` to both, or
  confirm portuale applied the defaults) before filing a divergence. Two
  backlog entries came from this mismatch, one of them withdrawn.
- **Check the oracle's binhost cache** (package counts in its `Packages`) before
  trusting a capture: a bad cache hides a whole binrepo from Portage.
- **ResolverPlayground recipe** (`3rdparty/portage`): copy
  `lib/portage/tests/.gnupg` to a scratch dir, `chmod 700`, export
  `PORTAGE_GNUPGHOME=<copy>` and `PATH=$PWD/bin:$PATH`,
  `sys.path.insert(0, "lib")`, then
  `ResolverPlayground(ebuilds=..., user_config={"make.conf": ('USE="foo"',)}, debug=True)`;
  `pg.run(atoms, options=...)` returns `.depgraph` (call `display_problems()`,
  read `_dynamic_config`). Afterwards
  `gpgconf --homedir <copy> --kill all`. It matches the container byte for byte
  when `USE="foo"` is mirrored, but committed evidence still comes from the
  fixture-oracle bed.
