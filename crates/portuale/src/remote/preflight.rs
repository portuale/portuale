//! Preflight gates checked before a remote merge.

use crate::pretend::json::json_string;
use crate::remote::*;

// --- Preflight -------------------------------------------------------------

/// Read-only gates, generated bash (no arrays, no `set -e` -- every gate
/// reports instead of aborting). `KEY=VALUE` on stdout, human log on
/// stderr. `@ROOT@`/`@WORKDIR@` are substituted server-side, pre-quoted.
/// `bin` is `(dirs, candidates)` from the client-binary search: per
/// candidate the full digest or `missing`, plus `uname -m` and each
/// directory's existence, writability and octal mode. `None` skips the
/// binary section (local transport without the override installs
/// nothing, so there is nothing to report).
pub(crate) fn preflight_script(
    root: &str,
    workdir: &str,
    bin: Option<(&[String], &[String])>,
) -> String {
    let mut script = format!(
        r#"echo "PREFLIGHT=1"
echo "BASH_MAJOR=${{BASH_VERSINFO[0]}}"
echo "BASH_MINOR=${{BASH_VERSINFO[1]}}"
for t in tar mkdir rm cat chmod ln find grep sed cmp stat readlink id tail sha256sum mv uname mktemp; do
  if command -v "$t" >/dev/null 2>&1; then echo "TOOL_$t=yes"; else echo "TOOL_$t=no"; fi
done
ROOT={root}
WORKDIR={workdir}
if [ -w "$ROOT" ]; then echo "ROOT_WRITABLE=yes"; else echo "ROOT_WRITABLE=no"; fi
if [ -d "$ROOT/var/db/pkg" ]; then echo "VDB_DIR=yes"; else echo "VDB_DIR=no"; fi
# The run executes scripts from here, so nobody else may own or write it. It
# stays once made: a removed one could be made again by somebody else.
others_can_write() {{
  local owner
  for owner in $(stat -c %u -- "$1"; stat -L -c %u -- "$1"); do
    [ "$owner" = 0 ] || [ "$owner" = "$(id -u)" ] || return 0
  done
  [ -n "$(find "$1/" -maxdepth 0 -perm -0002)" ]
}}
mkdir -p -m 700 -- "$WORKDIR" 2>/dev/null
if [ ! -d "$WORKDIR" ]; then
  echo "WORKDIR=uncreatable"
elif [ ! -w "$WORKDIR" ]; then
  echo "WORKDIR=unwritable"
elif others_can_write "$WORKDIR"; then
  echo "WORKDIR=open to other users"
else
  echo "WORKDIR=writable"
fi
echo "CLIENT_TIME=$(date +%s)"
"#,
        root = sh_quote(root),
        workdir = sh_quote(workdir),
    );
    if let Some((dirs, candidates)) = bin {
        script.push_str("echo \"UNAME_M=$(uname -m)\"\n");
        for (i, candidate) in candidates.iter().enumerate() {
            script.push_str(&format!(
                concat!(
                    "CAND={cand}\n",
                    "if [ -f \"$CAND\" ]; then echo \"CAND_{i}_SHA=$(sha256sum -- \"$CAND\" 2>/dev/null | cut -d' ' -f1)\"; ",
                    "else echo \"CAND_{i}_SHA=missing\"; fi\n",
                ),
                cand = sh_quote(candidate),
                i = i,
            ));
        }
        for (j, dir) in dirs.iter().enumerate() {
            script.push_str(&format!(
                concat!(
                    "BINDIR={dir}\n",
                    "if [ -d \"$BINDIR\" ]; then echo \"DIR_{j}_EXISTS=yes\"; else echo \"DIR_{j}_EXISTS=no\"; fi\n",
                    "if [ -w \"$BINDIR\" ]; then echo \"DIR_{j}_WRITABLE=yes\"; else echo \"DIR_{j}_WRITABLE=no\"; fi\n",
                    "if [ -d \"$BINDIR\" ]; then echo \"DIR_{j}_MODE=$(stat -c %a -- \"$BINDIR\" 2>/dev/null || echo unknown)\"; fi\n",
                ),
                dir = sh_quote(dir),
                j = j,
            ));
        }
    }
    script
}

