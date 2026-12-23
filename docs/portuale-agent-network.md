# The agent over the network: threat model and setup

`portuale-agent` is a root job runner. ponte asks it to run `emerge` and a few
other applets, and it runs them with the agent's privileges (root). v0 reaches
it only over a Unix socket. #979 adds an optional TCP listener for a ponte in
another container, off unless the administrator enables a separate systemd
socket.

This page says what is at risk, who can attack it, which mitigation stops each
attacker, and how to create the certificates and enable the socket. The design
is in [`../LLM/02.979-agent-network-transport.opus.md`](../LLM/02.979-agent-network-transport.opus.md);
the Unix-socket agent is in
[`../LLM/02.976-portuale-agent-v0.opus.md`](../LLM/02.976-portuale-agent-v0.opus.md).

## Asset and trust boundary

The asset is a **root job runner bounded by the allowlist**. Two independent
checks stand between a client and a job:

1. **Authentication, at the TLS handshake.** The client must present a
   certificate signed by the CA the agent was started with (`--client-ca`). A
   peer without one never completes the handshake, so the agent parses no
   protocol byte from an unauthenticated peer.
2. **Authorization, before anything runs.** Every `run` request is checked by
   `AllowlistValidator` in
   [`../crates/portuale-agent/src/auth.rs`](../crates/portuale-agent/src/auth.rs):
   a closed set of applets and job classes, a closed set of options per class,
   and a program path that must be the agent's own
   `<EPREFIX>/usr/bin/<applet>`. That last rule is a security boundary: a
   basename-only check would let a client run a script it owns as root. The
   allowlist is described in
   [`../LLM/02.981-emerge-argv-parser.opus.md`](../LLM/02.981-emerge-argv-parser.opus.md)
   (Task 5, #976 S2); it is the second gate, not a replacement for the first.

The Unix socket keeps its own peer check: `SO_PEERCRED`, admitting root or a
peer whose effective group is `ponte`. **That check does not exist over TCP**;
TCP has no uid, gid or process behind the socket. Over TCP, identity is exactly
"holds the private key of a certificate signed by the configured CA". There is
no name check on that certificate.

The agent runs **one job at a time**, oldest first, whatever the transport.
The connection cap below limits clients, not jobs. To install on several hosts
at once, run several agents, one per group of hosts, each with its own socket
and certificate.

## Attackers and what stops them

| Attacker | What they try | What stops it | What is left |
|---|---|---|---|
| Anyone who can reach the port | Connect and send protocol frames | The handshake fails without a client certificate; the connection is closed before a request is read | Nothing reaches the request parser |
| A client with a certificate from another CA, or an expired one | Complete the handshake | The verifier trusts only the configured CA and checks the validity period | A certificate from the configured CA that is still valid is accepted, whoever it names |
| A plain-TCP probe, or a TLS 1.2 client | Find out what the port speaks | TLS 1.3 only, with ALPN `portuale-agent/0`; a non-TLS peer gets no response byte | The port's existence is visible to a port scan |
| A stolen client key | Run jobs and read or cancel other clients' jobs | Nothing at the handshake: the certificate stays valid until it expires or the CA is rotated, and the agent checks no CRL or OCSP; the allowlist bounds the commands | Everything an ordinary authenticated client can do, until the certificate expires (at most 30 days) or the CA is rotated |
| A compromised ponte (or any holder of a valid client certificate) | Use the agent as a root executor | The handshake proves the certificate; the allowlist bounds the commands | Installation, unmerge and depclean of packages from the configured repository, reading or cancelling every job, and — through the `mrg` class — arbitrary ssh command execution, use of any key file the agent user can read, and shipment of any file the agent user can read (see "Threat model of the `mrg` class"); see "Out of scope" |
| A peer that opens a connection and stalls the handshake | Hold resources without authenticating | The handshake has a 10 s timeout; the connection is dropped and its slot freed | It can occupy a slot for up to 10 s per attempt |
| A peer that opens many connections | Exhaust the listener | At most 16 concurrent TCP connections; further connections are accepted and closed at once | A valid client can hold all 16 slots and starve other clients; there is no per-client quota |
| A client that asks for a program or option outside the allowlist | Run something else as root | `AllowlistValidator` refuses the request and names the refused token and its index; the agent runs nothing | Nothing outside the allowlist |
| A local unprivileged user | Read the server's private key | The agent refuses to start unless `--tls-key` is owned by root and not group- or world-readable | A leaked server key lets an attacker impersonate the agent to ponte, not run jobs on the agent |
| A misconfigured start with the test validator | Run the TCP loop without the allowlist | The agent refuses to start the TCP loop unless the validator is `AllowlistValidator` (`PermissiveValidator` is test-only) | Nothing; the process does not listen |

Two honest limits of the table:

- The allowlist bounds the **commands**, not their effects. `emerge -1 <atom>`,
  `emerge -C`, `--depclean` and `--sync` are legitimate jobs, so an
  authenticated client can install or remove packages and run the ebuilds of
  the configured repository as root. That trust in the repository is the same
  trust the agent already requires on the Unix socket.
- Any authenticated client can `list`, `get`, `cancel`, `kill`, `input`,
  `answer`, `resize`, `attach`, `view` and `log` every job, not only the jobs
  it submitted. The agent has no per-client job ownership or isolation.

## What the agent admits

The per-class lists are closed, and widening one is a deliberate edit that
breaks a test. Four points are worth stating plainly.

`--select` and `--deselect` jobs are admitted, although portuale itself reports
`--select` as a Portage option it does not implement
([`../crates/portage-emerge-args/src/table.rs`](../crates/portage-emerge-args/src/table.rs),
`implemented: false`). The agent runs whatever `<EPREFIX>/usr/bin/emerge` is
installed: with Portage the job writes only the `world` file and works, while
portuale stops it with `option "--select" is a Portage emerge option, but is
not yet implemented in portuale`. Neither class admits more than `--pretend`,
`--verbose` and `--quiet`.

`qcheck` already admits `-s REGEX`/`--skip REGEX` and
`-F FORMAT`/`--format FORMAT`, together with
`-A -B -H -T -P -p -v -q -C -h -V`: 13 options, each with a short and a long
spelling (26 spellings). Bundles such as `-qv` are refused.

`revdep-rebuild` accepts only `-p` in sestante, so the agent admits
`-p`/`--pretend`, `-h`/`--help` and `--json`, needs `-p` or `-h`, and refuses
every other word. To rebuild, a client reads `revdep-rebuild -p --json` and
submits an ordinary `emerge --oneshot` job. A non-pretend `revdep-rebuild` would mean admitting gentoolkit's program,
which runs `emerge` as root with its own options; it is not admitted.

`dispatch-conf` and `etc-update` are admitted as config-update jobs, so a
client can apply or discard the `._cfgNNNN_` updates a merge left, interactively
through `attach`. `dispatch-conf` admits `-h/--help`, `--version`, `--list`,
`--auto`, `--protect-mask DIR` and `--answers LETTERS`; `etc-update` admits
`-p`, `-q`, `-v`, `-h`, `-V`, `--protect-mask DIR` and `--automode -3|-5|-7`.
Neither takes a positional word: a client-chosen scan list would widen the scan
beyond the protected tree, so the whole tree is scanned. The values are the
next word (`--answers=u` is refused). Only `dispatch-conf` has an interactive
menu: its `e` key starts `$EDITOR` (and `m` runs the configured merge command),
and an editor can start a shell. The sestante `etc-update` runs its modes
(`-p`, `--automode -3|-5|-7`) without a menu or an editor and needs no
`attach`. The agent still gates the two rows together: both are refused unless
the agent runs with `--allow-root-shell` (reason `needs --allow-root-shell: its
editor key is a root shell`), and each start writes the same audit line as the
root shell. A live run of `dispatch-conf` over `attach` is recorded in
[`../LLM/evidence/02.995/probe-1019.md`](../LLM/evidence/02.995/probe-1019.md).

Four applets that write are admitted as ordinary root jobs; the owner accepts
the risk of `euse` and `eclean` as root. As everywhere in sestante, words are
matched whole: no bundles, a value is the next word.

- `euse` takes exactly one of `-E/--enable`, `-D/--disable`, `-R/--remove`,
  `-P/--prune`, exactly one `-p/--package ATOM`, at least one flag
  (`[A-Za-z0-9][A-Za-z0-9+_@-]*`) and optionally `--pretend` and `--json`.
  Without a package `euse` would write `make.conf`, so it is refused. A
  `-flag` word is admitted only after `--`
  (`euse -E -p cat/pkg -- -nls ssl`): there the applet reads every word as a
  flag, never as an option, and `-flag` turns the flag off (`-E` and `-D`
  record `-flag`, `-R` and `-P` drop it). Before `--` a word starting with `-`
  must be one of the options above. A mode the user typed (`user_extra`) is
  refused as changing the command.
- `eix-update` takes `-q/--quiet` only; `-o FILE` writes to any path.
- `eclean-pkg` takes `-p/--pretend`, `-d/--deep`, `-D/--destructive` (the
  same as `-d`), `-n/--package-names`, `-t/--time-limit NUMBER(y|m|w|d|h)`,
  `-q/--quiet`, `-C/--nocolor` and `-i/--ignore-failure`; `eclean-dist` takes
  the same but `-i` (there it means interactive, which sestante never is) and
  also `-s/--size-limit NUMBER[G|M|K|B]` and `-f/--fetch-restricted`. `-e FILE`
  reads any path. Without `-p` files are deleted; what
  `/etc/eclean/distfiles.exclude` or `packages.exclude` lists is kept.

None of them takes `--root`, `--vdb`, `--host` or help, and only `euse` takes
`--json`.

`sestante profile` is admitted with exactly `show`, `list`, or `set TARGET`;
`TARGET` is a number of `list` or `[repo:]name` (a repository of
`[A-Za-z0-9_-]+`, a name starting with a letter or digit, without `..`). No
option is admitted, so neither `--force` nor `--root`. `show` and `list` only
read. `set` changes what root builds and needs `--allow-root-shell`, as
`dispatch-conf` does, and each start writes the same audit line, under either
program spelling. An allowlist file
can remove the whole `profile` row, not one action of it.

No sestante applet but `euse` uses `user_extra` for an option (`profile`
refuses a `set` the user typed); that residue is #1000, plan
`02.997` Task 2, and is safe while every sestante word that starts with `-` is
checked against its closed table. The pins are in
[`../crates/portuale-agent-proto/src/tests/allowlist_pins.rs`](../crates/portuale-agent-proto/src/tests/allowlist_pins.rs).

## Threat model of the `mrg` class

The `mrg` class admits exactly the remote-run surface: `--getbinpkgonly`
(which every job must carry, except the two listings and a removal),
`--pretend`, `--keep-going`, the update options `--update`, `--deep` and
`--newuse` (also as `-u`, `-D`, `-N`, bundled or not), `--oneshot` (or `-1`,
also in the same bundle), the removals
`--unmerge` and `--depclean`, and the 23 `--remote-*` longs, each with a value check by kind (`--remote-edb` takes `server:` only). The class is deny-by-default: a word outside that set
never reaches the command. Three of the admitted options hand a capability
to whoever holds a client certificate, so they deserve plain words.

`--unmerge` and `--depclean` are accepted only with `--remote-hostname`, so
an `mrg` job never removes packages from the agent's own machine. Both
refuse sets, the update options, `--oneshot`, `--keep-going`, `--remote-binpkg`,
`--remote-list-installed`, `--remote-list-ledger`, a `server:` `--remote-vdb`
and each other;
`--unmerge` needs at least one atom. An allowlist file narrows them like any
other `mrg` option.

The listings `--remote-list-installed` and `--remote-list-ledger` only read.
Both need `--remote-hostname` and refuse atoms, actions, removals,
`--remote-binpkg` and `--pretend`. `--remote-list-ledger` also refuses the
update options, `--oneshot` and `--remote-list-installed`.

A job without `--remote-hostname` carries no remote option at all, and it is
accepted: `mrg --getbinpkgonly ATOM` installs binary packages on the agent's
own machine, as root.

`--remote-vdb=server:` names a `files` tree. `mrg` refuses it, before anything
runs, when the selected backend is `redb` or `sqlite` (`--vdb-backend`,
`PORTUALE_VDB_BACKEND` or `make.conf`).

`--pretend` previews a remote run: the plan, the read-only gates and the number
of units. It needs `--remote-hostname` and is refused with
`--remote-list-installed`, `--remote-list-ledger` and with `--remote-binpkg`. A preview applies no
global updates, prints no news notice (so writes no news state), keeps no copy
of the client's installed-package database, and ships, installs and records
nothing. These may still be left behind: the ssh control socket and its
directory, the `known_hosts` entry of a first contact, the server's binhost
index cache and the `--remote-workdir` directory that the client check creates.
The plan is resolved against the **client's** installed state, both in the
preview and in the real run; the server's installed packages are not read.

`--remote-ssh-args` is one free-text value that is passed to ssh without
being checked token by token. A client can therefore make the server run any
command through ssh, for example with `-o ProxyCommand=...`. The validator
deliberately does not parse the value: no token list separates a harmless
flag from a command execution.

`--remote-key-file` points ssh at any key file the agent user can read. A
client cannot read the file through the agent, but it can make the server
authenticate with that key.

`--remote-portuale-binary` ships any file the agent user can read to the
client. A client that names a readable file receives a copy of it.

Keeping secrets away from the agent user is the installer's job. The
allowlist bounds which words a client may send; it does not bound which
files the agent user may read, and the three options above assume the
installer placed the agent accordingly.

## The narrowing allowlist file

The built-in allowlist above is the ceiling. An administrator may place a file
at `/etc/portuale-agent/allowlist`, or name one with `--allowlist PATH`, to
narrow it further. The file can only **remove a rule** and **keep a subset of
a rule's options**; it can never add a class, an option or a program. In
particular `--allow-root-shell` is not an option of any rule and can never
appear in the file.

One rule per line, followed by the long option names the rule keeps:

```text
# Keep every update option, but only pretend and verbose for unmerge.
emerge update
emerge unmerge --pretend --verbose
qcheck --quiet
```

A rule is one of `emerge update`, `emerge unmerge`, `emerge depclean`,
`emerge sync`, `emerge select`, `emerge deselect`, `revdep-rebuild`, `qcheck`,
`dispatch-conf`, `etc-update`, `mrg`, `euse`, `eix-update`, `eclean-pkg`,
`eclean-dist` and `profile`. With no options the rule keeps all of its built-in options; with
options it keeps only those, so `emerge update --pretend --verbose` admits
`-p`/`--pretend` and `-v`/`--verbose` and refuses `--deep`. Blank lines and
`#` comments are ignored.

The file is read once at startup with a fail-closed rule of its own: it must be
a regular file (not a symlink), owned by root, and have no group or other write
bit (`0644` is accepted, `0664` is not). An unknown rule, a rule listed twice,
an option the rule does not accept, a symlink, another owner or a writable
file stops the agent before it binds a socket, with an error naming the file
and, for a grammar error, the line. An explicit `--allowlist` that does not
exist refuses to start; a missing `/etc/portuale-agent/allowlist` keeps the
built-in table.

A request for a removed class is refused at the program word, and a request
for an option its rule no longer keeps is refused at that option's word, both
as `InvalidArg` with the reason `disabled by the allowlist file`. That is the
same protocol error as every other allowlist refusal.

## Driving a running job: kill, input, resize, attach, events

Besides `run`, `list`, `get` and `cancel`, an authenticated client can drive
the one running job with five more requests. Like `cancel`, they all name the
running job and are answered `Invalid` when no job runs; like everything else,
any authenticated client may use them on any job (see "No per-client job
isolation" below).

### Forced kill

`{"type":"kill","job":"…"}` kills the whole job with `SIGKILL`: under
`--job-scope systemd` the agent kills the job's scope, otherwise every process
group of the job's session except the wrapper. The answer names the job and
its state right after the request, and the job is recorded `cancelled` with
`last_event "killed"`. A normal `cancel` stays `^C` only.

A kill that arrives while the job is merging a package is refused:
`{"result":"error","error":"refused","reason":"job is merging a package; use
cancel"}`. The job keeps running, and `cancel` still works, so a forced stop
never leaves a half-merged package. The agent knows the merge state from the
`merge_start`/`merge_done` boundaries `portuale` writes on the job's event
pipe. A job whose merge state is unknown (an adopted job, or a program that
never wrote an event) is refused when its program can merge (`portuale`,
`mrg`, `emerge`, `revdep-rebuild`, `crossdev`, `catalyst`; for `sestante` the
applet counts) and allowed otherwise; an adopted job under
`--job-scope none` has no pidfd, so a kill that passes the merge check still
answers `JobNotRunning`.

### Input, answer, resize

`input {job, data}` types raw bytes into the job's terminal (`data` is
base64, at most 4096 decoded bytes); `answer {job, text}` types one line of
text with a newline added. The bytes reach the PTY master unchanged: typing
`\x03` is just bytes, and a job that dies of the resulting `SIGINT` is
recorded `failed`, not `cancelled`. `resize {job, rows, cols}` changes the
terminal size (1–200 rows, 1–500 columns); the kernel winsize changes, the
emulator rewraps later output, and the new size is recorded so a replay after
a restart shows the same screen. Any authenticated connection may resize any
job; while a job is attached (below), `input`/`answer` from another connection
are refused `busy`, and `resize` stays open.

### Attach and detach

`attach {job}` connects this connection to the running job's terminal: the
answer carries the current rows, columns and formatted screen, then every
chunk of PTY output arrives as `attach_data {data}` (base64) and
`attach_input {data}` types raw bytes (same 4096-byte cap as `input`). The
connection keeps serving every other request while attached. One connection
holds at most one attachment, and one job has at most one writer: a second
`attach` to the same job, like `input`/`answer` from elsewhere while attached,
answers `busy`. A client that stops reading is dropped (its output is
discarded, never buffered without bound) and the job keeps running. `detach`
ends the attachment, and so does closing the connection; when the job ends the
agent sends `attach_end` with its final state. Attaching to a job that is not
running answers `attach_end` at once: a finished job has no live terminal, and
`view` serves its recorded rows.

### Event subscriptions

`subscribe_events` (with an optional `job` filter, applied server-side)
streams `{"result":"event","event":"state","job":"…","state":"…"}` frames as
jobs move through their states. The per-connection queue holds 64 events; a
subscriber that does not keep up is cut — it drains what is buffered, then
gets one `lagged` event and the subscription closes, and it resyncs with
`list`. `unsubscribe_events` stops the stream, and one connection holds at
most one subscription. Besides the state frames the stream carries each
structured event line a job writes to its event pipe (`plan`, `pkg_start`,
`phase`, …) as `{"result":"event","event":"raw","job":"…","line":"…"}`, the
line exactly as written. View frames are not forwarded: they are bulk bytes,
and a client that needs the screen asks for `view`.

## The opt-in root shell

The agent runs one fixed root shell, and only when the administrator opts in
with `--allow-root-shell` on the agent's command line (a systemd drop-in,
never the narrowing allowlist file). With the flag, `run
["<EPREFIX>/bin/bash", "-l"]` validates and queues like any other job
(behind a running job, never preempting it); without the flag, and for any
other argv (`bash -c …`, `sh -l`, an extra word), the request is refused
`InvalidArg` at the offending word — index 0 with reason `program not
allowed` when the flag is off. Only jobs the allowlist let start can be
attached to, so the shell is the one interactive job `attach` can reach beside
an allowlisted emerge, or a `dispatch-conf` or `etc-update` config update
(only with `--allow-root-shell`, see "What the agent admits").

