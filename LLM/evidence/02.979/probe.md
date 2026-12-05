# 02.979 Task 5 — the agent over TCP, from another container

Two containers on one podman network: A runs systemd, both socket units and the
agent; B has only the `tls_client` example and a client certificate. The client
opens a mutually authenticated TLS 1.3 connection to A, sends `run` for
`["/usr/bin/portuale","emerge","-1","=dev-libs/p980sig-1"]`, follows a tail
view at 10 fps, and prints the final job record. A second run without a client
certificate is refused at the handshake.

Plan: [`../../02.979-agent-network-transport.opus.md`](../../02.979-agent-network-transport.opus.md),
Task 5. Brief: `.superpowers/sdd/2026-12-04-976-984/02.979-t5.md`. Container
recipe: [`../02.976/s6b.md`](../02.976/s6b.md), "Container probe with systemd";
the real `emerge` under the agent is [`../02.976/s7.md`](../02.976/s7.md).

## Provenance (2026-12-05)

- `portuale` checkout `/home/vivo/repo/PORTUALE/portuale`, branch
  `backlog/979-agent-tcp`, HEAD
  `127680da164208cea7a6e360dbc16056d797ee06`
  (`Take the agent's TCP socket from systemd when enabled (#979)`); the
  example is the only new source file, and
  `LLM/evidence/02.979/probe.md` is added with it.
- `pmtest` at `/home/vivo/repo/PORTUALE/pmtest`, same branch, `fixtures/`
  mounted read-only at `/pmtest` (repo `repo`, profile
  `repo/profiles/default`, `repos.conf` with relative locations).
- Host: Gentoo, rustc/cargo 1.99.0 (`b940084d7`/`5f94df478`), podman 6.1.4
  (rootless user scope).
- Alpine 3.24.1 build container: rustc 1.96.1 (the workspace floor); both
  binaries and the example are static musl there, no dynamic section.
- Container A: Debian 13 (trixie) systemd 257.13-1~deb13u1. Alpine has no
  systemd package (checked in S6b), so the systemd host is Debian and the
  binaries are the static Alpine/musl ones.
- Container B: plain `docker.io/library/debian:trixie`, no portuale or agent
  binary (`command -v portuale`, `command -v portuale-agent` both print
  "absent"); only the static musl `tls_client` and the certificates.

| Item | Value |
|---|---|
| network | `pa979`, id `b8256b6d11afb2feff0c9abb731349f32bf621b6d64be609841fe06e5bd9a3af`, subnet `10.89.79.0/24` |
| container A | `pa-a`, id `d077575ce956dcab4f5b913dec30f964babbbb997f43cea7a1224307d397d9bb`, hostname `pa-a`, IP `10.89.79.10` |
| container B | `pa-b`, id `d0e60287e91682171aa3562a4b95e6a037b47ff23df40f4bdded0915b239e79c`, hostname `pa-b`, IP `10.89.79.11` |
| systemd image | `localhost/portuale-979-systemd`, id `0db8f46b58a6df3baf317de6bbe9207db630d6c424e22e9b91259cb7f05d40e0` (Debian trixie + `systemd systemd-sysv dbus`) |
| Alpine build image | `docker.io/library/alpine:3.24.1`, id `d529dd0c6e5597ac7e4a3e2dea65c3fcc6173f4cae713c409265c1dd9914a11b` |
| Debian base | `docker.io/library/debian:trixie`, id `28c78786d96ae39c25f486212a5cbfd48b2f9755c559a161a17e199ec3023d72` |

## Binaries

Built inside `alpine:3.24.1` with `CARGO_NET_OFFLINE=true`, the host cargo
registry mounted read-only, and
`cargo build --release --target x86_64-alpine-linux-musl -p portuale
-p portuale-agent --bins --example tls_client` (19.66 s, then 2 m 06 s for the
`--bins` pass, 14.23 s for the example after the marker-line change).

| Binary | Size | sha256 | Linkage |
|---|---|---|---|
| `portuale-agent` | 5,311,640 B | `f2d33cddebf8a3614d0b2b6cb69907770c8aef450cee693b832a3469e4412ff6` | static, no dynamic section |
| `portuale` | 29,474,320 B | `4414461ae33480c9e7cd22a3ea0b7e077cf8ba63e4e11f4964335a92401bb028` | static, no dynamic section |
| `examples/tls_client` | 2,880,520 B | `acc07882fbdef13d552e2440eab1f26ec0852747317882deca06f8c85567d404` | static, no dynamic section |

