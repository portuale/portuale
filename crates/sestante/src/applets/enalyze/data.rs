//! What `enalyze` reads: the installed packages, the system settings and
//! the analysis of USE flags and keywords. Nothing here writes.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::applets::pkgmatch::Pkg;
use crate::applets::useflags::profile_config;
use crate::common::Common;
use crate::ctx::ReadDb;
use crate::tree::Tree;

/// The system as the settings describe it.
pub struct System {
    /// `ARCH`.
    pub arch: String,
    /// `ACCEPT_KEYWORDS`, sorted.
    pub accept: Vec<String>,
    /// The final `USE` of the system.
    pub use_flags: BTreeSet<String>,
    archlist: BTreeSet<String>,
    /// Lower case `USE_EXPAND` names.
    use_expand: Vec<String>,
    /// Prefixes (`name_`) of the hidden `USE_EXPAND` names.
    hidden: Vec<String>,
    config: portage_profile::Config,
}

impl System {
    /// Reads the settings under the root.
    pub fn load(common: &Common) -> System {
        let c = profile_config(&common.root);
        let lower = |s: &std::collections::HashSet<String>| -> Vec<String> {
            let mut v: Vec<String> = s.iter().map(|x| x.to_lowercase()).collect();
            v.sort();
            v
        };
        let mut accept: Vec<String> = c.accept_keywords.iter().cloned().collect();
        accept.sort();
        System {
            arch: c.other_vars.get("ARCH").cloned().unwrap_or_default(),
            accept,
            use_flags: c.use_flags.iter().cloned().collect(),
            archlist: c.archlist.iter().cloned().collect(),
            use_expand: lower(&c.use_expand),
            hidden: lower(&c.use_expand_hidden)
                .into_iter()
                .map(|h| format!("{h}_"))
                .collect(),
            config: c,
        }
    }
}

/// An installed package with what the reports need.
pub struct Installed {
    pub pkg: Pkg,
    pub cpv: String,
    pub use_: String,
    pub iuse: Vec<String>,
    pub keywords: String,
    pub repo: String,
}

impl Installed {
    /// `category/name`.
    pub fn cp(&self) -> String {
        format!("{}/{}", self.pkg.key.category, self.pkg.pn)
    }
}

/// Every installed package, sorted by `category/pf`. The `IUSE` is the
/// current ebuild's when the tree has it, else the installed record's.
///
/// # Errors
/// The installed database cannot be read.
pub fn installed(common: &Common, db: &ReadDb) -> Result<Vec<Installed>, String> {
    let mut tree_iuse: HashMap<String, Vec<String>> = HashMap::new();
    let pkgs = Pkg::all(db)?;
    if let Ok(tree) = Tree::open(&common.root) {
        let want: BTreeSet<String> = pkgs.iter().map(Pkg::cpv).collect();
        for e in tree.ebuilds() {
            let cpv = e.cpv();
            if want.contains(&cpv) && !tree_iuse.contains_key(&cpv) {
                let meta = e.metadata();
                if meta.is_empty() {
                    continue;
                }
                let iuse = meta.get("IUSE").map_or("", String::as_str);
                tree_iuse.insert(cpv, iuse.split_whitespace().map(str::to_string).collect());
            }
        }
    }
    let mut v = Vec::new();
    for pkg in pkgs {
        let cpv = pkg.cpv();
        let iuse = match tree_iuse.remove(&cpv) {
            Some(i) => i,
            None => db
                .field(&pkg.key, "IUSE")?
                .split_whitespace()
                .map(str::to_string)
                .collect(),
        };
        v.push(Installed {
            use_: db.field(&pkg.key, "USE")?,
            keywords: db.field(&pkg.key, "KEYWORDS")?,
            repo: db.field(&pkg.key, "repository")?,
            iuse,
            cpv,
            pkg,
        });
    }
    v.sort_by(|a, b| a.cpv.cmp(&b.cpv));
    Ok(v)
}

/// How one package uses the flags of its `IUSE`.
#[derive(Default, Debug, PartialEq, Eq)]
pub struct Flags {
    /// Set at install time.
    pub plus: BTreeSet<String>,
    /// Default on, but off at install time.
    pub minus: BTreeSet<String>,
    /// Neither a default nor used.
    pub unset: BTreeSet<String>,
}