The shell is the whole machine: a login shell as root, over both the Unix
socket and the mutual-TLS TCP socket. Every start writes one audit line to
stderr (journald): `portuale-agent: root shell started by <peer>`, where
`<peer>` is the Unix uid (`0` for root) or, over TLS, the SHA-256 fingerprint
of the client's end-entity certificate. A `dispatch-conf` or `etc-update` job
writes the same line, because its editor key is a root shell.

## Job retention

A finished job keeps its directory (`meta.json`, `pty.raw`, the frozen rows)
until the agent prunes it. A directory is removed only when all of these hold:
the job finished (`done`, `failed` or `cancelled`; an `orphaned` job may still
be running and is never removed), it is not running or queued, no open view
looks at it, it ended more than `--keep-days` days ago, and it is not among the
newest `--keep-jobs` finished jobs. The defaults are 30 days and 200 jobs.

Pruning runs once at startup and after each job ends. A directory whose name is
not a plain job id, whose `meta.json` cannot be read, or that is a symlink is
left in place, so a damaged or unusual entry never costs a job its files.

Change the rule with a service drop-in:

```ini
[Service]
ExecStart=
ExecStart=/usr/bin/portuale-agent --job-scope systemd --keep-days 90 --keep-jobs 1000
```

## Administrator requirements

