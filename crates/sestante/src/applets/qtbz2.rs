//! `qtbz2`: split a `.tbz2` into its `tar.bz2` and its xpak. Joining
//! (`-j`) writes a package and is refused.

use std::fs;
use std::io::Write;
use std::path::Path;

use super::args;
use crate::common::{Common, Output};
use crate::json;

const USAGE: &str = "usage: qtbz2 [-s|-t|-x] [-d DIR] [-O] <tbz2> [<out tar.bz2> <out xpak>]  : split tbz2 packages";
const KNOWN: &[&str] = &[
    "d", "dir", "j", "join", "s", "split", "t", "tarbz2", "x", "xpak", "O", "stdout", "v",
    "verbose", "q", "quiet", "C", "nocolor", "color", "h", "help",
];
const REFUSED: &str = "writes files: not implemented yet";

/// Runs `qtbz2`; 0 when split, 2 for usage, bad input, I/O errors and `-j`.
pub fn run(common: &Common, argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let fail = |err: &mut dyn Write, msg: &str| {
        let _ = writeln!(err, "qtbz2: {msg}");
        crate::EXIT_ERROR
    };
    let p = match args::parse(argv, &["d", "dir"]) {
        Ok(p) => p,
        Err(e) => return fail(err, &e),
    };
    if p.has(&["h", "help"]) {
        let _ = writeln!(out, "{USAGE}");
        return 0;
    }
    if let Some(bad) = p.unknown(KNOWN) {
        return fail(err, &format!("{bad} is not an option of qtbz2"));
    }
    if p.has(&["j", "join"]) || p.pos.first().is_some_and(|f| f.contains(".tar.bz2")) {
        return fail(err, &format!("join {REFUSED}"));
    }
    let Some(input) = p.pos.first() else {
        let _ = writeln!(err, "{USAGE}");
        return crate::EXIT_ERROR;
    };
    // `-t` and `-x` pick one half; the last of them wins, as in the original.
    let last = p
        .opts
        .iter()
        .rev()
        .find(|(n, _)| ["t", "tarbz2", "x", "xpak"].contains(&n.as_str()))
        .map(|(n, _)| n.as_str());
    let (want_tar, want_xpak) = match last {
        Some("t" | "tarbz2") => (true, false),
        Some(_) => (false, true),
        None => (true, true),
    };
    if !p.has(&["s", "split", "t", "tarbz2", "x", "xpak"]) && !input.contains(".tbz2") {
        return fail(
            err,
            &format!("{input}: need -s, or a name ending in .tbz2, to split"),
        );
    }
    let (tar, xpak) = match split(Path::new(input)) {
        Ok(v) => v,
        Err(e) => return fail(err, &format!("{input}: {e}")),
    };
    let stem = Path::new(input)
        .file_name()
        .map_or(String::new(), |n| n.to_string_lossy().into_owned());
    let stem = stem.strip_suffix(".tbz2").unwrap_or(&stem);
    let dir = p.value(&["d", "dir"]).map(Path::new);
    let to_stdout = p.has(&["O", "stdout"]);
    if let (false, Some(d)) = (to_stdout, dir)
        && !d.is_dir()
    {
        return fail(err, &format!("{}: not a directory", d.display()));
    }
    let verbose = p.has(&["v", "verbose"]);
    let parts = [
        (want_tar, "tar.bz2", &tar, p.pos.get(1)),
        (want_xpak, "xpak", &xpak, p.pos.get(2)),
    ];
    for (wanted, kind, data, given) in parts {
        if !wanted {
            continue;
        }
        if to_stdout {
            let _ = out.write_all(data);
            continue;
        }
        // A name the user typed is theirs; a derived one is one plain file name.
        let target = match given {
            Some(g) => dir.unwrap_or(Path::new(".")).join(g),
            None => {
                let name = format!("{stem}.{kind}");
                if name.contains('/') || stem.is_empty() {
                    return fail(
                        err,
                        "refusing a derived output name that would leave the destination",
                    );
                }
                dir.unwrap_or(Path::new(".")).join(name)
            }
        };
        if let Err(e) = fs::write(&target, data) {
            return fail(err, &format!("{}: {e}", target.display()));
        }
        if common.output == Output::Json {
            let _ = writeln!(
                out,
                "{}",
                json::object(&[
                    ("part", json::string(kind)),
                    ("path", json::string(&target.display().to_string())),
                    ("bytes", data.len().to_string()),
                ])
            );
        } else if verbose {
            let _ = writeln!(
                out,
                "output {kind}: {} ({} bytes)",
                target.display(),
                data.len()
            );
        }
    }
    0
}

/// The `(tar.bz2, xpak)` byte ranges of a tbz2: `tar.bz2 xpak be32(len) "STOP"`.
fn split(path: &Path) -> Result<(Vec<u8>, Vec<u8>), String> {
    let bytes = fs::read(path).map_err(|e| e.to_string())?;
    let n = bytes.len();
    if n < 8 || &bytes[n - 4..] != b"STOP" {
        return Err("Invalid tbz2".to_string());
    }
    let xlen =
        u32::from_be_bytes([bytes[n - 8], bytes[n - 7], bytes[n - 6], bytes[n - 5]]) as usize;
    if xlen == 0 || xlen >= n {
        return Err(format!("invalid xpak size: {xlen}"));
    }
    let tlen = n - 8 - xlen;
    if tlen == 0 {
        return Err("invalid tar size: 0".to_string());
    }
    Ok((bytes[..tlen].to_vec(), bytes[tlen..tlen + xlen].to_vec()))
}
