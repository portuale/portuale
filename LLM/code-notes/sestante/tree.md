# crates/sestante/src/tree.rs
The package repositories, shared by the applets that look at the tree.

## fn Tree::ebuilds
Best effort: what cannot be read is silently left out. Right for queries only.

## fn Tree::ebuilds_of_all
For `eclean-dist` and `eclean-pkg` (#1146, charter property 5): an unreadable tree must not make files look
unwanted. Refused: a `repos.conf` section with no location, a location that cannot be listed or holds only
hidden entries (an unmounted mount point), one that `find_repos` drops (nonexistent directory, or a
`repo_name` that differs from the section name), and any repository, category or package directory that
cannot be listed or an entry that cannot be stat'ed (dangling link). `profiles`, `metadata`, `eclass`,
`distfiles`, `packages` and `lost+found` at a repository root are not looked at. `eclean-pkg` is included:
without `-d` it keeps binary packages by the tree's ebuilds. `-d` of `eclean-pkg` reads no tree.
