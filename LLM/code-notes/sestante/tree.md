# crates/sestante/src/tree.rs
The package repositories, shared by the applets that look at the tree.

## fn Tree::ebuilds
Best effort, for queries: what cannot be read is left out, noted in `UNREAD`, and `run_with` prints one `<applet>: warning: cannot read <path>: <error>; the answer may be incomplete` per path after the applet (backlog #1148; before it the answer was silently partial). The exit status is the applet's own: none of the query applets has a status for a partial answer. A thread-local because the applets call this from many helpers without the error stream; in-process tests capture it through `run_with`. `ebuilds` must be called on the applet's own thread (it is today), else the note is lost.

## fn Tree::ebuilds_and_unread
For callers that act on what the tree does not name: `emaint --fix world` (removes nothing unless the list is whole) and `emirrordist --delete` (same, and an unreadable `Manifest` counts). Unlike `ebuilds_of_all` it does not require every configured repository to be present.

## fn Tree::ebuilds_of_all
For `eclean-dist` and `eclean-pkg` (#1146, charter property 5): an unreadable tree must not make files look
unwanted. Refused: a `repos.conf` section with no location, a location that cannot be listed or holds only
hidden entries (an unmounted mount point), one that `find_repos` drops (nonexistent directory, or a
`repo_name` that differs from the section name), and any repository, category or package directory that
cannot be listed or an entry that cannot be stat'ed (dangling link). `profiles`, `metadata`, `eclass`,
`distfiles`, `packages` and `lost+found` at a repository root are not looked at. `eclean-pkg` is included:
without `-d` it keeps binary packages by the tree's ebuilds. `-d` of `eclean-pkg` reads no tree.