/// Parse `KEY=VALUE` stdout lines into a map (anything else ignored).
pub(crate) fn parse_kv(stdout: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for line in stdout.lines() {
        if let Some((key, value)) = line.split_once('=')
            && !key.is_empty()
            && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        {
            map.insert(key.to_string(), value.to_string());
        }
    }
    map
}

/// One preflight gate result. The six gate names are `bash-version`,
/// `tool-floor`, `root-writable`, `workdir-usable`, `vdb-present` and
/// `clock-skew`. The text report prints one
/// `mrg:   <name>: ok|fail <detail>` line per check; `--json` carries the
/// same triples. Failure details keep the legacy gate strings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PreflightCheck {
    pub(crate) name: &'static str,
    pub(crate) ok: bool,
    pub(crate) detail: String,
}

/// Structured preflight outcome: per-check results plus the flat
/// failure/warning lines the report prints (same strings, same order as
/// the legacy pair, so the summary lines stay byte-identical).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PreflightOutcome {
    pub(crate) checks: Vec<PreflightCheck>,
    pub(crate) failures: Vec<String>,
    pub(crate) warnings: Vec<String>,
}

/// The read-only gates over parsed preflight values: hard gates fail the
/// run; a missing vdb only warns (the placement matrix owns the degrade
/// -- see docs/remote-merge.md §7). One check per gate, except the tool
/// floor, which reports one check per missing tool and a single ok line
/// when all 18 are present.
pub(crate) fn grade_preflight(values: &HashMap<String, String>) -> PreflightOutcome {
    let mut checks = Vec::new();
    let mut failures = Vec::new();
    let mut warnings = Vec::new();
    let major: u32 = values
        .get("BASH_MAJOR")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let minor: u32 = values
        .get("BASH_MINOR")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    if major < 5 || (major == 5 && minor < 3) {
        let detail = format!("client bash is {major}.{minor}, need 5.3 or better");
        checks.push(PreflightCheck {
            name: "bash-version",
            ok: false,
            detail: detail.clone(),
        });
        failures.push(detail);
    } else {
        checks.push(PreflightCheck {
            name: "bash-version",
            ok: true,
            detail: format!("client bash is {major}.{minor}"),
        });
    }
    let mut missing_tools = Vec::new();
    for tool in [
        "tar",
        "mkdir",
        "rm",
        "cat",
        "chmod",
        "ln",
        "find",
        "grep",
        "sed",
        "cmp",
        "stat",
        "readlink",
        "id",
        "tail",
        "sha256sum",
        "mv",
        "uname",
        "mktemp",
    ] {
        if values
            .get(format!("TOOL_{tool}").as_str())
            .map(String::as_str)
            != Some("yes")
        {
            missing_tools.push(tool);
        }
    }
    if missing_tools.is_empty() {
        checks.push(PreflightCheck {
            name: "tool-floor",
            ok: true,
            detail: "all 18 client tools present".to_string(),
        });
    }
    for tool in missing_tools {
        let detail = format!("client is missing /bin/{tool}");
        checks.push(PreflightCheck {
            name: "tool-floor",
            ok: false,
            detail: detail.clone(),
        });
        failures.push(detail);
    }
    if values.get("ROOT_WRITABLE").map(String::as_str) != Some("yes") {
        let detail = "client target ROOT is not writable".to_string();
        checks.push(PreflightCheck {
            name: "root-writable",
            ok: false,
            detail: detail.clone(),
        });
        failures.push(detail);
    } else {
        checks.push(PreflightCheck {
            name: "root-writable",
            ok: true,
            detail: "client target ROOT is writable".to_string(),
        });
    }
    match values.get("WORKDIR").map(String::as_str) {
        Some("writable") => checks.push(PreflightCheck {
            name: "workdir-usable",
            ok: true,
            detail: "client workdir is writable".to_string(),
        }),
        Some(other) => {
            let detail = format!("client workdir is {other}");
            checks.push(PreflightCheck {
                name: "workdir-usable",
                ok: false,
                detail: detail.clone(),
            });
            failures.push(detail);
        }
        None => {
            let detail = "client workdir check missing from preflight output".to_string();
            checks.push(PreflightCheck {
                name: "workdir-usable",
                ok: false,
                detail: detail.clone(),
            });
            failures.push(detail);
        }
    }
    if values.get("VDB_DIR").map(String::as_str) != Some("yes") {
        let detail =
            "client vdb not found under the target ROOT (stateless degrade, slice 5)".to_string();
        checks.push(PreflightCheck {
            name: "vdb-present",
            ok: false,
            detail: detail.clone(),
        });
        warnings.push(detail);
    } else {
        checks.push(PreflightCheck {
            name: "vdb-present",
            ok: true,
            detail: "client vdb found under the target ROOT".to_string(),
        });
    }
    PreflightOutcome {
        checks,
        failures,
        warnings,
    }
}

