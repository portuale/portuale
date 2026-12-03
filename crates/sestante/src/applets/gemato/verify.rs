//! `gemato verify`: check a tree against its full-tree Manifests.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io::Write;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use portage_binpkg::bytes_hex_digest;

use super::manifest::{self, Entry, Kind};
use super::refresh::{self, Network};
use super::sig;
use crate::applets::args;
use crate::common::{Common, Output};
use crate::json;

const KNOWN: &[&str] = &[
    "s",
    "k",
    "K",
    "P",
    "x",
    "j",
    "q",
    "debug",
    "R",
    "W",
    "h",
    "help",
    "keyserver",
    "proxy",
    "timeout",
    "require-secure-hashes",
    "no-require-secure-hashes",
];

struct Opts {
    keep_going: bool,
    skip_signature: bool,
    need_signed: bool,
    one_fs: bool,
    secure: Option<bool>,
    keyfile: Option<PathBuf>,
    json: bool,
    quiet: bool,
    net: Network,
}

/// One failure; `path` is relative to the top-level Manifest, empty for a
/// failure of the run itself.
struct Finding {
    path: String,
    what: String,
}

/// Runs `gemato verify`: 0 verified, 1 a check failed, 2 usage or I/O.
pub fn run(common: &Common, rest: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let p = match args::parse(rest, &["K", "j", "keyserver", "proxy", "timeout"]) {
        Ok(p) => p,
        Err(e) => return super::fail(err, &e),
    };
    if p.has(&["h", "help"]) {
        let _ = writeln!(out, "{}", super::USAGE);
        return 0;
    }
    if let Some(bad) = p.unknown(KNOWN) {
        return super::fail(err, &format!("{bad} is not an option of verify"));
    }
    let keyfile = p.value(&["K"]).map(PathBuf::from);
    let net = match refresh::network(&p, keyfile.is_some()) {
        Ok(n) => n,
        Err(e) => return super::fail(err, &e),
    };
    let o = Opts {
        keep_going: p.has(&["k"]),
        skip_signature: p.has(&["P"]),
        need_signed: p.has(&["s"]),
        one_fs: p.has(&["x"]),
        secure: if p.has(&["no-require-secure-hashes"]) {
            Some(false)
        } else if p.has(&["require-secure-hashes"]) {
            Some(true)
        } else {
            None
        },
        keyfile,
        json: common.output == Output::Json,
        quiet: p.has(&["q"]),
        net,
    };
    let paths = if p.pos.is_empty() {
        vec![".".to_string()]
    } else {
        p.pos.clone()
    };
    let mut worst = 0;
    for path in paths {
        match verify_one(&path, &o, out) {
            Ok(rc) => worst = worst.max(rc),
            Err(e) => return super::fail(err, &format!("{path}: {e}")),
        }
    }
    worst
}

fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_string()
    } else {
        format!("{dir}/{name}")
    }
}

/// `p` is `base` or lies below it.
fn within(p: &str, base: &str) -> bool {
    base.is_empty() || p == base || p.strip_prefix(base).is_some_and(|r| r.starts_with('/'))
}

fn covered(ignores: &[String], rel: &str) -> bool {
    ignores.iter().any(|i| within(rel, i))
}

