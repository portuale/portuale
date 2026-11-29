//! `--host=NAME`: run the same applet on another machine over SSH and relay
//! what it prints. It never falls back to a local answer.

use std::io::Write;
use std::process::{Command, Stdio};

/// Exit status when the remote machine cannot be reached.
pub const EXIT_UNREACHABLE: u8 = 255;

/// Single-quotes `s` for a remote POSIX shell.
fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// The remote command line: `sestante <applet> <args>`.
///
/// `$SESTANTE_REMOTE` replaces the program name on the other side.
pub fn remote_command(program: &str, applet: &str, args: &[String]) -> String {
    let mut parts = vec![quote(program), quote(applet)];
    parts.extend(args.iter().map(|a| quote(a)));
    parts.join(" ")
}

/// Takes `--host NAME` / `--host=NAME` off `args`; the name and the rest.
pub fn strip(args: &[String]) -> (Option<String>, Vec<String>) {
    let mut host = None;
    let mut rest = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == "--" {
            rest.push(a.clone());
            rest.extend(it.by_ref().cloned());
        } else if a == "--host" {
            match it.next() {
                Some(v) => host = Some(v.clone()),
                None => rest.push(a.clone()),
            }
        } else if let Some(v) = a.strip_prefix("--host=") {
            host = Some(v.to_string());
        } else {
            rest.push(a.clone());
        }
    }
    (host, rest)
}

/// Runs `applet args` on `host` and relays its output; returns its exit status.
///
/// `$SESTANTE_SSH` replaces the `ssh` program (tests use a stub).
pub fn run(
    host: &str,
    applet: &str,
    args: &[String],
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let ssh = std::env::var("SESTANTE_SSH").unwrap_or_else(|_| "ssh".into());
    let program = std::env::var("SESTANTE_REMOTE").unwrap_or_else(|_| "sestante".into());
    let result = Command::new(&ssh)
        .args(["-o", "BatchMode=yes", "--", host])
        .arg(remote_command(&program, applet, args))
        .stdin(Stdio::null())
        .output();
    match result {
        Ok(o) => {
            let _ = out.write_all(&o.stdout);
            let _ = err.write_all(&o.stderr);
            match o.status.code() {
                Some(255) => {
                    let _ = writeln!(err, "{applet}: cannot reach host {host}");
                    EXIT_UNREACHABLE
                }
                Some(c) => u8::try_from(c).unwrap_or(2),
                None => 2,
            }
        }
        Err(e) => {
            let _ = writeln!(err, "{applet}: cannot run {ssh}: {e}");
            EXIT_UNREACHABLE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn host_is_taken_off_in_both_spellings() {
        assert_eq!(
            strip(&s(&["-I", "--host=a", "x"])),
            (Some("a".into()), s(&["-I", "x"]))
        );
        assert_eq!(
            strip(&s(&["--host", "b", "--", "--host=c"])),
            (Some("b".into()), s(&["--", "--host=c"]))
        );
    }

    #[test]
    fn arguments_are_quoted_for_the_remote_shell() {
        assert_eq!(
            remote_command("sestante", "qlist", &s(&["it's", "a b"])),
            "'sestante' 'qlist' 'it'\\''s' 'a b'"
        );
    }
}
