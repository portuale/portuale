# crates/sestante/src/applets/equery/vis.rs

## fn Vis::load
- Visibility without `portage-profile`: `ARCH` and the incremental `ACCEPT_KEYWORDS` come from `make.defaults` along the `make.profile` chain (`parent` files, `repo:path` lines resolved through the repositories found) and then `make.conf`; `package.accept_keywords` adds per-package words; masks come from the chain's `package.mask` (a `-atom` line cancels the parent's), each repository's `profiles/package.mask`, and the user's; the same three for `package.unmask`.
- Without a profile the architecture is the machine's (`std::env::consts::ARCH`).
- Not looked at: `package.license`, `ACCEPT_LICENSE`, `package.env`, `use.mask`, `REQUIRED_USE`, `/etc/portage/profile`.

## fn Vis::column
- Mask column: first character `M` for a hard mask; second ` ` when the keywords are accepted, `~` when testing and not accepted, `-` when not keyworded for the architecture. Same table as the original's.

## fn select
- Name matching over the tree, shared by `which`, `meta`, `depgraph` and `list -p/-o`: a bare name is exact, an atom with an operator or slot uses the SLOT of the cache, a regex searches `category/name`.
