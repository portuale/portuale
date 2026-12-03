# crates/sestante/src/json.rs
The few JSON writers the applets need; no dependency for them (plan `09.857-sestante-multicall.opus.md` §2).

## fn string
- Returns `s` as a quoted JSON string. It escapes `"`, `\`, newline, carriage return, tab and every control character below `0x20` as `\u00XX`; other characters are passed through as UTF-8. Unit test: `strings_are_escaped`.

## fn opt / fn array / fn object
- `opt(Some(s))` is `string(s)`, `opt(None)` is `null`. `array` joins already encoded items with commas; `object` takes `(key, already encoded value)` pairs and writes them in the order given, so field order is stable for tests and `--json` consumers.
- The module deliberately has no JSON crate: the output is JSON Lines with one object per row, which is all the applets write. There is no separate `equery/json.rs`; this is the writer the equery modules use. `--json` is sestante's own (plan §2); gentoolkit 0.8.2 and portage-utils have no JSON mode (report `LLM/reports/sestante-883-report.md`). The equery modules use these helpers from `belongs.rs`, `check.rs`, `depends.rs`, `files.rs`, `size.rs`, `uses.rs`, `which.rs` and `list.rs`, as `equery/*.md` records.
- Unit test: `objects_keep_field_order_and_nulls`.
