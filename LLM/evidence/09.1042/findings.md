# #1042 lane B0 findings (2026-12-13, portuale 4272f4cf, release build of the worktree)

## Verdict: (c) the premise does not hold on this host. Nothing rebuilds, and Portage prints the same row as portuale. NEEDS_CONTEXT.

No fixture was tuned to force a result.

## What the host really has (the plan's premise was wrong in one detail)

- `grep -rlE 'dev-lang/go:=' /.gentoo/repos/gentoo` finds ONE ebuild, `app-admin/mongo-tools-100.9.4`. Everything else
  gets go through `go-module.eclass`, which sets only `BDEPEND=">=dev-lang/go-1.24.11:="`.
- The host VDB DOES hold about 20 installed consumers, all with the binding in BDEPEND only, e.g.
  `app-admin/mongo-tools-100.9.4/BDEPEND = dev-lang/go:0/1.27.1=`, `app-containers/runc-1.4.3/BDEPEND = ... >=dev-lang/go-1.24.11:0/1.27.1= ...`.
  No consumer has the binding in RDEPEND or DEPEND, so a consumer would only rebuild through a build-time slot-op.
- go 1.27.1 -> 1.27.3 is a sub-slot change (`0/1.27.1` -> `0/1.27.3`), so the host is a real case of the shape
  (tree tops out at 1.27.3).

## Runs (all pretend, read-only; the real /var/db/pkg was never written)

1. Host root, no deep, both PMs (`s0-probe-hostroot-nodeep.log`, `s0-portage-hostroot-nodeep.log.gz`):
   - portuale: `PORTUALE_BT_TRACE=1 target/release/portuale emerge --pretend --verbose --update dev-lang/go --debug`
     `[binary    gU  ] dev-lang/go-1.27.3-1:0/1.27.3::gentoo [1.27.1:0/1.27.1::gentoo] ... 45170 KiB`, `Total: 1 package`,
     `BT-RESULT slot_operator_replaced 0 []`, `BT-RESULT abi_rebuilds 0 []`.
   - Portage: `emerge -pvu dev-lang/go --debug`: the same row, `[binary    gU  ] dev-lang/go-1.27.3-1 ...`, `Total: 1 package`,
     no `backtrack:` line, no "causing rebuilds" block. Identical to portuale.
2. Scratch root (`$SCRATCH/root`, scratchpad dir) holding VDB copies of go-1.27.1, mongo-tools, runc, go-md2man
   (`s0-probe.log`): `ROOT=$SCRATCH/root PORTUALE_BT_TRACE=1 target/release/portuale emerge --pretend --verbose --update --deep dev-lang/go --debug`
   - rows: `[ebuild U ] dev-lang/go-1.27.3 [1.27.1]` twice (one for BROOT `/`, one `to $SCRATCH/root`), no consumer row,
     `BT-RESULT slot_operator_replaced 0 []`, `BT-RESULT abi_rebuilds 0 []`.
   - Portage on the same root (`ROOT=$SCRATCH/root emerge -pvuD dev-lang/go --debug`, `s0-portage.log.gz`) cannot finish:
     it resolves BDEPEND against the host `/` and ends with masked-package errors (openssl-4). Not comparable.
3. Host root with `--update --deep` (`s0-probe-hostroot.log.gz`, `s0-portage-hostroot-deep.log`): both PMs fail on this
   host's wider state. portuale ends in the blocker error (qtdeclarative/qtsvg conflicts), prints no `BT-RESULT`;
   Portage ends `backtrack: 20/20` with "All ebuilds that could satisfy >=dev-libs/openssl-3.0.0:0/4= have been masked".
   Nothing about `go` can be read from these two.

## Reading

- A scratch ROOT cannot model the real case faithfully: the consumers' binding is BDEPEND, which is resolved against
  BROOT (`/`), not against the scratch ROOT, hence the double go row and the host's unrelated state leaking in.
- With BDEPEND-only consumers on this host, Portage itself does not rebuild them and does not add `r`. So the premise of
  #1042 ("go gets `rU` because many `go:=` consumers rebuild") is not reproduced here. The 2026-12-10 fs-test run had
  go 1.27.4 -> 1.27.5 and a Portage `backtrack: 3/20`; whatever put go into Portage's replace set there is not visible
  on this host (different installed state, binary vs ebuild candidates, or RDEPEND/DEPEND bindings in the installed set).
- Neither (a) nor (b) is observed. portuale == Portage on the host's own case: `U`, no rebuild.

## Limits

- Tree has no 1.27.4/1.27.5; the 2026-12-10 `/Portuale` run is not on this host.
- `--root` is not an option; the root is `ROOT=` in the environment (as Portage).
- No sudo needed. `/var/tmp` was 14% used; logs: about 12 MB gzipped (the raw `--debug` logs were 70-80 MB each).
- Next step (needs an owner call): either find the 2026-12-10 installed state (consumers with RDEPEND/DEPEND `go:=`) or
  build a fixture with a RDEPEND `:=` consumer (the shape of pmtest `slotoperatorpkg` / `p589b`), which tests the
  fixture-level case that #1041 already pins.
