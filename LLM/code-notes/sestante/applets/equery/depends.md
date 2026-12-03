# crates/sestante/src/applets/equery/depends.rs
gentoolkit 0.8.2 `equery depends`: which installed packages depend on a name, read from their dependency fields.
## fn run
Options: `-D/--indirect`, `--depth=N` (needs `-D`; 0 or absent = no limit), `-F`. `-d/--direct` is accepted and ignored (the original keeps it in the opts as a legacy no-op). `-a` needs the tree and answers "not implemented yet" (exit 2). A non-numeric `--depth` is exit 2.
Differences from gentoolkit 0.8.2: the original reads dependencies from the tree first, so it shows unreduced `!build ?` / `test ?` conditions and unions of USE-flagged atoms; we read only the VDB fields, which hold the already reduced strings, so those conditions and some atoms (`:0/0=` slot operators appear, tree atoms do not) differ. Exit is 1 when nothing depends on the query (the original is always 0). The heading ` * These packages depend on X:` goes to stderr (as the original). `-F` rows carry no indent and `$location` is always `I--`, `$mask` blank; `$keywords`/`$repo` come from the VDB.

## fn search
Direct dependents are listed sorted by category, name, version; with `-D` each one is searched once for its own dependents (by `category/name`), rows still repeat. Continuation rows for more matching atoms of one package line up under the first `(`.
