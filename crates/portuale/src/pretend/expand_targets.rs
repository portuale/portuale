//! Expanding the command-line arguments (sets, package moves, bare names) into the atoms to resolve.

use crate::pretend::*;
use portage_profile::Config;
use portage_repo::RepoConfig;
use std::path::PathBuf;

/// What [`expand_targets`] hands back to its caller.
pub(crate) struct ExpandTargetsOut {
    pub(crate) expanded_atoms: Vec<String>,
    pub(crate) selected_set_args: Vec<String>,
    pub(crate) set_args: HashSet<String>,
    /// Expanded set member -> `@name` of the set argument it came from.
    pub(crate) argument_sets: HashMap<String, String>,
    /// Named-set `Validation failed …` lines, printed after the merge list
    /// (Portage depgraph.py:11142-11145); `@selected`/world drops silently.
    pub(crate) set_validation_errors: Vec<String>,
    /// Exact atoms named by binary-package path arguments; the resolver needs
    /// binary candidates enabled for them.
    pub(crate) binary_path_atoms: Vec<String>,
}

/// The values [`expand_targets`] reads from its caller.
pub(crate) struct ExpandTargetsArgs<'a> {
    pub(crate) opts: &'a EmergeOpts<'a>,
    pub(crate) color: &'a Colorizer,
    pub(crate) config: &'a Config,
    pub(crate) root: &'a Path,
    pub(crate) config_root: &'a Path,
    pub(crate) repos: &'a [RepoConfig],
    /// The run-shared allow-list, built once by the caller.
    pub(crate) categories: &'a portage_repo::Categories,
}

