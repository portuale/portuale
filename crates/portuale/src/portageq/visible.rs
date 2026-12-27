//! The visibility queries: `best_visible`, `mass_best_visible` and
//! `all_best_visible`.
//!
//! "Visible" is the resolver's own `is_visible`: not masked, keywords and
//! licenses accepted.

use std::path::Path;

use portage_profile::Config;
use portage_repo::{Candidate, RepoConfig};

const TYPES: [&str; 3] = ["ebuild", "binary", "installed"];

struct Ctx {
    repos: Vec<RepoConfig>,
    config: Config,
    root: std::path::PathBuf,
    config_root: std::path::PathBuf,
}

impl Ctx {
    fn load(eroot: &str) -> Result<Self, u8> {
        let config_root = portage_repo::config_root_from_env();
        let root = Path::new(eroot).to_path_buf();
        let repos = portage_repo::find_repos_quiet(&config_root).map_err(|e| {
            eprintln!("portageq: {e}");
            1u8
        })?;
        let config =
            crate::pretend::resolve_config_for_root(&config_root, &repos, &root).map_err(|e| {
                eprintln!("portageq: {e}");
                1u8
            })?;
        Ok(Self {
            repos,
            config,
            root,
            config_root,
        })
    }

    /// Expand a bare name through the categories of `pkgtype`.
    fn expand_atom(&self, pkgtype: &str, atom: &str) -> Result<String, BestError> {
        super::dep_expand_with(atom, |pn| {
            Ok(match pkgtype {
                "installed" => super::installed_categories_of(&self.root, pn),
                "binary" => {
                    let index = portage_repo::build_local_binpkg_index(&self.config);
                    categories_of_cp(&index.all_cp(), pn)
                }
                _ => {
                    let cats = portage_repo::repo_categories(&self.repos, &self.config_root);
                    categories_of_cp(&portage_repo::all_cp(&self.repos, &cats), pn)
                }
            })
        })
        .map_err(|e| match e {
            super::ExpandError::Invalid => BestError::Invalid,
            super::ExpandError::Ambiguous(list) => BestError::Ambiguous(list),
            super::ExpandError::Internal(msg) => BestError::Internal(msg),
        })
    }

    /// The best visible `cat/pkg-version` for `atom`, `Ok(None)` when
    /// nothing is visible.
    fn best(&self, pkgtype: &str, atom: &str) -> Result<Option<String>, BestError> {
        let atom = self.expand_atom(pkgtype, atom)?;
        let parsed = portage_dep::parse_atom(&atom).ok_or(BestError::Invalid)?;
        let (cat, pn) = (&parsed.category, &parsed.package);
        let use_deps = parsed.use_deps.clone().unwrap_or_default();
        if pkgtype == "installed" {
            return Ok(self.best_installed(&atom, &use_deps));
        }
        let candidates: Vec<Candidate> = if pkgtype == "binary" {
            let index = portage_repo::build_local_binpkg_index(&self.config);
            portage_repo::list_binary_candidates(&index, cat, pn)
        } else {
            portage_repo::list_candidates(&self.repos, cat, pn)
                .map(|c| c.to_vec())
                .unwrap_or_default()
        };
        let visible: Vec<&Candidate> = candidates
            .iter()
            .filter(|c| {
                portage_repo::is_visible(c, cat, pn, &self.config)
                    && portage_repo::candidate_use_deps_satisfied(
                        c,
                        cat,
                        pn,
                        &use_deps,
                        &self.config,
                    )
            })
            .collect();
        let strs: Vec<String> = visible.iter().map(|c| c.match_str(cat, pn)).collect();
        let refs: Vec<&str> = strs.iter().map(String::as_str).collect();
        let matched = portage_dep::match_from_list(&atom, &refs).ok_or(BestError::Invalid)?;
        let best = visible
            .iter()
            .zip(&refs)
            .filter(|(_, s)| matched.contains(s))
            .map(|(c, _)| *c)
            .max_by(|a, b| {
                portage_versions::vercmp(&a.version, &b.version)
                    .unwrap_or(0)
                    .cmp(&0)
                    .then(a.repo_priority.cmp(&b.repo_priority))
            });
        Ok(best.map(|c| format!("{cat}/{pn}-{}", c.version)))
    }

