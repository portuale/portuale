# crates/portuale-agent-proto/src/split.rs
The word splitter for the client's free-text field.

## fn split_user_extra
- Splits on ASCII whitespace with shell-like grouping but no shell: single quotes keep everything literal, double quotes keep everything literal except `\"` and `\\`, and outside quotes a backslash escapes the next character. `$HOME`, `~`, `*`, backticks and `$(` stay text; nothing is expanded, so the result cannot turn into a glob, a substitution or a second command.
- An unterminated quote or a trailing backslash is an error rather than a best-effort guess; the caller reports it before a job is created.
- The words are argv words, not a shell line: the agent runs the request's `argv` directly, so the splitter is the only place where quoting exists.
- Tests: `split_handles_quotes_and_backslash` (grouping, empty tokens, both error cases) and `split_expands_nothing` (`$HOME`, `~`, `*`, `$(id)`, backticks stay literal).
