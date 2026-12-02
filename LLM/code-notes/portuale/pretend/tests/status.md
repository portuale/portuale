# crates/portuale/src/pretend/tests/status.rs
`emerge --status` viewer pins (backlog #930 S1).

## module
- Oracle: `LLM/evidence/02.930/S0-host-emerge-status.md` (idle: empty `status-idle.stdout`, the 126-byte hint line in `status-idle.stderr` with its newline included, rc 1) and its cited source (`lib/_emerge/main.py:1294-1314`, the hint branch). The idle test asserts the hint byte-for-byte against the same literal `portageq/jobs.rs` prints, and pins that `--json` changes nothing on the hint path (stdout stays empty, same rc). The live test fakes the run path with a snapshot whose `emerge_pid` is the test process itself (the reader's liveness rule needs a live pid; same trick as the `portageq` jobs tests). The combo test pins the documented rule: with another action the other action runs (`--version` wins, no hint, rc 0).