`sha256sum` inside the containers matches the table:
`/usr/bin/portuale`, `/usr/bin/portuale-agent` in A and `/opt/probe/tls_client`
in B.

## Containers and units

```sh
podman network create --subnet 10.89.79.0/24 pa979
podman build -t localhost/portuale-979-systemd -f Containerfile.systemd .
podman run -d --name pa-a --hostname pa-a --network pa979 --ip 10.89.79.10 \
  --systemd=always --privileged \
  -v /home/vivo/repo/PORTUALE/pmtest/fixtures:/pmtest:ro,Z \
  localhost/portuale-979-systemd
podman run -d --name pa-b --hostname pa-b --network pa979 --ip 10.89.79.11 \
  docker.io/library/debian:trixie sh -c 'sleep infinity'

podman cp .../x86_64-alpine-linux-musl/release/portuale-agent pa-a:/usr/bin/portuale-agent
podman cp .../x86_64-alpine-linux-musl/release/portuale       pa-a:/usr/bin/portuale
podman cp packaging/systemd/portuale-agent.service            pa-a:/etc/systemd/system/
podman cp packaging/systemd/portuale-agent.socket             pa-a:/etc/systemd/system/
podman cp packaging/systemd/portuale-agent-tcp.socket         pa-a:/etc/systemd/system/
podman cp server.crt server.key ca.crt                        pa-a:/etc/portuale/tls/
podman cp examples/tls_client                                 pa-b:/opt/probe/tls_client
podman cp client.crt client.key ca.crt foreign-ca.crt         pa-b:/etc/portuale/tls/

podman exec pa-a sh -c '
  chmod 0755 /usr/bin/portuale /usr/bin/portuale-agent
  chown 0:0 /etc/portuale/tls/*
  chmod 0600 /etc/portuale/tls/server.key
  chmod 0644 /etc/portuale/tls/server.crt /etc/portuale/tls/ca.crt
  groupadd -g 1001 ponte
  groupadd -g 250 portage
  mkdir -p /var/lib/portuale-agent/jobs
  systemctl daemon-reload
  systemctl enable --now portuale-agent-tcp.socket
  systemctl start portuale-agent.service'
podman exec pa-a apt-get install -y --no-install-recommends \
  bzip2 pax-utils binutils file python3
```

Inside A the server key is root-owned and mode `0600`; the agent started, so
its `check_key_file` check accepted it:

```
$ podman exec pa-a ls -l /etc/portuale/tls
-rw-r--r-- 1 root root 639 ... ca.crt
-rw-r--r-- 1 root root 709 ... server.crt
-rw------- 1 root root 241 ... server.key
```

### Drop-ins

`/etc/systemd/system/portuale-agent-tcp.socket.d/10-listen.conf`:

```ini
[Socket]
ListenStream=0.0.0.0:7443
```

`/etc/systemd/system/portuale-agent.service.d/10-portage-tls.conf`:

```ini
[Service]
Environment=PORTAGE_CONFIGROOT=/pmtest
Environment=ROOT=/
Environment=EMERGE_DEFAULT_OPTS=
ExecStart=
ExecStart=/usr/bin/portuale-agent --job-scope systemd --tls-cert /etc/portuale/tls/server.crt --tls-key /etc/portuale/tls/server.key --client-ca /etc/portuale/tls/ca.crt
```

The shipped `portuale-agent-tcp.socket` carries no `ListenStream=` and the
service carries no TLS flags, so the TCP unit needs **both** drop-ins: the
address on the socket unit and the three flags on the service unit. Enabling the
TCP socket pulls in the Unix socket (`Requires=`/`After=` on the service) and
one agent process serves both descriptors.

### systemd

```
$ podman exec pa-a systemctl status portuale-agent.service portuale-agent.socket portuale-agent-tcp.socket --no-pager --lines=0
● portuale-agent.service - portuale agent (root job runner for ponte)
     Loaded: loaded (/etc/systemd/system/portuale-agent.service; disabled; preset: enabled)
    Drop-In: /etc/systemd/system/portuale-agent.service.d
             └─10-portage-tls.conf
     Active: active (running) since Sat 2026-12-05 00:29:53 UTC; 1min 27s ago
TriggeredBy: ● portuale-agent-tcp.socket
             ● portuale-agent.socket
   Main PID: 124 (portuale-agent)
   FD Store: 0 (limit: 64)
             └─124 /usr/bin/portuale-agent --job-scope systemd --tls-cert ... --client-ca ...

● portuale-agent.socket - portuale agent socket
     Active: active (running)
   Triggers: ● portuale-agent.service
     Listen: /run/portuale/agent.sock (Stream)

● portuale-agent-tcp.socket - portuale agent TCP socket
     Active: active (running)
    Drop-In: /etc/systemd/system/portuale-agent-tcp.socket.d
             └─10-listen.conf
   Triggers: ● portuale-agent.service
     Listen: 0.0.0.0:7443 (Stream)
```

