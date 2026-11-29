//! What the repositories and the configuration say about whether an ebuild
//! can be installed: keywords against `ACCEPT_KEYWORDS`, and `package.mask`.
//! Also the matching of a command-line name against the ebuilds of the tree.

use std::fs;
use std::path::{Path, PathBuf};

use regex::Regex;

use crate::applets::pkgmatch::{Pkg, matches};
use crate::tree::Ebuild;

/// How an ebuild's `KEYWORDS` stand towards the architecture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kw {
    Stable,
    Testing,
    Missing,
}

/// One `package.mask` entry with the comment above it.
#[derive(Clone, Debug)]
pub struct Mask {
    /// The repository the file belongs to; `None` for the user's own file.
    repo: Option<PathBuf>,
    atom: String,
    pub file: PathBuf,
    pub comment: Vec<String>,
}

/// The visibility rules of one installation.
pub struct Vis {
    arch: String,
    accept: Vec<String>,
    /// `(atom, words)` of `package.accept_keywords`.
    per_package: Vec<(String, Vec<String>)>,
    masks: Vec<Mask>,
    unmasks: Vec<Mask>,
}

/// What is known about one ebuild.
pub struct Status<'a> {
    pub kw: Kw,
    pub accepted: bool,
    pub mask: Option<&'a Mask>,
}

impl Status<'_> {
    /// Whether the ebuild may be installed.
    pub fn visible(&self) -> bool {
        self.accepted && self.mask.is_none()
    }
}

impl Vis {
    /// Reads the profile chain, `make.conf`, `package.accept_keywords` and the
    /// `package.mask` files of the repositories of `ebuilds` and of the user.
    pub fn load(root: &Path, ebuilds: &[Ebuild]) -> Vis {
        let mut repos: Vec<(String, PathBuf)> = Vec::new();
        for e in ebuilds {
            if !repos.iter().any(|(n, _)| *n == e.repo) {
                repos.push((e.repo.clone(), e.location.clone()));
            }
        }
        let mut arch = String::new();
        let mut accept: Vec<String> = Vec::new();
        let profile = root.join("etc/portage/make.profile");
        let mut masks = Vec::new();
        let mut unmasks = Vec::new();
        for dir in profile_chain(&profile, &repos) {
            apply(&dir.join("make.defaults"), &mut arch, &mut accept);
            // A `-atom` line of a child profile cancels its parents' line.
            for m in mask_file(&dir.join("package.mask"), None) {
                match m.atom.strip_prefix('-') {
                    Some(a) => masks.retain(|x: &Mask| x.atom != a),
                    None => masks.push(m),
                }
            }
            unmasks.extend(mask_file(&dir.join("package.unmask"), None));
        }
        for f in [
            root.join("etc/make.conf"),
            root.join("etc/portage/make.conf"),
        ] {
            for (path, _) in read_all(&f) {
                apply(&path, &mut arch, &mut accept);
            }
        }
        if arch.is_empty() {
            arch = host_arch().to_string();
        }
        if accept.is_empty() {
            accept.push(arch.clone());
        }
        let mut per_package = Vec::new();
        for (_, text) in read_all(&root.join("etc/portage/package.accept_keywords")) {
            for line in text.lines() {
                let mut w = line.split('#').next().unwrap_or("").split_whitespace();
                let Some(atom) = w.next() else { continue };
                let mut words: Vec<String> = w.map(str::to_string).collect();
                if words.is_empty() {
                    words.push(format!("~{arch}"));
                }
                per_package.push((atom.to_string(), words));
            }
        }
        for (_, loc) in &repos {
            masks.extend(mask_file(
                &loc.join("profiles/package.mask"),
                Some(loc.clone()),
            ));
            unmasks.extend(mask_file(
                &loc.join("profiles/package.unmask"),
                Some(loc.clone()),
            ));
        }
        masks.extend(mask_file(&root.join("etc/portage/package.mask"), None));
        unmasks.extend(mask_file(&root.join("etc/portage/package.unmask"), None));
        Vis {
            arch,
            accept,
            per_package,
            masks,
            unmasks,
        }
    }

