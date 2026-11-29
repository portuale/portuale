//! What the tree applets about keywords share: the keyword words of an
//! ebuild, the architecture list of the repositories, which ebuilds an
//! argument names, the main architecture of a system and `metadata.xml`.

use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

use regex::Regex;

use super::atom_split::Split;
use crate::tree::Ebuild;

/// How one ebuild treats one architecture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kw {
    /// Not mentioned.
    None,
    /// `-arch`, or `-*` without a later word for it.
    Minus,
    /// `~arch`.
    Testing,
    /// `arch`.
    Stable,
}

/// The `KEYWORDS` of one ebuild.
#[derive(Debug, Default)]
pub struct Keywords {
    all_minus: bool,
    map: HashMap<String, Kw>,
}

impl Keywords {
    /// Reads a `KEYWORDS` value such as `amd64 ~arm -sparc`.
    pub fn parse(text: &str) -> Keywords {
        let mut k = Keywords::default();
        for w in text.split_whitespace() {
            if w == "-*" {
                k.all_minus = true;
            } else if let Some(a) = w.strip_prefix('~') {
                k.map.insert(a.to_string(), Kw::Testing);
            } else if let Some(a) = w.strip_prefix('-') {
                k.map.insert(a.to_string(), Kw::Minus);
            } else {
                k.map.insert(w.to_string(), Kw::Stable);
            }
        }
        k
    }

    /// The status for `arch`.
    pub fn get(&self, arch: &str) -> Kw {
        match self.map.get(arch) {
            Some(k) => *k,
            None if self.all_minus => Kw::Minus,
            None => Kw::None,
        }
    }

    /// Whether `-*` was written.
    pub fn has_star(&self) -> bool {
        self.all_minus
    }

    /// The status written for `arch`, ignoring `-*`.
    pub fn written(&self, arch: &str) -> Kw {
        self.map.get(arch).copied().unwrap_or(Kw::None)
    }

    /// Whether any architecture is stable or testing.
    pub fn any_keyworded(&self) -> bool {
        self.map
            .values()
            .any(|k| matches!(k, Kw::Stable | Kw::Testing))
    }

    /// The architecture names written, in no particular order.
    pub fn names(&self) -> impl Iterator<Item = &String> {
        self.map.keys()
    }
}

/// The slot without its sub-slot, `0` when the ebuild has none.
pub fn slot_of(meta: &HashMap<String, String>) -> String {
    let s = meta.get("SLOT").map_or("0", String::as_str);
    s.split('/').next().unwrap_or("0").to_string()
}

/// Plain names first, then prefix ones (`x64-macos`) by their tail.
fn arch_order(a: &str, b: &str) -> Ordering {
    match (a.split_once('-'), b.split_once('-')) {
        (None, Some(_)) => Ordering::Less,
        (Some(_), None) => Ordering::Greater,
        (None, None) => a.cmp(b),
        (Some((_, x)), Some((_, y))) => x.cmp(y).then_with(|| a.cmp(b)),
    }
}

/// The distinct repository directories of `ebuilds`.
fn locations(ebuilds: &[Ebuild]) -> Vec<&Path> {
    let mut v: Vec<&Path> = Vec::new();
    for e in ebuilds {
        if !v.contains(&e.location.as_path()) {
            v.push(&e.location);
        }
    }
    v
}

/// The architectures of the repositories (`profiles/arch.list`), plain
/// names first. A tree without that file gives the names its ebuilds use.
pub fn arch_list(ebuilds: &[Ebuild]) -> Vec<String> {
    let mut archs: Vec<String> = Vec::new();
    for loc in locations(ebuilds) {
        let text = fs::read_to_string(loc.join("profiles/arch.list")).unwrap_or_default();
        for l in text.lines() {
            let w = l.split('#').next().unwrap_or("").trim();
            if !w.is_empty() && !archs.iter().any(|a| a == w) {
                archs.push(w.to_string());
            }
        }
    }
    if archs.is_empty() {
        for e in ebuilds {
            let k = Keywords::parse(e.metadata().get("KEYWORDS").map_or("", String::as_str));
            for a in k.names() {
                if !archs.contains(a) {
                    archs.push(a.clone());
                }
            }
        }
    }
    archs.sort_by(|a, b| arch_order(a, b));
    archs
}

