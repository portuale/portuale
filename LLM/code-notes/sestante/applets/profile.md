# crates/sestante/src/applets/profile.rs
`profile show|list|set` (#1120; ponte request P36). Behaviour source, read only:
`/usr/share/eselect/modules/profile.eselect` and `arch()` of `/usr/share/eselect/libs/package-manager.bash`.
On the dev host `show` and `list` (also `--brief`) were byte-identical to `eselect --colour=no` (2026-12-23).

## fn run
`PORTAGE_CONFIGROOT` (non-empty) wins over `--root`/`ROOT` for the link and `repos.conf`, as in eselect.
`--brief` may stand anywhere. No colour. `--json` is sestante's own. Errors exit 2 (eselect: 1).

## fn repos
eselect puts `ROOT` in front of what `portageq get_repo_path` says; so does this, for absolute locations.
The name is `profiles/repo_name`, else the section; `layout.conf` `repo-name` is not read (the other
sestante applets drop such a repository through `find_repos`).

## fn arch
eselect asks `portageq envvar ARCH`; here the last `ARCH` of the selected profile's `make.defaults`
chain. `make.conf` and the environment are not looked at. The fallback by architecture only when
`ROOT` is `/`, as `arch()` does with `HOSTTYPE`.

## fn set
`--force` skips the architecture check only. Unlike eselect, a target with `..` or a leading `/` is
refused even with `--force`.

## fn replace_link
eselect removes the link and then runs `ln -s`; a rename over it leaves no moment without
`make.profile` (charter property 5).