```
$ podman exec pa-a systemctl show portuale-agent.service \
    -p MainPID -p NFileDescriptorStore -p ExecStart -p Environment -p TriggeredBy
MainPID=124
NFileDescriptorStore=0
ExecStart={ path=/usr/bin/portuale-agent ; argv[]=/usr/bin/portuale-agent --job-scope systemd --tls-cert /etc/portuale/tls/server.crt --tls-key /etc/portuale/tls/server.key --client-ca /etc/portuale/tls/ca.crt ; ... }
Environment=HOME=/root PORTAGE_CONFIGROOT=/pmtest ROOT=/ EMERGE_DEFAULT_OPTS=
TriggeredBy=portuale-agent-tcp.socket portuale-agent.socket
```

The process holds both listening sockets, and the inodes match the two socket
units. The agent removed `LISTEN_FDS`/`LISTEN_FDNAMES` from its own environment
before the jobs start (that is why the `Environment=` line has neither):

```
$ podman exec pa-a cat /proc/net/tcp | awk '$2 ~ /:1D13$/ {print $2, $4, $10}'
00000000:1D13 0A 343422679          # 0.0.0.0:7443, fd 3
$ podman exec pa-a grep agent.sock /proc/net/unix
000000008b7bf359: ... 01 343438228 /run/portuale/agent.sock   # fd 4

$ podman exec pa-a sh -c 'ls -l /proc/124/fd'
1 -> socket:[343408018]
2 -> socket:[343408018]
3 -> socket:[343422679]             # tcp listener
4 -> socket:[343438228]             # unix listener
5 -> anon_inode:[eventpoll]
...
```

Both transports were exercised in the same process: a Unix-socket `list` from
inside A printed `{"result":"list","jobs":[]}` before the job, and the TCP
client below ran the job. After the job
`systemd-analyze fdstore portuale-agent.service` reported
`No file descriptors in fdstore of 'portuale-agent.service'.`
(`NFileDescriptorStore=0`); the job was short and the descriptor-store entry is
removed when the job ends, as in S6b.

## Certificates

The recipe is the one in [`../../../docs/portuale-agent-network.md`](../../../docs/portuale-agent-network.md),
with OpenSSL 3.6.5 on the host, ECDSA P-256, and A's network name and IP in the
server SAN:

```sh
openssl genpkey -algorithm EC -pkeyopt ec_paramgen_curve:P-256 -out ca.key
openssl req -x509 -new -key ca.key -sha256 -days 3650 \
  -subj "/CN=portuale-agent client CA" \
  -addext "basicConstraints=critical,CA:TRUE" \
  -addext "keyUsage=critical,keyCertSign,cRLSign" -out ca.crt

openssl genpkey -algorithm EC -pkeyopt ec_paramgen_curve:P-256 -out server.key
openssl req -new -key server.key -subj "/CN=portuale-agent" -out server.csr
printf '%s\n' \
  'basicConstraints=critical,CA:FALSE' \
  'keyUsage=critical,digitalSignature' \
  'extendedKeyUsage=serverAuth' \
  'subjectAltName=DNS:pa-a,DNS:localhost,IP:10.89.79.10,IP:127.0.0.1' > server.ext
openssl x509 -req -in server.csr -CA ca.crt -CAkey ca.key -CAcreateserial \
  -days 825 -sha256 -extfile server.ext -out server.crt

openssl genpkey -algorithm EC -pkeyopt ec_paramgen_curve:P-256 -out client.key
openssl req -new -key client.key -subj "/CN=ponte" -out client.csr
printf '%s\n' \
  'basicConstraints=critical,CA:FALSE' \
  'keyUsage=critical,digitalSignature' \
  'extendedKeyUsage=clientAuth' > client.ext
openssl x509 -req -in client.csr -CA ca.crt -CAkey ca.key -CAcreateserial \
  -days 825 -sha256 -extfile client.ext -out client.crt
```

