//! `qmanifest`: check the Manifest files of a repository, or with `-g`
//! generate them (and sign the top one with `-s`).

use std::collections::HashSet;
use std::fs;
use std::io::Write;
use std::io::{BufRead, IsTerminal};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use portage_binpkg::bytes_hex_digest;

use super::args::{self, Parsed};
use super::gemato::create;
use crate::common::{Common, Output};
use crate::json;

const USAGE: &str = "usage: qmanifest [-c] [-d|-o] [--distdir DIR] [-q] [repo|dir]...  : check Manifest files\n       qmanifest -g [-s KEY] [-p] [-d|-o] repo|dir...  : generate Manifest files";
const KNOWN: &[&str] = &[
    "c",
    "check",
    "d",
    "dir",
    "o",
    "overlay",
    "distdir",
    "v",
    "verbose",
    "q",
    "quiet",
    "C",
    "nocolor",
    "color",
    "h",
    "help",
    "g",
    "generate",
    "s",
    "signas",
    "p",
    "passphrase",
];

/// One problem found.
struct Finding {
    manifest: String,
    path: Option<String>,
    message: String,
}

/// What a run adds up to.
#[derive(Default)]
struct Run {
    manifests: usize,
    files: usize,
    findings: Vec<Finding>,
    /// The first PGP-signed Manifest met, as it was read.
    signed: Option<(String, Vec<u8>)>,
}

/// One parsed Manifest line.
struct Entry {
    kind: String,
    name: String,
    size: Option<u64>,
    hashes: Vec<(String, String)>,
}

/// Runs `qmanifest`; 0 when every Manifest checks out, 1 when something
/// does not, 2 on a usage or I/O error or an unimplemented part.
pub fn run(common: &Common, argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let p = match args::parse(argv, &["s", "signas", "distdir"]) {
        Ok(p) => p,
        Err(e) => return fail(err, &e),
    };
    if p.has(&["h", "help"]) {
        let _ = writeln!(out, "{USAGE}");
        return 0;
    }
    if let Some(rc) = args::write_version(&p, "qmanifest", out) {
        return rc;
    }
    if let Some(bad) = p.unknown(KNOWN) {
        return fail(err, &format!("{bad} is not an option of qmanifest"));
    }
    // `-p` needs no handling here: checking ignores it, and `generate`
    // reads it only when a key is signed.
    if p.has(&["g", "generate"]) {
        return generate(common, &p, out, err);
    }
    if p.has(&["s", "signas"]) {
        return fail(err, "-s signs the Manifest that -g generates: give -g too");
    }
    let targets = match targets(common, &p) {
        Ok(t) => t,
        Err(e) => return fail(err, &e),
    };
    let distdir = p.value(&["distdir"]).map(PathBuf::from);
    let json_out = common.output == Output::Json;
    let quiet = p.has(&["q", "quiet"]);
    let mut worst = 0u8;
    for (label, dir) in targets {
        if !json_out && !quiet {
            let _ = writeln!(out, "verifying {label}...");
        }
        let mut run = Run::default();
        if let Err(e) = check_target(&dir, distdir.as_deref(), &mut run) {
            let _ = writeln!(err, "qmanifest: {label}: {e}");
            return crate::EXIT_ERROR;
        }
        report(&run, &label, json_out, quiet, out);
        let mut rc = u8::from(!run.findings.is_empty());
        if let Some((name, signed)) = &run.signed {
            match check_signature(signed) {
                Ok(()) => {}
                Err(SigError::Bad(m)) => {
                    let _ = writeln!(err, "qmanifest: {label}: {name}: bad signature: {m}");
                    rc = rc.max(1);
                }
                Err(SigError::Unavailable(m)) => {
                    let _ = writeln!(
                        err,
                        "qmanifest: {label}: {name}: signature not checked: {m}"
                    );
                    rc = crate::EXIT_ERROR;
                }
            }
        }
        worst = worst.max(rc);
    }
    worst
}

