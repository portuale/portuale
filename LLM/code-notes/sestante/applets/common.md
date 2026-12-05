# crates/sestante/src/applets/common.rs
Helpers shared by several applets.

## fn portuale_binary
The `portuale` locator moved here from `eixsource.rs`: `$PORTUALE`, else `portuale` beside this executable (one or two directories up), else `PATH`. `eixsource` and `crossdev --execute` both use it, so there is still one definition of where the binary is.