### A dedicated client CA

The agent accepts **any** certificate signed by the CA in `--client-ca`, with
no check of the subject or SAN. The CA is therefore the whole identity system:

- Use a CA created for this agent's clients only. Do not reuse a CA that signs
  anything else, and do not use a public CA.
- Whoever can use the CA key can mint a client. Keep the CA key offline or on
  a machine that is not the agent host, mode `0600`, and sign client
  certificates on request.
- Keep the clocks on the agent and on ponte in sync: the verifier checks the
  certificate's validity period, so a wrong clock makes every handshake fail.

### Create the certificates with `openssl`

The commands below use OpenSSL 3 and ECDSA P-256; RSA also works. They create
everything in `/etc/portuale-agent/tls`. A stricter deployment runs the CA
commands on a machine that keeps `ca.key` off the agent host, then copies only
`ca.crt`, `server.crt` and `server.key` to the agent. Issue client certificates
with `extendedKeyUsage=clientAuth`, as below; the agent checks the chain, not
the name. Generate the client key where ponte runs, or copy it there once and
delete the copy from the agent.

```sh
install -d -m 0700 /etc/portuale-agent/tls
cd /etc/portuale-agent/tls

# The CA. This is the only thing that decides which clients are accepted.
openssl genpkey -algorithm EC -pkeyopt ec_paramgen_curve:P-256 -out ca.key
openssl req -x509 -new -key ca.key -sha256 -days 3650 \
  -subj "/CN=portuale-agent client CA" \
  -addext "basicConstraints=critical,CA:TRUE" \
  -addext "keyUsage=critical,keyCertSign,cRLSign" \
  -out ca.crt

# The server certificate. ponte checks the name it dials, so put the address
# you will connect to in subjectAltName. The agent itself checks no name.
openssl genpkey -algorithm EC -pkeyopt ec_paramgen_curve:P-256 -out server.key
openssl req -new -key server.key -subj "/CN=portuale-agent" -out server.csr
printf '%s\n' \
  'basicConstraints=critical,CA:FALSE' \
  'keyUsage=critical,digitalSignature' \
  'extendedKeyUsage=serverAuth' \
  'subjectAltName=DNS:portuale-agent,IP:127.0.0.1' > server.ext
openssl x509 -req -in server.csr -CA ca.crt -CAkey ca.key -CAcreateserial \
  -days 825 -sha256 -extfile server.ext -out server.crt

# One client certificate per ponte instance, short-lived by design: 30 days,
# renewed on a timer (see "Out of scope and known residues"). Use a real name
# in a comment beside the certificate; the agent does not read it.
openssl genpkey -algorithm EC -pkeyopt ec_paramgen_curve:P-256 -out client.key
openssl req -new -key client.key -subj "/CN=ponte" -out client.csr
printf '%s\n' \
  'basicConstraints=critical,CA:FALSE' \
  'keyUsage=critical,digitalSignature' \
  'extendedKeyUsage=clientAuth' > client.ext
openssl x509 -req -in client.csr -CA ca.crt -CAkey ca.key -CAcreateserial \
  -days 30 -sha256 -extfile client.ext -out client.crt

rm -f server.csr client.csr server.ext client.ext
chown root:root ca.key server.key client.key
chmod 0600 ca.key server.key client.key
openssl verify -CAfile ca.crt server.crt client.crt
```

