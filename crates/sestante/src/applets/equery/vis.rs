//! What the repositories and the configuration say about whether an ebuild
//! can be installed: keywords against `ACCEPT_KEYWORDS`, and `package.mask`.
//! Also the matching of a command-line name against the ebuilds of the tree.

use std::path::{Path, PathBuf};

use regex::Regex;

use crate::applets::pkgmatch::{Pkg, matches};
use crate::applets::useflags::profile_config;
use crate::tree::Ebuild;

/// How an ebuild's `KEYWORDS` stand towards the architecture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kw {
    Stable,
    Testing,
    Missing,
}

/// The `package.mask` entry that hides an ebuild, with the comment above it.
#[derive(Clone, Debug)]
pub struct Mask {
    pub atom: String,
    pub file: PathBuf,
    pub comment: Vec<String>,
}

/// The visibility rules of one installation.
pub struct Vis {
    arch: String,
    config: portage_profile::Config,
    /// `ACCEPT_KEYWORDS` was empty and `arch` stands in for it.
    accept_defaulted: bool,
}

/// What is known about one ebuild.
pub struct Status {
    pub kw: Kw,
    pub accepted: bool,
    pub mask: Option<Mask>,
}

impl Status {
    /// Whether the ebuild may be installed.
    pub fn visible(&self) -> bool {
        self.accepted && self.mask.is_none()
    }
}

impl Vis {
    /// Reads the configuration under `root`: the profile chain, `make.conf`,
    /// `package.accept_keywords` and the `package.mask` files of the
    /// repositories and of the user.
    pub fn load(root: &Path, _ebuilds: &[Ebuild]) -> Vis {
        let mut config = profile_config(root);
        let arch = match config.other_vars.get("ARCH") {
            Some(a) if !a.is_empty() => a.clone(),
            _ => host_arch().to_string(),
        };
        let accept_defaulted = config.accept_keywords.is_empty();
        if accept_defaulted {
            config.accept_keywords.insert(arch.clone());
        }
        Vis {
            arch,
            config,
            accept_defaulted,
        }
    }

    /// The `ACCEPT_KEYWORDS` the configuration sets, sorted; empty when it
    /// sets none (the architecture default is not a setting).
    pub fn accept_keywords(&self) -> Vec<String> {
        if self.accept_defaulted {
            return Vec::new();
        }
        let mut words: Vec<String> = self.config.accept_keywords.iter().cloned().collect();
        words.sort();
        words
    }

