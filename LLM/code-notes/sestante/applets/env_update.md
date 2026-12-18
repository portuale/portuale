# crates/sestante/src/applets/env_update.rs
`env-update`, sestante's own implementation (owner decision 2026-11-30: sestante must have it). Written from the behaviour of Gentoo's `env-update`/`env_update()` and from what portuale decided; `crates/portuale/src/env_update.rs` was read, not copied, and sestante does not depend on it.

## fn run
`env-update [-n|--no-ldconfig] [-c|--check]`. Default writes; `--check` (sestante's addition) prints `would write <path>` per file that differs and writes nothing, exit 1 when any would change, 0 when current. Write mode prints `wrote <path>` per changed file (an up-to-date file is not rewritten, so a second run prints nothing). Exit 2 for usage errors or a file that cannot be read/written; a failing ldconfig is a stderr warning and exit 0 (the files are already correct).

## fn generate
- Files `etc/env.d/NN*` (two leading digits, not dotfile, not `~` or `.bak`), sorted by bytes. Parsed per line: `KEY=value`, `"..."`, `'...'`, bare word, optional `export `, trailing `# comment`; no multi-line values, no escapes (decision: same as portuale, simpler than shlex).
- Space keys (CONFIG_PROTECT, CONFIG_PROTECT_MASK) and colon keys (ADA_INCLUDE_PATH ... ROOTPATH) accumulate across files, duplicates dropped, first occurrence kept. Any other key: later file wins.
- `profile.env` (`export K='v'`; a value starting with `$` but not `${` is written `$'rest'`), `csh.env` (`setenv K 'v'`), both sorted, LDPATH left out. `ld.so.conf`: header comment plus one LDPATH directory per line.
- Decision, `include ld.so.conf.d/*.conf`: NOT kept. `etc/ld.so.conf` is a generated file and is rewritten whole, as Gentoo does; a distribution that wants includes puts them in LDPATH sources or its own files.
- Decision, systemd `etc/environment.d/10-gentoo-env.conf`: written only when `etc/environment.d` already exists (portuale creates the directory and always writes it; sestante makes no directories). Empty values are skipped there.
- A missing `etc/env.d` is an empty set; nothing creates directories, so a root without `etc` fails with exit 2.

## fn run_ldconfig / run_ldconfig_for_os / ldconfig_os / operating_system
`<root>/sbin/ldconfig` or `<root>/usr/sbin/ldconfig`, if a regular executable file, run from `/` with args selected by `uname(2)`'s system name as Portage 3.0.84's `_env_update` does: Linux or a name ending in `gnu` gets `-X -r <root>`; `FreeBSD`/`DragonFly` get `-elf -i -f <root>/var/run/ld-elf.so.hints <root>/etc/ld.so.conf`; any other name warns `!!! not running ldconfig: unrecognized operating system '<name>'` and skips `ldconfig` (Portage's `else` branch that avoids `UnboundLocalError`). None found: skipped silently (before the OS check, like Portage). Always run when not `-n` and not `--check` (no mtime cache: redundant runs are harmless). `ld.so.cache` is written only by ldconfig. Tests use `-n` or a stub script in a temp root; no real ldconfig is run, and unit tests pin the classification and the unrecognized warning with a stub that must not run.

## Step 8 review: every write site
One write function, `sync_file`, called for `etc/ld.so.conf`, `etc/profile.env`, `etc/csh.env` and, if the directory exists, `etc/environment.d/10-gentoo-env.conf`; never in check mode. It writes `<file>.env-update-tmp` in the same directory, sets mode 0644, renames over the target; the temp file is removed on failure. A reader sees the old or the new file. Skipped when the content is identical.
Symlink safety (`resolve_target`): the target's directory is canonicalised and must lie under the canonical root; if the target itself is a symlink its resolution must too (dangling is an error). Escapes are refused with exit 2 and nothing is written. A symlink resolving inside the root is followed (the pointee is replaced, the link stays).
The only other side effect is the ldconfig child process, which rewrites `etc/ld.so.cache` and may touch lib directories under the root; it is a program of the root itself. Not in the merge path, so no glibc+bash gate. Not covered: a concurrent writer of the same files between our compare and rename (same window as the original).
