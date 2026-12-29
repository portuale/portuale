# crates/portuale/src/log_dirs.rs

## fn create_log_dirs
#1481. Portage makes a missing log directory 02770, group `portage`, and leaves an existing one alone (`prepare_build_dirs.py`, `prepare_build_dirs`; `elog/mod_save.py` and `mod_save_summary.py`, `process`). Subdirectories take the group and `02070` bits (`_ensure_log_subdirs`), so under umask 022 `elog` is 02775 below a 02770 parent (probed 2026-12-29).

Two differences:
- Without the portage group (unknown group, or a user who is not a member) the new directory is 02700. Portage sets 02770 whatever group the directory got, which would let that group write to the logs.
- Portage also adds the group bits to subdirectories that already exist and can change the owner of an existing log directory to `portage`; portuale touches only what it creates.
