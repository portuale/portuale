# Remote binary-package merge (`mrg` only): plan

Standalone planning document (deliberately **not** an edit to
`agent-context.md` / `scope-backlog.md` / `what-this-proves.md`, to avoid
rebase conflicts with `main`). All six slices are implemented (the slice
lines below say so).

## 1. Goal and non-goals

Install portuale-built **gpkg** binary packages (`*.gpkg.tar`) on a
**client** machine over SSH from the **server** machine running
portuale, with **no Portage on the client** and
**no internet on the client** — its only remote contact is the server.
The client needs no portuale binary beforehand: the server installs
and verifies its own binary there (same-SHA-256 preflight plus an
`install-bin` stage, §5.5–§6), and every client call after that uses
its absolute path, never `$PATH`.
**xpak (`.tbz2`) is out of scope for `mrg`**: it is the old format, and
`mrg` targets the modern gpkg format, not full binary-format
compatibility. (The shared server-side binpkg reader happens to open
`.tbz2` too, so it may work incidentally -- but it is never a tested or
guaranteed `mrg` path; `emerge`/`ebuild` keep their own local xpak
support.)

- Resolution always happens on the **server** (repositories live only
  there), binary-only: `--getbinpkgonly` is mandatory, never a source
  build on the client.
- The four ebuild phases that a local binpkg merge runs --
  `pkg_pretend`, `pkg_setup`, `pkg_preinst`, `pkg_postinst` -- run **on
  the client**, against the client's own filesystem.
- The tarball reaches the client **through the SSH connection**
  (stdin stream), never via a client-side download.
- `mrg` only. `emerge` never learns these options (same split as
  `--solver`'s Rust-only status and `mrg`'s own portuale-only standing:
  no Python reference implementation).
- New options are all prefixed `--remote-` (e.g. `--remote-hostname`).

Non-goals for v1: source builds on the client (forever out -- the
client has no toolchain by design), multi-client fan-out in one
invocation (one `--remote-hostname` per run; orchestration loops in
shell), privilege escalation on the client beyond the SSH login user
(no sudo/become layer -- the remote user must own the target ROOT;
the usual client login is root, otherwise it could not install
packages into `/`, so `/opt/bin` and `/usr/local/bin` are writable --
a non-root login that owns its target ROOT stays supported, but only
through `--remote-portuale-dir=<abs dir>` pointing at a directory it
can write; without a writable default directory and without the
option, preflight fails and says so),
gpkg `.sig` verification on the client (the server verifies at
bundle-build time -- `build_bundle` runs the same merge-time
`GpgVerify` policy `merge_binpkg` does -- and the SSH channel is the
integrity boundary -- see §9).

## 2. Terminology

- **server**: runs `portuale mrg`; holds repos, `$PKGDIR`, config,
  the SSH client binary. Builds nothing new during a remote run when
  the binpkgs already exist (plain `--getbinpkgonly` semantics).
- **client**: receives and merges. Has **bash ≥ 5.3**, POSIX `/bin`
  (see §6 for the exact tool floor, deliberately no `bzip2`), an SSH
  server, and -- after the first run -- the server's own portuale
  binary at an absolute path (`/opt/bin`, `/usr/local/bin`, or
  `--remote-portuale-dir`), verified by SHA-256 before anything
  merges. Portuale's own machinery needs no system Python on the
  client: hook phases run through the installed binary's native
  helpers. (Ebuilds that themselves need Python still need it --
  that is an ebuild requirement, not a Portage one.)
- **unit**: one resolved `Binary` `GraphEntry` = one tarball + one
  client-side merge, executed in the resolver's merge order.

## 3. Grounding in Portage code

Local binpkg merge today (`crates/portuale/src/emerge_getbinpkg.rs`,
`crates/portuale/src/ebuild_merge/`, `merge_binpkg`):

1. `merge_one_binary_entry`: `AlreadyInstalled` is a no-op; else locate
   the binpkg (local `$PKGDIR` or `download_and_verify` remote:
   `Packages` `SIZE` + `MD5`) and call `merge_binpkg`.
2. `merge_binpkg` peeks embedded metadata (`CATEGORY`/`PF`/`SLOT`/
   `repository`), extracts image + `build-info/` into
   `${PORTAGE_TMPDIR}/portage/<cat>/<pf>` (`image/` = `${D}`,
   `build-info/` carries `CONTENTS`, the ebuild, `environment.bz2`,
   `DEFINED_PHASES`, per-class `*DEPEND`), then in Portage's
   `_emerge/Binpkg` + `treewalk()` order: `pkg_setup` →
   collision/protect-owned check → `pkg_preinst` → copy image→`${ROOT}`
   (`merge_tree`, CONFIG_PROTECT-aware) → vdb write
   (`write_vdb_entry_from_dir`) → same-slot replace (old version's
   `pkg_prerm`/`pkg_postrm` from its vdb env) → `pkg_postinst`
   (non-fatal) → `env_update`.
3. Hooks run via `ebuild_phases::run_phase_from_saved_env`
   (`ebuild_phases.rs:2650`, `pub(crate)`): ebuild file +
   decompressed `environment.bz2` + local dirs + a shell backend
   (`bash` default) + `EMERGE_FROM=binary`. Gated on `DEFINED_PHASES`;
   a binpkg defining no hooks spawns no shell at all.
4. `pkg_pretend` does **not** run in a local binpkg merge today (it runs
   at resolve time on the server). Requirement §1 adds it on the client,
   so the remote flow is pretend → setup → preinst → copy+vdb →
   postinst per unit.