/// Clock gate: `|server - client| <= max_skew` (`0` disables). Returns
/// the failure message, if any.
pub(crate) fn clock_gate(
    client_time: Option<&str>,
    server_time: u64,
    max_skew: u64,
) -> Option<String> {
    clock_gate_with(
        crate::deterministic::enabled(),
        client_time,
        server_time,
        max_skew,
    )
}

/// [`clock_gate`] with the deterministic mode supplied, so the tests can run
/// both. The mode replaces the measured skew with the smallest value the gate
/// rejects, so the line still reads as a failure.
pub(crate) fn clock_gate_with(
    deterministic: bool,
    client_time: Option<&str>,
    server_time: u64,
    max_skew: u64,
) -> Option<String> {
    if max_skew == 0 {
        return None;
    }
    let client: u64 = client_time?.parse().ok()?;
    let skew = server_time.abs_diff(client);
    if skew > max_skew {
        let shown = if deterministic {
            max_skew.saturating_add(1)
        } else {
            skew
        };
        Some(format!(
            "client/server clocks differ by {shown}s (limit {max_skew}s)"
        ))
    } else {
        None
    }
}

/// How the preflight connection ended in failure: `Unreachable` is an ssh
/// transport error (exit 255 or its fatal stderr signatures), `Failed` any
/// other command failure. Carried typed so the exit-code decision never
/// matches on message text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PreflightError {
    Unreachable(String),
    Failed(String),
}

impl PreflightError {
    /// The `mrg: …`-prefixed report line, for either variant.
    pub(crate) fn message(&self) -> &str {
        match self {
            Self::Unreachable(message) | Self::Failed(message) => message,
        }
    }
}

/// Connect and run the preflight script: parsed `KEY=VALUE` gates on
/// success, a typed [`PreflightError`] on transport or command failure.
/// Human log lines (client stderr) print straight through on success, to
/// stdout in text mode and to stderr under `--json` (where stdout carries
/// only the object). The binary facts (`bin_preflight`) are computed
/// before the first connection, so an unreadable `--remote-portuale-binary`
/// fails fast.
/// Returns the parsed values plus the binary facts the client-binary
/// gates decide on (`None` when the run skips those gates by design).
pub(crate) fn run_preflight_inner(
    ctx: &RemoteContext,
    control: Option<&std::path::Path>,
    json: bool,
) -> Result<(HashMap<String, String>, Option<BinPreflight>), PreflightError> {
    let bin = bin_preflight(ctx).map_err(PreflightError::Failed)?;
    let script = match &bin {
        Some(pre) => preflight_script(&ctx.root, &ctx.workdir, Some((&pre.dirs, &pre.candidates))),
        None => preflight_script(&ctx.root, &ctx.workdir, None),
    };
    let output = run_script_stdin(ctx, control, &script).map_err(|message| {
        PreflightError::Failed(if ctx.transport == RemoteTransport::Local {
            format!("mrg: local preflight command failed: {message}")
        } else {
            message
        })
    })?;
    let code = output.status.code();
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !output.status.success() {
        if ctx.transport == RemoteTransport::Ssh && is_transport_error(code, &stderr) {
            let mut message = format!("mrg: client {} unreachable:", ctx.hostname);
            for line in stderr.lines().take(5) {
                message.push_str(&format!("\nmrg:   {line}"));
            }
            return Err(PreflightError::Unreachable(message));
        }
        let mut message = format!(
            "mrg: client preflight command failed (exit {}):",
            code.unwrap_or(-1)
        );
        for line in stderr.lines().take(5) {
            message.push_str(&format!("\nmrg:   {line}"));
        }
        return Err(PreflightError::Failed(message));
    }
    for line in stderr.lines() {
        if json {
            eprintln!("{line}");
        } else {
            println!("{line}");
        }
    }
    Ok((parse_kv(&String::from_utf8_lossy(&output.stdout)), bin))
}

