//! `revdep-rebuild`: report installed programs and libraries whose needed
//! shared libraries are missing. Report only: nothing is written and the
//! package manager is never run.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use portage_vdb::contents::{ContentsLine, parse_line};

use super::args;
use super::pkgmatch::Pkg;
use crate::common::{Common, Output};
use crate::ctx::ReadDb;
use crate::json;

const USAGE: &str = "usage: revdep-rebuild -p  : list the installed ELF files with a missing library and the packages to rebuild";
const DEFAULT_DIRS: [&str; 4] = ["/lib", "/usr/lib", "/lib64", "/usr/lib64"];

/// What the dynamic section of an ELF file asks for.
#[derive(Debug, Default, PartialEq, Eq)]
struct Elf {
    needed: Vec<String>,
    rpath: Option<String>,
    runpath: Option<String>,
}

/// Bytes read with the byte order and word size of the file.
struct Reader<'a> {
    d: &'a [u8],
    le: bool,
    wide: bool,
}

impl Reader<'_> {
    fn bytes<const N: usize>(&self, at: u64) -> Option<[u8; N]> {
        let at = usize::try_from(at).ok()?;
        self.d.get(at..at.checked_add(N)?)?.try_into().ok()
    }
    fn u16(&self, at: u64) -> Option<u64> {
        let b = self.bytes::<2>(at)?;
        Some(u64::from(if self.le {
            u16::from_le_bytes(b)
        } else {
            u16::from_be_bytes(b)
        }))
    }
    fn u32(&self, at: u64) -> Option<u64> {
        let b = self.bytes::<4>(at)?;
        Some(u64::from(if self.le {
            u32::from_le_bytes(b)
        } else {
            u32::from_be_bytes(b)
        }))
    }
    fn u64(&self, at: u64) -> Option<u64> {
        let b = self.bytes::<8>(at)?;
        Some(if self.le {
            u64::from_le_bytes(b)
        } else {
            u64::from_be_bytes(b)
        })
    }
    /// A word of the file's size.
    fn word(&self, at: u64) -> Option<u64> {
        if self.wide {
            self.u64(at)
        } else {
            self.u32(at)
        }
    }
    fn cstr(&self, at: u64) -> Option<String> {
        let at = usize::try_from(at).ok()?;
        let tail = self.d.get(at..)?;
        let end = tail.iter().position(|b| *b == 0)?;
        Some(String::from_utf8_lossy(&tail[..end]).into_owned())
    }
}

/// Reads the dynamic section of `data`; `None` when it is not an ELF file.
/// A broken or truncated file gives what could be read.
fn parse_elf(data: &[u8]) -> Option<Elf> {
    if data.get(..4)? != b"\x7fELF" {
        return None;
    }
    let wide = match data.get(4)? {
        1 => false,
        2 => true,
        _ => return None,
    };
    let le = match data.get(5)? {
        1 => true,
        2 => false,
        _ => return None,
    };
    let r = Reader { d: data, le, wide };
    let mut elf = Elf::default();
    let (phoff, phentsize, phnum) = if wide {
        (r.u64(0x20), r.u16(0x36), r.u16(0x38))
    } else {
        (r.u32(0x1c), r.u16(0x2a), r.u16(0x2c))
    };
    let (Some(phoff), Some(phentsize), Some(phnum)) = (phoff, phentsize, phnum) else {
        return Some(elf);
    };
    // (vaddr, file offset, file size) of PT_LOAD; the PT_DYNAMIC range.
    let mut loads = Vec::new();
    let mut dynamic = None;
    for i in 0..phnum {
        let ph = phoff + i * phentsize;
        let Some(kind) = r.u32(ph) else { break };
        let (off, vaddr, filesz) = if wide {
            (r.u64(ph + 8), r.u64(ph + 16), r.u64(ph + 32))
        } else {
            (r.u32(ph + 4), r.u32(ph + 8), r.u32(ph + 16))
        };
        let (Some(off), Some(vaddr), Some(filesz)) = (off, vaddr, filesz) else {
            break;
        };
        match kind {
            1 => loads.push((vaddr, off, filesz)),
            2 => dynamic = Some((off, filesz)),
            _ => {}
        }
    }
    let Some((doff, dsize)) = dynamic else {
        return Some(elf);
    };
    let step = if wide { 16 } else { 8 };
    let word = if wide { 8 } else { 4 };
    let mut entries = Vec::new();
    let mut at = doff;
    while at + step <= doff + dsize {
        let (Some(tag), Some(val)) = (r.word(at), r.word(at + word)) else {
            break;
        };
        if tag == 0 {
            break;
        }
        entries.push((tag, val));
        at += step;
    }
    let strtab = entries.iter().find(|(t, _)| *t == 5).and_then(|(_, v)| {
        loads
            .iter()
            .find(|(va, _, sz)| *v >= *va && *v < va + sz)
            .map(|(va, off, _)| v - va + off)
    });
    let Some(strtab) = strtab else {
        return Some(elf);
    };
    for (tag, val) in entries {
        let Some(s) = r.cstr(strtab + val) else {
            continue;
        };
        match tag {
            1 => elf.needed.push(s),
            15 => elf.rpath = Some(s),
            29 => elf.runpath = Some(s),
            _ => {}
        }
    }
    Some(elf)
}