Option plumbing precedent: `mrg.rs`'s `OPTIONS` table + `Kind::Value`
with `choices` + `emerge_handles()` + `to_emerge_argv` forwarding
(`--solver=` is the template: clap validates, the emerge codepath
executes). `--getbinpkgonly` already forces binary-only resolve
(`usepkgonly`), so the remote run reuses the whole resolve path
unchanged and only swaps the *execution* of `run_merge_plan`'s per-entry
closure.

State today: no SSH/remote code exists anywhere (`ssh://` appears only
as a binhost `sync-uri` scheme); no repo-position history DB exists
(`mtimedb.rs` is resume-list only) -- both are new (§7, §10).

## 4. Ansible: what to steal, what to reject

References (read 2026-09-07): `ansible.builtin.ssh` connection plugin
docs, the shell-plugin index, and the `executor/` + `play_context.py`
layout named in the request.

Steal:

- **Transport = the system `ssh` binary, not a library.**
  `ansible.builtin.ssh` is explicitly "mostly a wrapper to the `ssh`
  CLI"; behavior follows the tool. Same for us: zero new Rust
  dependencies (no libssh -- the musl-static story and the
  near-zero-deps discipline both survive), server needs OpenSSH client,
  multiplexing via `-o ControlMaster=auto -o ControlPersist=60s`
  (ansible's own default `ssh_args`) so N units share one TCP
  connection + one authentication.
- **Pipelining over file transfer where possible.** Ansible's
  `pipelining=true` executes modules without file transfers; our
  analogue: the per-unit driver script goes over `ssh bash -s`
  (stdin), and the tarball streams through the *same* stdin channel
  (`tar` reading a heredoc-style concatenated stream) instead of an
  scp/sftp round-trip. `sftp` stays the fallback transfer method only
  if stdin streaming proves unworkable (ansible's `smart` order is
  sftp > scp > piped; ours is piped > sftp, because the client must
  not need an sftp server beyond sshd's internal-sftp -- usually
  present, but not guaranteed).
- **`play_context`-style separation.** Ansible splits *connection
  parameters* (play_context: host/user/port/key/become) from *task
  execution* (executor: queue, per-host state). Mirror it: one
  `RemoteContext` struct (all `--remote-*` values, validated once)
  threaded through, and one `run_remote_plan` executor consuming the
  already-resolved `Vec<GraphEntry>` -- resolution never knows the
  target is remote.
- **Return-code discipline.** Ansible treats ssh rc 255 as *transport
  error* (vs. remote command failure). Adopt verbatim: 255 (and ssh
  fatal stderr signatures) → "client unreachable", abort the plan;
  any other non-zero → the unit failed (keep-going drops dependents,
  same `run_merge_loop` policy as local).
- **Shell quoting model.** `ansible.builtin.sh` = POSIX `/bin/sh`
  quoting. Our client guarantees bash ≥ 5.3, so generate
  `bash -s` payloads with `printf %q`-style single-quote escaping done
  server-side in Rust (one `sh_quote` helper, unit-tested against
  adversarial filenames) -- never string-interpolate client paths.

Reject:

- **Python on the client.** Ansible ships modules + `AnsiballZ`
  self-extracting zips executed by remote Python. Our client agent is
  **generated bash** (one script, `set -u`, no arrays-of-doom, no
  process substitution -- only constructs POSIX sh *plus* the few
  bashisms we gate on the §6 preflight). No interpreter bootstrap,
  ever.
- **Become/privilege escalation.** Out for v1 (§1): the SSH user must
  already own the target ROOT (typically root via key). A `--remote-
  become` is a named future slice, not a silent addition.
- **Facts gathering.** Ansible's `setup` module harvests the client.
  We harvest exactly one fact set in preflight (§6) and take the rest
  (USE, keywords, acceptance) from the *server-side* config targeting
  the client (see §7).

## 5. Architecture

```
server (portuale mrg)                          client (bash 5.3+, no net)
─────────────────────                          ─────────────────────────
resolve --getbinpkgonly (local, unchanged)
        │
for each Binary GraphEntry, in merge order:
  locate binpkg ($PKGDIR / binhost, SIZE+MD5)         ┌─ one multiplexed
  build unit bundle: image.tar + build-info/ ──stdin─▶│  ssh connection
        + remote-manifest (§6)                        │  per invocation
  ssh bash -s < driver.sh  ──status/log──▶ stdout/err │
  record vdb-shadow + repo ledger (§7)                └─ workdir per unit
report merged/failed/skipped (keep-going policy)
```

`run_remote_plan` replaces `run_merge_plan`'s per-entry closure when
`--remote-hostname` is present. `--pretend` with `--remote-hostname` is a
preview of that run: it takes the same front half (preflight, the
client's config), prints the plan, then runs the read-only gates. It
never ships (see *`--pretend` preview* in §10).

## 6. The client-side driver (generated bash)

One self-contained script, rendered server-side per unit with all values
pre-quoted. Stages, each emitting `portuale-remote: <stage> <rc>` status
lines on a dedicated fd (stderr stays the human log):

0. **Preflight** (once per invocation, not per unit): `bash --version`
   ≥ 5.3 (`BASH_VERSINFO`, same gate style as `bin/ebuild.sh`'s own
   `__check_bash_version`), the §6 tool floor present, workdir
   created (and kept) or found, owned by the login user or root and not
   writable by everybody, target ROOT writable, `${ROOT}/var/db/pkg`
   reachable per §7 placement. **Client binary** (read-only): the
   server's own binary identity (SHA-256 + ELF machine, from
   `current_exe()` or `--remote-portuale-binary`) is compared against
   `portuale` / `portuale-<hash>` in `/opt/bin` then `/usr/local/bin`
   (or only the `--remote-portuale-dir` pair): the first full-digest
   match wins, a mismatched plain `portuale` is reported and left
   alone, an arch mismatch or no writable directory fails here.
   **Clock check**: `date +%s` on both
   sides; `|server - client| > 900s` aborts the run (see §5.5 for why
   time matters; `--remote-max-clock-skew` overrides). Any failure →
   transport-ok/unit-fatal before touching anything.
1. **Receive**: `tar -x` reads the bundle off stdin into
   `<workdir>/<cat>/<pf>/` (`image/`, `build-info/`,
   `remote-manifest`, driver already resident). No network, no second
   connection.
2. **Hooks from the binpkg's own files** (same gating as local:
   `DEFINED_PHASES` + ebuild + `environment.bz2` present): `pkg_pretend`
   (new vs. local -- a non-zero pretend aborts *this unit before any
   mutation*), `pkg_setup`, `pkg_preinst` with `${D}=…/image`,
   `${T}`, `${ROOT}`, `${EROOT}` exported exactly as
   `run_phase_from_saved_env` sets them (`EMERGE_FROM=binary` too).
