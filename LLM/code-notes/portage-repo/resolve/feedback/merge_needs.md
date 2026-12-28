# crates/portage-repo/src/resolve/feedback/merge_needs.rs

## fn unmet_merge (#1459)
The last check of a plan that is about to succeed. Random trees with USE dependencies gave about 2% unsound plans: the slot-conflict steps drop one of two instances that differ only by a flag, and the package that needed the dropped one was built without it. Many steps lead there (direct solve, installed keepers, complete mode, `:=` rebuilds), so the end of the plan is checked once instead of each step. It reads what the walk read (`GraphEntry::dep_input`), and looks at one package name at a time, so an `||` group with another arm never refuses.
Not checked: `--nodeps`, `--onlydeps`, `--fetchonly`, `--buildpkgonly`, `--root-deps` on one root, a plan that already asks for configuration changes, and a dependency on a package with a temporary cycle-breaking build (charter 2a: that build need not meet other packages' `[flag]`).
In `resolve_with_held_pins` a follower whose plan fails this check, or needs a USE change, is not a way out: the provider is held instead, and the slot-conflict report names the flag to change.

## fn unmet_merge, two roots (#1159)
`BDEPEND`, `DEPEND` and `IDEPEND` are looked up in the running root (as `dep_child_root`), the rest in the row's own root.