/// The architectures for a table, in the order of Bugzilla and `eshowkw`:
/// plain names before prefix ones, stable-keyword architectures before
/// testing ones, those with a non-experimental profile before the rest, then
/// by name. Prefix architectures are left out unless `prefix`.
pub fn table_arches(ebuilds: &[Ebuild], prefix: bool) -> Vec<String> {
    let mut stable_kw: HashMap<String, bool> = HashMap::new();
    let mut level: HashMap<String, u8> = HashMap::new();
    for loc in locations(ebuilds) {
        let text = fs::read_to_string(loc.join("profiles/arches.desc")).unwrap_or_default();
        for l in text.lines() {
            let mut w = l.split('#').next().unwrap_or("").split_whitespace();
            if let (Some(a), Some(s)) = (w.next(), w.next()) {
                stable_kw.insert(a.to_string(), s == "stable");
            }
        }
        let text = fs::read_to_string(loc.join("profiles/profiles.desc")).unwrap_or_default();
        for l in text.lines() {
            let w: Vec<&str> = l
                .split('#')
                .next()
                .unwrap_or("")
                .split_whitespace()
                .collect();
            if let [a, _, status] = w[..] {
                let lv = u8::from(status == "exp");
                let e = level.entry(a.to_string()).or_insert(lv);
                *e = (*e).min(lv);
            }
        }
    }
    let is_prefix = |a: &str| a.split_once('-').is_some_and(|(_, t)| t != "fbsd");
    let mut v: Vec<String> = arch_list(ebuilds)
        .into_iter()
        .filter(|a| prefix || !is_prefix(a))
        .collect();
    v.sort_by_key(|a| {
        (
            is_prefix(a),
            !stable_kw.get(a).copied().unwrap_or(false),
            level.get(a).copied().unwrap_or(99),
            a.matches('-').count(),
            a.split('-').rev().map(str::to_string).collect::<Vec<_>>(),
        )
    });
    v
}

/// The newest ebuild of each `(category/name, repository)`, in that order.
pub fn newest(ebuilds: &[Ebuild]) -> Vec<&Ebuild> {
    let mut m: BTreeMap<(String, String), &Ebuild> = BTreeMap::new();
    for e in ebuilds {
        // `ebuilds` is sorted, so the last one of a key is the newest.
        m.insert((e.cp(), e.repo.clone()), e);
    }
    m.into_values().collect()
}

/// The ebuilds of each `(category/name, repository)`, oldest version first,
/// in that order.
pub fn groups(ebuilds: &[Ebuild]) -> Vec<Vec<&Ebuild>> {
    let mut m: BTreeMap<(String, String), Vec<&Ebuild>> = BTreeMap::new();
    for e in ebuilds {
        m.entry((e.cp(), e.repo.clone())).or_default().push(e);
    }
    m.into_values().collect()
}

/// The atoms of every `profiles/package.mask` of the repositories.
pub fn package_masks(ebuilds: &[Ebuild]) -> Vec<String> {
    let mut v = Vec::new();
    for loc in locations(ebuilds) {
        let m = loc.join("profiles/package.mask");
        let mut files = vec![m.clone()];
        if let Ok(rd) = fs::read_dir(&m) {
            files = rd.flatten().map(|e| e.path()).collect();
            files.sort();
        }
        for f in files {
            for l in fs::read_to_string(f).unwrap_or_default().lines() {
                let l = l.split('#').next().unwrap_or("").trim();
                if !l.is_empty() {
                    v.push(l.to_string());
                }
            }
        }
    }
    v
}

/// Whether one of `masks` matches the ebuild.
pub fn masked_by<'a>(masks: &'a [String], e: &Ebuild, slot: &str) -> Option<&'a String> {
    let cand = format!("{}:{slot}", e.cpv());
    masks
        .iter()
        .find(|m| portage_dep::match_from_list(m, &[cand.as_str()]).is_some_and(|r| !r.is_empty()))
}

/// Whether `arg` names the ebuild `e`: `cat/name`, a bare name, a versioned
/// atom with an operator, or a `*` glob. `meta` is the ebuild's metadata.
pub fn names(arg: &str, e: &Ebuild, meta: &HashMap<String, String>) -> bool {
    let arg = arg.split("::").next().unwrap_or(arg);
    if arg.starts_with(['<', '>', '=', '~', '!']) {
        let cand = format!("{}:{}", e.cpv(), slot_of(meta));
        return portage_dep::match_from_list(arg, &[cand.as_str()]).is_some_and(|m| !m.is_empty());
    }
    if arg.contains('*') {
        let pat = if arg.contains('/') {
            arg.to_string()
        } else {
            format!("*/{arg}")
        };
        return portage_dep::extended_cp_match(&pat, &e.cp());
    }
    let Ok(a) = Split::parse(arg) else {
        return false;
    };
    if a.slot.as_deref().is_some_and(|s| s != slot_of(meta)) {
        return false;
    }
    a.pn == e.pn && a.category.as_ref().is_none_or(|c| *c == e.category)
}

/// The architecture the system is for: `ARCH` of `make.conf`, or of the
/// profile `make.profile` points to (parents first). `None` when unknown.
pub fn system_arch(root: &Path) -> Option<String> {
    let conf = root.join("etc/portage");
    let mut arch = None;
    let mut profiles = Vec::new();
    if let Ok(p) = fs::canonicalize(conf.join("make.profile")) {
        profile_chain(&p, &mut profiles);
    }
    let mut files: Vec<PathBuf> = profiles.iter().map(|d| d.join("make.defaults")).collect();
    match fs::read_dir(conf.join("make.conf")) {
        Ok(rd) => {
            let mut v: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
            v.sort();
            files.extend(v);
        }
        Err(_) => files.push(conf.join("make.conf")),
    }
    for f in files {
        if let Some(a) = arch_of(&f) {
            arch = Some(a);
        }
    }
    arch
}