3. **Copy + vdb**: collision/protect-owned check against the client's
   live vdb (or the server-kept shadow when the vdb lives server-side
   -- §7), CONFIG_PROTECT-aware copy per the manifest, `CONTENTS`
   recording, vdb entry write, same-slot replace with the replaced
   version's own `pkg_prerm`/`pkg_postrm` (from *its* vdb env, which
   must therefore also be on the client -- forces vdb placement for
   replaced versions, see §7), `pkg_postinst` (non-fatal, local rule
   kept), `env_update` equivalent (`ldconfig -r` + `env-update`
   if present; best-effort, logged). The vdb entry initially carries
   the binpkg's build-time `environment.bz2` (never a plain
   `environment` file -- Portage's vdb has `environment.bz2` only); the
   regen run below then overwrites it with the merge-time env, so a
   regen failure still leaves a usable (if build-time) hook env.
4. **Report**: per-unit `STATUS=merged|failed|skipped:<reason>` trailer
   + exit code (0 merged-or-skipped, 1 unit-failed, 255 transport --
   never produced client-side, reserved for ssh itself).

Client tool floor (preflight-enforced): `bash` ≥ 5.3, GNU-or-BusyBox
`tar` (no `--selinux`/`--xattrs` flags used -- portable subset only),
`mkdir`/`rm`/`cat`/`chmod`/`ln`/`find`/`grep`/`sed`/`cmp`/`stat`/
`readlink`/`id`/`tail` from POSIX `/bin`, plus `sha256sum`, `mv`,
`uname` and `mktemp` for the client-binary install. Exactly the tools
the preflight `command -v` loop checks -- no more, no fewer.
Deliberately **no
`bzip2`**: the server pre-decompresses `environment.bz2` (the exact
`bzip2 -dc` step `run_phase_from_saved_env` already runs locally) and
ships a plain `environment` file in the bundle -- start uncompressed,
revisit wire compression (e.g. zstd) only if bundle sizes ever justify
a new client tool. That plain file is only the hook runtime's
pre-image, never vdb content (backlog #171): after the merge the
client re-saves the env from the live postinst phase to a unit-local
`environment.regen` (still plain text -- Portage's `phase-functions.sh`
`PORTAGE_UPDATE_ENV` block always compresses, so the run points
`${PORTAGE_BZIP2_COMMAND}` at a pass-through shipped in the bundle's
`bin/` that ignores `-c -f9` and copies stdin to stdout), and the
server pulls it, compresses (`bzip2 -9`) and installs it over the
vdb's `environment.bz2`. Replaced versions' old hooks get the same
treatment in reverse: the server pulls their `environment.bz2`,
decompresses server-side, and stages the plain text at
`$UNIT/old-env/<pf>` for the driver. Everything else (digests, merge
math) is computed server-side and shipped in the manifest.

## 7. Configuration placement (server vs. client)

Every path below is settable, and each states *where it lives*. Prefix
rule: `--remote-etc-portage=<server:/path|client:/path>`,
`--remote-vdb=<...>`, `--remote-edb=<...>` (default: everything
client-side at its real location -- the least surprising mapping).
The server always reads the *effective* config for resolution from the
designated side before resolving (client-side files are pulled once
over the multiplexed connection at plan start, cached server-side for
the run; server-side files are read directly).

The resolve reads installed state from the client only. For the run, the
server builds a temporary stand-in `ROOT` holding the client's vdb (or the
`server:` tree of `--remote-vdb`), `var/lib/portage/world`, `world_sets` and
`preserved_libs_registry`, `etc/profile.env` and `etc/ld.so.conf`, with an
empty file for each preserved library the client still has. The server's own `ROOT` is neither read
for installed state nor written. The
news notice counts the client's read state (`var/lib/gentoo/news`, copied into
the stand-in) and writes nothing back. The binhost index cache stays on the
server: its `ROOT/var/cache/edb`, or the `--remote-edb` directory.