/// A name pattern with `*` and `?`.
fn wild(pat: &[u8], s: &[u8]) -> bool {
    match pat.split_first() {
        None => s.is_empty(),
        Some((b'*', rest)) => (0..=s.len()).any(|i| wild(rest, &s[i..])),
        Some((b'?', rest)) => !s.is_empty() && wild(rest, &s[1..]),
        Some((c, rest)) => s.first() == Some(c) && wild(rest, &s[1..]),
    }
}

/// The directories named by `ld.so.conf` below `root`, with its includes.
fn ld_conf_dirs(root: &Path, conf: &str, depth: u32, dirs: &mut Vec<String>) {
    let Ok(text) = fs::read_to_string(root.join(conf.trim_start_matches('/'))) else {
        return;
    };
    let base = Path::new(conf)
        .parent()
        .unwrap_or(Path::new("/"))
        .to_path_buf();
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or("").trim();
        if let Some(pat) = line
            .strip_prefix("include")
            .filter(|r| r.starts_with(char::is_whitespace))
        {
            if depth == 0 {
                continue;
            }
            let pat = pat.trim();
            let full = if pat.starts_with('/') {
                PathBuf::from(pat)
            } else {
                base.join(pat)
            };
            let (Some(dir), Some(name)) = (full.parent(), full.file_name()) else {
                continue;
            };
            let Ok(rd) = fs::read_dir(root.join(dir.to_string_lossy().trim_start_matches('/')))
            else {
                continue;
            };
            let mut names: Vec<String> = rd
                .flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| wild(name.to_string_lossy().as_bytes(), n.as_bytes()))
                .collect();
            names.sort();
            for n in names {
                ld_conf_dirs(root, &dir.join(n).to_string_lossy(), depth - 1, dirs);
            }
        } else if line.starts_with('/') {
            dirs.push(line.to_string());
        }
    }
}

/// What the user excludes from the check.
struct Masks {
    /// `SEARCH_DIRS_MASK` below the root, symlinks resolved.
    dirs: Vec<PathBuf>,
    /// `LD_LIBRARY_MASK`: library names, file names or paths.
    libs: BTreeSet<String>,
}

impl Masks {
    /// Reads the environment and the files of `etc/revdep-rebuild` below
    /// `root`.
    // Portage: gentoolkit revdep_rebuild/settings.py, parse_revdep_config
    fn read(root: &Path) -> Masks {
        let env = |name| std::env::var(name).unwrap_or_default();
        let mut dirs = env("SEARCH_DIRS_MASK");
        let mut libs = env("LD_LIBRARY_MASK");
        let mut confs: Vec<PathBuf> = fs::read_dir(root.join("etc/revdep-rebuild"))
            .map(|rd| rd.flatten().map(|e| e.path()).collect())
            .unwrap_or_default();
        confs.sort();
        for conf in confs {
            let Ok(text) = fs::read_to_string(conf) else {
                continue;
            };
            for line in text.lines().map(str::trim) {
                for (name, to) in [
                    ("SEARCH_DIRS_MASK=\"", &mut dirs),
                    ("LD_LIBRARY_MASK=\"", &mut libs),
                ] {
                    let value = line.strip_prefix(name).and_then(|r| r.split_once('"'));
                    if let Some((value, _)) = value {
                        to.push(' ');
                        to.push_str(value);
                    }
                }
            }
        }
        let dirs = ["/lib/modules", "/lib32/modules", "/lib64/modules"]
            .into_iter()
            .chain(dirs.split_whitespace().take_while(|d| *d != "-*"))
            .flat_map(|d| expand(root, d))
            .map(resolved)
            .collect();
        let libs = libs.split_whitespace().map(ToString::to_string).collect();
        Masks { dirs, libs }
    }