    /// The keyword standing of `keywords` (the `KEYWORDS` words).
    pub fn kw(&self, keywords: &str) -> Kw {
        let testing = format!("~{}", self.arch);
        let mut kw = Kw::Missing;
        for w in keywords.split_whitespace() {
            if w == self.arch || w == "*" {
                return Kw::Stable;
            }
            if w == testing || w == "~*" {
                kw = Kw::Testing;
            }
        }
        kw
    }

    /// Everything known about `e`; `meta` is its cached metadata.
    pub fn status(
        &self,
        e: &Ebuild,
        meta: &std::collections::HashMap<String, String>,
    ) -> Status<'_> {
        let get = |k: &str| meta.get(k).map_or("", String::as_str);
        let kw = self.kw(get("KEYWORDS"));
        let slot = get("SLOT");
        let cand = format!("{}:{}", e.cpv(), if slot.is_empty() { "0" } else { slot });
        let mut words = self.accept.clone();
        for (atom, w) in &self.per_package {
            if atom == "*/*" || atom_matches(atom, &cand) {
                words.extend(w.iter().cloned());
            }
        }
        let testing = format!("~{}", self.arch);
        let accepted = match kw {
            Kw::Stable => true,
            Kw::Testing => words
                .iter()
                .any(|w| *w == testing || w == "~*" || w == "**"),
            Kw::Missing => words.iter().any(|w| w == "**"),
        };
        let applies = |m: &&Mask| {
            m.repo.as_ref().is_none_or(|r| *r == e.location) && atom_matches(&m.atom, &cand)
        };
        let mask = self
            .masks
            .iter()
            .find(applies)
            .filter(|_| !self.unmasks.iter().any(|m| applies(&m)));
        Status { kw, accepted, mask }
    }

    /// The two-character mask column: `M` hard masked, then `~` or `-` when
    /// the keywords are not accepted.
    pub fn column(&self, s: &Status) -> String {
        let a = if s.mask.is_some() { 'M' } else { ' ' };
        let b = match (s.accepted, s.kw) {
            (true, _) => ' ',
            (false, Kw::Testing) => '~',
            (false, _) => '-',
        };
        format!("{a}{b}")
    }

    /// The keyword shown for a dependency: the arch word, or why it is masked.
    pub fn label(&self, s: &Status) -> String {
        if s.mask.is_some() {
            return "M[package.mask]".to_string();
        }
        match (s.accepted, s.kw) {
            (true, Kw::Stable) => self.arch.clone(),
            (true, Kw::Testing) => format!("~{}", self.arch),
            (true, Kw::Missing) => format!("-{}", self.arch),
            (false, Kw::Testing) => format!("M[~{} keyword]", self.arch),
            (false, _) => "M[missing keyword]".to_string(),
        }
    }
}

/// Whether the mask or keyword atom `atom` matches `cand` (`cat/pf:slot`).
fn atom_matches(atom: &str, cand: &str) -> bool {
    let a = atom.split("::").next().unwrap_or(atom);
    let a = portage_dep::without_use(a);
    portage_dep::match_from_list(a, &[cand]).is_some_and(|m| !m.is_empty())
}

/// The architecture of the machine, as Gentoo names it, for when no profile says.
fn host_arch() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        "powerpc64" => "ppc64",
        "powerpc" => "ppc",
        "riscv64" => "riscv",
        "s390x" => "s390",
        "i686" | "x86" => "x86",
        other => other,
    }
}