`openssl verify` must print `OK` for both certificates. The agent's own check
covers only `--tls-key` (the server key). Guard `ca.key` yourself: it is the
key that can mint clients. The client key lives with ponte and should be
readable only by the user ponte runs as.

### Key file permissions

`--tls-key` must be owned by root and not readable by group or others, or the
agent refuses to start and names the file. Use mode `0600` (or `0400`); `0640`
is refused even when the group is root's. This keeps a local unprivileged user
from copying the server key.

### The systemd socket and the three flags

`portuale-agent-tcp.socket` is shipped but has no `ListenStream=` and is not
enabled. Add the address in a drop-in; **`systemctl enable` fails until that
drop-in exists**, because systemd refuses a socket unit with no listen
setting:

```sh
install -d /etc/systemd/system/portuale-agent-tcp.socket.d
cat >/etc/systemd/system/portuale-agent-tcp.socket.d/10-listen.conf <<'EOF'
[Socket]
ListenStream=0.0.0.0:7443
EOF
```

Replace `0.0.0.0:7443` with the address and port ponte will dial. The socket
unit passes the descriptor to `portuale-agent.service` with
`FileDescriptorName=tcp`; the agent picks its listeners by name, never by
position, so the Unix and TCP sockets can arrive in either order.

The service also needs the three TLS flags: `--tls-cert` (the server
certificate), `--tls-key` (its private key) and `--client-ca` (the dedicated
CA). Add a service drop-in, because the shipped unit starts the Unix-socket
agent and the agent refuses to start when it is given a TCP descriptor without
TLS files:

