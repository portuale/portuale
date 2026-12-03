# crates/sestante/src/applets/equery/check.rs
gentoolkit 0.8.2 `equery check`: compare installed files with the package's `CONTENTS` and report missing or changed entries.
## fn problem
Per CONTENTS entry the first problem wins: missing, a directory that is not one (reached through symlinks, so a merged-usr `/bin` passes), a symlink that is not one or has another target, an object whose digest (MD5 for 32 characters, SHA-1 for 40; `Digest3` from qcheck) or whole-second mtime differs. Devices and fifos are only checked for existence.
## fn report
Options `-f/--full-regex`, `-o/--only-failures`. Failures go to stderr as `!!! path reason`; the summary line goes to stdout; a blank line follows each package and one more between queries. No CONFIG_PROTECT handling, so edited config files fail (as the original). Differences: headings are printed with their own package, not all first; exit stays 0 when files fail (as the original), 1 when a query matched nothing.