```
$ openssl verify -CAfile ca.crt server.crt client.crt
server.crt: OK
client.crt: OK

$ openssl x509 -in server.crt -noout -subject -issuer -dates -ext subjectAltName
subject=CN=portuale-agent
issuer=CN=portuale-agent client CA
notBefore=Dec  5 00:29:22 2026 GMT
notAfter=Mar  9 00:29:22 2029 GMT
X509v3 Subject Alternative Name:
    DNS:pa-a, DNS:localhost, IP Address:10.89.79.10, IP Address:127.0.0.1

$ openssl x509 -in client.crt -noout -subject -issuer -ext extendedKeyUsage
subject=CN=ponte
issuer=CN=portuale-agent client CA
X509v3 Extended Key Usage:
    TLS Web Client Authentication
```

A second, unrelated CA (`foreign-ca.crt`) was created only for the wrong-CA
check; it signs nothing the agent trusts.

## The client (`examples/tls_client.rs`)

The example is a small `#[tokio::main(flavor = "current_thread")]` program using
only the agent's existing dependencies (`rustls` 0.23 with `ring`,
`tokio-rustls`, `rustls-pki-types` through `rustls::pki_types`). It reads
`--server HOST:PORT --ca PEM [--cert PEM --key PEM] [--frames N]`, offers TLS
1.3 with ALPN `portuale-agent/0`, and uses `portuale-agent-proto`'s
`encode_json`/`write_frame`/`read_frame`/`decode_json` for every message, so the
wire framing is the same as on the Unix socket. It sends `run` for
`["/usr/bin/portuale","emerge","-1","=dev-libs/p980sig-1"]` (the agent adds
`--ignore-default-opts`), opens a tail view at 10 fps over 48 rows, prints every
frame's `seq`, `total_lines`, `first_line`, changed-line count and mode, prints
the text of any frame line containing `>>> Emerging (1 of 1)`, polls `get`, and
prints the final job record. Without `--cert`/`--key` it uses
`with_no_client_auth()`.

The client runs only TCP; B has no agent and no portuale binary.

## Recorded run: with the client certificate

```
$ podman exec pa-b /opt/probe/tls_client \
    --server 10.89.79.10:7443 \
    --ca /etc/portuale/tls/ca.crt \
    --cert /etc/portuale/tls/client.crt \
    --key /etc/portuale/tls/client.key --frames 40
connected: version=Some(TLSv1_3) alpn=Some("portuale-agent/0")
run: job 1796430663852-0000124-000001
view: 1
emerging line: >>> Emerging (1 of 1) dev-libs/p980sig-1::testrepo
frame: seq=0 total_lines=4 first_line=0 lines=4 mode=Tail emerging=true
get: state=Running total_lines=4 exit=None
frame: seq=1 total_lines=8 first_line=0 lines=4 mode=Tail emerging=false
get: state=Running total_lines=9 exit=None
frame: seq=2 total_lines=9 first_line=0 lines=1 mode=Tail emerging=false
frame: seq=3 total_lines=10 first_line=0 lines=1 mode=Tail emerging=false
get: state=Done total_lines=10 exit=Some(0)
final: {
  "job": "1796430663852-0000124-000001",
  "state": "done",
  "argv": [
    "/usr/bin/portuale",
    "emerge",
    "--ignore-default-opts",
    "-1",
    "=dev-libs/p980sig-1"
  ],
  "cols": 160,
  "rows": 48,
  "created_at_ms": 1796430663853,
  "started_at_ms": 1796430663853,
  "ended_at_ms": 1796430664234,
  "exit": 0,
  "total_lines": 10,
  "last_event": "exit 0"
}
summary: frames=4 emerging=true state=Done exit=Some(0)
$ echo $?
0
```

**Exit status: 0. Total lines: 10. Frames: 4 (one complete frame at `view`,
three pushed by the 10 fps ticker).** The `>>> Emerging (1 of 1)` line is in
frame `seq=0`, printed from the frame itself. The complete S7 `>>>` sequence is
also in the job's `pty.raw`:

```
Calculating dependencies ... done!
Dependency resolution took 0.02 s (backtrack: 0/20).
>>> Emerging (1 of 1) dev-libs/p980sig-1::testrepo
!!! /usr/bin/sandbox not found (for FEATURES="sandbox"); src_* phases run without filesystem confinement
>>> Install dev-libs/p980sig-1 into /var/tmp/portage/dev-libs/p980sig-1/image
>>> Completed installing dev-libs/p980sig-1 into /var/tmp/portage/dev-libs/p980sig-1/image
 * Final size of build directory:   1 KiB
 * Final size of installed tree:  206 KiB
>>> Installing (1 of 1) dev-libs/p980sig-1::testrepo
>>> Completed (1 of 1) dev-libs/p980sig-1::testrepo
```