/// Expanding the command-line arguments (sets, package moves, bare names) into the atoms to resolve.
pub(crate) fn expand_targets(args: ExpandTargetsArgs<'_>) -> Result<ExpandTargetsOut, ExitCode> {
    let ExpandTargetsArgs {
        opts,
        color,
        config,
        root,
        config_root,
        repos,
        categories,
    } = args;
    let &EmergeOpts {
        autounmask_continue,
        autounmask,
        ref atom_args,
        quiet,
        ..
    } = opts;

    // `--autounmask-continue` + `--autounmask=n`: warn that the former is
    // disabled. Portuale's only observable effect for the flag.
    // Portage: actions.py, depgraph.py
    if autounmask_continue.is_some() && autounmask == Some(false) {
        eprintln!(
            " {} --autounmask-continue has been disabled by --autounmask=n",
            color.c("WARN", "*")
        );
    }

    // One set registry expands every package set: built-ins from
    // `portage.conf`, package-provided set files under
    // `usr/share/portage/config/sets`, user sets and nested references.
    // Bare `world`/`system` are the same sets.
    // Portage: _sets/__init__.py; _emerge/actions.py, expand_set_arguments
    let sets = package_sets(root, config_root, repos, config);
    let expand = |name: &str| {
        sets.expand_set(name).map_err(|e| {
            eprintln!("emerge: {e}");
            ExitCode::from(1)
        })
    };
    let mut expanded_atoms: Vec<String> = Vec::new();
    // Which expanded atoms rode a `@world`/`@selected` argument (a member that
    // selects no package drops into `_missing_args` instead of failing the run).
    // Parallel to `expanded_atoms` below, index-preserving.
    let mut expanded_from_set: Vec<bool> = Vec::new();
    // The `@name` of the set argument behind each expanded atom, parallel to
    // `expanded_atoms`; `None` for a plain atom argument.
    let mut expanded_set_name: Vec<Option<String>> = Vec::new();
    // The set nested in `@world` that holds each of its atoms (`@selected`,
    // `@system`); a later nested set wins, as in the expansion order.
    // Portage: _sets (WorldSelectedSet), depgraph.py _get_dep_chain
    let mut world_nested: HashMap<String, &'static str> = HashMap::new();
    // The `@name` set args (leading `@` stripped) resolved via a set file,
    // recorded in `world_sets` after a successful non-`--pretend` merge.
    // Portage: depgraph.py, saveNomergeFavorites
    let mut selected_set_args: Vec<String> = Vec::new();
    // A named set's dropped lines, printed after the merge list (S8).
    let mut set_validation_errors: Vec<String> = Vec::new();
    let mut effective_args: Vec<String> = Vec::with_capacity(atom_args.len());
    let mut binary_path_atoms: Vec<String> = Vec::new();
    for &raw in atom_args.iter() {
        match path_argument(PathArgumentArgs { raw, config, repos }) {
            Ok(Some(parsed)) => {
                if let Some(include) = parsed.binary {
                    binary_path_atoms.push(include);
                }
                effective_args.push(parsed.atom);
            }
            Ok(None) => effective_args.push(raw.to_string()),
            Err(code) => return Err(code),
        }
    }
    // Every non-set argument must be a valid package atom before anything
    // else runs (Portage `run_action`, `_emerge/actions.py:4244-4262`):
    // short names get `cat/` spliced in, repos and build-ids are allowed,
    // blockers are not. A bad argument prints two `!!!` lines and exits 1.
    // Existing filesystem paths pass through untouched (Portage's
    // `os.sep`-prefix / `os.lstat` skips); `@sets` validate on their own
    // path (S8). Checked before set expansion, like Portage checks before
    // the depgraph touches any argument.
    for raw in &effective_args {
        if raw.starts_with('@') || raw == "world" || raw == "system" {
            continue;
        }
        if std::path::Path::new(raw).is_absolute() || std::fs::metadata(raw).is_ok() {
            continue;
        }
        if !is_valid_package_atom(raw) {
            eprintln!("!!! '{raw}' is not a valid package atom.");
            eprintln!("!!! Please check ebuild(5) for full details.");
            return Err(ExitCode::from(1));
        }
    }

    for atom_str in &effective_args {
        let token = if atom_str == "world" || atom_str == "system" {
            format!("@{atom_str}")
        } else {
            atom_str.clone()
        };
        let first_new = expanded_atoms.len();
        if token == "@world" || token == "@selected" {
            // `@world` is `@profile` + `@selected` + `@system`, not just the
            // world file. Portage sorts each nested set's atoms.
            // Portage: _sets/__init__.py, depgraph.py
            let nested: &[(&str, Option<&'static str>)] = if token == "@world" {
                &[
                    ("profile", None),
                    ("selected", Some("@selected")),
                    ("system", Some("@system")),
                ]
            } else {
                &[("selected", None)]
            };
            for (name, label) in nested {
                let atoms = expand(name)?.atoms;
                if let Some(label) = label {
                    world_nested.extend(atoms.iter().map(|a| (a.clone(), *label)));
                }
                expanded_from_set.extend(std::iter::repeat_n(true, atoms.len()));
                expanded_atoms.extend(atoms);
            }
        } else if let Some(name) = token.strip_prefix('@') {
            let out = expand(name)?;
            expanded_from_set.extend(std::iter::repeat_n(false, out.atoms.len()));
            expanded_atoms.extend(out.atoms);
            if sets.world_candidate(name) {
                selected_set_args.push(name.to_string());
            }
            set_validation_errors.extend(out.errors);
        } else {
            expanded_from_set.push(false);
            expanded_atoms.push(atom_str.clone());
        }
        let name = token.starts_with('@').then_some(token);
        expanded_set_name.extend(std::iter::repeat_n(name, expanded_atoms.len() - first_new));
    }

    normalize_expanded_atoms(
        &mut expanded_atoms,
        &mut expanded_from_set,
        &mut expanded_set_name,
    );

    // A bare name (`emerge eix`) is qualified against the allow-listed repo
    // tree plus installed packages and, with binary options, the binary index:
    // exactly one match is used silently; zero or several are fatal (exit 1).
    // Portage: lib/portage/dbapi, dep_expand
    let gate = portage_repo::CategoryGate::new(repos, categories, config_root);
    let has_bare = expanded_atoms.iter().any(|a| {
        let deref = a.strip_prefix('*').unwrap_or(a);
        !a.starts_with('@') && !deref.split(':').next().unwrap_or(deref).contains('/')
    });
    let local_binpkg = (binary_options_enabled(opts) && (has_bare || opts.update_if_installed))
        .then(|| local_binary_index(config));
    qualify_bare_names(QualifyBareNamesArgs {
        expanded_atoms: &mut expanded_atoms,
        opts,
        config,
        root,
        repos,
        categories,
        config_root,
        local_binpkg: local_binpkg.as_ref(),
        quiet,
        color,
    })?;

    // `--update-if-installed`: an argument with a candidate but no installed
    // instance is skipped. An atom with no candidate stays, so it still
    // reaches the "no ebuilds to satisfy" error.
    // Portage: _emerge/depgraph.py, _select_files (`update_if_installed`)
    if opts.update_if_installed {
        let installed = portage_repo::all_installed_packages(root);
        let keep: Vec<bool> = expanded_atoms
            .iter()
            .map(|a| {
                let Some(parsed) = parse_atom(a) else {
                    return true;
                };
                atom_installed(a, &parsed, &installed)
                    || !atom_has_visible_candidate(AtomVisibleArgs {
                        atom: &parsed,
                        config,
                        gate: &gate,
                        opts,
                        root,
                        local_binpkg: local_binpkg.as_ref(),
                    })
            })
            .collect();
        let mut it = keep.iter();
        expanded_atoms.retain(|_| *it.next().unwrap_or(&true));
        let mut it = keep.iter();
        expanded_from_set.retain(|_| *it.next().unwrap_or(&true));
        let mut it = keep.iter();
        expanded_set_name.retain(|_| *it.next().unwrap_or(&true));
    }
    // The droppable set members, built after expansion so renames match the
    // resolver's own atom texts.
    let set_args: HashSet<String> = expanded_atoms
        .iter()
        .zip(expanded_from_set.iter())
        .filter(|(_, f)| **f)
        .map(|(a, _)| (*a).clone())
        .collect();

    let argument_sets: HashMap<String, String> = expanded_atoms
        .iter()
        .zip(expanded_set_name.iter())
        .filter_map(|(a, n)| {
            let n = n.as_ref()?;
            // Stored outermost first: `@world @selected`.
            let path = match world_nested.get(a) {
                Some(nested) if n == "@world" => format!("{n} {nested}"),
                _ => n.clone(),
            };
            Some((a.clone(), path))
        })
        .collect();

    for atom_str in &expanded_atoms {
        let Some(atom) = parse_atom(atom_str) else {
            eprintln!("emerge: invalid atom {atom_str:?}");
            return Err(ExitCode::from(1));
        };
        if atom.blocker != Blocker::None {
            eprintln!("emerge: {atom_str:?} is a blocker, not a valid emerge target");
            return Err(ExitCode::from(2));
        }
    }
    Ok(ExpandTargetsOut {
        expanded_atoms,
        selected_set_args,
        set_args,
        argument_sets,
        set_validation_errors,
        binary_path_atoms,
    })
}

/// Applies package moves and drops duplicate atoms, keeping first position.
fn normalize_expanded_atoms(
    expanded_atoms: &mut Vec<String>,
    expanded_from_set: &mut Vec<bool>,
    expanded_set_name: &mut Vec<Option<String>>,
) {
    // `profiles/updates` package moves rewrite each expanded atom before it is
    // resolved or used as a display key (applied in memory on read).
    // Portage: profiles/updates, global-updates
    for atom in expanded_atoms.iter_mut() {
        *atom = portage_repo::apply_updates_to_atom(atom);
    }

    // A package set is an unordered set, and `@world` now folds `@system` in:
    // drop later duplicates, keeping first position (merge order is
    // position-sensitive). An atom given both explicitly and through a set
    // keeps its explicit nature.
    {
        let explicit: HashSet<String> = expanded_atoms
            .iter()
            .zip(expanded_from_set.iter())
            .filter(|(_, f)| !**f)
            .map(|(a, _)| (*a).clone())
            .collect();
        let plain: HashSet<String> = expanded_atoms
            .iter()
            .zip(expanded_set_name.iter())
            .filter(|(_, n)| n.is_none())
            .map(|(a, _)| (*a).clone())
            .collect();
        let mut seen: HashSet<String> = HashSet::new();
        let mut kept_atoms = Vec::with_capacity(expanded_atoms.len());
        let mut kept_flags = Vec::with_capacity(expanded_from_set.len());
        let mut kept_names = Vec::with_capacity(expanded_set_name.len());
        for ((a, f), n) in expanded_atoms
            .drain(..)
            .zip(expanded_from_set.drain(..))
            .zip(expanded_set_name.drain(..))
        {
            if seen.insert(a.clone()) {
                kept_flags.push(f && !explicit.contains(a.as_str()));
                kept_names.push(n.filter(|_| !plain.contains(a.as_str())));
                kept_atoms.push(a);
            }
        }
        *expanded_atoms = kept_atoms;
        *expanded_from_set = kept_flags;
        *expanded_set_name = kept_names;
    }
}

/// Arguments of [`qualify_bare_names`].
struct QualifyBareNamesArgs<'a> {
    expanded_atoms: &'a mut Vec<String>,
    opts: &'a EmergeOpts<'a>,
    config: &'a Config,
    root: &'a Path,
    repos: &'a [RepoConfig],
    categories: &'a portage_repo::Categories,
    config_root: &'a Path,
    local_binpkg: Option<&'a portage_repo::BinaryIndex>,
    quiet: bool,
    color: &'a Colorizer,
}

