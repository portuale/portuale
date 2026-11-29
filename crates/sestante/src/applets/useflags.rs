//! What `euse` and `equery uses` know about USE flags: descriptions from the
//! repositories and a small reader of the USE settings (make.globals, the
//! profile, make.conf, package.use, the environment).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

use super::atom_split::Split;

/// `(flag, default)` for every word of an `IUSE` value; the default is
/// `Some(true)` for `+flag`, `Some(false)` for `-flag`.
pub fn iuse_flags(iuse: &str) -> Vec<(String, Option<bool>)> {
    iuse.split_whitespace()
        .map(|w| match w.as_bytes()[0] {
            b'+' => (w[1..].to_string(), Some(true)),
            b'-' => (w[1..].to_string(), Some(false)),
            _ => (w.to_string(), None),
        })
        .collect()
}

/// The repositories `repos.conf` under `root` names, as `(name, location)`.
pub fn repos(root: &Path) -> Vec<(String, PathBuf)> {
    portage_repo::find_repos(root)
        .map(|r| r.into_iter().map(|r| (r.name, r.location)).collect())
        .unwrap_or_default()
}

/// A flag description of a repository.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalDesc {
    pub cp: String,
    pub flag: String,
    pub desc: String,
}

/// The global descriptions: `profiles/use.desc` as written, and each
/// `profiles/desc/<name>.desc` as `<name>_<flag>`. A later repository wins.
pub fn global_descs(repos: &[(String, PathBuf)]) -> BTreeMap<String, String> {
    let mut m = BTreeMap::new();
    for (_, loc) in repos {
        read_desc_file(&loc.join("profiles/use.desc"), "", &mut m);
        let mut files: Vec<PathBuf> = fs::read_dir(loc.join("profiles/desc"))
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .collect();
        files.sort();
        for f in files {
            if let Some(stem) = f
                .file_name()
                .and_then(|n| n.to_str())
                .and_then(|n| n.strip_suffix(".desc"))
            {
                read_desc_file(&f, &format!("{stem}_"), &mut m);
            }
        }
    }
    m
}

/// Lines `flag - description`, comments skipped.
fn read_desc_file(path: &Path, prefix: &str, into: &mut BTreeMap<String, String>) {
    let text = fs::read_to_string(path).unwrap_or_default();
    for l in text.lines() {
        let l = l.trim();
        if l.is_empty() || l.starts_with('#') {
            continue;
        }
        if let Some((flag, desc)) = l.split_once(" - ") {
            into.insert(format!("{prefix}{}", flag.trim()), desc.trim().to_string());
        }
    }
}

/// The package-local descriptions of the packages `cps`, from `metadata.xml`
/// and, for what that does not describe, `profiles/use.local.desc`.
/// Sorted by package and flag.
pub fn local_descs(repos: &[(String, PathBuf)], cps: &BTreeSet<String>) -> Vec<LocalDesc> {
    let mut m: BTreeMap<(String, String), String> = BTreeMap::new();
    for (_, loc) in repos {
        let text = fs::read_to_string(loc.join("profiles/use.local.desc")).unwrap_or_default();
        for l in text.lines() {
            let l = l.trim();
            if l.starts_with('#') {
                continue;
            }
            if let Some((cp, rest)) = l.split_once(':')
                && let Some((flag, desc)) = rest.split_once(" - ")
            {
                m.insert(
                    (cp.to_string(), flag.trim().to_string()),
                    desc.trim().to_string(),
                );
            }
        }
        for cp in cps {
            let xml = fs::read_to_string(loc.join(cp).join("metadata.xml")).unwrap_or_default();
            for (flag, desc) in metadata_flags(&xml) {
                m.insert((cp.clone(), flag), desc);
            }
        }
    }
    m.into_iter()
        .map(|((cp, flag), desc)| LocalDesc { cp, flag, desc })
        .collect()
}

/// The `<flag name="x">text</flag>` entries of the English `<use>` blocks.
pub fn metadata_flags(xml: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(i) = rest.find("<use") {
        let after = &rest[i + 4..];
        // `<use>` or `<use lang="..">`; not `<useless>`.
        let Some(gt) = after.find('>') else { break };
        let head = &after[..gt];
        let Some(end) = after.find("</use>") else {
            break;
        };
        let body = &after[gt + 1..end];
        rest = &after[end + 6..];
        if !(head.is_empty() || head.starts_with(' ')) {
            continue;
        }
        if head.contains("lang=") && !head.contains("lang=\"en\"") {
            continue;
        }
        let mut b = body;
        while let Some(f) = b.find("<flag") {
            let t = &b[f + 5..];
            let Some(tg) = t.find('>') else { break };
            let attrs = &t[..tg];
            let Some(close) = t.find("</flag>") else {
                break;
            };
            let text = &t[tg + 1..close];
            b = &t[close + 7..];
            let Some(n) = attrs
                .split("name=\"")
                .nth(1)
                .and_then(|s| s.split('"').next())
            else {
                continue;
            };
            out.push((n.to_string(), clean_text(text)));
        }
    }
    out
}