/// Gates + clock over parsed preflight values: one [`PreflightCheck`] per
/// gate (the clock gate last), plus the flat failure/warning lines the
/// report prints. Pure (unit-tested).
pub(crate) fn evaluate_preflight(
    ctx: &RemoteContext,
    values: &HashMap<String, String>,
) -> PreflightOutcome {
    let mut outcome = grade_preflight(values);
    let server_time = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    match clock_gate(
        values.get("CLIENT_TIME").map(String::as_str),
        server_time,
        ctx.max_clock_skew_secs,
    ) {
        Some(message) => {
            outcome.checks.push(PreflightCheck {
                name: "clock-skew",
                ok: false,
                detail: message.clone(),
            });
            outcome.failures.push(message);
        }
        None => outcome.checks.push(PreflightCheck {
            name: "clock-skew",
            ok: true,
            detail: if ctx.max_clock_skew_secs == 0 {
                "client/server clock check disabled".to_string()
            } else {
                format!(
                    "client/server clocks agree (limit {}s)",
                    ctx.max_clock_skew_secs
                )
            },
        }),
    }
    outcome
}

/// Arguments of [`preflight_json`]. `ok` stays explicit: a warn-only
/// gate (missing vdb) reads `ok:false` per check while the top-level
/// `ok` stays true, so it cannot be derived from the checks.
pub(crate) struct PreflightJsonArgs<'a> {
    pub(crate) hostname: &'a str,
    pub(crate) checks: &'a [PreflightCheck],
    pub(crate) ok: bool,
    pub(crate) unreachable: bool,
}

/// One-line `--json` preflight object with stable key order (`host`, `ok`,
/// `checks`, `unreachable`; per check `name`, `ok`, `detail`) and details
/// escaped by the shared serializer. `ok` is false when any hard gate
/// failed; `unreachable` only when no check ran.
pub(crate) fn preflight_json(args: PreflightJsonArgs<'_>) -> String {
    let PreflightJsonArgs {
        hostname,
        checks,
        ok,
        unreachable,
    } = args;
    let checks: Vec<String> = checks
        .iter()
        .map(|check| {
            format!(
                "{{\"name\":{},\"ok\":{},\"detail\":{}}}",
                json_string(check.name),
                check.ok,
                json_string(&check.detail)
            )
        })
        .collect();
    format!(
        "{{\"host\":{},\"ok\":{},\"checks\":[{}],\"unreachable\":{unreachable}}}",
        json_string(hostname),
        ok,
        checks.join(",")
    )
}

/// Arguments of [`print_preflight_report`].
pub(crate) struct PrintPreflightReportArgs<'a> {
    pub(crate) ctx: &'a RemoteContext,
    pub(crate) checks: &'a [PreflightCheck],
    pub(crate) failures: &'a [String],
    pub(crate) warnings: &'a [String],
    pub(crate) first_contact: bool,
    /// `--json` of the preflight-only remote run: the object alone goes to
    /// stdout, the human lines (TOFU, warnings, failure summary) to stderr.
    /// Text mode is unchanged.
    pub(crate) json: bool,
}