/// Expands bare package names against the repo, installed and binary pools.
fn qualify_bare_names(args: QualifyBareNamesArgs<'_>) -> Result<(), ExitCode> {
    let QualifyBareNamesArgs {
        expanded_atoms,
        opts,
        config,
        root,
        repos,
        categories,
        config_root,
        local_binpkg,
        quiet,
        color,
    } = args;
    let gate = portage_repo::CategoryGate::new(repos, categories, config_root);
    {
        let mut all_cp = portage_repo::all_cp(repos, &categories.set);
        let installed = portage_repo::all_installed_packages(root);
        all_cp.extend(
            installed
                .iter()
                .map(|p| format!("{}/{}", p.category, p.package)),
        );
        if let Some(index) = local_binpkg {
            all_cp.extend(index.all_cp());
            if opts.getbinpkg || opts.getbinpkgonly {
                all_cp.extend(portage_repo::remote_binary_all_cp(&config.binrepos, root));
            }
        }
        all_cp.sort();
        all_cp.dedup();
        for atom in expanded_atoms.iter_mut() {
            match dep_expand_token(atom, &all_cp) {
                DepExpand::Unchanged => {}
                DepExpand::Qualified(q) => *atom = q,
                DepExpand::Ambiguous(matches) => {
                    if quiet {
                        eprintln!(
                            "\n!!! The short ebuild name \"{atom}\" is ambiguous. Please specify"
                        );
                        eprintln!(
                            "!!! one of the following fully-qualified ebuild names instead:\n"
                        );
                        for cp in &matches {
                            println!("    {}", color.c("INFORM", cp));
                        }
                    } else {
                        render_ambiguous_search_output(
                            SearchContext {
                                repos,
                                root,
                                config,
                                color,
                            },
                            atom,
                            &matches,
                        );
                    }
                    return Err(ExitCode::from(1));
                }
                // A bare name no repo carries is reported like any other missing
                // package: resolution notice, ` for <root>`, similar names.
                // Portage: depgraph.py, _show_unsatisfied_dep
                DepExpand::NoMatch => {
                    show_resolution_header_with_counts(ShowResolutionHeaderWithCountsArgs {
                        opts,
                        backtrack_restarts: 0,
                        backtrack_max: opts.backtrack_max,
                        pretend_abort: opts.pretend,
                        pretend_changes: false,
                        color,
                    });
                    let msg = format!(
                        "there are no ebuilds to satisfy {atom:?}{}.",
                        portage_repo::display_root_suffix()
                    );
                    eprintln!("\nemerge: {msg}");
                    if let Some(extra) = misspell_suggestion_block(
                        &msg,
                        gate,
                        root,
                        opts.misspell_suggestions,
                        SimilarNameDbs {
                            ebuild: true,
                            pkgdir: None,
                            binrepos: &[],
                        },
                    ) {
                        eprint!("{extra}");
                    }
                    eprintln!();
                    return Err(ExitCode::from(1));
                }
            }
        }
    }
    Ok(())
}