    /// An installed package is skipped when `package.mask` masks it (and
    /// `package.unmask` does not undo that), when its recorded `LICENSE` is
    /// not accepted, or when its recorded `USE` misses the atom's `[use]`
    /// deps. Portage's installed visibility keeps the mask and license
    /// reasons and skips KEYWORDS/PROPERTIES/RESTRICT.
    // Portage: Package.py, _eval_visibility
    fn best_installed(&self, atom: &str, use_deps: &[portage_dep::UseDep]) -> Option<String> {
        let matches = portage_repo::installed_matches(&self.root, atom)?;
        let hit = |entries: &[String], cpv: &str| {
            entries
                .iter()
                .any(|m| portage_dep::match_from_list(m, &[cpv]).is_some_and(|l| !l.is_empty()))
        };
        let implicit = std::cell::OnceCell::new();
        let implicit_iuse = || implicit.get_or_init(|| self.config.iuse_effective.clone());
        matches.into_iter().rev().find(|cpv| {
            let Some((category, pf)) = cpv.split_once('/') else {
                return false;
            };
            let Some((package, version)) = portage_repo::split_pf(pf) else {
                return false;
            };
            (!hit(&self.config.package_mask, cpv) || hit(&self.config.package_unmask, cpv))
                && portage_repo::installed_license_accepted(
                    &self.root,
                    category,
                    &package,
                    &version,
                    &self.config,
                )
                && (use_deps.is_empty()
                    || portage_repo::installed_entry_satisfies_use(
                        &self.root,
                        category,
                        &package,
                        &version,
                        use_deps,
                        implicit_iuse(),
                    ))
        })
    }
}

/// Categories holding `pn` in a list of `cat/pn` strings.
fn categories_of_cp(cps: &[String], pn: &str) -> Vec<String> {
    let mut out: Vec<String> = cps
        .iter()
        .filter_map(|cp| cp.split_once('/'))
        .filter(|(_, name)| *name == pn)
        .map(|(cat, _)| cat.to_string())
        .collect();
    out.sort();
    out.dedup();
    out
}

/// Why an atom could not be matched.
enum BestError {
    Invalid,
    Ambiguous(Vec<String>),
    Internal(String),
}

/// Print the best visible match, or an empty line; the exit code.
fn print_best(ctx: &Ctx, pkgtype: &str, atom: &str) -> u8 {
    match ctx.best(pkgtype, atom) {
        Ok(Some(cpv)) => {
            println!("{cpv}");
            0
        }
        Ok(None) => {
            println!();
            1
        }
        Err(BestError::Invalid) => {
            eprintln!("ERROR: Invalid atom: '{atom}'");
            2
        }
        Err(BestError::Ambiguous(list)) => {
            eprintln!("You specified an unqualified atom that matched multiple packages:");
            for pkg in list {
                eprintln!("* {pkg}");
            }
            eprintln!("\nPlease use a more specific atom.");
            1
        }
        Err(BestError::Internal(msg)) => {
            eprintln!("portageq: {msg}");
            super::EX_INTERNAL
        }
    }
}

pub(super) fn best_visible(args: &[String]) -> u8 {
    if args.len() < 2 {
        eprintln!("ERROR: insufficient parameters!");
        return 2;
    }
    let (pkgtype, atom) = if args.len() > 2 {
        (args[1].as_str(), args[2].as_str())
    } else {
        ("ebuild", args[1].as_str())
    };
    if !TYPES.contains(&pkgtype) {
        eprintln!("Unrecognized package type: '{pkgtype}'");
        return 2;
    }
    if pkgtype == "installed"
        && let Err(code) = super::installed::open_for_query(&args[0])
    {
        return code;
    }
    match Ctx::load(&args[0]) {
        Ok(ctx) => print_best(&ctx, pkgtype, atom),
        Err(code) => code,
    }
}

pub(super) fn mass_best_visible(args: &[String]) -> u8 {
    if args.len() < 2 {
        println!("ERROR: insufficient parameters!");
        return 2;
    }
    let (pkgtype, packs) = if TYPES.contains(&args[1].as_str()) {
        (args[1].as_str(), &args[2..])
    } else {
        ("ebuild", &args[1..])
    };
    if pkgtype == "installed"
        && let Err(code) = super::installed::open_for_query(&args[0])
    {
        return code;
    }
    let ctx = match Ctx::load(&args[0]) {
        Ok(c) => c,
        Err(code) => return code,
    };
    for pack in packs {
        print!("{pack}:");
        print_best(&ctx, pkgtype, pack);
    }
    0
}

pub(super) fn all_best_visible(args: &[String]) -> u8 {
    let Some(eroot) = args.first() else {
        eprintln!("ERROR: insufficient parameters!");
        return 2;
    };
    let ctx = match Ctx::load(eroot) {
        Ok(c) => c,
        Err(code) => return code,
    };
    let categories = portage_repo::repo_categories(&ctx.repos, &ctx.config_root);
    for cp in portage_repo::all_cp(&ctx.repos, &categories) {
        if let Ok(Some(best)) = ctx.best("ebuild", &cp) {
            println!("{best}");
        }
    }
    0
}