/// The profile directories from the oldest ancestor to `start` itself.
fn profile_chain(start: &Path, repos: &[(String, PathBuf)]) -> Vec<PathBuf> {
    fn walk(dir: &Path, repos: &[(String, PathBuf)], out: &mut Vec<PathBuf>, depth: usize) {
        let Ok(dir) = fs::canonicalize(dir) else {
            return;
        };
        if depth > 20 || out.contains(&dir) {
            return;
        }
        if let Ok(text) = fs::read_to_string(dir.join("parent")) {
            for line in text.lines() {
                let line = line.split('#').next().unwrap_or("").trim();
                if line.is_empty() {
                    continue;
                }
                let parent = match line.split_once(':') {
                    Some((name, rest)) => match repos.iter().find(|(n, _)| n == name) {
                        Some((_, loc)) => loc.join("profiles").join(rest),
                        None => continue,
                    },
                    None => dir.join(line),
                };
                walk(&parent, repos, out, depth + 1);
            }
        }
        out.push(dir);
    }
    let mut out = Vec::new();
    walk(start, repos, &mut out, 0);
    out
}

/// Applies the `ARCH` and `ACCEPT_KEYWORDS` assignments of one file; the
/// second is incremental, as Portage treats it.
fn apply(file: &Path, arch: &mut String, accept: &mut Vec<String>) {
    let Ok(text) = fs::read_to_string(file) else {
        return;
    };
    for (key, value) in assignments(&text) {
        match key.as_str() {
            "ARCH" => *arch = value.trim().to_string(),
            "ACCEPT_KEYWORDS" => {
                for w in value
                    .replace("${ARCH}", arch)
                    .replace("$ARCH", arch)
                    .split_whitespace()
                {
                    if w == "-*" {
                        accept.clear();
                    } else if let Some(rm) = w.strip_prefix('-') {
                        accept.retain(|x| x != rm);
                    } else {
                        accept.push(w.to_string());
                    }
                }
            }
            _ => {}
        }
    }
}

/// The `KEY=value` and `KEY="value"` lines of a shell-like file.
fn assignments(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        let line = line.trim_start();
        let line = line.strip_prefix("export ").unwrap_or(line);
        let Some((key, rest)) = line.split_once('=') else {
            continue;
        };
        if key.is_empty() || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
            continue;
        }
        let value = match rest.chars().next() {
            Some(q @ ('"' | '\'')) => {
                let mut v = rest[1..].to_string();
                while !v.contains(q) {
                    match lines.next() {
                        Some(more) => {
                            v.push(' ');
                            v.push_str(more);
                        }
                        None => break,
                    }
                }
                v.split(q).next().unwrap_or("").to_string()
            }
            _ => rest.split('#').next().unwrap_or("").trim().to_string(),
        };
        out.push((key.to_string(), value));
    }
    out
}

/// The files of `p`: itself, or the files under it when it is a directory.
fn read_all(p: &Path) -> Vec<(PathBuf, String)> {
    fn walk(p: &Path, out: &mut Vec<PathBuf>) {
        if p.is_dir() {
            let mut kids: Vec<PathBuf> = fs::read_dir(p)
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| e.path())
                .filter(|k| {
                    k.file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| !n.starts_with('.') && !n.ends_with('~'))
                })
                .collect();
            kids.sort();
            for k in kids {
                walk(&k, out);
            }
        } else if p.is_file() {
            out.push(p.to_path_buf());
        }
    }
    let mut files = Vec::new();
    walk(p, &mut files);
    files
        .into_iter()
        .filter_map(|f| fs::read_to_string(&f).ok().map(|t| (f, t)))
        .collect()
}

/// The atoms of a `package.mask`-style file or directory, each with the
/// comment block above it.
fn mask_file(p: &Path, repo: Option<PathBuf>) -> Vec<Mask> {
    let mut out = Vec::new();
    for (file, text) in read_all(p) {
        let mut comment: Vec<String> = Vec::new();
        let mut after_comment = false;
        for line in text.lines() {
            let t = line.trim();
            if let Some(c) = t.strip_prefix('#') {
                if !after_comment {
                    comment.clear();
                }
                after_comment = true;
                comment.push(c.strip_prefix(' ').unwrap_or(c).trim_end().to_string());
            } else if t.is_empty() {
                comment.clear();
                after_comment = false;
            } else {
                after_comment = false;
                out.push(Mask {
                    repo: repo.clone(),
                    atom: t.to_string(),
                    file: file.clone(),
                    comment: comment.clone(),
                });
            }
        }
    }
    out
}