/// Splits the flags of a package. With `only_changes` the flags that are on
/// both by default and at install time are left out of `plus`.
pub fn analyse(sys: &System, p: &Installed, only_changes: bool) -> Flags {
    let slot = match p.pkg.slot.split_once('/') {
        Some(_) => p.pkg.slot.clone(),
        None => format!("{0}/{0}", p.pkg.slot),
    };
    let keywords: Vec<String> = p.keywords.split_whitespace().map(String::from).collect();
    let pinned = portage_repo::forced_or_masked_flags(portage_repo::ForcedOrMaskedFlagsArgs {
        iuse: &p.iuse.join(" "),
        keywords: &keywords,
        candidate_str: &format!("{}:{slot}::{}", p.cpv, p.repo),
        build_id: None,
        category: &p.pkg.key.category,
        package: &p.pkg.pn,
        config: &sys.config,
    });
    let mut iuse: BTreeMap<&str, Option<bool>> = BTreeMap::new();
    for w in &p.iuse {
        let (flag, default) = match w.as_bytes()[0] {
            b'+' => (&w[1..], Some(true)),
            b'-' => (&w[1..], Some(false)),
            _ => (w.as_str(), None),
        };
        let hidden = sys.hidden.iter().any(|h| flag.starts_with(h.as_str()));
        if hidden || sys.archlist.contains(flag) {
            continue;
        }
        if !pinned.contains(flag) {
            iuse.insert(flag, default);
        }
    }
    let installed: BTreeSet<&str> = p.use_.split_whitespace().collect();
    let mut defaults: BTreeSet<&str> = iuse
        .iter()
        .filter(|(f, d)| match d {
            Some(on) => *on,
            None => sys.use_flags.contains(**f),
        })
        .map(|(f, _)| *f)
        .collect();
    // A `-flag` default beats the system setting.
    defaults.retain(|f| iuse[f] != Some(false));
    let used: BTreeSet<&str> = iuse
        .keys()
        .copied()
        .filter(|f| installed.contains(f))
        .collect();
    let plus: BTreeSet<&str> = if only_changes {
        used.difference(&defaults).copied().collect()
    } else {
        used.clone()
    };
    let minus: BTreeSet<&str> = defaults.difference(&used).copied().collect();
    let unset: BTreeSet<&str> = iuse
        .keys()
        .copied()
        .filter(|f| !defaults.contains(f) && !plus.contains(f) && !minus.contains(f))
        .filter(|f| !sys.use_expand.iter().any(|x| f.contains(x.as_str())))
        .collect();
    let own = |s: BTreeSet<&str>| s.into_iter().map(str::to_string).collect();
    Flags {
        plus: own(plus),
        minus: own(minus),
        unset: own(unset),
    }
}

/// The keyword a package was installed with, `~arch`, `-arch` (none), or a plain
/// name; the flag says the install did not use this system's `ARCH`.
pub fn keyword_of(sys: &System, p: &Installed) -> (String, bool) {
    let kw: Vec<&str> = p.keywords.split_whitespace().collect();
    let used: BTreeSet<&str> = p.use_.split_whitespace().collect();
    let mismatch = !used.contains(sys.arch.as_str());
    let has = |k: &str| kw.contains(&k);
    if has(&sys.arch) {
        return (sys.arch.clone(), mismatch);
    }
    if has(&format!("~{}", sys.arch)) {
        return (format!("~{}", sys.arch), mismatch);
    }
    let absolute: BTreeSet<&str> = kw.iter().map(|k| k.trim_start_matches('~')).collect();
    let mut found: Vec<&str> = absolute.intersection(&used).copied().collect();
    if found.is_empty() {
        found = absolute
            .iter()
            .copied()
            .filter(|k| sys.archlist.contains(*k))
            .collect();
    } else if found.len() > 1 {
        let narrowed: Vec<&str> = found
            .iter()
            .copied()
            .filter(|k| sys.archlist.contains(*k))
            .collect();
        found = narrowed;
    }
    let key = match found.as_slice() {
        [one] => *one,
        _ => return (format!("-{}", sys.arch), mismatch),
    };
    let word = if has(key) {
        key.to_string()
    } else if has(&format!("~{key}")) {
        format!("~{key}")
    } else {
        format!("-{key}")
    };
    (word, mismatch)
}
