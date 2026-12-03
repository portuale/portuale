# sestante test scratch discipline
Unit-test scratch roots use `portage-util::TempDir` guards; the exceptions and the retention policy are below.
Unit-test scratch roots are `portage-util::TempDir` guards (backlog #954,
dev-dependency only — no product edge): the guard removes the directory,
including on panic, so a failing test leaves nothing behind. Helpers
return the guard, never a bare `PathBuf` (callers keep it bound;
destructuring with `_` would drop the tree mid-test). Tags keep the old
names for recognisability (`sestante-<area>-<name>`); uniqueness comes
from the guard (per-process sequence + pid + nanos), not the tag.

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