/// `qmanifest -g`: writes a full-tree Manifest (the `ebuild` layout of
/// `gemato create`) in each named repository or directory, keeping the
/// `DIST` lines of Manifests that are already there. The tree must be named.
fn generate(common: &Common, p: &Parsed, out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    if p.pos.is_empty() {
        return fail(err, "-g needs the repository or directory to write");
    }
    let targets = match targets(common, p) {
        Ok(t) => t,
        Err(e) => return fail(err, &e),
    };
    let sign = p
        .has(&["s", "signas"])
        .then(|| p.value(&["s", "signas"]).map(str::to_string));
    // `-p` reads the signing passphrase from stdin, like the original;
    // without `-s` there is nothing to hand it to, so stdin stays alone.
    let passphrase = (sign.is_some() && p.has(&["p", "passphrase"]))
        .then(|| read_passphrase(sign.as_ref().and_then(|o| o.as_deref())));
    if passphrase.as_deref() == Some("") {
        let _ = writeln!(
            err,
            "qmanifest: no GPG password given, gpg might ask for it again"
        );
    }
    let mut worst = 0u8;
    for (label, dir) in targets {
        let hashes = create::layout_hashes(&dir);
        if let Err(e) = create::check_hashes(&hashes, sign.is_some()) {
            return fail(err, &format!("{label}: {e}"));
        }
        // With a passphrase the tree is written unsigned and the top
        // Manifest is signed below, where `gpg` gets the passphrase;
        // `create::run` has no channel for it.
        let unsigned = matches!(&passphrase, Some(pw) if !pw.is_empty());
        let cfg = create::Config {
            profile: create::Profile::Ebuild,
            hashes,
            compress_at: Some(128),
            format: create::Compression::Gz,
            timestamp: true,
            force: false,
            incremental: false,
            update: false,
            one_fs: false,
            sign: if unsigned {
                create::Sign::Drop
            } else {
                sign.clone().map_or(create::Sign::Keep, create::Sign::With)
            },
            key: None,
            keyfile: None,
        };
        match create::run(&dir, &cfg) {
            Ok(s) => {
                if unsigned {
                    let key = sign.as_ref().and_then(|o| o.as_deref());
                    if let Err(e) = sign_top(&dir, key, passphrase.as_deref().unwrap_or("")) {
                        let _ = writeln!(err, "qmanifest: {label}: {e}");
                        worst = crate::EXIT_ERROR;
                        continue;
                    }
                }
                if common.output == Output::Json {
                    let _ = writeln!(
                        out,
                        "{}",
                        json::object(&[
                            ("target", json::string(&label)),
                            ("manifests_written", s.written.len().to_string()),
                            ("files_hashed", s.hashed.to_string()),
                        ])
                    );
                } else if !p.has(&["q", "quiet"]) {
                    let _ = writeln!(
                        out,
                        "generated {label}: {} Manifests, {} files hashed",
                        s.written.len(),
                        s.hashed
                    );
                }
            }
            Err(e) => {
                let _ = writeln!(err, "qmanifest: {label}: {e}");
                worst = crate::EXIT_ERROR;
            }
        }
    }
    worst
}

/// The `-p` passphrase: the first stdin line without its newline. The
/// original prompts (`Password for GPG-key <key>:`) only when both
/// streams are terminals; on a pipe it reads silently for scripted use.
// The original reads stdin only when a key is signed and warns when it
// gets nothing (host-oracle probes; see the code note).
fn read_passphrase(key: Option<&str>) -> String {
    if std::io::stdin().is_terminal() && std::io::stdout().is_terminal() {
        print!("Password for GPG-key {}: ", key.unwrap_or(""));
        let _ = std::io::stdout().flush();
    }
    let mut line = String::new();
    let _ = std::io::stdin().lock().read_line(&mut line);
    if line.ends_with('\n') {
        line.pop();
    }
    if line.ends_with('\r') {
        line.pop();
    }
    line
}