/// Text without tags, entities decoded, white space collapsed.
fn clean_text(s: &str) -> String {
    let mut plain = String::new();
    let mut in_tag = false;
    for c in s.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            c if !in_tag => plain.push(c),
            _ => {}
        }
    }
    let plain = plain
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&");
    plain.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Whether the query `arg` names the ebuild `cat/pn`, version `pv`, slot `slot`.
///
/// An operator or glob atom follows the PMS; a name matches the package
/// exactly (`pn` or `cat/pn`), with an optional version.
pub fn tree_matches(arg: &str, cat: &str, pn: &str, pv: &str, slot: &str) -> bool {
    if arg.starts_with(['<', '>', '=', '~', '!']) {
        let cand = format!("{cat}/{pn}-{pv}:{slot}");
        return portage_dep::match_from_list(arg, &[cand.as_str()]).is_some_and(|m| !m.is_empty());
    }
    if arg.contains('*') {
        let pat = if arg.contains('/') {
            arg.to_string()
        } else {
            format!("*/{arg}")
        };
        return portage_dep::extended_cp_match(&pat, &format!("{cat}/{pn}"));
    }
    let Ok(a) = Split::parse(arg) else {
        return false;
    };
    if a.slot
        .as_deref()
        .is_some_and(|s| Some(s) != slot.split('/').next())
    {
        return false;
    }
    a.pn == pn && a.category.as_ref().is_none_or(|c| c == cat) && a.pvr().is_none_or(|v| v == pv)
}

/// The flags one settings layer sets (`true`) or unsets (`false`).
#[derive(Default, Debug)]
struct Layer {
    /// `-*` was seen: everything before is off.
    reset: bool,
    map: HashMap<String, bool>,
}

impl Layer {
    fn apply(&mut self, tokens: &[String]) {
        for t in tokens {
            if t == "-*" {
                self.map.clear();
                self.reset = true;
            } else if let Some(f) = t.strip_prefix('-') {
                self.map.insert(f.to_string(), false);
            } else if !t.starts_with('$') {
                self.map.insert(t.to_string(), true);
            }
        }
    }

    fn get(&self, flag: &str) -> Option<bool> {
        self.map.get(flag).copied()
    }
}

/// Where a flag stands in each settings layer.
#[derive(Debug, Default, Clone, Copy)]
pub struct Status {
    pub env: Option<bool>,
    pub conf: Option<bool>,
    pub defaults: Option<bool>,
    pub globals: Option<bool>,
    pub forced: bool,
    pub masked: bool,
}

impl Status {
    /// Whether the flag ends up on.
    pub fn active(&self) -> bool {
        if self.masked {
            return false;
        }
        if self.forced {
            return true;
        }
        [self.env, self.conf, self.defaults, self.globals]
            .into_iter()
            .flatten()
            .next()
            .unwrap_or(false)
    }

    /// `[+  D   ]`: the result, then one column per layer: environment,
    /// make.conf, profile defaults, make.globals, force, mask. A capital
    /// letter is "on there", a small one "off there".
    pub fn render(&self) -> String {
        let col = |v: Option<bool>, c: char| match v {
            Some(true) => c,
            Some(false) => c.to_ascii_lowercase(),
            None => ' ',
        };
        format!(
            "[{}{}{}{}{}{}{}]",
            if self.active() { '+' } else { '-' },
            col(self.env, 'E'),
            col(self.conf, 'C'),
            col(self.defaults, 'D'),
            col(self.globals, 'G'),
            if self.forced { 'F' } else { ' ' },
            if self.masked { 'm' } else { ' ' },
        )
    }
}

/// The USE settings of a system.
#[derive(Default, Debug)]
pub struct Settings {
    env: Layer,
    conf: Layer,
    defaults: Layer,
    globals: Layer,
    force: Vec<Rule>,
    mask: Vec<Rule>,
    /// `(atom, tokens)` of every `package.use` line.
    package_use: Vec<(String, Vec<String>)>,
}

