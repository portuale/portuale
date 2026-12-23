//! The server/client merge ledger.

use crate::remote::*;

/// One repo-ledger line, shared by both sides:
/// `<unix-ts> <repo> <commit> <cpv>`.
pub(crate) struct LedgerEntry {
    pub ts: u64,
    pub repo: String,
    pub commit: String,
    pub cpv: String,
}

impl LedgerEntry {
    pub(crate) fn line(&self) -> String {
        format!("{} {} {} {}", self.ts, self.repo, self.commit, self.cpv)
    }

    /// The reverse of [`Self::line`]; `None` for any other shape.
    pub(crate) fn parse(line: &str) -> Option<Self> {
        let mut fields = line.split_whitespace();
        let entry = Self {
            ts: fields.next()?.parse().ok()?,
            repo: fields.next()?.to_string(),
            commit: fields.next()?.to_string(),
            cpv: fields.next()?.to_string(),
        };
        fields.next().is_none().then_some(entry)
    }
}

/// Number of ledger lines kept on each side after rotation.
const LEDGER_KEEP: usize = 50;

/// Append one line, keeping the last 50 (rotation both sides share).
pub(crate) fn ledger_append(path: &std::path::Path, line: &str) -> Result<(), String> {
    use std::io::Write as _;
    let mut lines: Vec<String> = std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .map(String::from)
        .collect();
    lines.push(line.to_string());
    while lines.len() > LEDGER_KEEP {
        lines.remove(0);
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let mut file = std::fs::File::create(path).map_err(|e| format!("{}: {e}", path.display()))?;
    for kept in &lines {
        writeln!(file, "{kept}").map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(())
}

/// Hostname made filename-safe for the server ledger file.
pub(crate) fn sanitize_hostname(hostname: &str) -> String {
    hostname
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// Server-side ledger record after one merged entry:
/// `<pkgdir>/remote-ledger/<hostname>`, last 50 kept. Takes the ledger
/// *directory*; the hostname file hangs off it.
pub(crate) fn record_server_ledger(
    ledger_dir: &std::path::Path,
    hostname: &str,
    entry: &LedgerEntry,
) -> Result<(), String> {
    ledger_append(&ledger_dir.join(sanitize_hostname(hostname)), &entry.line())
}

/// The client-side ledger destination baked into the merge driver:
/// `<ctx.root>/var/db/remote-repos` (a plain file, not the vdb).
pub(crate) fn client_ledger_file(ctx: &RemoteContext) -> String {
    format!("{}/var/db/remote-repos", ctx.root.trim_end_matches('/'))
}

/// The newest (last non-empty) line of a last-50 ledger file.
/// `None` for an absent/empty ledger.
pub(crate) fn newest_ledger_line(text: &str) -> Option<String> {
    text.lines()
        .map(str::trim)
        .rfind(|line| !line.is_empty())
        .map(String::from)
}

/// The server-side ledger record for one hostname:
/// `<base>/<hostname>` (last 50 kept). `None` when absent/empty.
pub(crate) fn server_latest_ledger(base: &std::path::Path, hostname: &str) -> Option<String> {
    std::fs::read_to_string(base.join(sanitize_hostname(hostname)))
        .ok()
        .and_then(|text| newest_ledger_line(&text))
}

/// Strict-mode provenance comparison: the client's and server's
/// *newest* ledger line must agree (both absent counts as agreeing).
pub(crate) fn ledger_lines_match(client: Option<&str>, server: Option<&str>) -> bool {
    match (client, server) {
        (None, None) => true,
        (Some(c), Some(s)) => c == s,
        _ => false,
    }
}

/// Run `script` against the client's ledger file, named `$f` in it, and
/// return its stdout. Only a transport or command failure is an `Err`.
fn run_ledger_script(
    ctx: &RemoteContext,
    control: Option<&std::path::Path>,
    script: &str,
) -> Result<Vec<u8>, String> {
    let script = format!("f={};\n{script}\n", sh_quote(&client_ledger_file(ctx)));
    let output = run_script_stdin(ctx, control, &script).map_err(|message| {
        if ctx.transport == RemoteTransport::Local {
            format!("mrg: local ledger read failed: {message}")
        } else {
            message
        }
    })?;
    let code = output.status.code();
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !output.status.success() {
        if ctx.transport == RemoteTransport::Ssh && is_transport_error(code, &stderr) {
            let reason = if crate::events::is_host_key_failure(&stderr) {
                crate::events::RemoteErrorReason::HostKeyChanged
            } else {
                crate::events::RemoteErrorReason::Unreachable
            };
            let mut message = format!("mrg: client {} unreachable:", ctx.hostname);
            for line in stderr.lines().take(5) {
                message.push_str(&format!("\nmrg:   {line}"));
            }
            crate::events::remote_error(reason, &message);
            return Err(message);
        }
        let mut message = format!(
            "mrg: reading the client ledger failed (exit {}):",
            code.unwrap_or(-1)
        );
        for line in stderr.lines().take(5) {
            message.push_str(&format!("\nmrg:   {line}"));
        }
        crate::events::remote_error(crate::events::classify_remote_error(&message), &message);
        return Err(message);
    }
    Ok(output.stdout)
}

/// Read the client ledger's newest line over the transport.
/// Missing/empty reads as `None`.
///
/// # Errors
/// The transport or the read failed.
pub(crate) fn read_client_latest_ledger(
    ctx: &RemoteContext,
    control: Option<&std::path::Path>,
) -> Result<Option<String>, String> {
    let out = run_ledger_script(ctx, control, "if [ -f \"$f\" ]; then tail -n 1 \"$f\"; fi")?;
    Ok(newest_ledger_line(&String::from_utf8_lossy(&out)))
}

/// Read the whole client ledger. A missing file reads as empty.
///
/// # Errors
/// The transport failed, or the file exists and cannot be read.
pub(crate) fn read_client_ledger(
    ctx: &RemoteContext,
    control: Option<&std::path::Path>,
) -> Result<Vec<u8>, String> {
    run_ledger_script(ctx, control, "if [ -e \"$f\" ]; then cat -- \"$f\"; fi")
}

/// The ledger as one JSON array, in file order, plus one warning for each
/// line that is not a ledger line. Blank lines are ignored.
pub(crate) fn ledger_json(text: &[u8]) -> (String, Vec<String>) {
    let mut rows = Vec::new();
    let mut warnings = Vec::new();
    for (index, raw) in text.split(|byte| *byte == b'\n').enumerate() {
        if raw.trim_ascii().is_empty() {
            continue;
        }
        match std::str::from_utf8(raw).ok().and_then(LedgerEntry::parse) {
            // Built by hand to keep the documented key order.
            Some(entry) => rows.push(format!(
                "{{\"ts\":{},\"repo\":{},\"commit\":{},\"cpv\":{}}}",
                entry.ts,
                serde_json::Value::from(entry.repo),
                serde_json::Value::from(entry.commit),
                serde_json::Value::from(entry.cpv),
            )),
            None => warnings.push(format!(
                "mrg: ledger line {} is malformed, skipped: {:?}",
                index + 1,
                String::from_utf8_lossy(raw)
            )),
        }
    }
    (format!("[{}]", rows.join(",")), warnings)
}

/// The strict-mode gate: abort with no client writes unless the client's
/// and server's newest ledger line agree (both-absent = fresh = ok).
pub(crate) fn check_ledger_match(
    ctx: &RemoteContext,
    control: Option<&std::path::Path>,
    server_ledger_base: &std::path::Path,
) -> Result<(), String> {
    let client = read_client_latest_ledger(ctx, control)?;
    let server = server_latest_ledger(server_ledger_base, &ctx.hostname);
    if ledger_lines_match(client.as_deref(), server.as_deref()) {
        return Ok(());
    }
    let show = |line: Option<&str>| line.unwrap_or("(no ledger)").to_string();
    let message = format!(
        "mrg: --remote-require-ledger-match: the client ledger provenance disagrees with the server record for {}:\nmrg:   client: {}\nmrg:   server: {}",
        ctx.hostname,
        show(client.as_deref()),
        show(server.as_deref()),
    );
    crate::events::remote_error(crate::events::RemoteErrorReason::LedgerMismatch, &message);
    Err(message)
}