/// TOFU receipt + per-check lines + warnings + ok/failed report. Returns
/// the exit code. Text mode prints one `mrg:   <name>: ok|fail <detail>`
/// line per check before the summary and keeps every legacy line
/// byte-identical; `--json` prints only the object on stdout.
pub(crate) fn print_preflight_report(args: PrintPreflightReportArgs<'_>) -> ExitCode {
    let PrintPreflightReportArgs {
        ctx,
        checks,
        failures,
        warnings,
        first_contact,
        json,
    } = args;
    let ok = failures.is_empty();
    let fingerprint = if first_contact && ctx.transport == RemoteTransport::Ssh {
        connection_fingerprint(ctx)
    } else {
        None
    };
    if json {
        println!(
            "{}",
            preflight_json(PreflightJsonArgs {
                hostname: &ctx.hostname,
                checks,
                ok,
                unreachable: false,
            })
        );
        if let Some(lines) = &fingerprint {
            eprintln!("mrg: added new host key for {}:", ctx.hostname);
            for line in lines.lines() {
                eprintln!("mrg:   {line}");
            }
        }
        for warning in warnings {
            eprintln!("mrg: warning: {warning}");
        }
        if !ok {
            eprintln!("mrg: remote preflight {} failed:", ctx.hostname);
            for failure in failures {
                eprintln!("mrg:   {failure}");
            }
        }
        return if ok {
            ExitCode::from(0)
        } else {
            ExitCode::from(1)
        };
    }
    for check in checks {
        println!(
            "mrg:   {}: {} {}",
            check.name,
            if check.ok { "ok" } else { "fail" },
            check.detail
        );
    }
    // Trust-on-first-use receipt: the key was added during this very
    // connection -- print its fingerprint. SSH-only: local transport
    // never touches known_hosts.
    if let Some(lines) = &fingerprint {
        println!("mrg: added new host key for {}:", ctx.hostname);
        for line in lines.lines() {
            println!("mrg:   {line}");
        }
    }

    for warning in warnings {
        println!("mrg: warning: {warning}");
    }
    if failures.is_empty() {
        println!(">>> Remote preflight {}: ok", ctx.hostname);
        ExitCode::from(0)
    } else {
        eprintln!("mrg: remote preflight {} failed:", ctx.hostname);
        for failure in failures {
            eprintln!("mrg:   {failure}");
        }
        ExitCode::from(1)
    }
}

// --- Bundle streaming --------------------------------------------------------

/// Unpack driver: byte-count gate, `tar -xpf`, member + manifest sanity.
/// Values baked in server-side, pre-quoted. The tarball itself arrived
/// earlier via `send_file` (`$WORKDIR/<pf>/bundle.tar`). `UNPACK=...` on
/// stdout, log on stderr; any gate prints its reason and exits 1.
pub(crate) fn unpack_script(workdir: &str, pf: &str, expected_bytes: u64) -> String {
    format!(
        r#"UNIT_DIR={unit}
BUNDLE="$UNIT_DIR/bundle.tar"
if [ ! -f "$BUNDLE" ]; then echo "UNPACK=missing-bundle"; exit 1; fi
ACTUAL=$(wc -c < "$BUNDLE")
if [ "$ACTUAL" != "{expected}" ]; then echo "UNPACK=byte-count-mismatch expected={expected} actual=$ACTUAL"; exit 1; fi
if ! tar -xpf "$BUNDLE" -C {workdir}; then echo "UNPACK=tar-failed"; exit 1; fi
# The archive restores the sender's mode; the unpacked package stays private.
if ! chmod 700 "$UNIT_DIR"; then echo "UNPACK=chmod-failed"; exit 1; fi
rm -f "$BUNDLE"
for member in "$UNIT_DIR/image" "$UNIT_DIR/build-info" "$UNIT_DIR/remote-manifest"; do
  if [ ! -e "$member" ]; then echo "UNPACK=missing-member member=$member"; exit 1; fi
done
# NOTE: build-info/CONTENTS is NOT gated here (fixture binpkgs lack it;
# real ones carry it) -- slice 4's merge owns that check, where a
# missing CONTENTS is genuinely unmergeable.
FORMAT=$(sed -n 's/^FORMAT=//p' "$UNIT_DIR/remote-manifest" | head -n 1)
if [ "$FORMAT" != "1" ]; then echo "UNPACK=bad-manifest format=$FORMAT"; exit 1; fi
echo "UNPACK=ok"
"#,
        unit = sh_quote(&format!("{workdir}/{pf}")),
        workdir = sh_quote(workdir),
        expected = expected_bytes,
    )
}
