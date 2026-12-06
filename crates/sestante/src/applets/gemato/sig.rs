//! OpenPGP checks through the system `gpg` program.

use std::collections::BTreeSet;
use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use super::refresh::{self, Network};

/// What a finished child process left behind.
pub struct Done {
    pub ok: bool,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

/// Runs `program`, feeds it `stdin` and waits. `home` becomes `GNUPGHOME`.
///
/// # Errors
/// The program cannot be started.
pub fn run(
    program: &str,
    args: &[&str],
    home: Option<&Path>,
    stdin: &[u8],
) -> Result<Done, String> {
    run_with_env(program, args, home, stdin, &[])
}

/// Like [`run`], with extra environment variables.
///
/// # Errors
/// The program cannot be started.
pub fn run_with_env(
    program: &str,
    args: &[&str],
    home: Option<&Path>,
    stdin: &[u8],
    env: &[(&str, &str)],
) -> Result<Done, String> {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(h) = home {
        cmd.env("GNUPGHOME", h);
    }
    cmd.envs(env.iter().copied());
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("cannot run {program}: {e}"))?;
    let mut pipe = child.stdin.take().ok_or("no stdin pipe")?;
    let data = stdin.to_vec();
    let feeder = std::thread::spawn(move || {
        let _ = pipe.write_all(&data);
    });
    let o = child.wait_with_output().map_err(|e| e.to_string())?;
    let _ = feeder.join();
    Ok(Done {
        ok: o.status.success(),
        stdout: o.stdout,
        stderr: o.stderr,
    })
}

/// The answer of one signature check.
pub struct Verdict {
    pub good: bool,
    pub detail: String,
}

/// The input of one signature check.
pub struct CheckArgs<'a> {
    /// What follows `--verify`.
    pub args: &'a [&'a str],
    /// Bytes fed to `gpg` on standard input.
    pub stdin: &'a [u8],
    /// Whether every signature must be good and trusted.
    pub require_all_good: bool,
}

/// One signature as `gpg` reported it.
struct Sig {
    kind: String,
    key: String,
    fpr: Option<String>,
    trusted: Option<bool>,
}

/// A `gpg` to check with: the user's own keyring, or a throwaway one that
/// holds only the keys of a file.
pub struct Env {
    program: String,
    home: Option<PathBuf>,
}

