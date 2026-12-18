# crates/portuale/src/pretend/tests/unmerge_parallel.rs
Parallel unmerge integration tests: dependency order, partner concurrency, failure stop, symlink owner wait.

## module
- Portage 3.0.84 1075 `test_depclean_parallel.py` shapes adapted to a scratch
  VDB/root with real saved environments: A/B/C dependent chain, D/E partner
  concurrency, B failure (unwritable payload directory) stopping C and keeping
  B/C installed, and L/M directory-symlink owner ordering leaving no symlink.