    fn hides_file(&self, real: &Path) -> bool {
        if real
            .file_name()
            .is_some_and(|n| self.libs.contains(&*n.to_string_lossy()))
        {
            return true;
        }
        let real = resolved(real.to_path_buf());
        self.dirs.iter().any(|d| real.starts_with(d))
    }
}

fn resolved(path: PathBuf) -> PathBuf {
    fs::canonicalize(&path).unwrap_or(path)
}

/// The paths below `root` that match `pattern`, with `*` and `?`.
fn expand(root: &Path, pattern: &str) -> Vec<PathBuf> {
    let mut found = vec![root.to_path_buf()];
    for part in pattern.split('/').filter(|p| !p.is_empty()) {
        if !part.contains(['*', '?']) {
            found.iter_mut().for_each(|f| f.push(part));
            continue;
        }
        found = found
            .iter()
            .filter_map(|dir| fs::read_dir(dir).ok())
            .flat_map(|rd| rd.flatten())
            .filter(|e| wild(part.as_bytes(), e.file_name().as_encoded_bytes()))
            .map(|e| e.path())
            .collect();
    }
    found
}

/// Whether a file is one to check: executable, or named like a library.
/// Firmware and other data in ELF form is neither.
// Portage: gentoolkit revdep_rebuild/collect.py, collect_libraries_from_dir
fn checked(path: &str, mode: u32) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    mode & 0o111 != 0 || name.ends_with(".so") || name.ends_with(".a") || name.contains(".so.")
}

/// The directories searched for `elf` found in `origin`: its run path, the
/// `ld.so.conf` directories, then the default ones. `RPATH` counts only
/// when there is no `RUNPATH`.
fn search_dirs(elf: &Elf, origin: &str, system: &[String]) -> Vec<String> {
    let mut v = Vec::new();
    if let Some(rp) = elf.runpath.as_ref().or(elf.rpath.as_ref()) {
        for d in rp.split(':').filter(|d| !d.is_empty()) {
            v.push(d.replace("${ORIGIN}", origin).replace("$ORIGIN", origin));
        }
    }
    v.extend(system.iter().cloned());
    v
}

/// Runs `revdep-rebuild`; 0 when nothing is broken, 1 when something is.
pub fn run(common: &Common, argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let p = match args::parse(argv, &[]) {
        Ok(p) => p,
        Err(e) => return fail(err, &e),
    };
    if p.has(&["h", "help"]) {
        let _ = writeln!(out, "{USAGE}");
        return 0;
    }
    if let Some(bad) = p.unknown(&["p", "pretend", "h", "help"]) {
        return fail(err, &format!("{bad} is not an option of revdep-rebuild"));
    }
    if !p.pos.is_empty() {
        return fail(err, "no arguments are taken");
    }
    if !p.has(&["p", "pretend"]) {
        return fail(
            err,
            "without -p this would run emerge, and sestante never runs the package manager",
        );
    }
    let db = match ReadDb::open(common) {
        Ok(d) => d,
        Err(e) => return fail(err, &e),
    };
    match scan(common, &db) {
        Ok(broken) => report(common, &broken, out),
        Err(e) => fail(err, &e),
    }
}

fn fail(err: &mut dyn Write, msg: &str) -> u8 {
    let _ = writeln!(err, "revdep-rebuild: {msg}");
    crate::EXIT_ERROR
}

/// One ELF file with missing libraries.
struct Broken {
    path: String,
    package: String,
    missing: Vec<String>,
}