impl Env {
    /// Looks for `gpg` (the `GNUPG` variable names another program) and,
    /// with `keyfile`, builds a temporary keyring that trusts its keys.
    ///
    /// # Errors
    /// No `gpg`, or the keys cannot be imported.
    pub fn new(keyfile: Option<&Path>) -> Result<Env, String> {
        let program = std::env::var("GNUPG").unwrap_or_else(|_| "gpg".into());
        if run(&program, &["--version"], None, &[]).is_err() {
            return Err(format!(
                "{program} was not found: install gnupg, or skip the signature check"
            ));
        }
        let Some(keyfile) = keyfile else {
            return Ok(Env {
                program,
                home: None,
            });
        };
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos());
        let home = std::env::temp_dir().join(format!("gemato-{}-{nanos}", std::process::id()));
        fs::create_dir(&home).map_err(|e| format!("{}: {e}", home.display()))?;
        let _ = fs::set_permissions(&home, fs::Permissions::from_mode(0o700));
        let env = Env {
            program,
            home: Some(home),
        };
        let keys = fs::read(keyfile).map_err(|e| format!("{}: {e}", keyfile.display()))?;
        let imp = env.gpg(&["--batch", "--import"], &keys)?;
        if !imp.ok {
            return Err(format!(
                "cannot import the keys: {}",
                String::from_utf8_lossy(&imp.stderr).trim()
            ));
        }
        let list = env.gpg(
            &["--batch", "--with-colons", "--fingerprint", "--list-keys"],
            &[],
        )?;
        let trust = primary_fingerprints(&String::from_utf8_lossy(&list.stdout));
        env.gpg(&["--batch", "--import-ownertrust"], trust.as_bytes())?;
        Ok(env)
    }

    /// The temporary `GNUPGHOME`, when the keys came from a file.
    pub fn home(&self) -> Option<&Path> {
        self.home.as_deref()
    }

    /// Writes the dirmngr timeouts gemato gives the isolated home
    /// (`openpgp.py:609-615`); gpg takes whole seconds, so the value is
    /// rounded up.
    fn write_dirmngr_timeout(&self, timeout: f64) {
        let Some(home) = &self.home else {
            return;
        };
        let secs = timeout.ceil();
        let text = format!("resolver-timeout {secs}\nconnect-timeout {secs}\n");
        let _ = fs::write(home.join("dirmngr.conf"), text);
    }

    /// A clear-signed copy of `text`, made by this environment's `gpg`.
    ///
    /// # Errors
    /// `gpg` cannot be run, or it refuses to sign.
    pub fn clearsign(&self, text: &[u8], key: Option<&str>) -> Result<Vec<u8>, String> {
        let mut argv = vec!["--batch", "--yes", "--clearsign"];
        if let Some(k) = key {
            argv.extend(["--local-user", k]);
        }
        let d = self.gpg(&argv, text)?;
        if d.ok {
            Ok(d.stdout)
        } else {
            Err(format!(
                "signing failed: {}",
                String::from_utf8_lossy(&d.stderr).trim()
            ))
        }
    }

    fn gpg(&self, args: &[&str], stdin: &[u8]) -> Result<Done, String> {
        run(&self.program, args, self.home.as_deref(), stdin)
    }

    fn gpg_env(&self, args: &[&str], stdin: &[u8], env: &[(&str, &str)]) -> Result<Done, String> {
        run_with_env(&self.program, args, self.home.as_deref(), stdin, env)
    }

    /// Refreshes the imported keys: WKD first, then the keyserver when WKD
    /// did not find every key (`openpgp.py:806-813`).
    ///
    /// # Errors
    /// The keyserver fails, injects a key, or misses one.
    pub fn refresh(&self, net: &Network) -> Result<(), String> {
        if let Some(t) = net.timeout {
            self.write_dirmngr_timeout(t);
        }
        let listing = self.gpg(
            &["--batch", "--with-colons", "--fingerprint", "--list-keys"],
            &[],
        )?;
        if !listing.ok {
            return Err(format!(
                "cannot list the keys: {}",
                String::from_utf8_lossy(&listing.stderr).trim()
            ));
        }
        let keys = refresh::parse_keys(&String::from_utf8_lossy(&listing.stdout));
        let expected: BTreeSet<String> = keys.iter().map(|k| k.fpr.clone()).collect();
        if expected.is_empty() {
            return Ok(());
        }
        if net.wkd && self.refresh_wkd(&keys, net, &expected)? {
            return Ok(());
        }
        self.refresh_keyserver(net, &expected)
    }

    fn refresh_wkd(
        &self,
        keys: &[refresh::Key],
        net: &Network,
        expected: &BTreeSet<String>,
    ) -> Result<bool, String> {
        let mut addrs = BTreeSet::new();
        for k in keys {
            if k.emails.is_empty() {
                return Ok(false);
            }
            addrs.extend(k.emails.iter().cloned());
        }
        let timeout = net.timeout.unwrap_or(180.0).to_string();
        let mut data = Vec::new();
        for a in addrs {
            let Some(url) = refresh::wkd_url(&a) else {
                return Ok(false);
            };
            let mut argv = vec![
                "--fail".to_string(),
                "--silent".to_string(),
                "--max-time".to_string(),
                timeout.clone(),
            ];
            if let Some(p) = &net.proxy {
                argv.push("--proxy".into());
                argv.push(p.clone());
            }
            argv.push(url);
            let refs: Vec<&str> = argv.iter().map(String::as_str).collect();
            let d = match run("curl", &refs, None, &[]) {
                Ok(d) => d,
                Err(_) => return Ok(false),
            };
            if !d.ok {
                return Ok(false);
            }
            data.extend_from_slice(&d.stdout);
        }
        let imp = self.gpg(&["--batch", "--import", "--status-fd", "1"], &data)?;
        if !imp.ok {
            return Err(format!(
                "WKD key import failed: {}",
                String::from_utf8_lossy(&imp.stderr).trim()
            ));
        }
        let imported: BTreeSet<String> = refresh::import_oks(&String::from_utf8_lossy(&imp.stdout))
            .into_iter()
            .collect();
        let unexpected: Vec<String> = imported.difference(expected).cloned().collect();
        if !unexpected.is_empty() {
            let mut argv: Vec<&str> = vec!["--batch", "--delete-keys"];
            argv.extend(unexpected.iter().map(String::as_str));
            self.gpg(&argv, &[])?;
        }
        Ok(expected.is_subset(&imported))
    }

    fn refresh_keyserver(&self, net: &Network, expected: &BTreeSet<String>) -> Result<(), String> {
        let mut argv: Vec<&str> = vec!["--batch", "--refresh-keys", "--status-fd", "1"];
        if let Some(ks) = &net.keyserver {
            argv.push("--keyserver");
            argv.push(ks);
        }
        let envs: Vec<(&str, &str)> = match &net.proxy {
            Some(p) => vec![("http_proxy", p.as_str())],
            None => Vec::new(),
        };
        let d = self.gpg_env(&argv, &[], &envs)?;
        if !d.ok {
            return Err(format!(
                "key refresh failed: {}",
                String::from_utf8_lossy(&d.stderr).trim()
            ));
        }
        let imported: BTreeSet<String> = refresh::import_oks(&String::from_utf8_lossy(&d.stdout))
            .into_iter()
            .collect();
        let extra: Vec<String> = imported.difference(expected).cloned().collect();
        if !extra.is_empty() {
            return Err(format!(
                "keyserver update injected additional keys: {}",
                extra.join(", ")
            ));
        }
        let missing: Vec<String> = expected.difference(&imported).cloned().collect();
        if !missing.is_empty() {
            return Err(format!("keyserver is missing keys: {}", missing.join(", ")));
        }
        Ok(())
    }

    /// Checks the signatures of `args` with `stdin` as input. With
    /// `require_all_good` every signature must be good and trusted; without
    /// it one good and trusted signature is enough, though a bad one still
    /// fails.
    ///
    /// # Errors
    /// `gpg` cannot be run.
    pub fn check(&self, a: CheckArgs<'_>) -> Result<Verdict, String> {
        let mut argv = vec![
            "--batch",
            "--auto-check-trustdb",
            "--status-fd",
            "1",
            "--verify",
        ];
        argv.extend(a.args);
        let d = self.gpg(&argv, a.stdin)?;
        let sigs = parse_status(&String::from_utf8_lossy(&d.stdout));
        if sigs.is_empty() {
            let why = String::from_utf8_lossy(&d.stderr);
            return Ok(Verdict {
                good: false,
                detail: format!("no signature found: {}", why.trim().replace('\n', "; ")),
            });
        }
        let good = verdict_good(&sigs, a.require_all_good);
        let detail: Vec<String> = sigs.iter().map(describe).collect();
        Ok(Verdict {
            good,
            detail: detail.join("; "),
        })
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        if let Some(h) = &self.home {
            let _ = run("gpgconf", &["--kill", "gpg-agent"], Some(h), &[]);
            let _ = fs::remove_dir_all(h);
        }
    }
}