impl Settings {
    /// Reads the settings under `root`. What cannot be read counts as empty.
    pub fn load(root: &Path, repos: &[(String, PathBuf)]) -> Settings {
        let mut s = Settings::default();
        let mut expand = BTreeSet::new();
        let mut unprefixed = BTreeSet::new();
        for g in ["usr/share/portage/config/make.globals", "etc/make.globals"] {
            if let Ok(t) = fs::read_to_string(root.join(g)) {
                feed(&mut s.globals, &t, &mut expand, &mut unprefixed);
            }
        }
        let chain = profile_chain(root, repos);
        for dir in &chain {
            if let Ok(t) = fs::read_to_string(dir.join("make.defaults")) {
                feed(&mut s.defaults, &t, &mut expand, &mut unprefixed);
            }
            fold_rules(&mut s.force, &dir.join("use.force"), false);
            fold_rules(&mut s.force, &dir.join("package.use.force"), true);
            fold_rules(&mut s.mask, &dir.join("use.mask"), false);
            fold_rules(&mut s.mask, &dir.join("package.use.mask"), true);
        }
        for f in files_of(&root.join("etc/portage/make.conf")) {
            if let Ok(t) = fs::read_to_string(f) {
                feed(&mut s.conf, &t, &mut expand, &mut unprefixed);
            }
        }
        if let Ok(u) = std::env::var("USE") {
            let toks: Vec<String> = u.split_whitespace().map(str::to_string).collect();
            s.env.apply(&toks);
        }
        for f in files_of(&root.join("etc/portage/package.use")) {
            let text = fs::read_to_string(f).unwrap_or_default();
            for l in text.lines() {
                let l = l.split('#').next().unwrap_or("");
                let mut w = l.split_whitespace();
                if let Some(atom) = w.next() {
                    s.package_use.push((atom.to_string(), expand_words(w)));
                }
            }
        }
        s
    }

    /// Every flag any layer sets, unsets, forces or masks.
    pub fn known_flags(&self) -> BTreeSet<String> {
        [&self.env, &self.conf, &self.defaults, &self.globals]
            .iter()
            .flat_map(|l| l.map.keys().cloned())
            .chain(self.force.iter().map(|r| r.flag.clone()))
            .chain(self.mask.iter().map(|r| r.flag.clone()))
            .collect()
    }

    /// `(forced, masked)` for `flag` in one package.
    pub fn forced_masked(&self, flag: &str, pkg: PkgRef) -> (bool, bool) {
        (
            rules_say(&self.force, flag, Some(pkg)),
            rules_say(&self.mask, flag, Some(pkg)),
        )
    }

    /// Where `flag` stands in each layer, for the system as a whole.
    pub fn status(&self, flag: &str) -> Status {
        Status {
            env: self.env.get(flag),
            conf: self.conf.get(flag),
            defaults: self.defaults.get(flag),
            globals: self.globals.get(flag),
            forced: rules_say(&self.force, flag, None),
            masked: rules_say(&self.mask, flag, None),
        }
    }

    /// What the `package.use` lines that match the package say about `flag`.
    pub fn package_use(&self, flag: &str, pkg: PkgRef) -> Option<bool> {
        let PkgRef { cat, pn, pv, slot } = pkg;
        let mut v = None;
        for (atom, toks) in &self.package_use {
            if !tree_matches(atom, cat, pn, pv, slot) && !cp_matches(atom, cat, pn) {
                continue;
            }
            for t in toks {
                if t == flag {
                    v = Some(true);
                } else if t.strip_prefix('-') == Some(flag) {
                    v = Some(false);
                }
            }
        }
        v
    }

    /// The final setting of `flag` for one package: the ebuild's default,
    /// then make.globals, the profile, make.conf, package.use and the
    /// environment, with the profile's force and mask on top.
    pub fn final_for(&self, flag: &str, default: Option<bool>, pkg: PkgRef) -> bool {
        let mut on = default == Some(true);
        for l in [&self.globals, &self.defaults, &self.conf] {
            if l.reset {
                on = false;
            }
            if let Some(v) = l.get(flag) {
                on = v;
            }
        }
        if let Some(v) = self.package_use(flag, pkg) {
            on = v;
        }
        if self.env.reset {
            on = false;
        }
        if let Some(v) = self.env.get(flag) {
            on = v;
        }
        if rules_say(&self.mask, flag, Some(pkg)) {
            return false;
        }
        on || rules_say(&self.force, flag, Some(pkg))
    }
}

/// The flags of a `package.use` line: plain words, and `NAME: a b` runs
/// that stand for `name_a name_b`.
fn expand_words<'a>(words: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut prefix: Option<String> = None;
    let mut out = Vec::new();
    for w in words {
        if let Some(n) = w.strip_suffix(':') {
            prefix = Some(n.to_ascii_lowercase());
            continue;
        }
        let (neg, bare) = match w.strip_prefix('-') {
            Some(b) => ("-", b),
            None => ("", w),
        };
        out.push(match &prefix {
            Some(p) => format!("{neg}{p}_{}", bare.to_ascii_lowercase()),
            None => w.to_string(),
        });
    }
    out
}