    /// [`Vis::load`] without the user's `package.mask` and `package.unmask`
    /// (the files under `<root>/etc/portage`): the view of a tool that, like
    /// gentoolkit's `imlate`, reads the repositories and profiles only.
    ///
    /// A user `-atom` line that would have removed a repository mask has
    /// already done so in the stacked list; that case is not undone.
    pub fn load_repository_only(root: &Path, ebuilds: &[Ebuild]) -> Vis {
        let mut vis = Vis::load(root, ebuilds);
        let user = root.join("etc/portage");
        let config = &mut vis.config;
        config
            .package_mask_files
            .retain(|(_, file)| !file.starts_with(&user));
        config.package_mask = config
            .package_mask_files
            .iter()
            .map(|(a, _)| a.clone())
            .collect();
        config
            .package_unmask_files
            .retain(|(_, file)| !file.starts_with(&user));
        config.package_unmask = config
            .package_unmask_files
            .iter()
            .map(|(a, _)| a.clone())
            .collect();
        vis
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
    pub fn status(&self, e: &Ebuild, meta: &std::collections::HashMap<String, String>) -> Status {
        let get = |k: &str| meta.get(k).map_or("", String::as_str);
        let slot = get("SLOT");
        let cand = format!("{}:{}", e.cpv(), if slot.is_empty() { "0" } else { slot });
        let kw = self.kw(get("KEYWORDS"));
        let full = match slot.contains('/') {
            true => format!("{}:{slot}::{}", e.cpv(), e.repo),
            false => format!(
                "{0}:{1}/{1}::{2}",
                e.cpv(),
                if slot.is_empty() { "0" } else { slot },
                e.repo
            ),
        };
        let accepted = self.accepts(&full, &e.category, &e.pn, get("KEYWORDS"));
        let applies = |m: &&String| scoped_to(m, e) && atom_matches(m, &cand);
        let mask = self
            .config
            .package_mask
            .iter()
            .find(applies)
            .filter(|_| !self.config.package_unmask.iter().any(|m| applies(&m)))
            .map(|atom| self.mask_of(atom));
        Status { kw, accepted, mask }
    }

    /// Whether the keywords are accepted: `portage_repo`'s rule, over
    /// `ACCEPT_KEYWORDS`, the matching `package.accept_keywords` lines and the
    /// keywords as the profiles' `package.keywords` amend them.
    fn accepts(&self, cand: &str, category: &str, package: &str, keywords: &str) -> bool {
        let c = &self.config;
        let own: Vec<String> = keywords.split_whitespace().map(String::from).collect();
        portage_repo::keywords_accepted(portage_repo::KeywordsAcceptedArgs {
            keywords: &portage_repo::effective_keywords(c, cand, category, package, &own),
            candidate_str: cand,
            build_id: None,
            category,
            package,
            accept_keywords: &c.accept_keywords,
            package_accept_keywords: &c.package_accept_keywords,
        })
    }

    /// The mask entry `atom` with the file it comes from and the comment above it.
    fn mask_of(&self, atom: &str) -> Mask {
        let (file, comment) =
            portage_profile::masking_file_comment(&self.config, atom).unwrap_or_default();
        let file = if file.as_os_str().is_empty() {
            self.config
                .package_mask_files
                .iter()
                .rev()
                .find(|(a, _)| a == atom)
                .map(|(_, f)| f.clone())
                .unwrap_or_default()
        } else {
            file
        };
        Mask {
            atom: atom.to_string(),
            file,
            comment: comment
                .iter()
                .map(|l| {
                    let c = l.strip_prefix('#').unwrap_or(l);
                    c.strip_prefix(' ').unwrap_or(c).trim_end().to_string()
                })
                .collect(),
        }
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

/// Whether the mask entry `atom` (`atom::repo` limits it to one repository)
/// applies to a candidate from the repository of `e`.
fn scoped_to(atom: &str, e: &Ebuild) -> bool {
    atom.split_once("::").is_none_or(|(_, r)| r == e.repo)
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

    fn vis(accept: &[&str], per_package: &[(&str, &[&str])]) -> Vis {
        let config = portage_profile::Config {
            accept_keywords: accept.iter().map(|s| s.to_string()).collect(),
            package_accept_keywords: per_package
                .iter()
                .map(|(a, w)| (a.to_string(), w.iter().map(|s| s.to_string()).collect()))
                .collect(),
            ..Default::default()
        };
        Vis {
            arch: "amd64".into(),
            config,
            accept_defaulted: false,
        }
    }

    #[test]
    fn keywords_are_accepted_by_the_global_and_the_package_lines() {
        let v = vis(&["amd64"], &[("a/b", &["~amd64"]), ("c/d", &["**"])]);
        assert!(v.accepts("x/y-1:0::r", "x", "y", "amd64"));
        assert!(!v.accepts("x/y-1:0::r", "x", "y", "~amd64"));
        assert!(v.accepts("a/b-1:0::r", "a", "b", "~amd64"));
        assert!(v.accepts("c/d-1:0::r", "c", "d", "-*"));
        assert!(!v.accepts("x/y-1:0::r", "x", "y", "~arm"));
    }

    #[test]
    fn profile_keywords_and_wildcards_amend_the_rule() {
        let mut v = vis(&["~*"], &[]);
        assert!(v.accepts("x/y-1:0/0::r", "x", "y", "~riscv"));
        assert!(!v.accepts("x/y-1:0/0::r", "x", "y", "riscv"));
        v.config.package_keywords_profile = vec![("x/y".into(), vec!["~riscv".into()])];
        v.config.accept_keywords = ["~riscv".to_string()].into();
        assert!(v.accepts("x/y-1:0/0::r", "x", "y", "-*"));
        assert!(!v.accepts("a/b-1:0/0::r", "a", "b", "-*"));
    }

    #[test]
    fn a_package_line_can_take_a_keyword_away() {
        let v = vis(&["amd64", "~amd64"], &[("a/b", &["-~amd64"])]);
        assert!(v.accepts("x/y-1:0::r", "x", "y", "~amd64"));
        assert!(!v.accepts("a/b-1:0::r", "a", "b", "~amd64"));
    }
}