/// Make the exact atoms named by binary-package paths eligible as binaries
/// without enabling binary candidates for other packages.
pub(crate) fn enable_binary_path_atoms(opts: &mut EmergeOpts<'_>, atoms: &[String]) {
    if atoms.is_empty() {
        return;
    }
    if !binary_options_enabled(opts) {
        opts.usepkg = true;
        opts.usepkg_include.extend(atoms.iter().cloned());
        if opts.binpkg_respect_use.is_none() {
            opts.binpkg_respect_use = Some(false);
        }
        if opts.binpkg_respect_user_patches.is_none() {
            opts.binpkg_respect_user_patches = Some(false);
        }
        if opts.binpkg_changed_deps_override.is_none() {
            opts.binpkg_changed_deps_override = Some(false);
        }
    } else if !opts.usepkg_include.is_empty() {
        opts.usepkg_include.extend(atoms.iter().cloned());
    }
}

/// Whether any binary option makes binary candidates eligible.
fn binary_options_enabled(opts: &EmergeOpts<'_>) -> bool {
    opts.usepkg || opts.usepkgonly || opts.getbinpkg || opts.getbinpkgonly
}

/// The local `$PKGDIR` binary index for argument expansion. The `Packages`
/// index is used when present, else the directory scan fills it.
fn local_binary_index(config: &Config) -> portage_repo::BinaryIndex {
    let pkgdir = Path::new(&config.pkgdir);
    let parsed = portage_repo::BinaryIndex::from_pkgdir(pkgdir);
    if !parsed.is_empty() {
        return parsed;
    }
    portage_repo::BinaryIndex::from_entries(local_binpkg_entries(config))
}

