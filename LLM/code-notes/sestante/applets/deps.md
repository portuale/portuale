# crates/sestante/src/applets/deps.rs
Dependency-string helpers for `qdepends` (#857, S2).

## fn parse (#857)
Whitespace tokens; `( ... )`, `|| (`, `^^ (`, `?? (` and `flag? (` / `!flag? (` open groups. Unbalanced parentheses or a prefix without `(` are errors; `qdepends` then skips that string like the original ("failed to parse depstring").

## fn names (#857)
Does a dependency atom name what a command-line argument names. Uses `portage_dep::parse_atom` for the dependency and `parse_match_atom` / `extended_cp_match` for the argument, so globs and an optional category work. The `Atom` type has a private `full_version`; the version and revision fields are compared directly.
