# crates/portage-profile/src/tests/profile_chain.rs

## fn read_parent_lines_strips_trailing_comments_only_at_token_start
- Backlog #1309: pins Portage `grabfile` token semantics (`lib/portage/util/__init__.py:171-200`, pinned `327efffc9`): full-line `#` comments (indented or not) and blank lines are dropped, trailing `# ...` tokens are stripped, and a `#` inside a path token (`../c#d`) is kept literally. Missing `parent` file still yields an empty `Vec`.

## fn read_parent_lines_rejects_parent_files_without_parent_paths
- Backlog #1311: Portage `LocationsManager.py:301-302` checks `grabfile` output (`if not parents: raise ParseError("Empty parent file: ...")`), so zero-byte, whitespace-only, and comment-only `parent` files all produce `Error::EmptyParentFile` (verified with pinned Portage `327efffc9` `bin/emerge`).

## fn profile_chain_visits_shared_and_repeated_parents_per_occurrence
- Backlog #1289: PMS 5.2.1 ("Parents are handled depth first, left to right, with duplicate parent paths being sourced for every time they are encountered") pins the exact post-order directory list `[d, b, d, c, top]` for the diamond `top -> [b, c]` with `b, c -> d`, and `[d, d, top]` for a literal repeated line `../d\n../d` in `top/parent`.

## fn profile_chain_rejects_cycles_instead_of_looping
- Backlog #1289 opposite ("a real parent loop still ends"): pins that a two-node cycle (`a -> b -> a`) and a self-loop (`a -> a`) terminate promptly with `Error::ParentCycle` instead of recursing (Portage dies with `RecursionError`; PMS 5.2.1 leaves behaviour on illegal cycles undefined).