```sh
install -d /etc/systemd/system/portuale-agent.service.d
cat >/etc/systemd/system/portuale-agent.service.d/10-tls.conf <<'EOF'
[Service]
ExecStart=
ExecStart=/usr/bin/portuale-agent --job-scope systemd --tls-cert /etc/portuale-agent/tls/server.crt --tls-key /etc/portuale-agent/tls/server.key --client-ca /etc/portuale-agent/tls/ca.crt
EOF
```

Then:

```sh
systemctl daemon-reload
systemctl enable --now portuale-agent-tcp.socket
systemctl status portuale-agent.service portuale-agent-tcp.socket
```

Both sockets are always enabled together in production: the Unix socket starts
`portuale-agent.service` and always passes the Unix listener, and the TCP
drop-in adds the second listener to that same process. There is no TCP-only
mode; the agent never starts with the TCP socket alone. A missing TLS file, a
readable key or a validator that is not the allowlist stops that whole process,
including the Unix socket, so apply both drop-ins before enabling the TCP
socket.

A firewall rule that admits only ponte's address (or container network) is
still worth having: TLS decides who may run jobs, not who may open a
connection.

### The client side

ponte needs `client.crt`, `client.key` and a copy of `ca.crt`. It must speak
TLS 1.3, offer ALPN `portuale-agent/0`, and use the address that is in the
server certificate's `subjectAltName`. The TLS client is ponte's work (#979
residue), not part of this repository.

