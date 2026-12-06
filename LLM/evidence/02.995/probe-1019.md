# 03.1019 — `dispatch-conf` as a real agent job over `attach`

Plan: [`../../03.1019-dispatch-conf-agent-job-probe.opus.md`](../../03.1019-dispatch-conf-agent-job-probe.opus.md),
Tasks 1-3. This is the positive twin of the refusal captured in
[`probe.md`](probe.md) ("The dispatch-conf step cannot run as the plan wrote
it"). The recipe is the two-container one of
[`../02.979/probe.md`](../02.979/probe.md) and `probe.md`. Raw captures:
[`probe-1019-raw/`](probe-1019-raw/).

## Provenance (2026-12-06)

| Item | Value |
|---|---|
| portuale | `1fa97491cd6183e5b80c61a13b0f0eba3aacd567` (branch `backlog/1012-1017-1019`), built from `git archive HEAD` in `/var/tmp/opencode/1019-src`, with one file overlaid: `crates/portuale-agent/examples/attach_client.rs` carrying the new `--events` action (not committed at build time) |
| build | `docker.io/library/alpine:3.25.0` (id `444018b91268…`), rustc 1.100.1 (Alpine), `CARGO_NET_OFFLINE=true`, host `~/.cargo/registry` and `~/.cargo/git` mounted read-only; `cargo build --release --target x86_64-alpine-linux-musl -p portuale -p portuale-agent -p sestante --bins --example attach_client --example tls_client` |
| binaries | `portuale-agent` `71b2df107f776582d43796a42d806f5eb4d324ff2cfafa33cbf05b5bbbe9acec`; `sestante` `13075766c5e7506b5a59e58afa2d45b02574c0d28bdcc6b2f37e6a7a5cc9a880`; `portuale` `b1b3b11bbe1ee0a3e20634400d827c8872502d28ccccc73ce02d331606a5b865`; `attach_client` `b41957856bda2ec268ea9216e03432b61efdb512fd0c3b3c60ed4e96ac73c31b`; `tls_client` `acfc5d4afb20f2328ac42672bfbf064e92655f43081f3997f6557ccb7a0a8039`; `readelf -d` on `portuale-agent`, `sestante`, `attach_client`: no dynamic section |
| network | `pa1019`, id `34c1c8bb1e7353ab54865d7c811688d000b3a3f4dd5347ed5ed7cd5589d1fd3c`, `10.89.79.0/24` |
| container A | `pa-a`, id `1b0f26784aefab45e82f3cf238273c1cdb51a9531d3e5d85f0d930e7da804a96`, `10.89.79.10`, image `localhost/portuale-probe-systemd` id `d89b4939097e…` (Debian trixie, systemd 257.13), no `nano`, no `EDITOR` |
| container B | `pa-b`, id `0422cdc1ccebb749b4599028db14f22cc5c4919e17443a1703419d9c34471e9e`, `10.89.79.11`, `docker.io/library/debian:trixie` id `28c78786d96a…`; only `/opt/attach_client` and the client certificate |
| certificates | the 02.979 recipe (ECDSA P-256, 30 days); server SAN `pa-a`, `localhost`, `10.89.79.10`, `127.0.0.1`; client `CN=ponte` |

The plan named `alpine:3.24.1` and the 02.995 image name
`localhost/portuale-979-systemd`. Neither could be used: Alpine 3.24.1 ships
rustc 1.96.1 and the workspace now requires 1.98.1 (`musl/Containerfile`
already builds on `alpine:3.25.0`), and the systemd image on this host is
`localhost/portuale-probe-systemd`. The workspace needs the git dependency
checkout (`brush`) too, so `~/.cargo/git` is mounted besides the registry.

## 1. Without `--allow-root-shell`: refused

Agent `ExecStart` has the three TLS flags and no `--allow-root-shell`
([`dropin-noflag.conf`](probe-1019-raw/dropin-noflag.conf)).

```
$ attach_client --socket /run/portuale/agent.sock --run /usr/bin/sestante dispatch-conf --auto
attach_client: run refused: InvalidArg(InvalidArg { index: 0, token: "/usr/bin/sestante", reason: "needs --allow-root-shell: its editor key is a root shell" })
$ attach_client ... --run /usr/bin/sestante etc-update -p
attach_client: run refused: InvalidArg(InvalidArg { index: 0, token: "/usr/bin/sestante", reason: "needs --allow-root-shell: its editor key is a root shell" })
```

([`refused.txt`](probe-1019-raw/refused.txt),
[`refused-etc-update.txt`](probe-1019-raw/refused-etc-update.txt).) The reason
is longer than the plan's `needs --allow-root-shell`; it starts with that text.

## 2. With the flag: `u`, `q`, `e`

The drop-in adds `--allow-root-shell` and nothing else
([`dropin-flag.conf`](probe-1019-raw/dropin-flag.conf)); `daemon-reload`,
`restart`. Before each run [`plant.sh`](probe-1019-raw/plant.sh) writes
`/etc/probe1019.conf` = `a=1\nb=1\n` and `/etc/._cfg0000_probe1019.conf` =
`a=2\nb=1\n`; `find /etc -name '._cfg????_*'` lists only that file.
[`key.sh`](probe-1019-raw/key.sh) runs the job, attaches with the keys on
stdin and records the files before and after.

`attach_client --run /usr/bin/sestante dispatch-conf` (no options) gives
`job=1796599627260-0000153-000000`; `printf 'u\n' | attach_client --job <id>`
(the first attempt, `run-u.txt`/`attach-u.txt`):

```
--- /etc/probe1019.conf
+++ /etc/._cfg0000_probe1019.conf
+a=2
-a=1
 b=1
[u]se new, [z]ap new, [s]kip, [q]uit, [m]erge, [t]oggle, [l]ook-merge, [e]dit, [h]elp: u
merged: /etc/probe1019.conf:
```

Afterwards: `/etc/probe1019.conf` is `a=2 b=1`; `/etc/._cfg*` is gone;
`/etc/config-archive/etc/probe1019.conf` holds `a=1 b=1` and
`/etc/config-archive/etc/probe1019.conf.dist` holds `a=2 b=1`; the job's
`meta.json` says `state done`, `exit 0` ([`jobs.txt`](probe-1019-raw/jobs.txt)).
The agent exited its attach with `AttachEnd` and `rc=0`.

| key | job | result |
|---|---|---|
| `u` | `…-000000` | file updated, update removed, old bytes archived, `done`/exit 0 |
| `q` | `…-000001`, `…-000002` | `pending: /etc/probe1019.conf: ._cfg0000_probe1019.conf`; file stays `a=1 b=1`, update stays, `done`/exit 0 ([`q.*`](probe-1019-raw/q.attach.txt)) |
| `e` then `q` | `…-000003` | `sh: 1: nano: not found`, the diff and prompt come back, then `q` leaves everything pending; no editor process is left ([`e.*`](probe-1019-raw/e.attach.txt)) |

The `e` key runs `sh -c "$EDITOR '<file>'"` for the job's user (`nano` when
`EDITOR` is unset); with an editor present it is a root shell, which is why the
rows need `--allow-root-shell`.

