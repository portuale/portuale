# crates/sestante/src/host.rs
`--host=NAME`: run the applet over SSH and relay its answer, never falling back to a local query.
`--host=NAME` (#857, slice S5).

## fn run

Runs `sestante <applet> <args>` through `ssh -o BatchMode=yes -- NAME` and writes the remote stdout and stderr to ours
unchanged; the remote exit status is ours. Exit 255 (ssh's own code for "cannot connect") adds the line
`<applet>: cannot reach host NAME`; a failure to start `ssh` is 255 too. Nothing ever falls back to a local answer, which
would describe the wrong machine. Every argument, including `--vdb`, `--root` and `--json`, is sent to the remote
sestante, which parses them there; only `--host` is taken off. `$SESTANTE_SSH` replaces the `ssh` program and
`$SESTANTE_REMOTE` the remote program name (default `sestante`, which must be on the remote `PATH`); the tests use
both with a stub `ssh` that runs the command locally.

## fn strip

`--host` with no value is left in place so the common-option parser reports it; it must not turn into a silent local run.

## fn quote

Arguments are single-quoted for the remote shell, so a name with spaces or quotes arrives intact.
