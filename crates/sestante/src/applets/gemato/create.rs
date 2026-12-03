//! Writing a Manifest tree: `gemato create` and `update`, `qmanifest -g`.
//!
//! The whole tree is planned in memory first (children before parents, so a
//! parent can list the final bytes of its nested Manifests); the files are
//! written only when every step worked, each through a temporary file in its
//! own directory and a rename.

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use portage_binpkg::bytes_hex_digest;
use portage_fetch::manifest_write;

use super::manifest::{self, Entry, Kind};
use super::{sig, verify};

pub use manifest_write::layout_hashes;

const MANIFEST_NAMES: [&str; 5] = [
    "Manifest",
    "Manifest.gz",
    "Manifest.bz2",
    "Manifest.xz",
    "Manifest.lzma",
];

/// A compression format for a nested Manifest.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Compression {
    Gz,
    Bz2,
    Xz,
    Lzma,
}

impl Compression {
    /// Parses a `-C` value; `gzip` and `bzip2` are accepted as well as the
    /// suffixes gemato's `compression.py` maps.
    ///
    /// # Errors
    /// The name is not a format a Manifest can take.
    pub fn parse(s: &str) -> Result<Compression, String> {
        match s {
            "gz" | "gzip" => Ok(Compression::Gz),
            "bz2" | "bzip2" => Ok(Compression::Bz2),
            "xz" => Ok(Compression::Xz),
            "lzma" => Ok(Compression::Lzma),
            _ => Err(format!(
                "compression format {s} is not supported (gz, bz2, xz, lzma)"
            )),
        }
    }

    /// The suffix the compressed Manifest name takes.
    fn suffix(self) -> &'static str {
        match self {
            Compression::Gz => ".gz",
            Compression::Bz2 => ".bz2",
            Compression::Xz => ".xz",
            Compression::Lzma => ".lzma",
        }
    }

    /// Compresses `text`: gzip in process, the other formats through the
    /// same system tools the reader decodes with.
    ///
    /// # Errors
    /// The system has no encoder or the tool fails.
    fn encode(self, text: &[u8]) -> Result<Vec<u8>, String> {
        let (program, args): (&str, &[&str]) = match self {
            Compression::Gz => return crate::gzip::encode(text).map_err(|e| e.to_string()),
            Compression::Bz2 => ("bzip2", &["-c"]),
            Compression::Xz => ("xz", &["-c"]),
            Compression::Lzma => ("xz", &["--format=lzma", "-c"]),
        };
        let d = sig::run(program, args, None, text)?;
        if d.ok {
            Ok(d.stdout)
        } else {
            Err(format!("cannot compress with {program}"))
        }
    }
}

/// What a tree looks like and which directories get a Manifest.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Profile {
    Default,
    Ebuild,
    OldEbuild,
}

impl Profile {
    /// # Errors
    /// The name is not a profile.
    pub fn parse(s: &str) -> Result<Profile, String> {
        match s {
            "default" => Ok(Profile::Default),
            "ebuild" => Ok(Profile::Ebuild),
            "old-ebuild" => Ok(Profile::OldEbuild),
            _ => Err(format!("unknown profile {s} (default, ebuild, old-ebuild)")),
        }
    }

    /// The hash list the profile implies when `-H` is absent; `default`
    /// implies none in gemato, the ebuild profiles imply `BLAKE2B SHA512`.
    pub fn implied_hashes(self) -> Option<&'static str> {
        match self {
            Profile::Default => None,
            Profile::Ebuild | Profile::OldEbuild => Some("BLAKE2B SHA512"),
        }
    }
}

/// What to do with the top-level signature.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Sign {
    /// Keep it when the tree had one (`-s`/`-S` absent).
    Keep,
    /// Sign now; the inner value names the key.
    With(Option<String>),
    /// Drop it (`-S`).
    Drop,
}

/// How to write.
pub struct Config {
    pub profile: Profile,
    /// Sorted, upper case, all computable.
    pub hashes: Vec<String>,
    /// Compress a Manifest of at least this many bytes (never the top one).
    pub compress_at: Option<u64>,
    /// The format a compressed Manifest takes.
    pub format: Compression,
    pub timestamp: bool,
    pub force: bool,
    pub incremental: bool,
    /// Bring an existing tree up to date instead of starting a new one.
    pub update: bool,
    pub one_fs: bool,
    /// Sign the top-level Manifest; the inner value is the key.
    /// What to do with the top-level signature.
    pub sign: Sign,
    /// The key `-k` names, used when a kept signature is made again.
    pub key: Option<String>,
    /// Build an isolated keyring from this file.
    pub keyfile: Option<PathBuf>,
}