/// Clear-signs the top-level `Manifest` of an unsigned `create::run`,
/// handing `gpg` the `-p` passphrase. The passphrase rides a `0600` file
/// (`--passphrase-file`) because `gpg`'s stdin already carries the text.
fn sign_top(dir: &Path, key: Option<&str>, passphrase: &str) -> Result<(), String> {
    let path = dir.join("Manifest");
    let text = fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let signed = clearsign_with(&text, key, passphrase)?;
    fs::write(&path, signed).map_err(|e| format!("{}: {e}", path.display()))
}

/// A clear-signed copy of `text`, made by the system `gpg` with
/// `--pinentry-mode loopback` and the passphrase on a `0600` file that
/// is removed afterwards, whether signing works or not.
fn clearsign_with(text: &[u8], key: Option<&str>, passphrase: &str) -> Result<Vec<u8>, String> {
    let program = std::env::var("GNUPG").unwrap_or_else(|_| "gpg".into());
    let tmp = std::env::temp_dir().join(format!(
        ".qmanifest-passphrase-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos())
    ));
    fs::write(&tmp, format!("{passphrase}\n"))
        .and_then(|()| fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600)))
        .map_err(|e| format!("{}: {e}", tmp.display()))?;
    let file = tmp.to_string_lossy().into_owned();
    let mut args = vec![
        "--batch",
        "--yes",
        "--pinentry-mode",
        "loopback",
        "--passphrase-file",
        &file,
        "--clearsign",
    ];
    if let Some(k) = key {
        args.extend(["--local-user", k]);
    }
    let done = run_gpg(&program, &args, text);
    let _ = fs::remove_file(&tmp);
    let (ok, stdout, stderr) = done?;
    if ok {
        Ok(stdout)
    } else {
        Err(format!(
            "signing failed: {}",
            String::from_utf8_lossy(&stderr).trim()
        ))
    }
}

/// Runs `gpg`, feeds it `text` on stdin and waits, like `gemato::sig::run`
/// (a private module, so `-p` signing keeps its own copy).
fn run_gpg(program: &str, args: &[&str], text: &[u8]) -> Result<(bool, Vec<u8>, Vec<u8>), String> {
    let mut child = std::process::Command::new(program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("cannot run {program}: {e}"))?;
    let mut pipe = child.stdin.take().ok_or("no stdin pipe")?;
    let data = text.to_vec();
    let feeder = std::thread::spawn(move || {
        let _ = pipe.write_all(&data);
    });
    let o = child.wait_with_output().map_err(|e| e.to_string())?;
    let _ = feeder.join();
    Ok((o.status.success(), o.stdout, o.stderr))
}

/// Why a signature did not check out.
enum SigError {
    /// gpg ran and refused the signature.
    Bad(String),
    /// The check could not be made: no gpg or no keyring.
    Unavailable(String),
}

/// Verifies a clear-signed Manifest with the binpkg keyring settings
/// (`BINPKG_GPG_VERIFY_*`, default `/etc/portage/gnupg`).
fn check_signature(signed: &[u8]) -> Result<(), SigError> {
    let gpg = portage_binpkg::GpgVerify::from_env();
    if !Path::new(&gpg.gpg_home).is_dir() {
        return Err(SigError::Unavailable(format!(
            "no keyring at {}",
            gpg.gpg_home
        )));
    }
    portage_binpkg::verify_clearsigned_text(signed, &gpg)
        .map(|_| ())
        .map_err(|e| {
            if e.starts_with("spawning") {
                SigError::Unavailable(e)
            } else {
                SigError::Bad(e.lines().next().unwrap_or("").to_string())
            }
        })
}

fn fail(err: &mut dyn Write, msg: &str) -> u8 {
    let _ = writeln!(err, "qmanifest: {msg}");
    crate::EXIT_ERROR
}

