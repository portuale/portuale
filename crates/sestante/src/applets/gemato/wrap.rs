//! `gemato gpg-wrap`: run a command under the `-K` keyring.
//!
//! gemato 20.15 refreshes the imported keys first, exactly as `verify` does
//! (`VerifyingOpenPGPMixin`, `cli.py:148,672`), then runs the command with
//! `GNUPGHOME` pointing at the temporary keyring.

use std::io::Write;
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::Command;

use super::refresh::{self, Network};
use super::sig;
use crate::applets::args;
use crate::common::Common;

/// Runs `gemato gpg-wrap`: 0 the child succeeded, the child's status
/// otherwise, 2 usage or setup, 127 the child cannot be started.
pub fn run(_common: &Common, rest: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let p = match args::parse(rest, &["K", "keyserver", "proxy", "timeout"]) {
        Ok(p) => p,
        Err(e) => return super::fail(err, &e),
    };
    if p.has(&["h", "help"]) {
        let _ = writeln!(out, "{}", super::USAGE);
        return 0;
    }
    if let Some(bad) = p.unknown(&["K", "R", "W", "keyserver", "proxy", "timeout", "h", "help"]) {
        return super::fail(err, &format!("{bad} is not an option of gpg-wrap"));
    }
    let Some(keyfile) = p.value(&["K"]) else {
        return super::fail(err, "gpg-wrap needs -K/--openpgp-key");
    };
    if p.pos.is_empty() {
        return super::fail(err, "gpg-wrap needs a command to run");
    }
    let net: Network = match refresh::network(&p, true) {
        Ok(n) => n,
        Err(e) => return super::fail(err, &e),
    };
    let env = match sig::Env::new(Some(Path::new(keyfile))) {
        Ok(e) => e,
        Err(e) => return super::fail(err, &e),
    };
    if net.refresh
        && let Err(e) = env.refresh(&net)
    {
        let _ = writeln!(err, "gemato: {e}");
        return 1;
    }
    let Some(home) = env.home() else {
        return super::fail(err, "gpg-wrap needs a temporary keyring");
    };
    match Command::new(&p.pos[0])
        .args(&p.pos[1..])
        .env("GNUPGHOME", home)
        .status()
    {
        Ok(s) => match s.code() {
            Some(c) => u8::try_from(c).unwrap_or(1),
            None => s
                .signal()
                .and_then(|sig| u8::try_from(128 + sig).ok())
                .unwrap_or(1),
        },
        Err(e) => {
            let _ = writeln!(err, "gemato: {}: {e}", p.pos[0]);
            127
        }
    }
}
