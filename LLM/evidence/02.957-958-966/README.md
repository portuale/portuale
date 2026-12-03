# 02.957-958-966 S0 — capture only (no product code)

Status: done 2026-12-03. Branch `backlog/957-958-966` in both repositories.

## Provenance (recorded first)

| item | value |
|---|---|
| product binary | `/home/vivo/repo/PORTUALE/portuale/target/release/portuale` |
| binary mtime | `2026-12-03 22:21:28.197453876 +0000` |
| binary size | `31 187 648` bytes |
| binary sha256 | `0136bc96ba0ae860500cf181ced9548d7ef0abbdbc22a7d3c5b1ff3ec60b673d` |
| portuale branch / HEAD | `backlog/957-958-966` / `89ac28efd8c92a49f78c132ecace586f58f84811` |
| pmtest branch / HEAD | `backlog/957-958-966` / `fbee71f2bf93bc6e9052460671d97d7ace1a869a` |
| host user / date | uid 1000 (`vivo`) / `2026-12-03T22:24:34Z` |

The binary was rebuilt from this HEAD with `cargo build --release`
(`Finished release profile [optimized] target(s) in 57.75s`) before the
captures: the pre-existing binary was mtime `21:29:30`, older than the HEAD
commit (`22:17:05`). No source was modified.

Scratch trees live under `/tmp/opencode/957-s0/` and are not committed; the
package files needed to rebuild them are in `captures/scratch/`. The census
script is a throwaway `python3 -I` file kept at `/tmp/opencode/957-s0/census.py`
and is not committed; only its result (`captures/census.out`) and the product
cross-check are recorded here.

## Results

1. **#957 pretend exposure — premise holds.**
   `pkg_pretend` *does* run for a tree whose `.ebuild` fails the Manifest
   size/hash check; the GLEP 74 refusal comes afterwards, on both the plain
   merge and `--buildpkgonly`. The marker file exists after each run and the
   error names the file. Full traces: `pretend-exposure.md` and
   `captures/{merge,buildpkgonly}.{out,err}`.
2. **#957 census — no unintended failing thick package dir.**
   Every repository under `../pmtest/fixtures` is thin except the dedicated
   `thickmanifest`; of its three packages the control passes and the two
   02.947 negative controls fail exactly as designed (`metadata.xml` unlisted,
   `files/extra.patch` unlisted). Nothing to repair. Full table:
   `census.md`, raw output `captures/census.out`, product cross-check
   `captures/census-product-crosscheck.txt`.