/// What a run did.
#[derive(Default)]
pub struct Summary {
    /// Manifests written, relative to the top directory.
    pub written: Vec<String>,
    pub unchanged: usize,
    pub hashed: usize,
    pub reused: usize,
    pub warnings: Vec<String>,
}

/// Checks hash names.
///
/// # Errors
/// An unknown name, or an insecure one when `secure` is set.
pub fn check_hashes(names: &[String], secure: bool) -> Result<(), String> {
    for n in names {
        if bytes_hex_digest(b"", n).is_none() {
            return Err(format!("unsupported hash {n}"));
        }
        if secure && matches!(n.as_str(), "MD5" | "SHA1") {
            return Err(format!(
                "{n} is not a secure hash (needed for a signed Manifest)"
            ));
        }
    }
    Ok(())
}

/// A Manifest that was read from disk.
struct Old {
    text: String,
    parsed: manifest::Parsed,
    /// Every `Manifest*` file found in the directory.
    files: Vec<PathBuf>,
}

/// One Manifest being planned.
struct Coll {
    rel: String,
    top: bool,
    /// A package directory (it holds an `.ebuild`).
    pkg: bool,
    /// The top Manifest already had a `TIMESTAMP`.
    had_ts: bool,
    ignores: Vec<String>,
    dist: Vec<Entry>,
    old_entries: BTreeMap<String, Entry>,
    old_files: Vec<PathBuf>,
    /// Files this Manifest covers, relative to the top directory.
    files: Vec<String>,
    children: Vec<Child>,
}

/// A finished nested Manifest, as its parent lists it.
struct Child {
    path: String,
    size: u64,
    hashes: Vec<(String, String)>,
}

struct Pending {
    path: PathBuf,
    bytes: Vec<u8>,
    remove: Vec<PathBuf>,
}

struct Plan<'a> {
    top: PathBuf,
    cfg: &'a Config,
    dev: u64,
    old_ts: Option<i64>,
    ignores: Vec<String>,
    stack: Vec<PathBuf>,
    writes: Vec<Pending>,
    sum: Summary,
    /// The keyring that signs the top Manifest, built once per run.
    env: Option<sig::Env>,
    /// The signature the top Manifest gets: `None` leaves it unsigned.
    want_sign: Option<Option<String>>,
}

fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_string()
    } else {
        format!("{dir}/{name}")
    }
}

fn covered(ignores: &[String], rel: &str) -> bool {
    ignores.iter().any(|i| {
        rel == i
            || rel
                .strip_prefix(i.as_str())
                .is_some_and(|r| r.starts_with('/'))
    })
}

/// The `TIMESTAMP` of a Manifest text, as seconds since the epoch.
fn timestamp_of(text: &str) -> Option<i64> {
    let v = text.lines().find_map(|l| l.strip_prefix("TIMESTAMP "))?;
    chrono::NaiveDateTime::parse_from_str(v.trim(), "%Y-%m-%dT%H:%M:%SZ")
        .ok()
        .map(|d| d.and_utc().timestamp())
}

/// Non-hidden entries of a directory, sorted: name and whether a directory.
fn listing(dir: &Path) -> Vec<(String, bool)> {
    let mut v: Vec<(String, bool)> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            if n.starts_with('.') {
                return None;
            }
            let md = fs::metadata(e.path()).ok()?;
            Some((n, md.is_dir()))
        })
        .collect();
    v.sort();
    v
}

/// Whether the top Manifest gets a signature, and with which key. gemato
/// 20.15 dumps with `sign_openpgp=None` by default, which signs only a
/// Manifest that came signed (`manifest.py:457-476`).
fn want_signature(cfg: &Config, old_top_signed: bool) -> Option<Option<String>> {
    match &cfg.sign {
        Sign::Keep => old_top_signed.then(|| cfg.key.clone()),
        Sign::With(key) => Some(key.clone()),
        Sign::Drop => None,
    }
}

