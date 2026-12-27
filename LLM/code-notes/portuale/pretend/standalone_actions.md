# crates/portuale/src/pretend/standalone_actions.rs
The standalone actions: --resume, --config, --search, --check-news, --info, --status, --clean, --rage-clean, --unmerge, --depclean, --prune.

## fn dispatch_standalone_actions
- `--resume` / `-r`: ports Portage's `_emerge/actions.py` resume handling.

## fn dispatch_queries
- `--config <atom>`: ports Portage's `action_config` (`--pretend` is rejected earlier by `validate_and_early_actions`).
- `--search`/`-s`: ports Portage's `action_search`, which passes `search`'s `verbose` as `"--quiet" not in myopts`.
- `--check-news`: ports Portage's `actions.py` `count_unread_news` block.
- `--info`: ports Portage's `action_info`, narrowed to its deterministic config block plus the per-atom "Package Settings" block.
- `--search`: Portage's `action_search` passes `search`'s `verbose` as `"--quiet" not in myopts` -- so the full `Latest version` / `Homepage` / `Description` block shows by default and `-q` makes it terse; `-v` is irrelevant to search.
- `--info`: Portage's `action_info` consults `bindb` (the local `$PKGDIR` pool) for its `(bindb, "binary")` search half whenever `--usepkg` is on -- so scan `$PKGDIR` here too, exactly as the ordinary `--usepkg` resolve path does further down (that scan runs after this standalone-action dispatch, so `--info` needs its own).
- `--status` (#930): the passive viewer, dispatched after `dispatch_maintenance` returns `None` -- every other action already claimed the run above, so a combined `--status` is ignored (never refuses, never wins; a viewer must not swallow a resolving or destructive action). Portage: `_emerge/main.py`, `myaction == "status"`. Served by `portageq::run_status(json)` so the reader (`read_snapshots`, `format_snapshots`, `observability_on`, `NOT_ENABLED_HINT`) stays shared; the hint-path ruling (empty stdout, hint on stderr, exit 1) lives there, `jobs` untouched. `emerge --help`/`help.txt` and the short-usage text are untouched (contract-pinned; Wave 3 owns output pins); the combination rule is documented in `mrg --help`.

## fn dispatch_maintenance
- `--clean`: a standalone removal action -- keep only the newest version per slot.
- `--rage-clean`: a fast `--unmerge` (identical `--pretend` display).

## `--search` dispatch (#571)
- Forwards `config_root` into `RunSearchArgs` for the allow-list.