/// `$PKGDIR` binary records after the local scan, matching what the resolver
/// will read.
fn local_binpkg_entries(config: &Config) -> Vec<HashMap<String, String>> {
    if let Some(entries) = &config.scanned_binpkgs {
        return entries.clone();
    }
    let pkgdir = Path::new(&config.pkgdir);
    crate::binpkg::populate_local_pkgdir(
        pkgdir,
        pkgdir_index_trusted(config),
        pkgdir_gpkg_only(config),
    )
    .unwrap_or_default()
}

/// A command-line path argument resolved to the atom the resolver accepts.
struct PathArgument {
    atom: String,
    /// Plain-cpv atom enabled in the binary options when this is a binary path.
    binary: Option<String>,
}

/// Arguments of [`path_argument`].
struct PathArgumentArgs<'a> {
    raw: &'a str,
    config: &'a Config,
    repos: &'a [RepoConfig],
}

/// Portage's path-argument arms in `_select_files`: binary package paths and
/// ebuild file paths become exact-atom arguments.
// Portage: _emerge/depgraph.py, _select_files
fn path_argument(args: PathArgumentArgs<'_>) -> Result<Option<PathArgument>, ExitCode> {
    let PathArgumentArgs { raw, config, repos } = args;
    if [".gpkg.tar", ".tbz2", ".xpak"]
        .iter()
        .any(|ext| raw.ends_with(ext))
    {
        return binary_path_argument(raw, config).map(Some);
    }
    if raw.ends_with(".ebuild") {
        return ebuild_path_argument(raw, repos).map(Some);
    }
    Ok(None)
}

/// Resolve a binary-package path argument to its exact atom, verifying the
/// file belongs to the local `$PKGDIR` index.
fn binary_path_argument(raw: &str, config: &Config) -> Result<PathArgument, ExitCode> {
    let pkgdir = Path::new(&config.pkgdir);
    let path = if Path::new(raw).exists() {
        PathBuf::from(raw)
    } else {
        let all = pkgdir.join("All").join(raw);
        let direct = pkgdir.join(raw);
        if all.exists() {
            all
        } else if direct.exists() {
            direct
        } else {
            eprintln!("\n\n!!! Binary package '{raw}' does not exist.");
            eprintln!("!!! Please ensure the binpkg exists as specified.\n");
            return Err(ExitCode::from(1));
        }
    };
    let target = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
    let entries = local_binpkg_entries(config);
    let record = entries.iter().find(|entry| {
        let Some(rel) = entry.get("PATH").filter(|p| !p.is_empty()) else {
            return false;
        };
        let full = pkgdir.join(rel);
        std::fs::canonicalize(&full).unwrap_or(full) == target
    });
    let Some(record) = record else {
        eprintln!(
            "\n*** You need to adjust PKGDIR to emerge this package: {}\n",
            target.display()
        );
        return Err(ExitCode::from(1));
    };
    let Some(cpv) = record.get("CPV").filter(|c| !c.is_empty()) else {
        eprintln!(
            "\n*** Package is missing CATEGORY metadata: {}.\n",
            target.display()
        );
        return Err(ExitCode::from(1));
    };
    let plain = format!("={cpv}");
    let multi_instance = path
        .strip_prefix(pkgdir)
        .is_ok_and(|rel| rel.components().count() == 3);
    let build_id = record.get("BUILD_ID").filter(|id| !id.is_empty());
    let atom = match (multi_instance, build_id) {
        (true, Some(id)) => format!("={cpv}-{id}"),
        _ => plain.clone(),
    };
    Ok(PathArgument {
        atom,
        binary: Some(plain),
    })
}

