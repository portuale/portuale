//! `qxpak`: list and extract the members of an xpak archive (a `.tbz2`
//! tail or a bare `.xpak`) or of a gpkg's metadata, or create a bare xpak
//! from files (`-c`).

use std::fs;
use std::io::Write;
use std::path::Path;

use super::args;
use crate::common::{Common, Output};
use crate::json;

const USAGE: &str =
    "usage: qxpak [-l | -x [-d DIR] [-O] | -c] <archive> [member... | file...]  : xpak archives";
const KNOWN: &[&str] = &[
    "l", "list", "x", "extract", "d", "dir", "O", "stdout", "c", "create", "v", "verbose", "q",
    "quiet", "C", "nocolor", "color", "h", "help",
];

/// Runs `qxpak`; 0 when it worked, 1 when a named member is missing,
/// 2 for usage and I/O errors.
pub fn run(common: &Common, argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let fail = |err: &mut dyn Write, msg: &str| {
        let _ = writeln!(err, "qxpak: {msg}");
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
    if let Some(rc) = args::write_version(&p, "qxpak", out) {
        return rc;
    }
    if let Some(bad) = p.unknown(KNOWN) {
        return fail(err, &format!("{bad} is not an option of qxpak"));
    }
    if p.has(&["c", "create"]) {
        return create(&p, out, err);
    }
    let extract = p.has(&["x", "extract"]);
    if !extract && !p.has(&["l", "list"]) || p.pos.is_empty() {
        let _ = writeln!(err, "{USAGE}");
        return crate::EXIT_ERROR;
    }
    let to_stdout = p.has(&["O", "stdout"]);
    let verbose = p.count(&["v", "verbose"]);
    let quiet = p.has(&["q", "quiet"]);
    let members = match read_members(Path::new(&p.pos[0])) {
        Ok(m) => m,
        Err(e) => return fail(err, &format!("{}: {e}", p.pos[0])),
    };
    let wanted = &p.pos[1..];
    let dir = p.value(&["d", "dir"]).map(Path::new);
    if let (true, false, Some(d)) = (extract, to_stdout, dir)
        && !d.is_dir()
    {
        return fail(err, &format!("{}: not a directory", d.display()));
    }
    let mut missing = wanted.to_vec();
    for (name, data) in &members {
        if !wanted.is_empty() && !wanted.contains(name) {
            continue;
        }
        missing.retain(|m| m != name);
        if extract && to_stdout {
            let _ = out.write_all(data);
            continue;
        }
        let mut written = None;
        if extract {
            let dest = match safe_target(dir, name) {
                Ok(d) => d,
                Err(e) => return fail(err, &e),
            };
            if let Err(e) = fs::write(&dest, data) {
                return fail(err, &format!("{}: {e}", dest.display()));
            }
            written = Some(dest.display().to_string());
        }
        // Like the original, extraction prints only with -v.
        if common.output == Output::Json {
            let mut f = vec![
                ("name", json::string(name)),
                ("bytes", data.len().to_string()),
            ];
            if let Some(w) = &written {
                f.push(("path", json::string(w)));
            }
            let _ = writeln!(out, "{}", json::object(&f));
        } else if verbose > usize::from(extract) {
            let s = if data.len() > 1 { "s" } else { "" };
            let _ = writeln!(out, "{name}: {} byte{s}", data.len());
        } else if verbose == usize::from(extract) {
            let _ = writeln!(out, "{name}");
        }
    }
    if !quiet {
        for m in &missing {
            let _ = writeln!(err, "qxpak: Could not locate '{m}' in archive");
        }
    }
    u8::from(!missing.is_empty())
}

/// Where member `name` is written: directly inside `dir` (or the current
/// directory). A name that could leave it, or an existing symlink, is refused.
fn safe_target(dir: Option<&Path>, name: &str) -> Result<std::path::PathBuf, String> {
    if name.is_empty() || name == "." || name == ".." || name.contains(['/', '\0']) {
        return Err(format!(
            "refusing member name {name:?}: it would leave the destination"
        ));
    }
    let dest = dir.unwrap_or(Path::new(".")).join(name);
    if fs::symlink_metadata(&dest).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err(format!(
            "{}: refusing to write through a symlink",
            dest.display()
        ));
    }
    Ok(dest)
}

