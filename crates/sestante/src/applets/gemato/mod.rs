//! `gemato`: verify a full-tree Manifest, hash files, check OpenPGP
//! signatures, create and update Manifest trees, and run a command under a
//! keyring.

pub(super) mod create;
mod manifest;
mod refresh;
pub(in crate::applets) mod sig;
mod verify;
mod wrap;
mod write;

use std::io::{Read, Write};
use std::path::Path;

use portage_binpkg::bytes_hex_digest;

use super::args;
use crate::common::{Common, Output};
use crate::json;

const USAGE: &str = "usage: gemato <command> [options] [args]\n\
commands: verify [-s] [-k] [-K KEYS] [-P] [-x] [--require-secure-hashes] [PATH...]\n          \
hash -H HASHES [FILE...]\n          \
openpgp-verify [--no-require-all-good] [-K KEYS] [FILE...]\n          \
openpgp-verify-detached [--no-require-all-good] [-K KEYS] SIG DATA\n\
create|update [-p PROFILE] [-H HASHES] [-j N] [-s [-k KEY]] [-S] [-c N] [-C FORMAT] [-f] [-t] [-i] [-x] [PATH...]\n\
gpg-wrap [-K KEYS] [-R] [-W] [--keyserver S] [--proxy P] [--timeout N] -- COMMAND...";

fn fail(err: &mut dyn Write, msg: &str) -> u8 {
    let _ = writeln!(err, "gemato: {msg}");
    crate::EXIT_ERROR
}

/// Runs `gemato`; 0 ok, 1 a verification failed, 2 usage, I/O or a part
/// that is not implemented.
pub fn run(common: &Common, argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let Some(cmd) = argv.first() else {
        return fail(err, USAGE);
    };
    let rest = &argv[1..];
    match cmd.as_str() {
        "-h" | "--help" | "help" => {
            let _ = writeln!(out, "{USAGE}");
            0
        }
        "create" => write::run(common, false, rest, out, err),
        "update" => write::run(common, true, rest, out, err),
        "gpg-wrap" => wrap::run(common, rest, out, err),
        "verify" => verify::run(common, rest, out, err),
        "hash" => hash(common, rest, out, err),
        "openpgp-verify" => openpgp(common, rest, false, out, err),
        "openpgp-verify-detached" => openpgp(common, rest, true, out, err),
        other => fail(err, &format!("unknown command {other}")),
    }
}

/// Hash names from a list separated by blanks or commas: upper case,
/// sorted, each one computable.
///
/// # Errors
/// A name that cannot be computed, or an empty list.
fn hash_names(spec: &str) -> Result<Vec<String>, String> {
    let mut names: Vec<String> = spec
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|s| !s.is_empty())
        .map(str::to_uppercase)
        .collect();
    names.sort();
    names.dedup();
    if let Some(bad) = names.iter().find(|n| bytes_hex_digest(b"", n).is_none()) {
        return Err(format!("unsupported hash {bad}"));
    }
    if names.is_empty() {
        return Err("no hash named".into());
    }
    Ok(names)
}

/// `gemato hash`: a Manifest line per file, standard input when no file is
/// given. `-H` is required: `hash` takes no profile that could imply a set.
fn hash(common: &Common, rest: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let p = match args::parse(rest, &["H", "hashes", "j"]) {
        Ok(p) => p,
        Err(e) => return fail(err, &e),
    };
    if let Some(bad) = p.unknown(&["h", "H", "hashes", "j", "q", "debug", "help"]) {
        return fail(err, &format!("{bad} is not an option of hash"));
    }
    if p.has(&["h", "help"]) {
        let _ = writeln!(out, "{USAGE}");
        return 0;
    }
    let Some(spec) = p.value(&["H", "hashes"]) else {
        return fail(err, "the following arguments are required: -H/--hashes");
    };
    let names = match hash_names(spec) {
        Ok(n) => n,
        Err(e) => return fail(err, &e),
    };
    let files = if p.pos.is_empty() {
        vec!["-".to_string()]
    } else {
        p.pos.clone()
    };
    for f in &files {
        let (tag, shown, bytes) = if f == "-" {
            let mut b = Vec::new();
            if let Err(e) = std::io::stdin().read_to_end(&mut b) {
                return fail(err, &format!("standard input: {e}"));
            }
            ("STDIN", "-".to_string(), b)
        } else {
            match std::fs::read(f) {
                Ok(b) => ("DATA", f.clone(), b),
                Err(e) => return fail(err, &format!("{f}: {e}")),
            }
        };
        let sums: Vec<(String, String)> = names
            .iter()
            .filter_map(|n| bytes_hex_digest(&bytes, n).map(|h| (n.clone(), h)))
            .collect();
        if common.output == Output::Json {
            let hs: Vec<(&str, String)> = sums
                .iter()
                .map(|(n, h)| (n.as_str(), json::string(h)))
                .collect();
            let _ = writeln!(
                out,
                "{}",
                json::object(&[
                    ("path", json::string(&shown)),
                    ("size", bytes.len().to_string()),
                    ("hashes", json::object(&hs)),
                ])
            );
        } else {
            let hs: Vec<String> = sums.iter().map(|(n, h)| format!("{n} {h}")).collect();
            let _ = writeln!(
                out,
                "{tag} {} {} {}",
                manifest::escape(&shown),
                bytes.len(),
                hs.join(" ")
            );
        }
    }
    0
}

