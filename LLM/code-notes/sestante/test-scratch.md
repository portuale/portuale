# sestante test scratch discipline
Scratch roots use `portage-util::TempDir` guards; the exceptions and the retention policy are below.
Unit-test scratch roots are `portage-util::TempDir` guards (backlog #954;
`portage-util` is a normal dependency since product code imports it too):
the guard removes the directory, including on panic, so a failing test
leaves nothing behind. Helpers return the guard, never a bare `PathBuf`
(callers keep it bound; destructuring with `_` would drop the tree
mid-test). Tags keep the old names for recognisability
(`sestante-<area>-<name>`); uniqueness comes from the guard (per-process
sequence + pid + nanos), not the tag.

Integration-test helpers in `tests/support/mod.rs` keep returning
`PathBuf`, because many helpers pass the path through. `scratch` stores
the `TempDir` guard in a thread-local map keyed by name; libtest gives
each test its own thread, so the guard drops when that test ends, and a
repeated name in one test reuses and empties the same path. The old
fixed `target/tmp/sestante-<name>` paths were shared across runs and
concurrent test processes, and GPG keys its agent socket directory by
homedir path, so a reused gemato home could hit another run's agent
state; the unique guard path removes that sharing and the target/tmp
leftovers, and `GpgAgent` also removes the socketdir GnuPG left under
`/run/user`. The sudo-driven SELinux test in `tests/etc_update.rs` wraps
the same guard in `SudoScratch`, which removes the root-owned tree with
`sudo rm -rf` on drop. The emirrordist unit tests that still spelled
`temp_dir()` by hand now use the guard too.

## stays (not guards, with reasons)

- `catalyst_prepare` negative path (`no-such-sestante-dir`): asserted
  absent, never created — nothing to clean.
- Product temp paths, all cleaned on every `Result` path: `qmanifest`
  `clearsign_with` removes the `0600` passphrase file before returning
  (only a panic between write and remove would leak it);
  `emaint::sync::Keyring` and `gemato::sig::Env` remove their `0700`
  homedirs in `Drop`; `eixsource::fill` removes its scratch copy before
  and after sourcing. No product dependency is added for test hygiene.

## retention policy

Always-remove (the `TempDir` contract, unwind included). No
keep-on-failure: it would reintroduce leftovers exactly when tests fail.
Debug via a targeted rerun.