/// Writes a Manifest tree under `top_dir`.
///
/// # Errors
/// A syntax error in an existing Manifest, an unreadable file, a failed
/// signature or a failed write. Nothing is written when planning fails.
pub fn run(top_dir: &Path, cfg: &Config) -> Result<Summary, String> {
    let top = fs::canonicalize(top_dir).map_err(|e| format!("{}: {e}", top_dir.display()))?;
    let md = fs::metadata(&top).map_err(|e| e.to_string())?;
    if !md.is_dir() {
        return Err("not a directory".into());
    }
    let mut plan = Plan {
        top,
        cfg,
        dev: md.dev(),
        old_ts: None,
        ignores: Vec::new(),
        stack: Vec::new(),
        writes: Vec::new(),
        sum: Summary::default(),
        env: None,
        want_sign: None,
    };
    let old_top = plan.read_old(&plan.top.clone())?;
    if cfg.update && old_top.is_none() {
        return Err("no top-level Manifest here: use create".into());
    }
    if cfg.update {
        plan.old_ts = old_top.as_ref().and_then(|o| timestamp_of(&o.text));
    }
    if cfg.incremental && plan.old_ts.is_none() {
        return Err("-i needs a TIMESTAMP in the top-level Manifest".into());
    }
    let old_signed = old_top.as_ref().is_some_and(|o| o.parsed.signed);
    plan.want_sign = want_signature(cfg, old_signed);
    if cfg.update && matches!(cfg.sign, Sign::Drop) {
        plan.sum
            .warnings
            .push("the top-level Manifest signature is dropped as -S asked".into());
    }
    if plan.want_sign.is_some() || cfg.keyfile.is_some() {
        plan.env = Some(sig::Env::new(cfg.keyfile.as_deref())?);
    }
    let mut top_coll = plan.new_coll("", true)?;
    plan.visit("", &mut top_coll)?;
    plan.finish(top_coll)?;
    for w in &plan.writes {
        manifest_write::write_atomic(&w.path, &w.bytes)?;
        for r in &w.remove {
            fs::remove_file(r).map_err(|e| format!("{}: {e}", r.display()))?;
        }
    }
    Ok(plan.sum)
}