/// The name of the main repository: `main-repo` of `repos.conf`, else `gentoo`.
pub fn main_repo(root: &Path) -> String {
    portage_repo::find_repos(root)
        .ok()
        .and_then(|r| r.into_iter().find(|r| r.is_main).map(|r| r.name))
        .unwrap_or_else(|| "gentoo".to_string())
}

/// The ebuilds `arg` names: a bare name is the exact package name, anything
/// else follows `pkgmatch::matches`; with `regex`, the pattern is searched in
/// `category/name`. Sorted as `ebuilds` is.
///
/// # Errors
/// `regex` is set and `arg` is not a pattern.
pub fn select<'a>(
    ebuilds: &'a [Ebuild],
    arg: &str,
    regex: bool,
) -> Result<Vec<&'a Ebuild>, String> {
    let re = if regex {
        Some(Regex::new(arg).map_err(|e| format!("bad pattern '{arg}': {e}"))?)
    } else {
        None
    };
    let needs_slot = arg.contains(':') || arg.starts_with(['<', '>', '=', '~', '!']);
    Ok(ebuilds
        .iter()
        .filter(|e| match &re {
            Some(re) => re.is_match(&e.cp()),
            None => {
                let mut slot = String::new();
                if needs_slot {
                    if !(arg.contains(e.pn.as_str()) || arg.contains('*')) {
                        return false;
                    }
                    slot = e.metadata().remove("SLOT").unwrap_or_default();
                }
                matches(arg, &pkg_of(e, slot), true)
            }
        })
        .collect())
}

/// The `Pkg` view of an ebuild, for the shared matcher.
pub fn pkg_of(e: &Ebuild, slot: String) -> Pkg {
    Pkg {
        key: portage_vdb::EntryKey::new(&e.category, e.pf()),
        pn: e.pn.clone(),
        pv: e.pv.clone(),
        slot,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn assignments_read_quotes_and_incrementals() {
        let a = assignments("ARCH=\"amd64\"\nACCEPT_KEYWORDS='${ARCH}\n ~x'\nOTHER=1 # c\n");
        assert_eq!(a[0], ("ARCH".into(), "amd64".into()));
        assert_eq!(a[1], ("ACCEPT_KEYWORDS".into(), "${ARCH}  ~x".into()));
        assert_eq!(a[2], ("OTHER".into(), "1".into()));
        let (mut arch, mut accept) = (String::new(), Vec::new());
        let d = std::env::temp_dir().join("sestante-vis-unit");
        let _ = fs::create_dir_all(&d);
        fs::write(
            d.join("m"),
            "ARCH=\"arm64\"\nACCEPT_KEYWORDS=\"${ARCH} ~arm64 -~x\"\n",
        )
        .unwrap();
        apply(&d.join("m"), &mut arch, &mut accept);
        assert_eq!(
            (arch.as_str(), accept),
            ("arm64", vec!["arm64".to_string(), "~arm64".to_string()])
        );
    }

    #[test]
    fn mask_comment_block_belongs_to_the_atoms_below() {
        let d = std::env::temp_dir().join("sestante-vis-unit-mask");
        let _ = fs::create_dir_all(&d);
        fs::write(
            d.join("package.mask"),
            "# one\n# two\n=a/b-1\n>=c/d-2\n\n=e/f-1\n",
        )
        .unwrap();
        let m = mask_file(&d.join("package.mask"), None);
        assert_eq!(m.len(), 3);
        assert_eq!(m[0].comment, ["one", "two"]);
        assert_eq!(m[1].comment, ["one", "two"]);
        assert!(m[2].comment.is_empty());
    }
}
