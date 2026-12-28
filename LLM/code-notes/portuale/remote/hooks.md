# crates/portuale/src/remote/hooks.rs

## module
#1453. A client phase ignored the user's hooks: `/etc/portage/bashrc`, `/etc/portage/env/<category>/<name>` and the profiles' `profile.bashrc`/`package.bashrc`. The server picks the files a local run would source (`phase_hook_files`) from the configuration the plan used, so a config placed on the client gives the client's own hooks. Only these files are shipped; a file one of them sources by absolute path must exist on the client.
Layout below the hook directory: `etc/portage/…` as in a configuration root, and `profile/NNNN` for the profile files, whose names keep the order.

## fn HookSource::files_for
A hook file that exists but cannot be read is an error: a skipped hook could be the one that keeps the package working.

## const HOOK_ENV_SH
`PORTAGE_BASHRC`, `PM_EBUILD_HOOK_DIR` and `PORTAGE_BASHRC_FILES` are set in the shell that starts `ebuild.sh`, because the filter of the saved environment drops them.

## fn ship_removal_hooks
The directory comes from `mktemp -d` below the client's work directory, and the unmerge script removes it on exit.

## fn shipped_hook_config
`unmerge_phases_to_run` starts a phase only when the ebuild or a hook file mentions it, and reads the profile hooks from a `Config`; the client's helper has none, so the shipped names stand in.