impl Plan<'_> {
    fn abs(&self, rel: &str) -> PathBuf {
        if rel.is_empty() {
            self.top.clone()
        } else {
            self.top.join(rel)
        }
    }

    /// Reads the Manifest of a directory, if it has one.
    fn read_old(&mut self, dir: &Path) -> Result<Option<Old>, String> {
        let files: Vec<PathBuf> = MANIFEST_NAMES
            .iter()
            .map(|n| dir.join(n))
            .filter(|p| p.is_file())
            .collect();
        let Some(first) = files.first() else {
            return Ok(None);
        };
        let name = first
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let raw = fs::read(first).map_err(|e| format!("{}: {e}", first.display()))?;
        let bytes =
            verify::decompress(&name, &raw).map_err(|e| format!("{}: {e}", first.display()))?;
        let text = String::from_utf8_lossy(&bytes).into_owned();
        let parsed = manifest::parse(&text);
        if let Some(e) = parsed.errors.first() {
            let msg = format!("{}: syntax error: {e}", first.display());
            if self.cfg.update {
                return Err(msg);
            }
            self.sum.warnings.push(msg);
        }
        Ok(Some(Old {
            text,
            parsed,
            files,
        }))
    }

    /// The `IGNORE` lines a new Manifest of this directory starts with.
    fn default_ignores(&self, rel: &str) -> Vec<String> {
        if self.cfg.profile == Profile::Default {
            return Vec::new();
        }
        let list: &[&str] = match rel {
            "" => &["distfiles", "local", "lost+found", "packages"],
            "metadata" => &[
                "timestamp",
                "timestamp.chk",
                "timestamp.commit",
                "timestamp.x",
            ],
            "metadata/dtd" | "metadata/glsa" | "metadata/news" | "metadata/xml-schema" => {
                &["timestamp.chk", "timestamp.commit"]
            }
            _ => &[],
        };
        list.iter().map(|s| (*s).to_string()).collect()
    }

    fn new_coll(&mut self, rel: &str, top: bool) -> Result<Coll, String> {
        let abs = self.abs(rel);
        let old = self.read_old(&abs)?;
        let pkg = listing(&abs)
            .iter()
            .any(|(n, d)| !d && n.ends_with(".ebuild"));
        let mut c = Coll {
            rel: rel.to_string(),
            top,
            pkg,
            had_ts: false,
            ignores: Vec::new(),
            dist: Vec::new(),
            old_entries: BTreeMap::new(),
            old_files: Vec::new(),
            files: Vec::new(),
            children: Vec::new(),
        };
        c.ignores = self.default_ignores(rel);
        if let Some(o) = old {
            c.old_files = o.files;
            c.dist = o
                .parsed
                .entries
                .iter()
                .filter(|e| e.kind == Kind::Dist)
                .cloned()
                .collect();
            if self.cfg.update {
                c.ignores = o
                    .parsed
                    .entries
                    .iter()
                    .filter(|e| e.kind == Kind::Ignore)
                    .map(|e| e.path.clone())
                    .collect();
                c.had_ts = top && timestamp_of(&o.text).is_some();
                c.old_entries = o
                    .parsed
                    .entries
                    .into_iter()
                    .filter(|e| e.kind == Kind::Data)
                    .map(|e| (e.path.clone(), e))
                    .collect();
            }
        }
        for i in &c.ignores {
            self.ignores.push(join(rel, i.trim_end_matches('/')));
        }
        Ok(c)
    }

    /// Whether `rel` gets a Manifest of its own.
    fn wants_manifest(&self, rel: &str) -> bool {
        let abs = self.abs(rel);
        // A directory reached through a link that leads out of the tree is
        // never written to.
        if !fs::canonicalize(&abs).is_ok_and(|c| c.starts_with(&self.top)) {
            return false;
        }
        if self.cfg.update && MANIFEST_NAMES.iter().any(|n| abs.join(n).is_file()) {
            return true;
        }
        if self.cfg.profile == Profile::Default {
            return false;
        }
        let l = listing(&abs);
        if l.iter()
            .any(|(n, d)| !d && (n == "metadata.xml" || n.ends_with(".ebuild")))
        {
            return true;
        }
        let parts: Vec<&str> = rel.split('/').collect();
        match parts.as_slice() {
            [n] => {
                matches!(*n, "eclass" | "licenses" | "metadata" | "profiles")
                    || l.iter().any(|(_, d)| *d)
            }
            ["metadata", sub] => {
                matches!(*sub, "dtd" | "glsa" | "md5-cache" | "news" | "xml-schema")
            }
            ["metadata", "md5-cache", _] => true,
            _ => false,
        }
    }

    /// Collects the files below `dir_rel` into `coll`; a directory that
    /// wants its own Manifest is planned and finished on the way.
    fn visit(&mut self, dir_rel: &str, coll: &mut Coll) -> Result<(), String> {
        let abs = self.abs(dir_rel);
        let canon = fs::canonicalize(&abs).map_err(|e| format!("{dir_rel}: {e}"))?;
        if self.stack.contains(&canon) {
            return Err(format!("{dir_rel}: symlink loop"));
        }
        self.stack.push(canon);
        for (n, is_dir) in listing(&abs) {
            let rel = join(dir_rel, &n);
            if covered(&self.ignores, &rel) {
                continue;
            }
            if is_dir {
                let md = fs::metadata(abs.join(&n)).map_err(|e| format!("{rel}: {e}"))?;
                if self.cfg.one_fs && md.dev() != self.dev {
                    return Err(format!("{rel}: crosses a filesystem boundary"));
                }
                if self.wants_manifest(&rel) {
                    let mut c = self.new_coll(&rel, false)?;
                    self.visit(&rel, &mut c)?;
                    let child = self.finish(c)?;
                    coll.children.push(child);
                } else {
                    self.visit(&rel, coll)?;
                }
            } else if !(dir_rel == coll.rel && MANIFEST_NAMES.contains(&n.as_str())) {
                coll.files.push(rel);
            }
        }
        self.stack.pop();
        Ok(())
    }

    /// Size and hashes of a covered file, reused from the old Manifest when
    /// `-i` says the file has not changed since its `TIMESTAMP`.
    fn hash_file(
        &mut self,
        full: &str,
        local: &str,
        coll: &Coll,
    ) -> Result<(u64, Vec<(String, String)>), String> {
        let abs = self.top.join(full);
        let md = fs::metadata(&abs).map_err(|e| format!("{full}: {e}"))?;
        if let (true, Some(ts), Some(e)) = (
            self.cfg.incremental,
            self.old_ts,
            coll.old_entries.get(local),
        ) {
            let mut names: Vec<String> = e.hashes.iter().map(|(n, _)| n.to_uppercase()).collect();
            names.sort();
            if md.mtime() <= ts && e.size == md.len() && names == self.cfg.hashes {
                self.sum.reused += 1;
                return Ok((e.size, e.hashes.clone()));
            }
        }
        let bytes = fs::read(&abs).map_err(|e| format!("{full}: {e}"))?;
        self.sum.hashed += 1;
        Ok((bytes.len() as u64, self.digests(&bytes)))
    }

    fn digests(&self, bytes: &[u8]) -> Vec<(String, String)> {
        self.cfg
            .hashes
            .iter()
            .map(|n| (n.clone(), bytes_hex_digest(bytes, n).unwrap_or_default()))
            .collect()
    }

    /// Builds the Manifest text of `coll` and queues the file for writing.
    fn finish(&mut self, coll: Coll) -> Result<Child, String> {
        let old_style = self.cfg.profile == Profile::OldEbuild && coll.pkg;
        let prefix = if coll.rel.is_empty() {
            String::new()
        } else {
            format!("{}/", coll.rel)
        };
        let local_of = |full: &str| full.strip_prefix(&prefix).unwrap_or(full).to_string();
        let mut text = String::new();
        if coll.top && (self.cfg.timestamp || coll.had_ts) {
            text += &format!(
                "TIMESTAMP {}\n",
                chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ")
            );
        }
        let mut ignores = coll.ignores.clone();
        ignores.sort();
        ignores.dedup();
        for i in &ignores {
            text += &format!("IGNORE {}\n", manifest::escape(i));
        }
        let mut lines: Vec<(String, String)> = Vec::new();
        for c in &coll.children {
            let local = local_of(&c.path);
            lines.push((
                local.clone(),
                manifest_write::entry_line(
                    "MANIFEST",
                    &manifest::escape(&local),
                    c.size,
                    &c.hashes,
                ),
            ));
        }
        let mut data: Vec<(String, String)> = Vec::new();
        for full in &coll.files {
            let local = local_of(full);
            let (size, hashes) = self.hash_file(full, &local, &coll)?;
            let (tag, shown) = if old_style && !local.contains('/') && local.ends_with(".ebuild") {
                ("EBUILD", local.clone())
            } else if old_style && local == "metadata.xml" {
                ("MISC", local.clone())
            } else if let (true, Some(r)) = (old_style, local.strip_prefix("files/")) {
                ("AUX", r.to_string())
            } else {
                ("DATA", local.clone())
            };
            data.push((
                local.clone(),
                manifest_write::entry_line(tag, &manifest::escape(&shown), size, &hashes),
            ));
        }
        lines.sort();
        data.sort();
        let mut dist: Vec<(String, String)> = coll
            .dist
            .iter()
            .map(|e| {
                let mut h = e.hashes.clone();
                h.sort();
                (
                    e.path.clone(),
                    manifest_write::entry_line("DIST", &manifest::escape(&e.path), e.size, &h),
                )
            })
            .collect();
        dist.sort();
        for (_, l) in lines.iter().chain(&data).chain(&dist) {
            text += l;
            text.push('\n');
        }
        let compressed =
            !coll.top && !old_style && self.cfg.compress_at.is_some_and(|n| text.len() as u64 >= n);
        let (name, bytes) = if compressed {
            (
                format!("Manifest{}", self.cfg.format.suffix()),
                self.cfg.format.encode(text.as_bytes())?,
            )
        } else if let (true, Some(key)) = (coll.top, &self.want_sign) {
            let env = self
                .env
                .as_ref()
                .ok_or("no signing environment was built")?;
            (
                "Manifest".to_string(),
                env.clearsign(text.as_bytes(), key.as_deref())?,
            )
        } else {
            ("Manifest".to_string(), text.into_bytes())
        };
        let rel_path = join(&coll.rel, &name);
        let path = self.top.join(&rel_path);
        let remove: Vec<PathBuf> = coll
            .old_files
            .iter()
            .filter(|p| **p != path)
            .cloned()
            .collect();
        let same = fs::read(&path).is_ok_and(|b| b == bytes);
        if same && remove.is_empty() && !self.cfg.force {
            self.sum.unchanged += 1;
        } else {
            self.sum.written.push(rel_path.clone());
            self.writes.push(Pending {
                path,
                bytes: bytes.clone(),
                remove,
            });
        }
        Ok(Child {
            path: rel_path,
            size: bytes.len() as u64,
            hashes: self.digests(&bytes),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(sign: Sign) -> Config {
        Config {
            profile: Profile::Ebuild,
            hashes: vec!["SHA512".into()],
            compress_at: Some(128),
            format: Compression::Gz,
            timestamp: false,
            force: false,
            incremental: false,
            update: true,
            one_fs: false,
            sign,
            key: Some("KEY".into()),
            keyfile: None,
        }
    }

    #[test]
    fn want_signature_follows_sign_and_the_old_state() {
        assert_eq!(want_signature(&cfg(Sign::Keep), false), None);
        assert_eq!(
            want_signature(&cfg(Sign::Keep), true),
            Some(Some("KEY".into()))
        );
        assert_eq!(want_signature(&cfg(Sign::With(None)), false), Some(None));
        assert_eq!(
            want_signature(&cfg(Sign::With(Some("OTHER".into()))), true),
            Some(Some("OTHER".into()))
        );
        assert_eq!(want_signature(&cfg(Sign::Drop), true), None);
    }
}