## Out of scope and known residues

- **No revocation list; short-lived client certificates instead.** The agent
  checks no CRL and does no OCSP lookup, and it enforces no maximum validity: a
  certificate signed by the CA works until it expires. The policy is to issue
  each client certificate for at most 30 days (`-days 30` above) and renew it
  with a cron job or a systemd timer on the client host before it expires, so a
  lost or stolen key stops working within one renewal period. For an emergency,
  rotate the client CA: create a new CA, issue a new server certificate and new
  client certificates, restart the agent with the new `--client-ca`, and
  destroy the old CA key. Rotation also invalidates every other client, so it
  is the last resort rather than the routine renewal.
- **No rate limit beyond the connection cap.** There is a 16-connection cap
  and a 10 s handshake timeout, but no per-client quota, no limit on how many
  jobs one client queues, and no idle timeout after a successful handshake. A
  valid client can hold all 16 slots.
- **No client-name check.** Subject, SAN and EKU are not read, so
  certificates cannot be told apart by name. The one exception is the root
  shell's audit line: starting one writes `portuale-agent: root shell
  started by <peer>` to stderr, with the Unix uid or the TLS client
  certificate's SHA-256 fingerprint.
- **No per-client job isolation.** Every authenticated client sees and can
  kill, type into, resize, attach to and cancel every job.
- **A forced kill is refused while a job is merging a package.** `kill` answers
  `Refused` with `job is merging a package; use cancel`; `cancel` stays
  available and avoids a half-merged package. The agent knows this from the
  `merge_start`/`merge_done` boundaries `portuale` writes on the job's event
  pipe. A job whose merge state is unknown (an adopted job, or a program that
  has never written an event) is refused when its program can merge
  (the programs listed under "Forced kill") and allowed otherwise; an adopted
  job under `--job-scope none` has no pidfd, so a kill that passes the merge
  check still answers `JobNotRunning`. Two windows remain: a process that
  called `setsid` has left the job's session and is not reached under
  `--job-scope none`, and a replaced same-slot instance is unmerged without a
  bracket of its own (a bracket for a same-version reinstall would nest for the
  same cpv). The replace loop runs inside the new package's bracket, so it is
  covered there; a cleanup that unmerges after a failed merge is not.
- **No sandbox around a job.** An accepted `emerge` runs as root and does what
  the allowlist permits; the TLS layer does not narrow that. The same holds
  for an accepted `mrg` job: its `--remote-ssh-args`, `--remote-key-file` and
  `--remote-portuale-binary` options allow arbitrary ssh command execution,
  use of any key file the agent user can read, and shipment of any file the
  agent user can read (see "Threat model of the `mrg` class").
- **TCP is opt-in and off by default.** Nothing listens on a network address
  until the administrator adds `ListenStream=` and enables the socket.
- **No non-TLS fallback.** There is no token, no plain-TCP mode and no way to
  disable client-certificate verification.

## Verification pointers

These tests pin the mitigations; they are added by the plan's Task 3 and Task
4 and run with `cargo test --release -p portuale-agent`.

| Mitigation | Test |
|---|---|
| Authorised client lists jobs | `good_client_lists_jobs` |
| No client certificate is refused | `no_client_cert_refused` |
| A certificate from another CA is refused | `foreign_ca_refused` |
| An expired certificate is refused | `expired_cert_refused` |
| A plain-TCP peer gets no byte | `plain_tcp_gets_no_bytes` |
| TLS 1.2 is refused | `tls12_client_refused` |
| A stalled handshake times out | `stalled_handshake_times_out` |
| The seventeenth connection is closed | `seventeenth_connection_is_closed` |
| Listeners are chosen by fd name | `fd_names_decide_the_listener` |
| A TCP descriptor without TLS files refuses to start | `tcp_fd_without_tls_files_refuses_to_start` |
| A world- or group-readable key is refused | `refuses_a_readable_key` |
| A key not owned by root is refused | `refuses_a_key_not_owned_by_root` |
| The TCP loop needs the allowlist | `tcp_needs_the_allowlist_validator` |

The allowlist and program-path rules have their own tests in
`crates/portuale-agent/src/auth.rs` and `crates/portuale-agent-proto`; the
program-path test names are listed in
[`../LLM/code-notes/portuale-agent/auth.md`](../LLM/code-notes/portuale-agent/auth.md).

## See also

- [`architecture.md`](architecture.md) for the crates around the agent.
- [`../packaging/systemd/portuale-agent.socket`](../packaging/systemd/portuale-agent.socket)
  and [`../packaging/systemd/portuale-agent.service`](../packaging/systemd/portuale-agent.service)
  for the units the drop-ins extend.
- [`../../ponte/docs/architecture.md`](../../ponte/docs/architecture.md) for
  ponte's side of the protocol.