/// An ownertrust file (`FINGERPRINT:6:`) for the primary keys of a
/// `--with-colons` listing.
fn primary_fingerprints(listing: &str) -> String {
    let mut out = String::new();
    let mut want = false;
    for line in listing.lines() {
        let f: Vec<&str> = line.split(':').collect();
        match f[0] {
            "pub" => want = true,
            "fpr" if want => {
                if let Some(fp) = f.get(9) {
                    out.push_str(&format!("{fp}:6:\n"));
                }
                want = false;
            }
            _ => {}
        }
    }
    out
}

/// Reads the `[GNUPG:]` status lines into signatures.
fn parse_status(text: &str) -> Vec<Sig> {
    let mut sigs: Vec<Sig> = Vec::new();
    for line in text.lines() {
        let Some(rest) = line.strip_prefix("[GNUPG:] ") else {
            continue;
        };
        let mut w = rest.split_whitespace();
        let kw = w.next().unwrap_or("");
        match kw {
            "GOODSIG" | "EXPSIG" | "EXPKEYSIG" | "REVKEYSIG" | "BADSIG" | "ERRSIG" => {
                sigs.push(Sig {
                    kind: kw.into(),
                    key: w.next().unwrap_or("").into(),
                    fpr: None,
                    trusted: None,
                });
            }
            "NO_PUBKEY" => match sigs.last_mut() {
                Some(s) if s.kind == "ERRSIG" => s.kind = "NO_PUBKEY".into(),
                _ => sigs.push(Sig {
                    kind: kw.into(),
                    key: w.next().unwrap_or("").into(),
                    fpr: None,
                    trusted: None,
                }),
            },
            "VALIDSIG" => {
                if let Some(s) = sigs.last_mut() {
                    s.fpr = w.next().map(str::to_string);
                }
            }
            "TRUST_ULTIMATE" | "TRUST_FULLY" => {
                if let Some(s) = sigs.last_mut() {
                    s.trusted = Some(true);
                }
            }
            "TRUST_UNDEFINED" | "TRUST_NEVER" | "TRUST_MARGINAL" => {
                if let Some(s) = sigs.last_mut() {
                    s.trusted = Some(false);
                }
            }
            _ => {}
        }
    }
    sigs
}