**Package moves.** The stand-in also holds the client's `var/cache/edb/mtimedb`.
The `profiles/updates` files that record has not seen are applied to the stand-in
before the resolve, so the plan (preview or real) is made on the moved state. A
real run then ships those files and the client's portuale binary applies them
(`__helper global-updates`) under `--remote-root`: vdb, world,
`etc/portage` `package.*` (protected files get a `._cfg` sibling, as on a local
run) and the record. This happens after every read-only gate and before the first
unit, also when no unit ships. A preview, a refused run or a failed resolve
leaves the client alone. `--package-moves=n` skips it. A client vdb other than
`<remote-root>/var/db/pkg` with pending moves is refused. With
`--remote-vdb=server:` the moves of the vdb are applied to that tree on the
server, and the rest on the client; a preview works on a copy. `--remote-binpkg`
applies pending moves before it merges its package. The server's own vdb and
binary packages are not touched: a local run on the server moves them.

| Data | Default | Notes |
|---|---|---|
| `/etc/portage` (profiles, `package.*`, `make.conf`) | client | Resolution models the *client*. Pull-once-per-run keeps N units to one transfer. |
| `/var/db/pkg` (vdb) | client | Required client-side whenever a same-slot replace can run another version's `pkg_prerm/postrm` (its env lives in the vdb). Server keeps a **shadow copy** (pulled at plan start) purely for the collision/ownership pre-check, so a doomed unit fails before shipping its tarball. |
| `/var/cache/edb` (binhost `Packages` cache) | server | The client has no binhosts; the server resolves `--getbinpkgonly` against its own cache. Never shipped. |
| target `${ROOT}` | client `/` | `--remote-root` overrides (default `/`). The driver prefixes every mutation; nothing ever touches the server's `/`. |
| `${PORTAGE_TMPDIR}` work area | client `/var/tmp/portage-remote` | `--remote-workdir`; made 0700, as is each unit directory; removed per unit after the run. |
| repo position ledger | **both** | §8. |

Mixed placements (e.g. vdb on server for a stateless client image) are
allowed by the option matrix but degrade honestly: no client vdb ⇒ no
same-slot `prerm/postrm`, no collision-vs-owner check (fail-closed on
any collision instead), recorded in the unit report.

## 8. Repo position ledger (both sides remember)

Repositories stay on the server, always. At install time both sides
record *which* repos the resolved binpkgs were built from:

- Per unit installed: `(repo_name, commit_hash, commit_timestamp)`
  appended to a ledger; each side keeps the **last 50** ledger entries
  (append + trim -- same rotation shape as `mtimedb["resume"]`).
- Server ledger: alongside `$PKGDIR` (or `--remote-ledger-dir`);
  client ledger: `<--remote-root>/var/db/remote-repos` on the client, a
  plain file written by the merge driver.
- Format: one line per install,
  `<timestamp> <repo> <commit> <cpv>…` (human-greppable, no new
  serialization format to version).
