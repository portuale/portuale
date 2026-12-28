# crates/portuale/src/pretend/fetch_instructions.rs

## fn show_fetch_instructions
#1422. Rows marked `F` (RESTRICT=fetch, a distfile missing) get `Fetch instructions for <cpv>:` and their own `pkg_nofetch`, after the list and the totals, in every layout. Portage: output.py, `restrict_fetch_list` / `spawn_nofetch`. The phase runs in a temporary build directory that goes away. Not under `--fetchonly`, which prints the instructions when it lists the files. Portage 3.0.84 prints the messages twice (once live, once from the elog summary); portuale once.