/// The `(label, directory)` pairs to check: the arguments read as
/// repository names or directories, or the main repository.
fn targets(common: &Common, p: &Parsed) -> Result<Vec<(String, PathBuf)>, String> {
    let repos = portage_repo::find_repos(&common.root).map_err(|e| e.to_string())?;
    if p.pos.is_empty() {
        let main = repos
            .iter()
            .find(|r| r.is_main)
            .or(repos.first())
            .ok_or("no repository is configured")?;
        return Ok(vec![(main.name.clone(), main.location.clone())]);
    }
    let (dirs_only, repos_only) = (p.has(&["d", "dir"]), p.has(&["o", "overlay"]));
    let mut v = Vec::new();
    for a in &p.pos {
        let by_name = repos.iter().find(|r| &r.name == a);
        match by_name {
            Some(r) if !dirs_only || repos_only => v.push((r.name.clone(), r.location.clone())),
            _ if repos_only => return Err(format!("no such repository: {a}")),
            _ => v.push((a.clone(), PathBuf::from(a))),
        }
    }
    Ok(v)
}

/// Checks the Manifests under `dir`: its own `Manifest`, or, in a thin tree
/// with none, every package `Manifest` one or two levels down.
fn check_target(dir: &Path, distdir: Option<&Path>, run: &mut Run) -> Result<(), String> {
    if !dir.is_dir() {
        return Err("not a directory".into());
    }
    if dir.join("Manifest").is_file() || dir.join("Manifest.gz").is_file() {
        let name = if dir.join("Manifest").is_file() {
            "Manifest"
        } else {
            "Manifest.gz"
        };
        check_manifest(dir, "", name, distdir, run);
        return Ok(());
    }
    let mut roots = Vec::new();
    for a in subdirs(dir) {
        if dir.join(&a).join("Manifest").is_file() {
            roots.push(a.clone());
        }
        for b in subdirs(&dir.join(&a)) {
            if dir.join(&a).join(&b).join("Manifest").is_file() {
                roots.push(format!("{a}/{b}"));
            }
        }
    }
    if roots.is_empty() {
        return Err("no Manifest found".into());
    }
    for r in roots {
        check_manifest(dir, &r, "Manifest", distdir, run);
    }
    Ok(())
}

/// Sorted names of the directories in `dir`, dot names left out.
fn subdirs(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| !n.starts_with('.'))
        .collect();
    v.sort();
    v
}

fn join(dir_rel: &str, name: &str) -> String {
    if dir_rel.is_empty() {
        name.to_string()
    } else {
        format!("{dir_rel}/{name}")
    }
}