/// Finds the broken files and, for each, its owner. The packages to
/// rebuild are returned with them as `category/name:slot`.
fn scan(common: &Common, db: &ReadDb) -> Result<(Vec<Broken>, BTreeSet<String>), String> {
    let root = &common.root;
    let mut system = Vec::new();
    ld_conf_dirs(root, "/etc/ld.so.conf", 8, &mut system);
    system.extend(DEFAULT_DIRS.iter().map(ToString::to_string));
    let mut pkgs = Vec::new();
    let mut owned: BTreeSet<String> = BTreeSet::new();
    for pkg in Pkg::all(db)? {
        let text = db.contents(&pkg.key)?;
        let mut files = Vec::new();
        for line in text.lines().filter_map(parse_line) {
            if let ContentsLine::Obj { path, .. } | ContentsLine::Sym { path, .. } = line {
                if let Some(base) = path.rsplit('/').next() {
                    owned.insert(base.to_string());
                }
                if matches!(line, ContentsLine::Obj { .. }) {
                    files.push(path.to_string());
                }
            }
        }
        pkgs.push((pkg, files));
    }
    let masks = Masks::read(root);
    let mut broken = Vec::new();
    let mut rebuild = BTreeSet::new();
    for (pkg, files) in &pkgs {
        for path in files {
            let real = root.join(path.trim_start_matches('/'));
            let Ok(meta) = fs::symlink_metadata(&real) else {
                continue;
            };
            if !meta.is_file()
                || !checked(path, meta.permissions().mode())
                || masks.hides_file(&real)
            {
                continue;
            }
            let Ok(data) = fs::read(&real) else { continue };
            let Some(elf) = parse_elf(&data) else {
                continue;
            };
            drop(data);
            let origin = path
                .rsplit_once('/')
                .map_or("/", |(d, _)| if d.is_empty() { "/" } else { d });
            let dirs = search_dirs(&elf, origin, &system);
            let missing: Vec<String> = elf
                .needed
                .iter()
                .filter(|n| {
                    !masks.libs.contains(*n)
                        && !found(root, n, &dirs)
                        && !n.rsplit('/').next().is_some_and(|b| owned.contains(b))
                })
                .cloned()
                .collect();
            if !missing.is_empty() {
                rebuild.insert(format!(
                    "{}/{}:{}",
                    pkg.key.category,
                    pkg.pn,
                    pkg.slot_only()
                ));
                broken.push(Broken {
                    path: path.clone(),
                    package: format!("{}/{}", pkg.key.category, pkg.key.pf),
                    missing,
                });
            }
        }
    }
    broken.sort_by(|a, b| a.path.cmp(&b.path));
    Ok((broken, rebuild))
}

/// Whether library `name` exists in one of `dirs` (or at its own path when
/// it has a slash) below `root`.
fn found(root: &Path, name: &str, dirs: &[String]) -> bool {
    let at = |p: &Path| {
        fs::metadata(root.join(p.to_string_lossy().trim_start_matches('/')))
            .is_ok_and(|m| m.is_file())
    };
    if name.contains('/') {
        return at(Path::new(name));
    }
    dirs.iter().any(|d| at(&Path::new(d).join(name)))
}

fn report(
    common: &Common,
    (broken, rebuild): &(Vec<Broken>, BTreeSet<String>),
    out: &mut dyn Write,
) -> u8 {
    let mut by_pkg: BTreeMap<&str, usize> = BTreeMap::new();
    let mut lines = Vec::new();
    for b in broken {
        *by_pkg.entry(&b.package).or_default() += 1;
        if common.output == Output::Json {
            let miss: Vec<String> = b.missing.iter().map(|m| json::string(m)).collect();
            lines.push(json::object(&[
                ("path", json::string(&b.path)),
                ("package", json::string(&b.package)),
                ("missing", json::array(&miss)),
            ]));
        } else {
            lines.push(format!(
                "broken: {} ({}) needs {}",
                b.path,
                b.package,
                b.missing.join(" ")
            ));
        }
    }
    if common.output == Output::Json {
        let r: Vec<String> = rebuild.iter().map(|a| json::string(a)).collect();
        lines.push(json::object(&[("rebuild", json::array(&r))]));
    } else if !rebuild.is_empty() {
        lines.push("packages to rebuild:".to_string());
        lines.extend(rebuild.iter().map(|a| format!("  {a}")));
    }
    for l in lines {
        if writeln!(out, "{l}").is_err() {
            return crate::EXIT_ERROR;
        }
    }
    u8::from(!broken.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wildcards_match_names() {
        assert!(wild(b"*.conf", b"a.conf"));
        assert!(!wild(b"*.conf", b"a.cnf"));
        assert!(wild(b"a?c", b"abc"));
    }

    #[test]
    fn not_elf_is_none() {
        assert!(parse_elf(b"#!/bin/sh\n").is_none());
        assert_eq!(parse_elf(b"\x7fELF\x02\x01"), Some(Elf::default()));
    }
}