## 3. The event

A second connection runs `attach_client --socket … --events` (new in this
slice: subscribe to every job and print each event as a JSON line) while a
fresh `u` job runs ([`events.txt`](probe-1019-raw/events.txt)):

```
{"event":"state","job":"1796599654059-0000153-000004","state":"queued"}
{"event":"state","job":"1796599654059-0000153-000004","state":"running"}
{"event":"raw","job":"1796599654059-0000153-000004","line":"{\"ev\":\"file_changed\",\"path\":\"/etc/probe1019.conf\"}"}
{"event":"state","job":"1796599654059-0000153-000004","state":"done"}
```

The job id of the event lines is the one `key.sh` printed for the typed `u`
(`ev.run.txt`/`ev.attach.txt`); `/etc/probe1019.conf` ends as `a=2 b=1`. The
event line is the JSON event line (`{"ev":"file_changed","path":…}`), not the
`file_changed path=…` text the plan expected.

## 4. mTLS from container B

`pa-b$ /opt/attach_client --server 10.89.79.10:7443 --ca … --cert … --key …`
ran `dispatch-conf` (`job=1796599661047-0000153-000005`), attached with `u`,
and produced the same prompt and result (`tls.*`). The audit line carries the
certificate fingerprint, equal to
`openssl x509 -in client.crt -outform DER | sha256sum`:

```
portuale-agent: root shell started by 82ef4b53f3d9f145eb61c109d2efbc95af0364f3bef9fbfa7e42f18d8626be35
```

## 5. Audit lines

[`audit.txt`](probe-1019-raw/audit.txt): seven lines for seven accepted starts,
one per start (the refused requests wrote none): `root shell started by 0` for
the six Unix-socket jobs (`dispatch-conf` with `u`, `q`, `q`, `e`, the event
run, and `etc-update -p`) and the fingerprint line of section 4 for the mTLS
job.

## 6. `etc-update`

`etc-update -p` as a plain job (no attach): `job=1796599666445-0000153-000006`,
`state done`, `exit 0`; `pty.raw`/`screen.dat` hold
`pending: /etc/probe1019.conf: ._cfg0000_probe1019.conf` and the files were not
touched ([`eu.*`](probe-1019-raw/eu.jobrecord.txt)). Attaching to the finished
job shows an empty screen.

`etc-update --automode -9` never reaches the applet: the agent refuses it at
validation (`index: 3, token: "-9", reason: "not allowed for this job"`,
[`eu9.run.txt`](probe-1019-raw/eu9.run.txt)), so there is no `failed` job to
record. Run directly in the container the applet itself says
`etc-update: --automode -9 asks for confirmation in the original and sestante never prompts; use -7`, exit 2
([`eu9.direct.txt`](probe-1019-raw/eu9.direct.txt)).

## `musl/Containerfile` and `sestante`

The Containerfile builds with `--no-default-features`; the probe's own build
used the default features. A second Alpine 3.25.0 build of the same export with
`cargo build --release --target x86_64-alpine-linux-musl --no-default-features
-p sestante --bin sestante` finished in 1m53s, `readelf -d`: no dynamic
section, sha256 `a41b5f8ee02c5b6563a48cc9a9359f4f84861685363a0e7c8e12ed7ffb1e1105`.
The Containerfile now builds `--package sestante` and copies it to `/bin/sestante`
(not run through `musl/smoke_test.sh`).

## Cleanup

`podman rm -f pa-a pa-b`, `podman network rm pa1019`; the base images stay.
Scratch lives under `/var/tmp/opencode/1019-*`.
