# crates/sestante/src/applets/equery/vis.rs
gentoolkit 0.8.2 visibility rules: keywords against `ACCEPT_KEYWORDS`, `package.mask`, and the matching of tree ebuilds by name.
## fn Vis::load
- Visibility from `portage_profile::resolve_config` (through `useflags::profile_config`): `ARCH` is the config's scalar, `ACCEPT_KEYWORDS` its incremental set (make.conf sourced as shell, `${ARCH}`, env), `package.accept_keywords` its per-package lines (a bare atom already means `~arch`, a `-tok` takes a keyword away), and the masks are `package.mask`/`package.unmask` as the crate stacks them: repository files (`atom::repo` limits an entry to that repository), every profile level, the user profile and `/etc/portage/package.mask`.
- Without a profile the architecture is the machine's (`std::env::consts::ARCH`) and the accepted set is that architecture.
- The keyword rule in `Vis::accepts` is the Portage rule (`**`, `*`, `~*`, profile `package.keywords` amending the ebuild's keywords). `Vis::accepts` calls `portage_repo::keywords_accepted` and `effective_keywords` (made public for this); `is_visible` is not used because it needs a whole `Candidate` and also checks licences, and `equery which` shows only the mask and keyword half. The candidate string is `cat/pf:slot/sub::repo`, so `package.accept_keywords` atoms with a slot or repository match.
- The mask comment comes from `masking_file_comment`, looked up only for the entry that matched (reading it for every entry would read the whole tree's `package.mask` each run).
- Not looked at: `package.license`, `ACCEPT_LICENSE`, `package.env`, `REQUIRED_USE`.

## fn Vis::column
- Mask column: first character `M` for a hard mask; second ` ` when the keywords are accepted, `~` when testing and not accepted, `-` when not keyworded for the architecture. Same table as the original's.

## fn select
- Name matching over the tree, shared by `which`, `meta`, `depgraph` and `list -p/-o`: a bare name is exact, an atom with an operator or slot uses the SLOT of the cache, a regex searches `category/name`.