/// The members of an xpak file (bare, or the tail of a `.tbz2`) or of a
/// gpkg's metadata, in archive order. The gpkg form is an extension.
fn read_members(path: &Path) -> Result<Vec<(String, Vec<u8>)>, String> {
    let own = |m: Vec<(String, &[u8])>| m.into_iter().map(|(k, v)| (k, v.to_vec())).collect();
    let xpak_err = match portage_binpkg::read_xpak_segment(path) {
        Ok(seg) => {
            return portage_binpkg::parse_xpak_members(&seg)
                .map(own)
                .map_err(|e| e.message().to_string());
        }
        Err(e) => e,
    };
    let bytes = fs::read(path).map_err(|e| e.to_string())?;
    if bytes.starts_with(b"XPAKPACK") {
        return portage_binpkg::parse_xpak_members(&bytes)
            .map(own)
            .map_err(|e| e.message().to_string());
    }
    match portage_binpkg::load_gpkg_metadata(path) {
        Ok(meta) => Ok(meta.entries.into_iter().map(|e| (e.key, e.bytes)).collect()),
        Err(g) => Err(format!(
            "not an xpak archive ({}) and not a gpkg ({g})",
            xpak_err.message()
        )),
    }
}

/// `qxpak -c OUT PATH...`: packs the named files, and the plain files of the
/// named directories, into the bare xpak `OUT`. A member is named after its
/// file. Only `OUT` is written.
fn create(p: &args::Parsed, out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let fail = |err: &mut dyn Write, msg: &str| {
        let _ = writeln!(err, "qxpak: {msg}");
        crate::EXIT_ERROR
    };
    if p.pos.len() < 2 {
        return fail(err, "Create usage: <xpak output> <files/dirs to pack>");
    }
    let base = p.value(&["d", "dir"]).map(Path::new);
    let verbose = p.has(&["v", "verbose"]);
    let mut members: Vec<(String, Vec<u8>)> = Vec::new();
    for arg in &p.pos[1..] {
        let path = base.map_or_else(|| Path::new(arg).to_path_buf(), |b| b.join(arg));
        let Ok(meta) = fs::metadata(&path) else {
            let _ = writeln!(err, "qxpak: {arg}: cannot read, skipped");
            continue;
        };
        let mut files = Vec::new();
        if meta.is_dir() {
            let Ok(rd) = fs::read_dir(&path) else {
                let _ = writeln!(err, "qxpak: {arg}: cannot read, skipped");
                continue;
            };
            let mut names: Vec<_> = rd.flatten().map(|e| e.path()).collect();
            names.sort();
            files.extend(names);
        } else if meta.is_file() {
            files.push(path);
        } else {
            let _ = writeln!(err, "qxpak: Skipping non file/directory '{arg}'");
        }
        for f in files {
            let name = f.file_name().map(|n| n.to_string_lossy().into_owned());
            let Some(name) = name.filter(|n| !n.starts_with('.')) else {
                continue;
            };
            if !fs::metadata(&f).is_ok_and(|m| m.is_file()) {
                continue;
            }
            match fs::read(&f) {
                Ok(data) => members.push((name, data)),
                Err(e) => {
                    let _ = writeln!(err, "qxpak: {}: {e}, skipped", f.display());
                }
            }
        }
    }
    let target = Path::new(&p.pos[0]);
    if fs::symlink_metadata(target).is_ok_and(|m| m.file_type().is_symlink()) {
        return fail(
            err,
            &format!("{}: refusing to write through a symlink", target.display()),
        );
    }
    if let Err(e) = fs::write(target, portage_binpkg::xpak_segment(&members)) {
        return fail(err, &format!("{}: {e}", target.display()));
    }
    if verbose {
        for (n, d) in &members {
            let _ = writeln!(out, "{n}: {} bytes", d.len());
        }
    }
    0
}
