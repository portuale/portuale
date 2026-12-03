# crates/sestante/src/applets/equery/belongs.rs
gentoolkit 0.8.2 `equery belongs`: which installed packages own a file, with regex and early-out forms.
## fn run
Options `-f/--full-regex`, `-e/--early-out`, `-n/--name-only`, `-h/--help`.
`--earlyout` is accepted as `--early-out` without the original's deprecation
warning. The original's `-h` demands an argument (a `h:` getopt quirk); here
`-h` prints usage like `--help`.
Exit 0 on a hit, 1 on none, 2 on usage or I/O error.

## fn matcher
Plain queries: `./x` and `../x` become absolute against the current directory, slashes are squeezed.
A query starting with `/` matches the whole path (and its real path inside `--root`); any other query
matches as a path suffix after a `/`. Regex queries are OR-joined.
Intentional difference: a regex is searched anywhere in the path. gentoolkit anchors it unless it
contains `|`, so `bin/gsed$` finds nothing there.

## fn candidates
An exact-path query asks `ReadDb::owners` for the packages and reads only their `CONTENTS`;
everything else scans every installed package. Packages are sorted by category, name, version;
files keep `CONTENTS` order.

## fn row
Verbose: `cpv (path -> target)`; quiet: bare `cpv`, or `cp` with `-n`. One row per matching line,
no dedupe, like gentoolkit. The header ` * Searching for q1,q2 ...` has no trailing space
(gentoolkit has one). `./sed` from the current directory is resolved properly; gentoolkit
finds nothing for it on the host.
