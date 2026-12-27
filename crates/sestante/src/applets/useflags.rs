//! What `euse` and `equery uses` know about USE flags: descriptions from the
//! repositories and a small reader of the USE settings (make.globals, the
//! profile, make.conf, package.use, the environment).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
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

/// The configuration under `root` as Portage reads it: `make.globals`, the
/// profile chain, `make.conf` (sourced as shell), the environment and the
/// `package.*` files. A system that cannot be read gives the empty one.
pub fn profile_config(root: &Path) -> portage_profile::Config {
    let Ok(repos) = portage_repo::find_repos(root) else {
        return portage_profile::Config::default();
    };
    let config = resolve_config_at(root, root, &repos, false);
    config.ok().flatten().unwrap_or_default()
}

/// The settings under `config_root` for tools that need no repository:
/// `make.globals`, `make.conf` and the calling environment, plus the profile
/// chain when a repository is configured. Without one the chain is empty and
/// its `make.conf` is still read; `eroot` supplies `etc/profile.env`.
///
/// # Errors
/// The settings cannot be read. Defaults would send a tool that deletes to
/// a directory the user did not name.
pub fn settings_config(
    config_root: &Path,
    eroot: &Path,
) -> Result<portage_profile::Config, String> {
    let has_repos = std::env::var_os("PORTAGE_REPOSITORIES").is_some()
        || config_root.join("etc/portage/repos.conf").exists();
    let repos = if has_repos {
        portage_repo::find_repos(config_root).map_err(|e| e.to_string())?
    } else {
        Vec::new()
    };
    let config = resolve_config_at(config_root, eroot, &repos, true)?;
    Ok(config.unwrap_or_default())
}

/// The repository inputs of [`portage_profile::resolve_config`].
struct RepoArgs {
    name: String,
    location: PathBuf,
    overlays: Vec<(String, PathBuf)>,
    aliases: Vec<(String, PathBuf)>,
    masters: HashMap<String, Vec<PathBuf>>,
}

/// The main repository and the overlay lists `resolve_config` needs; `None`
/// when no repository is configured and no placeholder is allowed.
fn config_repos(
    config_root: &Path,
    repos: &[portage_repo::RepoConfig],
    placeholder: bool,
) -> Option<RepoArgs> {
    let Some(main) = repos.iter().find(|r| r.is_main).or(repos.first()) else {
        if !placeholder {
            return None;
        }
        return Some(RepoArgs {
            name: "gentoo".to_string(),
            location: config_root.join("var/db/repos/gentoo"),
            overlays: Vec::new(),
            aliases: Vec::new(),
            masters: HashMap::new(),
        });
    };
    Some(RepoArgs {
        name: main.name.clone(),
        location: main.location.clone(),
        overlays: repos
            .iter()
            .filter(|r| r.name != main.name)
            .map(|r| (r.name.clone(), r.location.clone()))
            .collect(),
        aliases: repos
            .iter()
            .flat_map(|r| r.aliases.iter().map(|a| (a.clone(), r.location.clone())))
            .collect(),
        masters: repos
            .iter()
            .map(|r| (r.name.clone(), r.masters.clone()))
            .collect(),
    })
}

/// Resolves the configuration from `repos`; with `placeholder`, an empty
/// list resolves against a placeholder main repository.
fn resolve_config_at(
    config_root: &Path,
    eroot: &Path,
    repos: &[portage_repo::RepoConfig],
    placeholder: bool,
) -> Result<Option<portage_profile::Config>, String> {
    let Some(args) = config_repos(config_root, repos, placeholder) else {
        return Ok(None);
    };
    portage_profile::resolve_config(portage_profile::ResolveConfigArgs {
        config_root,
        main_repo_location: &args.location,
        overlay_repos: &args.overlays,
        repo_aliases: &args.aliases,
        main_repo_name: &args.name,
        repo_masters: &args.masters,
        eroot,
    })
    .map(Some)
    .map_err(|e| e.to_string())
}

/// The flags one settings layer sets (`true`) or unsets (`false`).
#[derive(Default, Debug)]
struct Layer(HashMap<String, bool>);