/// A bare `cat/pn` atom (no operator) matches every version.
fn cp_matches(atom: &str, cat: &str, pn: &str) -> bool {
    atom.split(':').next() == Some(&format!("{cat}/{pn}")) || atom == format!("{cat}/{pn}")
}

/// The regular files of `p`: itself, or, for a directory, what it holds
/// (recursively) in name order, hidden and backup files left out.
pub fn files_of(p: &Path) -> Vec<PathBuf> {
    if p.is_file() {
        return vec![p.to_path_buf()];
    }
    let mut names: Vec<PathBuf> = fs::read_dir(p)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|f| {
            f.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| !n.starts_with('.') && !n.ends_with('~'))
        })
        .collect();
    names.sort();
    names.iter().flat_map(|f| files_of(f)).collect()
}

/// The profile directories from the most distant parent to the profile itself.
fn profile_chain(root: &Path, repos: &[(String, PathBuf)]) -> Vec<PathBuf> {
    let start = ["etc/portage/make.profile", "etc/make.profile"]
        .iter()
        .map(|p| root.join(p))
        .find_map(|p| fs::canonicalize(p).ok());
    let mut out = Vec::new();
    if let Some(s) = start {
        walk_profile(&s, repos, &mut out, 0);
    }
    out
}

fn walk_profile(dir: &Path, repos: &[(String, PathBuf)], out: &mut Vec<PathBuf>, depth: usize) {
    if depth > 32 {
        return;
    }
    let parents = fs::read_to_string(dir.join("parent")).unwrap_or_default();
    for l in parents.lines() {
        let l = l.trim();
        if l.is_empty() || l.starts_with('#') {
            continue;
        }
        let target = if l.starts_with('/') {
            PathBuf::from(l)
        } else if let Some((repo, rel)) = l.split_once(':') {
            let loc = repos
                .iter()
                .find(|(n, loc)| {
                    if repo.is_empty() {
                        dir.starts_with(loc.join("profiles"))
                    } else {
                        n == repo
                    }
                })
                .map(|(_, loc)| loc.clone());
            match loc {
                Some(loc) => loc.join("profiles").join(rel),
                None => continue,
            }
        } else {
            dir.join(l)
        };
        if let Ok(t) = fs::canonicalize(target) {
            walk_profile(&t, repos, out, depth + 1);
        }
    }
    out.push(dir.to_path_buf());
}

/// One package version, as the settings see it.
#[derive(Clone, Copy, Debug)]
pub struct PkgRef<'a> {
    pub cat: &'a str,
    pub pn: &'a str,
    pub pv: &'a str,
    pub slot: &'a str,
}

/// One line of a `use.force`-style file: a flag, for every package or only
/// those the atom names; `set` is false for `-flag`.
#[derive(Debug)]
struct Rule {
    atom: Option<String>,
    flag: String,
    set: bool,
}

/// Whether the rules, the last that applies winning, say `flag` is in force
/// (or masked) for the package; with no package only atom-less rules count.
fn rules_say(rules: &[Rule], flag: &str, pkg: Option<PkgRef>) -> bool {
    let mut v = false;
    for r in rules.iter().filter(|r| r.flag == flag) {
        let applies = match (&r.atom, pkg) {
            (None, _) => true,
            (Some(a), Some(k)) => {
                tree_matches(a, k.cat, k.pn, k.pv, k.slot) || cp_matches(a, k.cat, k.pn)
            }
            (Some(_), None) => false,
        };
        if applies {
            v = r.set;
        }
    }
    v
}

/// Reads a `use.force` / `use.mask` style file (or, with `with_atoms`, the
/// `package.use.*` form `atom flag...`) after the rules already there.
fn fold_rules(rules: &mut Vec<Rule>, path: &Path, with_atoms: bool) {
    for f in files_of(path) {
        for l in fs::read_to_string(f).unwrap_or_default().lines() {
            let l = l.split('#').next().unwrap_or("");
            let mut words = l.split_whitespace();
            let atom = if with_atoms {
                match words.next() {
                    Some(a) => Some(a.to_string()),
                    None => continue,
                }
            } else {
                None
            };
            for w in words {
                let (flag, set) = match w.strip_prefix('-') {
                    Some(x) => (x, false),
                    None => (w, true),
                };
                rules.push(Rule {
                    atom: atom.clone(),
                    flag: flag.to_string(),
                    set,
                });
            }
        }
    }
}

