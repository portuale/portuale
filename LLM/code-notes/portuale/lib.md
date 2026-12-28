# crates/portuale/src/lib.rs
The multicall dispatch: run set-up shared by every applet.

## fn set_default_umask
- #1471. Portage: `lib/_emerge/main.py`, `emerge_main` (`os.umask(0o22)`), and `lib/portage/_legacy_globals.py` for the other tools. Without it a run from a `umask 077` shell left the VDB entry, `world` and a new `/etc` readable by root alone.
- `__helper` runs before it: a helper is a child of a phase and must keep the umask the ebuild set.
- Set for every applet (`vdb` converts write the database too). The demoted phase child still sets its own (`ebuild_phases/commands.rs`).
- A file or directory that already exists keeps its mode; there is no repair code.
- A private file or directory asks for its own mode: nothing may rely on the caller's umask.