impl Layer {
    fn of<S: AsRef<str>>(values: &[S]) -> Layer {
        let mut l = Layer::default();
        for t in values.iter().flat_map(|v| v.as_ref().split_whitespace()) {
            if t == "-*" {
                l.0.clear();
            } else if let Some(f) = t.strip_prefix('-') {
                match f.strip_suffix('*') {
                    Some(stem) => l.0.retain(|k, _| !k.starts_with(stem)),
                    None => {
                        l.0.insert(f.to_string(), false);
                    }
                }
            } else {
                l.0.insert(t.strip_prefix('+').unwrap_or(t).to_string(), true);
            }
        }
        l
    }

    fn get(&self, flag: &str) -> Option<bool> {
        self.0.get(flag).copied()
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
    /// make.conf, profile defaults, make.globals, force, mask.
    /// A capital letter is "on there", a small one "off there".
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

/// The USE settings of a system, as the profile crate resolves them.
pub struct Settings {
    config: portage_profile::Config,
    env: Layer,
    conf: Layer,
    defaults: Layer,
    globals: Layer,
}

impl Settings {
    /// Reads the settings under `root`. What cannot be read counts as empty.
    pub fn load(root: &Path) -> Settings {
        Settings::from_config(profile_config(root))
    }

    /// The settings of an already resolved configuration.
    fn from_config(config: portage_profile::Config) -> Settings {
        // `use_tokens` holds make.globals' `USE` first, then each profile
        // level's `make.defaults`; what the levels do not own is make.globals'.
        let levels: usize = config
            .profile_use_layers
            .iter()
            .map(|l| l.make_defaults_use.len())
            .sum();
        let globals = &config.use_tokens[..config.use_tokens.len().saturating_sub(levels)];
        Settings {
            globals: Layer::of(globals),
            env: Layer::of(&config.env_use_tokens),
            conf: Layer::of(&config.conf_use_tokens),
            defaults: Layer::of(
                &config
                    .profile_use_layers
                    .iter()
                    .flat_map(|l| l.make_defaults_use.iter())
                    .collect::<Vec<_>>(),
            ),
            config,
        }
    }

    /// Every flag any layer sets, unsets, forces or masks.
    pub fn known_flags(&self) -> BTreeSet<String> {
        [&self.env, &self.conf, &self.defaults, &self.globals]
            .iter()
            .flat_map(|l| l.0.keys().cloned())
            .chain(self.config.use_force.iter().cloned())
            .chain(self.config.use_mask.iter().cloned())
            .collect()
    }

    /// Where `flag` stands in each layer, for the system as a whole.
    pub fn status(&self, flag: &str) -> Status {
        Status {
            env: self.env.get(flag),
            conf: self.conf.get(flag),
            defaults: self.defaults.get(flag),
            globals: self.globals.get(flag),
            forced: self.config.use_force.contains(flag),
            masked: self.config.use_mask.contains(flag),
        }
    }

    /// What the user's `package.use` lines that address the `cat/pn` package
    /// (any version or slot form) say about `flag`, for the editing forms.
    pub fn package_flag(&self, flag: &str, pkg: &str) -> Option<bool> {
        let mut v = None;
        for (atom, toks) in &self.config.package_use_user {
            let t = atom.trim_start_matches(['=', '<', '>', '~']);
            let t = t.split(':').next().unwrap_or(t);
            // Like `atom_covers_pkg` in `euse.rs`: a `-` suffix only counts
            // when a version follows it, so `foo-bar` never matches `foo`.
            let covers = t == pkg
                || t.strip_prefix(&format!("{pkg}-"))
                    .is_some_and(|rest| rest.starts_with(|ch: char| ch.is_ascii_digit()));
            if !covers {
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

    /// What the user's `package.use` lines that match the package say about `flag`.
    pub fn package_use(&self, flag: &str, pkg: PkgRef) -> Option<bool> {
        let PkgRef {
            cat, pn, pv, slot, ..
        } = pkg;
        let mut v = None;
        for (atom, toks) in &self.config.package_use_user {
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

    /// The flags of one package that are on, with the profile's force and
    /// mask (the `use.stable.*` ones too, by the package's keywords) applied.
    fn effective(&self, pkg: PkgRef) -> std::rc::Rc<HashSet<String>> {
        let keywords: Vec<String> = pkg.keywords.split_whitespace().map(String::from).collect();
        portage_repo::effective_use_flags(portage_repo::EffectiveUseFlagsArgs {
            config: &self.config,
            iuse: pkg.iuse,
            keywords: &keywords,
            candidate_str: &pkg.candidate(),
            build_id: None,
            category: pkg.cat,
            package: pkg.pn,
            eapi: pkg.eapi,
            masked_use: pkg.masked_use,
            restrict: pkg.restrict,
            properties: pkg.properties,
        })
    }

    /// `(forced, masked)` for `flag` in one package: a flag the profile
    /// pins is on when forced and off when masked.
    pub fn forced_masked(&self, flag: &str, pkg: PkgRef) -> (bool, bool) {
        let keywords: Vec<String> = pkg.keywords.split_whitespace().map(String::from).collect();
        let pinned = portage_repo::forced_or_masked_flags(portage_repo::ForcedOrMaskedFlagsArgs {
            iuse: pkg.iuse,
            keywords: &keywords,
            candidate_str: &pkg.candidate(),
            build_id: None,
            category: pkg.cat,
            package: pkg.pn,
            config: &self.config,
        });
        if !pinned.contains(flag) {
            return (false, false);
        }
        let on = self.effective(pkg).contains(flag);
        (on, !on)
    }

    /// The final setting of `flag` for one package.
    pub fn final_for(&self, flag: &str, pkg: PkgRef) -> bool {
        self.effective(pkg).contains(flag)
    }
}

/// A bare `cat/pn` atom (no operator) matches every version.
fn cp_matches(atom: &str, cat: &str, pn: &str) -> bool {
    atom.split(':').next() == Some(&format!("{cat}/{pn}")) || atom == format!("{cat}/{pn}")
}

/// One package version, as the settings see it.
#[derive(Clone, Copy, Debug)]
pub struct PkgRef<'a> {
    pub cat: &'a str,
    pub pn: &'a str,
    pub pv: &'a str,
    pub slot: &'a str,
    pub repo: &'a str,
    /// The `IUSE` and `KEYWORDS` values of its metadata.
    pub iuse: &'a str,
    pub keywords: &'a str,
    /// Raw `EAPI` and `MASKED_USE` metadata.
    pub eapi: &'a str,
    pub masked_use: &'a str,
    /// Raw `RESTRICT` and `PROPERTIES` metadata for the `test` USE rule.
    pub restrict: &'a str,
    pub properties: &'a str,
}

impl PkgRef<'_> {
    /// `cat/pn-pv:slot::repo`, what the profile crate matches atoms against.
    fn candidate(&self) -> String {
        let slot = if self.slot.contains('/') {
            self.slot.to_string()
        } else {
            format!("{0}/{0}", self.slot)
        };
        format!("{}/{}-{}:{slot}::{}", self.cat, self.pn, self.pv, self.repo)
    }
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
    fn a_layer_follows_incremental_tokens() {
        let l = Layer::of(&["a -b +c x_p x_q", "-x_* -a"]);
        assert_eq!(l.get("a"), Some(false));
        assert_eq!(l.get("b"), Some(false));
        assert_eq!(l.get("c"), Some(true));
        assert_eq!(l.get("x_p"), None);
    }

    #[test]
    fn status_prints_the_column_string() {
        let s = Status {
            defaults: Some(true),
            ..Status::default()
        };
        assert_eq!(s.render(), "[+  D   ]");
        let g = Status {
            globals: Some(true),
            ..Status::default()
        };
        assert_eq!(g.render(), "[+   G  ]");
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

    #[test]
    fn make_globals_use_fills_the_g_column() {
        let config = portage_profile::Config {
            use_tokens: vec!["g_on -g_off d_on".into(), "-g_on".into()],
            profile_use_layers: vec![portage_profile::ProfileUseLayer {
                make_defaults_use: vec!["-g_on".into()],
                package_use: vec![],
            }],
            ..Default::default()
        };
        let s = Settings::from_config(config);
        assert_eq!(s.status("g_off").render(), "[-   g  ]");
        assert_eq!(s.status("g_on").globals, Some(true));
        assert_eq!(s.status("g_on").defaults, Some(false));
        assert!(s.known_flags().contains("g_off"));
    }

    #[test]
    fn package_flag_ignores_longer_package_names() {
        let config = portage_profile::Config {
            package_use_user: vec![("app-misc/foo-bar".into(), vec!["nls".into()])],
            ..Default::default()
        };
        let s = Settings::from_config(config);
        assert_eq!(s.package_flag("nls", "app-misc/foo"), None);
        assert_eq!(s.package_flag("nls", "app-misc/foo-bar"), Some(true));
    }
}