fn is_good(s: &Sig) -> bool {
    s.kind == "GOODSIG" && s.trusted == Some(true)
}

fn is_bad(s: &Sig) -> bool {
    s.kind == "BADSIG"
}

/// Whether the reported signatures pass. Requiring all good is the strict
/// check; otherwise one good signature wins unless any is bad, the one
/// status gemato never forgives.
fn verdict_good(sigs: &[Sig], require_all_good: bool) -> bool {
    if require_all_good {
        sigs.iter().all(is_good)
    } else {
        !sigs.iter().any(is_bad) && sigs.iter().any(is_good)
    }
}

fn describe(s: &Sig) -> String {
    let who = s.fpr.as_deref().unwrap_or(&s.key);
    match (s.kind.as_str(), s.trusted) {
        ("GOODSIG", Some(true)) => format!("good signature by {who}"),
        ("GOODSIG", _) => format!("untrusted key {who}"),
        ("EXPSIG" | "EXPKEYSIG", _) => format!("expired key {who}"),
        ("REVKEYSIG", _) => format!("revoked key {who}"),
        ("BADSIG", _) => format!("bad signature by {who}"),
        ("NO_PUBKEY", _) => format!("unknown public key {who}"),
        _ => format!("signature error for {who}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_lines_give_good_and_untrusted() {
        let good =
            "[GNUPG:] GOODSIG AB CD\n[GNUPG:] VALIDSIG FPR1 x\n[GNUPG:] TRUST_ULTIMATE 0 pgp\n";
        let s = parse_status(good);
        assert!(is_good(&s[0]));
        assert_eq!(describe(&s[0]), "good signature by FPR1");
        let weak = "[GNUPG:] GOODSIG AB CD\n[GNUPG:] TRUST_UNDEFINED 0 pgp\n";
        assert!(!is_good(&parse_status(weak)[0]));
        let nokey = "[GNUPG:] ERRSIG AB 1 8 00 1 9\n[GNUPG:] NO_PUBKEY AB\n";
        let s = parse_status(nokey);
        assert_eq!(s.len(), 1);
        assert_eq!(describe(&s[0]), "unknown public key AB");
    }

    #[test]
    fn ownertrust_takes_primary_fingerprints_only() {
        let l = "pub:u:::::::::\nfpr:::::::::AAAA:\nsub:u:::::::::\nfpr:::::::::BBBB:\n";
        assert_eq!(primary_fingerprints(l), "AAAA:6:\n");
    }

    #[test]
    fn one_good_signature_wins_unless_all_are_required() {
        let sig = |kind: &str, trusted: Option<bool>| Sig {
            kind: kind.into(),
            key: "K".into(),
            fpr: None,
            trusted,
        };
        let good = || sig("GOODSIG", Some(true));
        let unknown = || sig("NO_PUBKEY", None);
        assert!(verdict_good(&[good()], true));
        assert!(!verdict_good(&[good(), unknown()], true));
        assert!(verdict_good(&[good(), unknown()], false));
        assert!(!verdict_good(&[good(), sig("BADSIG", None)], false));
        assert!(!verdict_good(&[unknown()], false));
    }
}