The merge really happened inside A: `/usr/bin/p980sig` prints
`p980sig version 1`, `/usr/share/p980sig` has 200 files, and
`/var/db/pkg/dev-libs/p980sig-1/CONTENTS` exists.

A `list` from the Unix socket after the run (same agent process) shows the two
jobs from this container, both `done`, exit 0:

```json
{"result":"list","jobs":[
  {"job":"1796430663852-0000124-000001","state":"done", ... "exit":0,"total_lines":10,"last_event":"exit 0"},
  {"job":"1796430615606-0000124-000000","state":"done", ... "exit":0,"total_lines":18,"last_event":"exit 0"}]}
```

The first job (`…-000000`) was a first pass used while the example was being
adjusted to print the marker line; its package was removed again and the run
above is the recorded one. No job was added by either refused connection below
(the list has exactly those two).

## Without a client certificate

```
$ podman exec pa-b /opt/probe/tls_client \
    --server 10.89.79.10:7443 --ca /etc/portuale/tls/ca.crt
connected: version=Some(TLSv1_3) alpn=Some("portuale-agent/0")
tls_client: read: frame I/O failed: received fatal alert: CertificateRequired
$ echo $?
1
```

TLS 1.3 verifies the client certificate after the client's `Finished`, so the
client's handshake call can return before the server's refusal arrives; the
first read then gets the fatal `CertificateRequired` alert and the agent
processes no protocol byte. This is the same shape as the Task 3 test
`no_client_cert_refused` (which accepts either a handshake error or a closed
connection).

For completeness, a client that trusts a different CA fails before any client
certificate is looked at:

```
$ podman exec pa-b /opt/probe/tls_client --server 10.89.79.10:7443 \
    --ca /etc/portuale/tls/foreign-ca.crt \
    --cert /etc/portuale/tls/client.crt --key /etc/portuale/tls/client.key
tls_client: TLS handshake with 10.89.79.10:7443 failed: invalid peer certificate: UnknownIssuer
$ echo $?
1
```

## Against the brief

| Requirement | Result |
|---|---|
| A: systemd + agent with both sockets, TCP on its network address | `pa-a`, `LISTEN /run/portuale/agent.sock` and `0.0.0.0:7443`, one process with both fds |
| B: only `tls_client` and a client certificate | `pa-b`, no portuale/agent binary; static client + certs |
| `run ["/usr/bin/portuale","emerge","-1","=dev-libs/p980sig-1"]` from B | job `1796430663852-0000124-000001` over TLS on `10.89.79.10:7443` |
| exit status 0 | 0 |
| `>>> Emerging (1 of 1)` in the frames | `emerging line: >>> Emerging (1 of 1) dev-libs/p980sig-1::testrepo`, frame `seq=0` |
| total lines / frames | 10 / 4 |
| without a certificate: handshake failure | `received fatal alert: CertificateRequired`, exit 1, no job created |
| key ownership/mode | server key `root:root 0600` in A; agent started |
| two-container recipe, TLS 1.3 + ALPN | `version=Some(TLSv1_3) alpn=Some("portuale-agent/0")` |

## Deviations

1. **The systemd host is Debian trixie, not Alpine** (Alpine ships no systemd
   package; S6b deviation reused). The agent and portuale are the static
   Alpine/musl builds, so the product ABI under test is musl; only the
   service manager's distro differs.
2. **The TCP unit needs two drop-ins, not one**: the address on
   `portuale-agent-tcp.socket` and the three TLS flags plus the job environment
   on `portuale-agent.service`. Without the service drop-in the agent refuses
   to start when it receives a `tcp` descriptor (Task 4), taking the Unix
   socket down with it.
3. **The no-certificate refusal is seen on the first read, not on connect**
   (TLS 1.3 post-`Finished` verification). The required failure is recorded
   above with its exact message.
4. **The recorded run is the second one in the container.** The first pass
   proved the path end to end; the example was then extended to print the
   marker line's text, the package was removed again, and the recorded run
   followed. The first job remains in the container's list and is shown above.
5. **The container needed the S7 runtime tools** (`bzip2`, `pax-utils`,
   `binutils`, `file`) and `groupadd portage 250`; with them the merge's
   postinst/strip steps succeed. `/usr/bin/sandbox` is absent, so portuale
   warns that `src_*` phases run without filesystem confinement, as in S7.

## Cleanup

`podman rm -f pa-a pa-b`, `podman network rm pa979`,
`podman rmi localhost/portuale-979-systemd`, and `rm -rf /var/tmp/979-probe`
(workspace, build target, certificates, transcripts). The containers' job
records live inside them and disappear with them. The host's `/` was never
written.

**Status: DONE**