/// Checks the Manifest `name` in `base/dir_rel` and the Manifests it lists.
fn check_manifest(base: &Path, dir_rel: &str, name: &str, distdir: Option<&Path>, run: &mut Run) {
    let label = join(dir_rel, name);
    let dir = base.join(dir_rel);
    let read = fs::read(dir.join(name))
        .map_err(|e| e.to_string())
        .and_then(|b| {
            if name.ends_with(".gz") {
                crate::gzip::decode(&b).map_err(|e| format!("bad gzip data: {e}"))
            } else {
                Ok(b)
            }
        });
    let text = match read {
        Ok(b) => b,
        Err(e) => {
            run.findings.push(Finding {
                manifest: label,
                path: None,
                message: format!("cannot read: {e}"),
            });
            return;
        }
    };
    run.manifests += 1;
    let (entries, bad, signed) = parse(&String::from_utf8_lossy(&text));
    if signed && run.signed.is_none() {
        run.signed = Some((label.clone(), text));
    }
    for line in bad {
        run.findings.push(Finding {
            manifest: label.clone(),
            path: None,
            message: format!("corrupt Manifest line: {line}"),
        });
    }
    let mut listed = HashSet::new();
    let mut ignored: Vec<String> = Vec::new();
    let mut nested: Vec<String> = Vec::new();
    let mut thick = false;
    for e in &entries {
        let rel = match e.kind.as_str() {
            "AUX" => format!("files/{}", e.name),
            "DIST" | "TIMESTAMP" => {
                if let (true, Some(dd)) = (e.kind == "DIST", distdir) {
                    check_dist(e, dd, &label, run);
                }
                continue;
            }
            "IGNORE" => {
                thick = true;
                ignored.push(e.name.trim_end_matches('/').to_string());
                continue;
            }
            "MANIFEST" | "DATA" | "EBUILD" | "MISC" => e.name.clone(),
            _ => continue,
        };
        thick = true;
        if unsafe_path(&rel) {
            run.findings.push(Finding {
                manifest: label.clone(),
                path: Some(rel),
                message: "path leaves the directory of the Manifest".into(),
            });
            continue;
        }
        listed.insert(rel.clone());
        verify_file(&dir.join(&rel), &rel, e, &label, run);
        if e.kind == "MANIFEST" {
            nested.push(rel);
        }
    }
    if thick {
        let skip: Vec<String> = nested
            .iter()
            .map(|n| n.rsplit_once('/').map_or("", |(d, _)| d).to_string())
            .collect();
        let mut files = Vec::new();
        walk(&dir, "", &skip, &mut files);
        for f in files {
            let hidden = ignored
                .iter()
                .any(|i| f == *i || f.starts_with(&format!("{i}/")));
            if !listed.contains(&f) && !hidden {
                run.findings.push(Finding {
                    manifest: label.clone(),
                    path: Some(f),
                    message: "file not listed in Manifest".into(),
                });
            }
        }
    }
    for n in nested {
        let (d, f) = n.rsplit_once('/').unwrap_or(("", &n));
        check_manifest(base, &join(dir_rel, d), f, distdir, run);
    }
}

/// Whether a Manifest path would step out of its directory.
fn unsafe_path(p: &str) -> bool {
    p.starts_with('/') || p.split('/').any(|c| c == "..")
}

/// Every file under `dir` as a `/` path relative to it, sorted. Dot names,
/// the directory's own Manifest and the directories in `skip` are left out.
fn walk(dir: &Path, rel: &str, skip: &[String], out: &mut Vec<String>) {
    let mut names: Vec<(String, bool)> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| {
            let is_dir = e.file_type().is_ok_and(|t| t.is_dir());
            (e.file_name().to_string_lossy().into_owned(), is_dir)
        })
        .filter(|(n, _)| !n.starts_with('.'))
        .collect();
    names.sort();
    for (n, is_dir) in names {
        let r = join(rel, &n);
        if is_dir {
            if !skip.contains(&r) {
                walk(&dir.join(&n), &r, skip, out);
            }
        } else if !(rel.is_empty()
            && matches!(n.as_str(), "Manifest" | "Manifest.gz" | "Manifest.files.gz"))
        {
            out.push(r);
        }
    }
}

/// Checks a DIST entry against the file in `distdir`; a distfile that is not
/// there is not an error.
fn check_dist(e: &Entry, distdir: &Path, manifest: &str, run: &mut Run) {
    let path = distdir.join(&e.name);
    if path.is_file() && !unsafe_path(&e.name) {
        verify_file(&path, &e.name, e, manifest, run);
    }
}

