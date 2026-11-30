# crates/sestante/src/applets/elogv.rs
`elogv`: a plain listing, no curses interface. Nothing writes. Uses `elog.rs` (see the `eread` note).

## fn run
- One line per elog file: cpv, date, `INFO=n WARN=n ERROR=n LOG=n QA=n` (counts of `CLASS: phase` header lines). `--json` gives one object each with a `counts` object.
- `-f TEXT` keeps files whose name or cpv contains TEXT. Every other option is refused with exit 2 ("interactive viewer"). Exit 1 when nothing is listed.
