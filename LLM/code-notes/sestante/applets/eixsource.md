# crates/sestante/src/applets/eixsource.rs
Metadata for ebuilds without a usable cache entry, for `eix-update`.

## fn fill
Entries that are empty or stale (`_md5_` differs from the md5 of the ebuild file, eix's rule) are sourced by running `portuale emerge --regen` on a scratch skeleton of the repositories. Full account, comparison with the host `eix-update` and the traps: `eix_update.md`, section "Sourcing". Warnings go to the applet's stderr writer, not the process stderr.

## fn regen
The ebuilds are copied, never linked (the phase resolves links and would find the real repository); `profiles/categories` is written because `--regen` walks only the listed categories.

## fn portuale_binary (moved)
The locator (`$PORTUALE`, beside the executable, `PATH`) now lives in `applets/common.rs`; `fill` calls it from there and keeps no copy. `crossdev --execute` uses the same function.