/// Folds the variable assignments of a make.conf-style file into `layer`:
/// `USE`, and the `USE_EXPAND` variables as `name_value` flags.
fn feed(
    layer: &mut Layer,
    text: &str,
    expand: &mut BTreeSet<String>,
    unprefixed: &mut BTreeSet<String>,
) {
    for (name, tokens) in assignments(text) {
        match name.as_str() {
            "USE" => layer.apply(&tokens),
            "USE_EXPAND" => expand.extend(tokens.into_iter().filter(|t| !t.starts_with('-'))),
            "USE_EXPAND_UNPREFIXED" => unprefixed.extend(tokens),
            n if expand.contains(n) => {
                let p = n.to_ascii_lowercase();
                let mut t: Vec<String> = Vec::new();
                for w in tokens.iter().filter(|w| !w.contains('$')) {
                    match w.strip_prefix('-') {
                        // `-*` clears only this variable's flags.
                        Some("*") => layer.map.retain(|f, _| !f.starts_with(&format!("{p}_"))),
                        Some(x) => t.push(format!("-{p}_{}", x.to_ascii_lowercase())),
                        None => t.push(format!("{p}_{}", w.to_ascii_lowercase())),
                    }
                }
                layer.apply(&t);
            }
            n if unprefixed.contains(n) => layer.apply(&tokens),
            _ => {}
        }
    }
}

/// `NAME="a b"` assignments in order, with the words of each value. Quotes
/// may span lines; shell syntax beyond that is not followed.
fn assignments(text: &str) -> Vec<(String, Vec<String>)> {
    let text = text.replace("\\\n", " ");
    let mut out = Vec::new();
    let mut rest = text.as_str();
    while !rest.is_empty() {
        let (line, tail) = rest.split_once('\n').unwrap_or((rest, ""));
        let l = line.trim_start();
        let l = l.strip_prefix("export ").unwrap_or(l).trim_start();
        let name_len = l
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .unwrap_or(l.len());
        if name_len > 0 && l[name_len..].starts_with('=') {
            let value_start = &l[name_len + 1..];
            // The value may continue on later lines when a quote stays open.
            let offset = value_start.as_ptr() as usize - text.as_ptr() as usize;
            let after = &text[offset..];
            let (value, used) = match after.chars().next() {
                Some(q @ ('"' | '\'')) => match after[1..].find(q) {
                    Some(e) => (&after[1..1 + e], e + 2),
                    None => (&after[1..], after.len()),
                },
                _ => {
                    let e = after.find(char::is_whitespace).unwrap_or(after.len());
                    (&after[..e], e)
                }
            };
            out.push((
                l[..name_len].to_string(),
                value.split_whitespace().map(str::to_string).collect(),
            ));
            rest = &after[used..];
            continue;
        }
        rest = tail;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iuse_defaults_are_read() {
        let v = iuse_flags("+a -b c");
        assert_eq!(v[0], ("a".into(), Some(true)));
        assert_eq!(v[1], ("b".into(), Some(false)));
        assert_eq!(v[2], ("c".into(), None));
    }

    #[test]
    fn metadata_use_block_is_flattened() {
        let xml = "<pkgmetadata><use><flag name=\"x\">Use <pkg>a/b</pkg> &amp;\n  more</flag></use>\
                   <use lang=\"de\"><flag name=\"x\">nein</flag></use></pkgmetadata>";
        assert_eq!(
            metadata_flags(xml),
            vec![("x".to_string(), "Use a/b & more".to_string())]
        );
    }

    #[test]
    fn assignments_follow_quotes_over_lines() {
        let a = assignments("A=1\nexport USE=\"x\n -y\" # c\nB='q r'\n");
        assert_eq!(
            a[1],
            ("USE".to_string(), vec!["x".to_string(), "-y".to_string()])
        );
        assert_eq!(a[2].1, vec!["q".to_string(), "r".to_string()]);
    }

    #[test]
    fn status_prints_the_column_string() {
        let s = Status {
            defaults: Some(true),
            ..Status::default()
        };
        assert_eq!(s.render(), "[+  D   ]");
        let m = Status {
            masked: true,
            ..Status::default()
        };
        assert_eq!(m.render(), "[-     m]");
    }

    #[test]
    fn names_and_atoms_match_a_version() {
        assert!(tree_matches("less", "sys-apps", "less", "1", "0"));
        assert!(!tree_matches("les", "sys-apps", "less", "1", "0"));
        assert!(tree_matches(
            ">=sys-apps/less-1",
            "sys-apps",
            "less",
            "2",
            "0"
        ));
    }
}
