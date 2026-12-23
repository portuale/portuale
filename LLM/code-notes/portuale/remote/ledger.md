# crates/portuale/src/remote/ledger.rs
The server/client merge ledger: per-host provenance lines on both sides.

## struct LedgerEntry
- One repo-ledger line, shared by both sides: `<unix-ts> <repo> <commit> <cpv>` (docs/remote-merge.md §8).
- The previous struct doc also carried the Slice-2 `--remote-binpkg <file>` stage description (build the bundle server-side via `remote_bundle`, stream it to `$WORKDIR/<pf>/bundle.tar`, unpack and verify there; exit 0 = `UNPACK=ok`); that behaviour is owned and documented by `run_bundle_stage` in binpkg_flow.rs.

## fn record_server_ledger
- Pass the ledger *directory* (`<placed-PKGDIR>/remote-ledger`, or `--remote-ledger-dir` when set); the hostname file hangs off it.

## fn newest_ledger_line
- The plan's append-ordered `<unix-ts> <repo> <commit> <cpv>` line (docs/remote-merge.md §8). `None` for an absent/empty ledger: a client (or server) that has never recorded provenance.

## fn ledger_lines_match
- Strict mode (`--remote-require-ledger-match`, plan §8): both absent (fresh client plus no server record) or byte-identical counts as agreeing. Any asymmetry is drift: a client that lost its ledger, was reimaged or hand-edited, or was last merged by a different server.

## fn read_client_latest_ledger
- Plan §8's "provenance story".
- The ssh transport branch emits a typed `remote_error` from `code` +
  `stderr` (`host_key_changed` when the two ssh sentences are present,
  else `unreachable`) with no message matching; the generic branch emits
  the classified message (usually `other`). Both abort the plan.

## fn check_ledger_match
- Strict mode (`--remote-require-ledger-match`, plan §8): abort with no
  client writes unless the client's and server's newest ledger line agree.
- Emits a typed `remote_error` with `ledger_mismatch` before returning the
  failure: the gate knows its own reason, so no message matching is needed.

## fn LedgerEntry::parse
- Reverse of `line`. Splits on whitespace: no field can hold a space. Exactly four fields and a `u64` timestamp.

## fn run_ledger_script
- Shared by the strict gate (`read_client_latest_ledger`, newest line) and the listing (`read_client_ledger`, whole file), so both report transport failures the same way. A failed read says "reading the client ledger failed".

## fn read_client_ledger
- Backlog #1169 (ponte P63). `-e`, not `-f`: a ledger path that is not a readable file fails `cat` and exits 1 instead of reading as empty.

## fn ledger_json
- Backlog #1169. A malformed or non-UTF-8 line is warned about and skipped, so one bad line neither breaks the JSON nor hides the rest. Rows are formatted by hand because `serde_json::Value` objects sort their keys.
