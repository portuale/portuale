# crates/sestante/src/applets/eread.rs
`eread` and the shared elog scanner `elog.rs`. Nothing writes: no prompt, no delete (the original pages the file and offers to delete it; here it only prints).

## fn run
- No argument: numbered list, newest first (file-name timestamp, then name); `summary.log` is last. A number is 1-based into that list; anything else is a path. Exit 0 shown, 1 no elog files at all, 2 usage or bad number.
- The directory is `<PORTAGE_LOGDIR>/elog` under `--root` (default `var/log/portage`). Names are `category:pf:YYYYMMDD-HHMMSS.log`; the `split-elog` layout (`elog/<category>/<pf>:<stamp>.log`) is read too.
- The original's file format has `CLASS: phase` header lines followed by message lines; `elog::class_counts` counts those headers.