/// The profile directories under `dir`, parents first, `dir` last.
fn profile_chain(dir: &Path, seen: &mut Vec<PathBuf>) {
    if seen.iter().any(|d| d == dir) {
        return;
    }
    let text = fs::read_to_string(dir.join("parent")).unwrap_or_default();
    for l in text.lines() {
        let l = l.split('#').next().unwrap_or("").trim();
        // `repo:path` parents need the repository list; the arch profile is
        // reached through plain relative ones.
        if l.is_empty() || l.contains(':') {
            continue;
        }
        if let Ok(p) = fs::canonicalize(dir.join(l)) {
            profile_chain(&p, seen);
        }
    }
    seen.push(dir.to_path_buf());
}

/// The last `ARCH="..."` of one file.
fn arch_of(file: &Path) -> Option<String> {
    let text = fs::read_to_string(file).ok()?;
    let mut found = None;
    for l in text.lines() {
        if let Some(v) = l.trim().strip_prefix("ARCH=") {
            found = Some(v.trim().trim_matches(['"', '\'']).to_string());
        }
    }
    found.filter(|a| !a.is_empty())
}

/// The text of the package's `metadata.xml`, when there is one.
pub fn read_xml(e: &Ebuild) -> Option<String> {
    fs::read_to_string(
        e.location
            .join(&e.category)
            .join(&e.pn)
            .join("metadata.xml"),
    )
    .ok()
}

/// The maintainer e-mail addresses of a `metadata.xml`.
pub fn maintainers(xml: &str) -> Vec<String> {
    let block = Regex::new(r"(?s)<maintainer\b.*?</maintainer>").unwrap();
    let email = Regex::new(r"(?s)<email>(.*?)</email>").unwrap();
    block
        .find_iter(xml)
        .filter_map(|m| email.captures(m.as_str()))
        .map(|c| c[1].trim().to_string())
        .collect()
}

/// The `(type, value)` remote ids of a `metadata.xml`.
pub fn remote_ids(xml: &str) -> Vec<(String, String)> {
    let re = Regex::new(r#"(?s)<remote-id\s+type="([^"]*)"\s*>(.*?)</remote-id>"#).unwrap();
    re.captures_iter(xml)
        .map(|c| (c[1].to_string(), c[2].trim().to_string()))
        .collect()
}

/// The `(flag, description)` pairs of a `metadata.xml`, tags removed and
/// white space collapsed.
pub fn use_flags(xml: &str) -> Vec<(String, String)> {
    let re = Regex::new(r#"(?s)<flag\s+name="([^"]*)"[^>]*>(.*?)</flag>"#).unwrap();
    let tag = Regex::new(r"<[^>]*>").unwrap();
    re.captures_iter(xml)
        .map(|c| {
            let plain = tag.replace_all(&c[2], "");
            let words: Vec<&str> = plain.split_whitespace().collect();
            (c[1].to_string(), words.join(" "))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keywords_read_stable_testing_minus_and_star() {
        let k = Keywords::parse("amd64 ~arm -sparc");
        assert_eq!(k.get("amd64"), Kw::Stable);
        assert_eq!(k.get("arm"), Kw::Testing);
        assert_eq!(k.get("sparc"), Kw::Minus);
        assert_eq!(k.get("x86"), Kw::None);
        let s = Keywords::parse("-* ~x86");
        assert_eq!(s.get("amd64"), Kw::Minus);
        assert_eq!(s.get("x86"), Kw::Testing);
        assert!(!Keywords::parse("-*").any_keyworded());
    }

    #[test]
    fn arches_put_prefix_names_last() {
        let mut v = vec!["x64-macos", "x86", "arm64-macos", "alpha", "x64-solaris"];
        v.sort_by(|a, b| arch_order(a, b));
        assert_eq!(
            v,
            ["alpha", "x86", "arm64-macos", "x64-macos", "x64-solaris"]
        );
    }

    #[test]
    fn metadata_xml_parts() {
        let xml = "<pkgmetadata><maintainer type=\"person\"><email>a@b</email></maintainer>\
<upstream><remote-id type=\"github\">x/y</remote-id></upstream>\
<use><flag name=\"ssl\">Use <pkg>dev-libs/openssl</pkg>\n  now</flag></use></pkgmetadata>";
        assert_eq!(maintainers(xml), ["a@b"]);
        assert_eq!(remote_ids(xml), [("github".into(), "x/y".into())]);
        assert_eq!(
            use_flags(xml),
            [("ssl".into(), "Use dev-libs/openssl now".into())]
        );
    }
}