fn rel_of(p: &Path, base: &Path) -> String {
    p.strip_prefix(base)
        .map(|r| r.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Verifies the tree at `path`; the report goes to `out`.
fn verify_one(path: &str, o: &Opts, out: &mut dyn Write) -> Result<u8, String> {
    let start = fs::canonicalize(path).map_err(|e| e.to_string())?;
    let start_dir = if start.is_dir() {
        start.clone()
    } else {
        start.parent().map(Path::to_path_buf).ok_or("no parent")?
    };
    let dev = fs::metadata(&start_dir).map_err(|e| e.to_string())?.dev();
    let mut cands: Vec<PathBuf> = Vec::new();
    let mut d = Some(start_dir.clone());
    while let Some(dir) = d {
        if o.one_fs && fs::metadata(&dir).map_or(true, |m| m.dev() != dev) {
            break;
        }
        if dir.join("Manifest").is_file() {
            cands.push(dir.clone());
        }
        d = dir.parent().map(Path::to_path_buf);
    }
    // Nearest first: an `IGNORE` that covers the start path stops the climb,
    // and the highest Manifest below it is the answer (GLEP 74, "Algorithm
    // for finding parent Manifests").
    let mut top = None;
    for c in &cands {
        let text = fs::read_to_string(c.join("Manifest")).unwrap_or_default();
        let ig: Vec<String> = manifest::parse(&text)
            .entries
            .into_iter()
            .filter(|e| e.kind == Kind::Ignore)
            .map(|e| e.path)
            .collect();
        if covered(&ig, &rel_of(&start, c)) {
            break;
        }
        top = Some(c.clone());
    }
    let Some(top) = top else {
        let f = [Finding {
            path: String::new(),
            what: "top-level Manifest not found".into(),
        }];
        report(&f, path, 0, o, out);
        return Ok(1);
    };
    let raw = fs::read(top.join("Manifest")).map_err(|e| e.to_string())?;
    let parsed = manifest::parse(&String::from_utf8_lossy(&raw));
    let mut t = Tree {
        top: top.clone(),
        start_rel: rel_of(&start, &top),
        dev,
        one_fs: o.one_fs,
        secure: o.secure.unwrap_or(parsed.signed),
        entries: BTreeMap::new(),
        ignores: Vec::new(),
        findings: Vec::new(),
        loaded: HashSet::new(),
        files: 0,
    };
    if o.need_signed && !parsed.signed {
        t.add("", "the top-level Manifest is not signed");
    }
    let env = if o.keyfile.is_some() || (parsed.signed && !o.skip_signature) {
        Some(sig::Env::new(o.keyfile.as_deref())?)
    } else {
        None
    };
    if o.net.refresh
        && let Some(env) = &env
    {
        env.refresh(&o.net)?;
    }
    if parsed.signed && !o.skip_signature {
        let env = env.as_ref().ok_or("no signing environment")?;
        let v = env.check(sig::CheckArgs {
            args: &["-"],
            stdin: &raw,
            require_all_good: true,
        })?;
        if !v.good {
            t.add("Manifest", &format!("signature check failed: {}", v.detail));
        }
    }
    t.load("", "Manifest", None);
    t.walk("", &mut Vec::new());
    t.check_listed();
    let mut f = t.findings;
    f.sort_by(|a, b| (&a.path, &a.what).cmp(&(&b.path, &b.what)));
    report(&f, &top.display().to_string(), t.files, o, out);
    Ok(u8::from(!f.is_empty()))
}

struct Tree {
    top: PathBuf,
    start_rel: String,
    dev: u64,
    one_fs: bool,
    secure: bool,
    entries: BTreeMap<String, Entry>,
    ignores: Vec<String>,
    findings: Vec<Finding>,
    loaded: HashSet<String>,
    files: usize,
}

impl Tree {
    fn add(&mut self, path: &str, what: &str) {
        self.findings.push(Finding {
            path: path.into(),
            what: what.into(),
        });
    }

    /// Reads the Manifest `name` of `dir_rel`, after checking it against the
    /// entry that lists it, and every Manifest it lists in turn.
    fn load(&mut self, dir_rel: &str, name: &str, expect: Option<&Entry>) {
        let rel = join(dir_rel, name);
        if !self.loaded.insert(rel.clone()) {
            return;
        }
        let raw = match fs::read(self.top.join(&rel)) {
            Ok(b) => b,
            Err(e) => return self.add(&rel, &format!("cannot read: {e}")),
        };
        if let Some(e) = expect {
            self.files += 1;
            let problems = check_bytes(&raw, e);
            if !problems.is_empty() {
                for m in problems {
                    self.add(&rel, &m);
                }
                return;
            }
        }
        let text = match decompress(name, &raw) {
            Ok(t) => t,
            Err(m) => return self.add(&rel, &m),
        };
        let parsed = manifest::parse(&String::from_utf8_lossy(&text));
        for m in &parsed.errors {
            self.add(&rel, &format!("syntax error: {m}"));
        }
        let mut nested = Vec::new();
        for e in parsed.entries {
            let full = join(dir_rel, &e.path);
            match e.kind {
                Kind::Ignore => self.ignores.push(full),
                Kind::Dist => {}
                Kind::Data | Kind::Manifest => {
                    if self.secure
                        && e.hashes
                            .iter()
                            .all(|(n, _)| matches!(n.as_str(), "MD5" | "SHA1"))
                    {
                        self.add(&full, "no secure hash in the entry");
                    }
                    if e.kind == Kind::Manifest {
                        nested.push((full.clone(), e.clone()));
                    }
                    if self.entries.insert(full.clone(), e).is_some() {
                        self.add(&full, "listed more than once");
                    }
                }
            }
        }
        for (full, e) in nested {
            let (d, f) = full.rsplit_once('/').unwrap_or(("", &full));
            self.load(d, f, Some(&e));
        }
    }

    /// Finds files the Manifests do not list, under the start path.
    fn walk(&mut self, dir_rel: &str, stack: &mut Vec<PathBuf>) {
        let abs = self.top.join(dir_rel);
        let canon = fs::canonicalize(&abs).unwrap_or(abs.clone());
        if stack.contains(&canon) {
            return self.add(dir_rel, "symlink loop");
        }
        stack.push(canon);
        let mut names: Vec<String> = fs::read_dir(&abs)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| !n.starts_with('.'))
            .collect();
        names.sort();
        for n in names {
            let rel = join(dir_rel, &n);
            let Ok(md) = fs::metadata(abs.join(&n)) else {
                continue;
            };
            if covered(&self.ignores, &rel) {
                continue;
            }
            if md.is_dir() {
                if !(within(&rel, &self.start_rel) || within(&self.start_rel, &rel)) {
                    continue;
                }
                if self.one_fs && md.dev() != self.dev {
                    self.add(&rel, "crosses a filesystem boundary");
                    continue;
                }
                self.walk(&rel, stack);
            } else if rel != "Manifest"
                && within(&rel, &self.start_rel)
                && !self.entries.contains_key(&rel)
            {
                self.add(&rel, "file not listed in any Manifest");
            }
        }
        stack.pop();
    }

    /// Checks every listed file under the start path: present, size, hashes.
    fn check_listed(&mut self) {
        let listed: Vec<(String, Entry)> = self
            .entries
            .iter()
            .filter(|(p, _)| within(p, &self.start_rel))
            .map(|(p, e)| (p.clone(), e.clone()))
            .collect();
        for (rel, e) in listed {
            let abs = self.top.join(&rel);
            if !abs.exists() {
                self.add(&rel, "listed in Manifest, but not found");
            } else if e.kind == Kind::Data {
                match fs::read(&abs) {
                    Ok(b) => {
                        self.files += 1;
                        for m in check_bytes(&b, &e) {
                            self.add(&rel, &m);
                        }
                    }
                    Err(err) => self.add(&rel, &format!("cannot read: {err}")),
                }
            }
        }
    }
}

/// Size and digest problems of `bytes` against `e`.
fn check_bytes(bytes: &[u8], e: &Entry) -> Vec<String> {
    let mut p = Vec::new();
    if e.size != bytes.len() as u64 {
        p.push(format!(
            "size mismatch: file has {}, Manifest says {}",
            bytes.len(),
            e.size
        ));
    }
    for (algo, want) in &e.hashes {
        match bytes_hex_digest(bytes, algo) {
            None => p.push(format!("unsupported hash {algo}")),
            Some(got) if !got.eq_ignore_ascii_case(want) => {
                p.push(format!(
                    "{algo} mismatch: file has {got}, Manifest says {want}"
                ));
            }
            Some(_) => {}
        }
    }
    p
}

/// A Manifest's text; gzip is read in process, the other formats go
/// through the system tool.
pub(super) fn decompress(name: &str, raw: &[u8]) -> Result<Vec<u8>, String> {
    let (prog, args): (&str, &[&str]) = match name.rsplit_once('.') {
        Some((_, "gz")) => {
            return crate::gzip::decode(raw).map_err(|e| format!("cannot decompress gzip: {e}"));
        }
        Some((_, "bz2")) => ("bzip2", &["-dc"]),
        Some((_, "xz")) => ("xz", &["-dc"]),
        Some((_, "lzma")) => ("xz", &["--format=lzma", "-dc"]),
        _ => return Ok(raw.to_vec()),
    };
    let d = sig::run(prog, args, None, raw)?;
    if d.ok {
        Ok(d.stdout)
    } else {
        Err(format!("cannot decompress with {prog}"))
    }
}

/// Prints the findings (only the first one without `-k`) and the summary.
fn report(f: &[Finding], top: &str, files: usize, o: &Opts, out: &mut dyn Write) {
    let shown = if o.keep_going {
        f.len()
    } else {
        f.len().min(1)
    };
    for x in &f[..shown] {
        let line = if o.json {
            json::object(&[
                ("path", json::string(&x.path)),
                ("problem", json::string(&x.what)),
            ])
        } else if x.path.is_empty() {
            x.what.clone()
        } else {
            format!("{}: {}", x.path, x.what)
        };
        let _ = writeln!(out, "{line}");
    }
    if o.json {
        let _ = writeln!(
            out,
            "{}",
            json::object(&[
                ("top", json::string(top)),
                ("checked_files", files.to_string()),
                ("failures", f.len().to_string()),
            ])
        );
    } else if !o.quiet {
        let _ = if f.is_empty() {
            writeln!(out, "verified {top}: {files} files checked")
        } else {
            writeln!(out, "verification of {top} failed: {} problems", f.len())
        };
    }
}