/// Compares the file's size and digests with the entry.
fn verify_file(path: &Path, shown: &str, e: &Entry, manifest: &str, run: &mut Run) {
    let mut problem = |msg: String| {
        run.findings.push(Finding {
            manifest: manifest.to_string(),
            path: Some(shown.to_string()),
            message: msg,
        });
    };
    let bytes = match fs::read(path) {
        Ok(b) => b,
        Err(_) if !path.exists() => return problem("listed in Manifest, but not found".into()),
        Err(err) => return problem(format!("cannot read: {err}")),
    };
    run.files += 1;
    let mut problems = Vec::new();
    if e.size != Some(bytes.len() as u64) {
        problems.push(format!(
            "size mismatch: file has {}, Manifest says {}",
            bytes.len(),
            e.size.map_or("nothing".to_string(), |s| s.to_string())
        ));
    }
    for (algo, want) in &e.hashes {
        match bytes_hex_digest(&bytes, algo) {
            None => problems.push(format!("unsupported hash {algo}")),
            Some(got) if !got.eq_ignore_ascii_case(want) => {
                problems.push(format!(
                    "{algo} mismatch: file has {got}, Manifest says {want}"
                ));
            }
            Some(_) => {}
        }
    }
    for m in problems {
        run.findings.push(Finding {
            manifest: manifest.to_string(),
            path: Some(shown.to_string()),
            message: m,
        });
    }
}

/// Reads Manifest text: the entries, the corrupt lines, and whether the
/// text was PGP-signed. Armour lines and the signature block are skipped.
fn parse(text: &str) -> (Vec<Entry>, Vec<String>, bool) {
    let (mut entries, mut bad) = (Vec::new(), Vec::new());
    let (mut signed, mut in_header) = (false, false);
    for raw in text.lines() {
        let line = raw.trim_end();
        if in_header {
            in_header = !line.is_empty();
            continue;
        }
        if line == "-----BEGIN PGP SIGNED MESSAGE-----" {
            signed = true;
            in_header = true;
            continue;
        }
        if line == "-----BEGIN PGP SIGNATURE-----" {
            break;
        }
        let line = line.strip_prefix("- ").unwrap_or(line);
        let t: Vec<&str> = line.split_whitespace().collect();
        let Some(kind) = t.first() else { continue };
        match *kind {
            "TIMESTAMP" => {}
            "IGNORE" if t.len() == 2 => entries.push(entry(kind, t[1], None, vec![])),
            "DIST" | "MANIFEST" | "DATA" | "EBUILD" | "MISC" | "AUX" | "IGNORE" => {
                let size = t.get(2).and_then(|s| s.parse().ok());
                if t.len() < 3 || size.is_none() || t.len().is_multiple_of(2) {
                    bad.push(line.to_string());
                    continue;
                }
                let hashes = t[3..]
                    .chunks(2)
                    .map(|c| (c[0].to_string(), c[1].to_string()))
                    .collect();
                entries.push(entry(kind, t[1], size, hashes));
            }
            _ => {}
        }
    }
    (entries, bad, signed)
}

fn entry(kind: &str, name: &str, size: Option<u64>, hashes: Vec<(String, String)>) -> Entry {
    Entry {
        kind: kind.into(),
        name: name.into(),
        size,
        hashes,
    }
}

/// Prints the findings and the summary.
fn report(run: &Run, label: &str, json_out: bool, quiet: bool, out: &mut dyn Write) {
    for f in &run.findings {
        let line = if json_out {
            json::object(&[
                ("target", json::string(label)),
                ("manifest", json::string(&f.manifest)),
                ("path", json::opt(f.path.as_deref())),
                ("problem", json::string(&f.message)),
            ])
        } else {
            match &f.path {
                Some(p) => format!("{}: {p}: {}", f.manifest, f.message),
                None => format!("{}: {}", f.manifest, f.message),
            }
        };
        let _ = writeln!(out, "{line}");
    }
    if json_out {
        let _ = writeln!(
            out,
            "{}",
            json::object(&[
                ("target", json::string(label)),
                ("checked_manifests", run.manifests.to_string()),
                ("checked_files", run.files.to_string()),
                ("failures", run.findings.len().to_string()),
            ])
        );
    } else if !quiet {
        let _ = writeln!(
            out,
            "checked {} Manifests, {} files, {} failures",
            run.manifests,
            run.files,
            run.findings.len()
        );
    }
}