- The `Packages` index the server resolved against already pins the
  binpkg bytes; the ledger pins the *provenance story* ("this client
  state came from server repos at these commits"). By default a mismatch
  is informational; `--remote-require-ledger-match` turns it into a
  fail-early gate (before anything ships): the client's and server's
  *newest* ledger line must agree -- both absent (a fresh client with no
  server record) or byte-identical -- otherwise the run aborts naming
  both lines (shipped 2026-09-09).

Commit hash source: `git -C <repo> rev-parse HEAD` + `git show -s
--format=%ct` at bundle-build time (repos are git checkouts in
practice; a non-git repo records `unknown` + mtime -- same honesty
rule as elsewhere).

## 9. Security model

- **Client trusts the server completely** (it executes server-rendered
  bash as the login user, typically root). No sandboxing on the
  client beyond "only the target ROOT is writable and only unit files
  are written" -- stated, not enforced, in v1 -- except the binary
  install itself, which is a write *outside* the target ROOT by
  design (`<dir>/portuale-<hash>` under `/opt/bin`,
  `/usr/local/bin`, or `--remote-portuale-dir`). On a client with
  `ROOT=/` that file sits inside the managed system with no vdb entry
  owning it; old `portuale-<hash>` files from earlier server builds
  accumulate the same way and are never cleaned up.
- **Server trusts the client's status lines partially**: exit codes +
  `STATUS=` trailers drive the report, but the *merge record*
  (ledger append, world-file updates if any) is keyed off them --
  a lying client can desync the ledgers. Acceptable: the threat model
  is accidents and drift, not a malicious client (documented).
- SSH: key auth only (no passwords, no `sshpass` -- cf. Ansible's
  password-mechanism matrix, which we collapse to one row);
  first contact uses **trust-on-first-use**: `StrictHostKeyChecking=
  accept-new` (new hosts are added automatically *and their fingerprint
  is printed*, changed keys still abort) -- a plain `yes` would fail on
  every new machine, which is the common case for provisioning;
  full `yes` remains one flag away
  (`--remote-strict-host-key-checking=yes`); multiplexed socket in
  `~/.portuale/cp` with `0700` (`ControlPersist=60s`).
- Digests: server verifies `SIZE`+`MD5` at download (existing
  `download_and_verify`) and the gpkg internal `Manifest` before
  bundling; the SSH channel (not the client) is the last integrity
  boundary -- the client re-checks the streamed byte count against
  the manifest (cheap, catches truncation, not malice).

## 10. Option surface (`mrg` only)

All `Kind::Value` (or `Flag`) entries in `mrg.rs::OPTIONS`, forwarded
through `to_emerge_argv` to a new `remote.rs` executor (not through
`pretend.rs`'s resolver -- resolution is shared, execution branches).
Required values are clap-required; unknown values exit 2 via clap.

| Option | Kind | Default | Meaning |
|---|---|---|---|
| `--remote-hostname` | Value (required) | — | client host (ansible `host`). Presence selects remote execution. |
| `--remote-user` | Value | current user | SSH login user (ansible `remote_user`). Must own target ROOT. |
| `--remote-port` | Value | 22 | SSH port (ansible `port`). |
| `--remote-key-file` | Value | agent/defaults | private key (ansible `private_key_file`); `ssh-agent` recommended, same as Ansible's note. |
| `--remote-root` | Value | `/` | client `${ROOT}`. |
| `--remote-workdir` | Value | `/var/tmp/portage-remote` | client per-unit work area. |
| `--remote-etc-portage` | Value | `client:/etc/portage` | `server:<path>` pulls from server instead (§7). |
| `--remote-vdb` | Value | `client:/var/db/pkg` | `server:<path>` = stateless-client degrade (§7); a `files` tree, refused with a `redb` or `sqlite` backend. |
| `--remote-edb` | Value | `server:<edb-cache>` | binhost index cache directory on the server; default its `ROOT/var/cache/edb`. |
| `--remote-timeout` | Value | `10` | ssh connect timeout (ansible `timeout`). |
| `--remote-max-clock-skew` | Value | `900` | abort if `|server - client|` clock differs by more seconds (`0` disables; §5.5). |
| `--remote-ssh-args` | Value | `-o ControlMaster=auto -o ControlPersist=60s` | passthrough (ansible `ssh_args`). |
| `--remote-strict-host-key-checking` | Value `accept-new\|yes\|no` | `accept-new` | TOFU by default (new key added + fingerprint printed, changed key aborts); `yes` for locked-down fleets, `no` only for throwaway labs (§9). |
| `--remote-config-protect` | Value | `/etc` | space-separated CONFIG_PROTECT list for the client merge (the placed config's own value wins unless flagged -- slice 6 derives it via `resolved_incremental`). |
| `--remote-config-protect-mask` | Value | `/etc/env.d` | space-separated CONFIG_PROTECT_MASK list (same derivation rule). |
| `--remote-ledger-dir` | Value | `<placed-PKGDIR>/remote-ledger` | server ledger directory override (slice 6). |
| `--remote-require-ledger-match` | Flag | off | strict-mode ledger provenance enforcement (§8): abort before anything ships unless the client's and server's newest ledger line agree (shipped 2026-09-09). |
| `--remote-portuale-binary` | Value | this binary | portuale binary the server installs and verifies on the client: its SHA-256 names `portuale-<hash>` and its ELF machine is compared with the client's `uname -m` (mismatch fails); e.g. a static musl build when the server itself runs a dynamic dev build. |
| `--remote-portuale-dir` | Value | first writable of `/opt/bin`, `/usr/local/bin` | absolute client directory holding the portuale binary: the same two names are searched there, and an install goes there. A non-root login needs this pointing at a directory it can write; without a writable directory and without the option, preflight fails. |
| `--remote-transport` | Value `ssh\|local` | `ssh` | how driver scripts and files reach the client; `local` runs the identical generated driver against local paths (offline debugging, SSH-free driver tests). |
| `--remote-binpkg` | Value | — | bundle, stream and unpack one explicit binpkg file, bypassing resolution (slices 2-4 trials; later an escape hatch). |
| `--remote-list-installed` | Flag | off | print the client installed packages as one JSON array on stdout (always JSON; refused with atoms, `--remote-binpkg` or actions). See below. |
| `--remote-list-ledger` | Flag | off | print the client's ledger as one JSON array on stdout (refused with atoms, actions, `--pretend`, `--remote-binpkg`, `--remote-list-installed` and the update options). See below. |
| `--json` | Flag | off | with the preflight-only remote run (no atoms, no `--remote-binpkg`, no `--pretend`): print the preflight report as one JSON object on stdout instead of the text lines (see below). Refused without `--check-world`/`--plan-world` anywhere else except with `--status`. |

`--getbinpkgonly` is **forced**: a remote run without it (or with a
plan containing any non-`Binary` entry) is a usage error, exit 2 --
"No source build on client" is enforced at the CLI layer, not
discovered mid-merge. Without `--remote-hostname`, `--pretend` stays
local (it prints the local plan). `--unmerge` and `--depclean` install
nothing and do not need `--getbinpkgonly`.

### The client's world file

A remote install records in the client's `var/lib/portage/world` and
`world_sets` what a local `emerge` would record: the requested atoms and sets,
not their dependencies. `--oneshot` (`-1`), `--onlydeps` and `--pretend`
record nothing. A requested package that is already installed is recorded too,
like a local `--noreplace`. Each package is recorded right after it merges, so a
run that stops keeps what it installed. After a failed run, or a package whose
`pkg_postinst` failed, only what merged is recorded, and that package is not.

The server computes the lines with the local code on its copy of the client's
state; the client's portuale binary writes them (`__helper record-world`). With
`--remote-vdb=server:` the world files are still the client's own and are
written there. `--remote-binpkg` takes no atoms and records nothing, so a later
`--depclean` may remove what it installed.

### Removing packages: `--unmerge` and `--depclean`

```
mrg --remote-hostname=H --unmerge  [--pretend] [--ask] <category/package or atom>...
mrg --remote-hostname=H --depclean [--pretend] [--ask] [<category/package or atom>...]
```

Both run the local action's selection on a copy of the **client's**
installed database, world files and `/etc/portage` (with the server's
repositories, as for a resolve), so its warnings and refusals apply
unchanged. The server's installed packages are not read. Each selected
package is then unmerged on the client, in the local action's order, by
the client's `ebuild <vdb ebuild> unmerge` (hooks, `CONFIG_PROTECT`,
preserved libraries), and dropped from the client's world file. The first
failure stops the run.

`--pretend` prints the local display, then one line per package and a
count, and changes nothing on the client:

```
would unmerge <category>/<package>-<version>
would unmerge <N> package(s)
```

`--unmerge` needs atoms, and one atom matching nothing removes nothing
(exit 1). `--depclean` without atoms covers the whole client. Sets, other
actions, `--remote-binpkg`, `--remote-list-installed`, `--remote-list-ledger`,
`--remote-vdb=server:` and a client database outside `--remote-root` are
refused (exit 2).

A remote `--depclean` also removes nothing and exits 1 when:

- the client's profile gives no system packages (an unresolved profile
  would leave them unprotected);
- the local `--depclean-lib-check` would need the client's files: a
  package to be removed will not have its libraries preserved
  (`FEATURES=-preserve-libs` or `RESTRICT=preserve-libs`) and provides a
  soname that a kept package needs.

### `--pretend` preview

`mrg --pretend --getbinpkgonly --remote-hostname=H ...` shows what a
real run to `H` would do, without changing the client. In order:

1. The usage checks of a real run (`--getbinpkgonly` missing is exit 2),
   then the ssh preflight and the pull of the client's `/etc/portage`.
   An unreachable client or a failed preflight fails the preview with
   the real run's message and exit code.
2. `Remote: <host>`, then the usual plan rows, resolved with the
   client's config.
3. The binary-only plan check (a non-binary entry exits 2), the client
   vdb shadow and, with `--remote-require-ledger-match`, the ledger
   match. A failure prints the real run's message and exits 1.
4. `would ship N unit(s)`: the entries a real run would put on the
   client.

It never installs the client binary, writes a ledger or ships a unit.
The closing `Remote summary` line is printed by real runs only. Per-unit
phases such as `pkg_pretend` on the client are not previewed.

### Installed listing

`mrg --remote-hostname=H --remote-list-installed` prints the client
installed packages as one JSON array on stdout, sorted by
`category/package-version` -- always JSON, no `--json` needed:

[{"build_time":1700000000,"cpv":"dev-libs/alpha-1.2","repository":"gentoo","slot":"0/1"}]

One object per installed package: `cpv`, the raw `SLOT` text with any
`/subslot` (`"0"` when missing), `repository` (`null` when missing),
and `build_time` epoch seconds (`null` when missing or unparseable).
The run is read-only: nothing is written on the client, in the ledger
or in `PKGDIR`, and the client binary is not installed; with
`--remote-vdb=server:<path>` the server-side tree is read directly.
Refused with atoms, `--remote-binpkg` or actions (exit 2).

### Ledger listing

`mrg --remote-hostname=H --remote-list-ledger` prints the client's ledger
(`<--remote-root>/var/db/remote-repos`, §8) as one line holding a JSON array,
oldest entry first, keys in this order:

```
[{"ts":1700000000,"repo":"gentoo","commit":"0a1b2c","cpv":"dev-libs/alpha-1.2"}]
```

`ts` is a number (epoch seconds), the rest are strings; `repo` may be
`__unknown__` and `commit` may be `unknown`. A missing or empty ledger is
`[]` (exit 0). A line that is not `<ts> <repo> <commit> <cpv>` is left out of
the array and named on stderr as
`mrg: ledger line <N> is malformed, skipped: "<line>"`; the exit code stays 0.
Blank lines are ignored. A ledger that exists but cannot be read, or an
unreachable client, exits 1 and prints no array.

The run only reads: no preflight, no config or database pull and no client
binary. It is refused (exit 2) with atoms, actions, `--deselect`,
`--pretend`, `--remote-binpkg`, `--remote-list-installed`, `--update`,
`--deep`, `--newuse` or `--oneshot`.

### Preflight report

Every remote run prints one
`mrg:   <name>: ok|fail <detail>` line per gate on stdout --
`bash-version`, `tool-floor`, `root-writable`, `workdir-usable`,
`vdb-present`, `clock-skew` -- before the final summary. A failing client-binary gate reports only through the failure summary, with no matching per-gate `fail` line. The summary
lines are unchanged: `>>> Remote preflight <host>: ok` on stdout, or
`mrg: remote preflight <host> failed:` plus one `mrg:   <detail>` line
per failure on stderr. With `--json` the run prints a single object
`{"host":..,"ok":..,"checks":[{"name":..,"ok":..,"detail":..}],"unreachable":..}`
on stdout and nothing else there (the host-key receipt and warnings move
to stderr). Exit codes: 0 when every hard gate passes, 1 when a gate
fails, 255 when the client is unreachable (`vdb-present` warns only and
never fails the run). A warn-only gate still prints its per-check `fail`
line (and `ok:false` for that check under `--json`) while the overall
report reads ok and the run exits 0. A real run (`--remote-binpkg`, or the resolve
path) keeps exit 1 on an unreachable client.

### 5.5. Fail-early ordering (no partial mutation on predictable errors)

Gates run in this order; each stage passes only if every check in it
passes, and **nothing on the client changes before stage 3b**:

1. **Server config sanity** (local, before any connection): remote
   options validate (hostname present, key file readable, `server:`/
   `client:` placements well-formed), `--getbinpkgonly` in effect.
2. **Client config pull + parse**: `/etc/portage` (per §7 placement)
   is pulled and must parse as a usable resolver config; the client
   preflight (§6.0, incl. the clock check and the read-only client-
   binary digest/arch gates) passes. A dead host
   (rc 255), an old bash, an unwritable ROOT, >900s clock skew, an
   arch mismatch, or no writable binary directory aborts here --
   zero client writes so far. An unreachable client exits 255 on the
   preflight-only run and 1 on a real run (see the preflight report in
   §10).
3. **Resolve + verify, still read-only**: `--getbinpkgonly` resolve
   against the pulled config; every `Binary` entry's tarball located
   (`$PKGDIR` or binhost) with `SIZE`+`MD5` verified; ledgers readable
   both sides. The first failure aborts the whole plan (or, under a
   future keep-going mode, drops just that unit -- still pre-mutation).
3b. **Client binary install** (one stage per invocation, the first and
   only client mutation outside the target ROOT): runs only when at
   least one unit ships -- never under `--pretend`, never with an
   empty plan. `mktemp <dir>/.portuale.XXXXXX`, stream the server
   binary over the existing connection, `chmod 0755`, re-check the
   digest, `mv` to `<dir>/portuale-<hash>`, then `"<abs>" __helper
   ping` (which must print the helper token). Any failure removes the
   temp file and fails the run before any unit streams. Status line:
   `portuale-remote: install-bin <rc>`; a reuse prints no such line.
4. **Per unit, mutation order**: stream bundle → byte-count check →
   `pkg_pretend` (aborts *this unit* pre-copy) → setup → preinst →
   collision check → copy+vdb → postinst. A failure anywhere stops
   that unit; earlier units in merge order are already live (same
   atomicity story as a local `run_merge_loop`, no more).

Why the clock check gates stage 2: CONTENTS records mtimes (unmerge's
`!mtime` staleness logic), the vdb compares `BUILD_TIME`s, and both
ledgers timestamp installs -- a >15min skew silently corrupts all
three. The 900s bound is `--remote-max-clock-skew` (seconds, `0`
disables -- only for labs with no NTP).

## 11. Bidirectional communication

- **Server→client**: multiplexed stdin (driver + bundle stream) and
  `ssh` argv (one `bash -s` per stage-group; preflight separate so a
  failed gate never consumes a bundle).
- **Client→server**: stdout = the merge log lines (`>>>`/`!!!`
  family, prefixed per unit so interleaving stays readable if units
  ever run in parallel); stderr = status channel
  (`portuale-remote: <stage> <rc|bytes>` + final
  `STATUS=merged|failed|skipped:<reason>`); exit code = unit fate
  (0/1; 255 reserved for ssh itself, §4). No structured RPC, no
  second connection, no client-initiated traffic -- "bidirectional"
  means full-duplex over the one channel, and the server never blocks
  waiting on a client prompt (all questions are CLI flags).

## 12. Testing strategy (no Python reference -- `mrg` rules)

- **Client fixture: a podman container.** Specialize
  `TEST/create-container.bash` (today builds `localhost/test-portuale`
  from a Gentoo stage3 via buildah) into a client variant: stage3 +
  `openssh` + `bash` 5.3 check + a seeded test key + `sshd` on a
  loopback port = a disposable, reproducible "new machine" for
  first-contact (TOFU), preflight-reject (old bash / missing tar /
  unwritable ROOT / skewed clock via `date -s` in the container), and
  full-merge tests. Lean: script specialization in-tree (same
  reproducibility story as the existing image); a hand-built image
  from the operator stays a fallback, not the primary path.
- **Transport tests**: against that container (skip-gated when podman
  is absent): preflight accept/reject matrix, rc-255 mapping
  (unroutable host / killed sshd), byte-exact stdin streaming, TOFU
  fingerprint print + changed-key abort.
- **Driver tests**: a `--remote-transport=local` mode executing the
  *same generated driver* against a local directory ROOT -- every
  phase-order/CONTENTS/vdb/CONFIG_PROTECT assertion runs without SSH
  (this mode is also the offline debugging story). Fixture binpkgs
  (`packagepkg`, `binpkgphasepkg`, `binpkgrmpkg` -- the hooks already
  assert `setup→preinst→postinst` order locally) get remote twins.
- **Placement matrix**: `server:`/`client:` combos for vdb +
  etc-portage over the local transport, including the stateless-client
  degrade (fail-closed collision, skipped prerm/postrm, report notes).
- **Ledger tests**: last-50 rotation on both sides, `unknown` commit
  honesty for non-git repos.
- Rust unit tests for `sh_quote`, status-line parsing, option
  validation, and the `--pretend` preview
  (`crates/portuale/src/remote/tests/client_binary.rs`); contract-suite
  untouched (`--pretend` output without `--remote-hostname` is unchanged).
- **Differential bed (L4, backlog #31)**: `pmtest`'s
  `differential-test-bed/findings/l4.md` holds the Portage oracle —
  a `porttest/setuid` gpkg merged by Portage vs. `mrg` remote over
  the loopback-sshd far end, recording bytes/modes/owners, the vdb entry
  and the actual per-stage ssh command sequence. The #31 S0 capture
  (`l31-s0-20260925T213346Z`) found `mrg` remote drops the
  setuid/setgid/sticky bits (merged `711/755/750` vs. Portage's
  `4711/2755/1750`; the receive stage's `tar -xf` lacks `-p`). S1/S2
  cells are the pmtest atomlist `l31-s0.txt`.

## 13. Slice plan (each: fixtures + tests + docs + full verify pass)

1. **Surface + transport**: `--remote-*` options in `mrg.rs`
   (choices/required/exit-2), `RemoteContext`, multiplexed `ssh`
   spawn, preflight-only run (`bash ≥ 5.3`, tool checks, clock skew,
   TOFU host-key path), rc-255 mapping, server-side option/config
   sanity gates (§5.5 stages 1-2). No payload yet. (shipped 2026-09-07,
   commit `mrg: remote-merge slice 1 -- transport plus preflight`)
2. **Streaming**: bundle build (image.tar + build-info/ +
   remote-manifest) + stdin transfer + client unpack + byte-count
   check, `--remote-transport=local` for tests. (shipped 2026-09-07;
   uncompressed tar, pre-decompressed `environment`, byte-count gate
   before unpack, `bundle.tar` removed after; `--remote-binpkg` trials
   bypass resolution)
3. **Phases on client**: pretend → setup → preinst from the bundle's
   own files, `DEFINED_PHASES`-gated, log streaming. (shipped 2026-09-07;
   `bin/` ships per unit, fresh `bash bin/ebuild.sh <phase>` per phase,
   path overrides exported client-side while EAPI/PN/PV/… ride the saved
   env -- the binary-branch load filter strips them from the file, so the
   driver re-exports them from server-side `_pkgsplit`; `S` intentionally
   unset for ebuild.sh's own default)
4. **Merge + vdb on client**: collision check, CONFIG_PROTECT copy,
   CONTENTS/vdb write, same-slot replace with old hooks, postinst,
   env_update equivalent. (shipped 2026-09-08; fail-closed collisions,
   always-protect-on-differ without cfgfiledict memory, no preserve-libs,
   old hooks warn-and-skip without readable env, prerm/postrm failures
   warn like the local unmerge, postinst non-fatal, `ldconfig -r`
   best-effort)
5. **Placement + ledger**: `server:`/`client:` matrix, vdb shadow,
   stateless degrade, last-50 ledger both sides, `--getbinpkgonly`
   enforcement. (shipped 2026-09-08 except the re-scoped cuts: the
   etc-portage matrix, both ledgers with last-50 rotation, and the
   enforcement are in; the vdb shadow + stateless degrade +
   `--remote-vdb`/`--remote-edb` moved to slice 6 with keep-going, and
   CONFIG_PROTECT derivation is deferred -- `Config` doesn't model it.
   Downloads + server ledger use the placed config's own `PKGDIR`.)
6. **Report + keep-going**: per-unit trailers, merged/failed/skipped
   summary, `--remote-jobs` still sequential (knob reserved). Plus the
   slice-5 re-scope: vdb shadow + stateless degrade. (shipped 2026-09-08:
   `STATUS=merged|failed:<step>` driver trailers gated server-side,
   `>>> Remote …: failed/skipped` loop trailers + `>>> Remote summary`
   line, Portage's `--keep-going` with the `run_merge_loop` dependent-drop
   policy, `--remote-vdb`/`--remote-edb`/`--remote-ledger-dir`,
   CONFIG_PROTECT derivation from the placed config, the vdb shadow with
   a pre-ship foreign-owner gate, and the stateless degrade -- files
   merge with no vdb entry, no old hooks, fail-closed collisions. The
   hookless-merge fix below rode along: hookless units returned before
   the merge and reported "merged" while writing nothing.)

## 14. Open questions (re-open, don't silently default)

1. ~~`environment.bz2` needs `bzip2` on the client for hook envs --
   keep the requirement, or have the server pre-decompress (bigger
   bundle, fewer client tools)?~~ **Decided**: server pre-decompresses
   (the `bzip2 -dc` step it already runs), bundle ships a plain
   `environment` file; no `bzip2` on the client (§6). Wire compression
   (zstd) only if bundle sizes ever justify it. Backlog #171 refined
   the second half (owner Q8: *"we need the real client env; it is
   also VERY important for the unmerge phase, which may happen in a
   far future with a very different portage version and
   environment"*): the bundle's plain `environment` is only the hook
   runtime's pre-image, never vdb content. Every merge runs the
   postinst phase -- defined or not, since Portage's
   `phase-functions.sh` `PORTAGE_UPDATE_ENV` block runs regardless --
   with `PORTAGE_UPDATE_ENV` pointed at a unit-local plain file and
   `PORTAGE_BZIP2_COMMAND` at the bundle's pass-through; the server
   pulls, `bzip2 -9`-compresses and installs it over the build-time
   `environment.bz2` (any regen/pull/compress/install failure keeps
   the build-time file with one `!!!` warning naming the package and
   the step). Old-instance hooks get the same treatment in reverse
   (server pulls + decompresses, stages plain text; legacy
   plain-`environment` entries still source when no `environment.bz2`
   exists; client `bzip2 -dc` is the last resort). The no-`bzip2`-
   on-the-client decision stands.
2. ~~gpkg-only v1, or `.tbz2` (xpak) from the start?~~ **Resolved: xpak
   is out of scope.** `mrg` targets gpkg only -- xpak is the old format
   and `mrg` does not need full binary-format compatibility (the shared
   server-side reader may open `.tbz2` incidentally, but that is never a
   tested or guaranteed `mrg` path; `emerge`/`ebuild` keep their own
   local xpak support).
3. Same-slot replace when the old version's vdb env is missing
   client-side: fail the unit, or merge without old hooks (local code
   degrades)? Lean: fail-closed (matches collision stance).
4. ~~Ledger strict mode (`--remote-require-ledger-match`) now or later?~~
   **Shipped 2026-09-09**: a Flag that aborts before anything ships
   unless the client's and server's newest ledger line agree (both
   absent = fresh, or byte-identical). Default stays off -- mismatch is
   informational without it.
5. `env_update`/`ldconfig` on exotic clients (no `ldconfig`)? Lean:
   best-effort + logged, never fatal (matches postinst stance).