/// `gemato openpgp-verify` (clear signatures) and
/// `openpgp-verify-detached` (`SIG DATA`, where DATA may be `-` for
/// standard input).
fn openpgp(
    common: &Common,
    rest: &[String],
    detached: bool,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let p = match args::parse(rest, &["K", "keyserver", "proxy", "timeout"]) {
        Ok(p) => p,
        Err(e) => return fail(err, &e),
    };
    let known = [
        "K",
        "R",
        "W",
        "keyserver",
        "proxy",
        "timeout",
        "no-require-all-good",
        "q",
        "debug",
        "h",
        "help",
    ];
    if p.has(&["h", "help"]) {
        let _ = writeln!(out, "{USAGE}");
        return 0;
    }
    if let Some(bad) = p.unknown(&known) {
        return fail(err, &format!("{bad} is not an option of this command"));
    }
    if detached && p.pos.len() != 2 {
        return fail(err, "openpgp-verify-detached needs SIG and DATA");
    }
    let keyfile = p.value(&["K"]).map(Path::new);
    let net = match refresh::network(&p, keyfile.is_some()) {
        Ok(n) => n,
        Err(e) => return fail(err, &e),
    };
    let env = match sig::Env::new(keyfile) {
        Ok(e) => e,
        Err(e) => return fail(err, &e),
    };
    if net.refresh
        && let Err(e) = env.refresh(&net)
    {
        return fail(err, &e);
    }
    let mut jobs: Vec<(String, Vec<String>, Vec<u8>)> = Vec::new();
    if detached {
        let data = &p.pos[1];
        let mut bytes = Vec::new();
        if data == "-"
            && let Err(e) = std::io::stdin().read_to_end(&mut bytes)
        {
            return fail(err, &format!("{data}: {e}"));
        }
        jobs.push((data.clone(), p.pos.clone(), bytes));
    } else {
        let files = if p.pos.is_empty() {
            vec!["-".to_string()]
        } else {
            p.pos.clone()
        };
        for f in files {
            let mut bytes = Vec::new();
            let r = if f == "-" {
                std::io::stdin().read_to_end(&mut bytes).map(|_| ())
            } else {
                std::fs::read(&f).map(|b| bytes = b)
            };
            if let Err(e) = r {
                return fail(err, &format!("{f}: {e}"));
            }
            jobs.push((f, vec!["-".to_string()], bytes));
        }
    }
    let require_all_good = !p.has(&["no-require-all-good"]);
    let mut rc = 0;
    for (name, args, stdin) in jobs {
        let a: Vec<&str> = args.iter().map(String::as_str).collect();
        let v = match env.check(sig::CheckArgs {
            args: &a,
            stdin: &stdin,
            require_all_good,
        }) {
            Ok(v) => v,
            Err(e) => return fail(err, &e),
        };
        if common.output == Output::Json {
            let _ = writeln!(
                out,
                "{}",
                json::object(&[
                    ("file", json::string(&name)),
                    ("good", v.good.to_string()),
                    ("detail", json::string(&v.detail)),
                ])
            );
        } else {
            let _ = writeln!(out, "{name}: {}", v.detail);
        }
        rc = rc.max(u8::from(!v.good));
    }
    rc
}
