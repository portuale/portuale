# 02.995 Task 5 — the attach/root-shell probe, Unix and mTLS

Plan: [`../../02.995-agent-attach-root-shell.opus.md`](../../02.995-agent-attach-root-shell.opus.md),
Task 5 Step 1. Owner go-ahead 2026-12-06 (run both remaining probes). The probe
uses the static musl binaries and the two-container setup of
[`../02.979/probe.md`](../02.979/probe.md) (Debian 13 systemd container A,
Debian trixie client container B, a podman network, the certificate recipe).

## Provenance

| Item | Value |
|---|---|
| portuale | `c6504aca` (`main`, the 2026-12-05 batch merge) |
| binaries | `portuale-agent` sha256 `0239822c85720beb025a2345d98f95b0f3dac79c8b508a4c4650050f46ba8652`; `attach_client` `ef6c41a11e86800ea6728e5648c1f6e6e548b65963489b6a892f1b62ed9a6d0f` (committed as `915a3858`) |
| container A | `pa-a`, `pa1012` network, `10.89.79.10`, systemd 257 |
| container B | `pa-b`, `10.89.79.11`, `docker.io/library/debian:trixie`; only `/opt/attach_client` and the client certificate |
| agent | `portuale-agent --job-scope systemd --allow-root-shell --tls-cert ... --tls-key ... --client-ca ...` |
| units | `portuale-agent.service`, `portuale-agent.socket` (Unix), `portuale-agent-tcp.socket` with `ListenStream=0.0.0.0:7443` |

`/etc/portuale/tls` on A holds the server key (0600 root) and the CA; B holds
the client certificate and key. The server certificate's SAN includes
`pa-a`/`10.89.79.10`; the client is `CN=ponte`.

## The Unix socket

```
run /bin/bash -l  -> job 1796517686809-0000126-000000
attach, type id   -> root@pa-a:/# id
                     uid=0(root) gid=0(root) groups=0(root)
detach, reattach  -> echo unix-reattach-ok ; unix-reattach-ok
type exit         -> logout, the job ends
```

The attachment's first screen is the formatted terminal, the typed line reaches
the PTY as `AttachInput`, and output returns as `AttachData`; closing stdin
detaches after the linger and the shell keeps running for the reattach.

## The mTLS socket, from another container

```
pa-b$ /opt/attach_client --server 10.89.79.10:7443 --ca ... --cert ... --key ... --run /bin/bash -l
job=1796517691103-0000126-000001
pa-b$ ... --job 1796517691103-0000126-000001  (stdin: id)
uid=0(root) gid=0(root) groups=0(root)
```

The same `attach`, `AttachInput` and `AttachData` messages run over the
mutually authenticated TLS 1.3 connection; no change to the protocol.

## Audit lines

```
portuale-agent: root shell started by 0
portuale-agent: root shell started by 3843846e53e3ef126f71c0fe4c5e3a8fd834d737026b7a2f5fddab9cefcf4135
```

The first is the Unix peer (uid 0); the second is the SHA-256 of the TLS
client's end-entity certificate. This is the audit-line exception the docs
record for the "no client identity" out-of-scope bullet.

## The dispatch-conf step cannot run as the plan wrote it

The plan's Step 1 also asks for a `dispatch-conf` job. The agent's allowlist
admits only `emerge`, `revdep-rebuild` and `qcheck` (`portuale-agent-proto`'s
`validate_argv`), so the request is refused before anything runs:

```
attach_client --run /usr/bin/portuale dispatch-conf
attach_client: run refused: InvalidArg(InvalidArg { index: 0, token: "/usr/bin/portuale", reason: "program not allowed" })
```

The attach mechanism itself is proven with the root shell above; the
config-file update path needs an allowlist decision, filed as residue **#1016** at
close-out. The positive twin (the applet allowed and run over `attach`) is in [`probe-1019.md`](probe-1019.md). The plan's intent — an interactive job
answered through `attach` — is met by the shell.

## Gate

The code was covered by the batch tail gate (`/var/tmp/opencode/gate-batch-4.log`:
workspace 5132 passed / 0 failed, contract 5230 passed / 0 failed). This probe
adds evidence only; no separate gate was re-run.

Raw captures: [`probe-raw/`](probe-raw/) (units, run/attach/reattach outputs,
audit, dispatch-conf refusal).