/// Resolve an ebuild file path argument to an exact repo-qualified atom,
/// checking the file sits in a configured repository.
// Portage: _emerge/depgraph.py, _select_files
fn ebuild_path_argument(raw: &str, repos: &[RepoConfig]) -> Result<PathArgument, ExitCode> {
    let layout_error = || {
        eprintln!(
            "\n\n!!! '{raw}' is not in a valid ebuild repository hierarchy or does not exist"
        );
        ExitCode::from(1)
    };
    let abs = std::path::absolute(raw).unwrap_or_else(|_| PathBuf::from(raw));
    let Some(file_name) = abs.file_name().and_then(|n| n.to_str()) else {
        return Err(layout_error());
    };
    let Some(pf) = file_name.strip_suffix(".ebuild") else {
        return Err(layout_error());
    };
    let pkg_dir = abs.parent().unwrap_or(Path::new(""));
    let Some((package, _)) = portage_repo::split_pf(pf) else {
        return Err(layout_error());
    };
    let Some(category) = pkg_dir
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
    else {
        return Err(layout_error());
    };
    if !is_valid_package_atom(&format!("{category}/{package}"))
        || !is_valid_package_atom(&format!("={category}/{pf}"))
    {
        return Err(layout_error());
    }
    let target = std::fs::canonicalize(&abs).ok();
    let mut any_configured = false;
    let mut matching_repo = None;
    for repo in repos {
        let candidate = repo.location.join(category).join(&package).join(file_name);
        if !candidate.is_file() {
            continue;
        }
        any_configured = true;
        if target.is_some() && std::fs::canonicalize(&candidate).ok() == target {
            matching_repo = Some(repo);
            break;
        }
    }
    let Some(repo) = matching_repo else {
        if any_configured {
            eprintln!("\n*** You need to adjust repos.conf to emerge this package.\n");
            return Err(ExitCode::from(1));
        }
        return Err(layout_error());
    };
    Ok(PathArgument {
        atom: format!("={category}/{pf}::{}", repo.name),
        binary: None,
    })
}

/// Arguments of [`atom_has_visible_candidate`].
struct AtomVisibleArgs<'a> {
    atom: &'a Atom,
    config: &'a Config,
    gate: &'a portage_repo::CategoryGate<'a>,
    opts: &'a EmergeOpts<'a>,
    root: &'a Path,
    local_binpkg: Option<&'a portage_repo::BinaryIndex>,
}

/// Whether `atom` has a visible candidate in the databases eligible for this
/// run, as Portage's package selection sees it before `--update-if-installed`.
fn atom_has_visible_candidate(args: AtomVisibleArgs<'_>) -> bool {
    let AtomVisibleArgs {
        atom,
        config,
        gate,
        opts,
        root,
        local_binpkg,
    } = args;
    let matches = |c: &portage_repo::Candidate| {
        portage_repo::is_visible(c, &atom.category, &atom.package, config)
            && portage_dep::match_atom_matches_candidate(
                atom,
                &c.match_str(&atom.category, &atom.package),
                c.build_id.as_deref(),
            )
    };
    if !opts.usepkgonly
        && !opts.getbinpkgonly
        && gate
            .repo_candidates(&atom.category, &atom.package)
            .is_ok_and(|cs| cs.iter().any(matches))
    {
        return true;
    }
    if !binary_options_enabled(opts) {
        return false;
    }
    let Some(index) = local_binpkg else {
        return false;
    };
    if portage_repo::list_binary_candidates(index, &atom.category, &atom.package)
        .iter()
        .any(matches)
    {
        return true;
    }
    (opts.getbinpkg || opts.getbinpkgonly)
        && portage_repo::list_remote_binary_candidates(
            &config.binrepos,
            root,
            index,
            &atom.category,
            &atom.package,
        )
        .iter()
        .any(matches)
}

/// Whether any installed instance satisfies `atom`'s package, version and
/// slot (USE deps are not evaluated).
fn atom_installed(
    atom_str: &str,
    atom: &portage_dep::Atom,
    installed: &[portage_repo::InstalledPackage],
) -> bool {
    let bare = atom_str
        .split(['[', ':'])
        .next()
        .unwrap_or(atom_str)
        .to_string();
    installed.iter().any(|p| {
        p.category == atom.category
            && p.package == atom.package
            && atom.slot.as_ref().is_none_or(|s| *s == p.slot)
            && match_from_list(&bare, &[p.cpv().as_str()]).is_some_and(|m| !m.is_empty())
    })
}
