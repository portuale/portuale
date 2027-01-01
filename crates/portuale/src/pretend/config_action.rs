//! `emerge --config`.

use crate::portage_lock::BuildDirLock;
use crate::pretend::*;

/// Arguments of [`run_config_action`].
pub(crate) struct RunConfigActionArgs<'a> {
    pub(crate) atom_args: &'a [&'a str],
    pub(crate) root: &'a Path,
    pub(crate) shell: ebuild_phases::ShellBackend,
    pub(crate) debug: bool,
    pub(crate) ask: bool,
    pub(crate) color: &'a Colorizer,
}

/// Portage's `_emerge/actions.py::action_config` (`emerge --config <atom>`):
/// run `pkg_config` for a single installed package. Exactly one atom,
/// matched against the vdb the same way `--unmerge` matches. Zero matches
/// print `No packages found.` (exit 0); more than one lists them (exit 1);
/// exactly one runs `pkg_config` from that version's own vdb-stored
/// environment, then a best-effort builddir clean on success.
/// Portage: actions.py, action_config
///
/// `--ask` shows the numbered menu and the `Ready to configure?` confirm.
/// Cuts: `elog` processing.
pub(crate) fn run_config_action(args: RunConfigActionArgs<'_>) -> ExitCode {
    let RunConfigActionArgs {
        atom_args,
        root,
        shell,
        debug,
        ask,
        color,
    } = args;
    if atom_args.len() != 1 {
        // Stdout, with the string's own trailing newline plus `print`'s.
        // Portage: actions.py, action_config
        println!(
            "{}",
            color.c(
                "red",
                "!!! config can only take a single package atom at this time\n"
            )
        );
        return ExitCode::from(1);
    }
    let raw = atom_args[0];

    let matches: Vec<(String, String, String)> = if !raw.contains('/') {
        let all_cp: Vec<String> = installed_cp_versions(root)
            .iter()
            .map(|(c, p, _, _)| format!("{c}/{p}"))
            .collect();
        match dep_expand_token(raw, &all_cp) {
            DepExpand::Qualified(q) => installed_atom_matches(root, &q),
            DepExpand::Ambiguous(names) => {
                eprintln!("\n!!! The short package name \"{raw}\" is ambiguous. Please specify");
                eprintln!("!!! one of the following fully-qualified package names instead:\n");
                for n in names {
                    println!("    {n}");
                }
                return ExitCode::from(1);
            }
            DepExpand::NoMatch | DepExpand::Unchanged => Vec::new(),
        }
    } else {
        if parse_atom(raw).is_none() {
            eprintln!("!!! '{raw}' is not a valid package atom.");
            eprintln!("!!! Please check ebuild(5) for full details.");
            eprintln!("!!! (Did you specify a version but forget to prefix with '='?)");
            return ExitCode::from(1);
        }
        installed_atom_matches(root, raw)
    };

    println!();
    if matches.is_empty() {
        println!("No packages found.\n");
        return ExitCode::SUCCESS;
    }
    let mut sorted_matches = matches.clone();
    sorted_matches.sort_by(|a, b| {
        format!("{}/{}-{}", a.0, a.1, a.2).cmp(&format!("{}/{}-{}", b.0, b.1, b.2))
    });
    let chosen: &(String, String, String) = if sorted_matches.len() > 1 {
        if !ask {
            // Without `--ask`, list the matches and bail.
            println!("The following packages available:");
            for (c, p, v) in &sorted_matches {
                println!("* {c}/{p}-{v}");
            }
            println!("\nPlease use a specific atom or the --ask option.");
            return ExitCode::from(1);
        }
        // Numbered menu + `X) Cancel` (`X` -> exit `128 + SIGINT`).
        println!("Please select a package to configure:");
        for (idx, (c, p, v)) in sorted_matches.iter().enumerate() {
            println!("{}) {c}/{p}-{v}", idx + 1);
        }
        println!("X) Cancel");
        match ask_select(sorted_matches.len()) {
            Some(i) => &sorted_matches[i],
            None => return ExitCode::from(130),
        }
    } else {
        &sorted_matches[0]
    };

    let (category, package, version) = chosen;
    let pf = format!("{package}-{version}");
    println!();
    if ask {
        if !ask_confirm(color, &format!("Ready to configure {category}/{pf}?")) {
            return ExitCode::from(130);
        }
    } else {
        println!("Configuring pkg...");
    }
    println!();

    let portage_tmpdir = portage_repo::portage_tmpdir_from_env();
    let options = ebuild_merge::MergeOptions::from_env(shell, debug);
    let scratch = portage_tmpdir.join("portage").join("_config_src");
    let builddir = portage_tmpdir.join("portage").join(category).join(&pf);
    // `config` leaves files in the directory this removes below.
    let _builddir_lock = match BuildDirLock::acquire(&builddir) {
        Ok(lock) => lock,
        Err(e) => {
            eprintln!("emerge: {e}");
            return ExitCode::from(1);
        }
    };
    let rc = match ebuild_merge::run_vdb_saved_env_phase(ebuild_merge::RunVdbSavedEnvPhaseArgs {
        root,
        category,
        package,
        pf: &pf,
        phase: "config",
        scratch_dir: &scratch,
        portage_tmpdir: &portage_tmpdir,
        options: &options,
        replaced_by_version: None,
    }) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("emerge: {e}");
            return ExitCode::from(1);
        }
    };
    // Drop the per-package builddir on success.
    if rc == 0 {
        let _ = std::fs::remove_dir_all(&builddir);
    }
    println!();
    if rc == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(rc.clamp(0, 255) as u8)
    }
}

/// Installed versions whose `cat/pkg` and slot match `atom_str`.
fn installed_atom_matches(root: &Path, atom_str: &str) -> Vec<(String, String, String)> {
    let Some(atom) = parse_atom(atom_str) else {
        return Vec::new();
    };
    portage_repo::installed_candidates(root, &atom.category, &atom.package)
        .into_iter()
        .filter(|(version, slot, sub_slot)| {
            let cs = format!(
                // match-str-ok: partial form (no ::repo) built from a record's or tuple's version/slot fields; match_str would add the repo
                "{}/{}-{version}:{slot}/{sub_slot}",
                atom.category, atom.package
            );
            match_from_list(atom_str, &[cs.as_str()]).is_some_and(|m| !m.is_empty())
        })
        .map(|(version, _slot, _sub)| (atom.category.clone(), atom.package.clone(), version))
        .collect()
}

/// The databases Portage's similar-name search and `cp_exists` check read besides the
/// installed one: the ebuild db unless `--usepkgonly` (any value) drops it, and the binary
/// db under `--usepkg`.
// Portage: depgraph.py, _show_unsatisfied_dep (`dbs`)
#[derive(Clone, Copy)]
pub(crate) struct SimilarNameDbs<'a> {
    pub(crate) ebuild: bool,
    pub(crate) pkgdir: Option<&'a Path>,
    /// The binrepos read under `--getbinpkg`; empty otherwise.
    pub(crate) binrepos: &'a [portage_profile::BinRepo],
}

/// `--misspell-suggestions` (default on): when `resolve_pretend_graph`
/// aborts a top-level atom whose `cat/pkg` genuinely doesn't exist in any
/// repo, print close `cat/pkg` matches. Returns the block to append to the
/// already-printed `emerge: <message>`, or `None` when it doesn't apply.
// Portage: portage/dbapi/_similar_name_search.py (`similar_name_search`),
// called from depgraph.py `_show_unsatisfied_dep` and actions.py
pub(crate) fn misspell_suggestion_block(
    message: &str,
    gate: portage_repo::CategoryGate<'_>,
    root: &Path,
    enabled: bool,
    dbs: SimilarNameDbs<'_>,
) -> Option<String> {
    if !enabled {
        return None;
    }
    // The message's first line quotes the atom; pull it back out.
    let first = message.lines().next()?;
    let rest = first
        .strip_prefix("there are no ebuilds to satisfy \"")
        .or_else(|| first.strip_prefix("there are no binary packages to satisfy \""))?;
    // The line may carry ` for <root>/` after the quoted atom (a `ROOT`
    // other than the running root), so cut at the closing quote.
    let atom_str = rest.split_once('"')?.0;
    if !atom_str.contains('/') && !atom_str.is_empty() {
        return bare_name_suggestion_block(atom_str, gate.repos, &gate.categories.set, root, dbs);
    }
    let atom = parse_atom(atom_str)?;
    let binary = dbs.pkgdir.map(|pkgdir| {
        let mut cps = portage_repo::BinaryIndex::from_pkgdir(pkgdir).all_cp();
        cps.extend(portage_repo::remote_binary_all_cp(dbs.binrepos, root));
        cps
    });
    let target = format!("{}/{}", atom.category, atom.package);
    // Only when no database that is read has the `cat/pkg` (`cp_exists`): an installed
    // one reports no similar-names block (the S0-backed `360-gone-pv` capture).
    // Portage: depgraph.py, _show_unsatisfied_dep. The ebuild half reads the
    // allow-listed tree silently: the walk already fired the `!!!` for a cp
    // the miss names, and this display gate must not re-print it.
    let ebuild_has = dbs.ebuild && gate.has_ebuilds(&atom.category, &atom.package);
    let installed_has =
        !portage_repo::installed_candidates(root, &atom.category, &atom.package).is_empty();
    let binary_has = binary.as_ref().is_some_and(|cps| cps.contains(&target));
    if ebuild_has || installed_has || binary_has {
        return None;
    }
    let mut orig_cp_map: std::collections::BTreeMap<String, Vec<String>> = Default::default();
    for cp in portage_repo::all_installed_packages(root)
        .iter()
        .map(|p| format!("{}/{}", p.category, p.package))
        .chain(
            dbs.ebuild
                .then(|| portage_repo::all_cp(gate.repos, &gate.categories.set))
                .into_iter()
                .flatten(),
        )
        .chain(binary.into_iter().flatten())
    {
        // `all_cp.discard(atom.cp)`: the exact-case target goes before the
        // lowercase map is built.
        // Portage: portage/dbapi/_similar_name_search.py
        if cp == target {
            continue;
        }
        // The candidate pool is a set in Portage: the same `cat/pkg` may
        // arrive from the installed db, the ebuild repos and the binhosts,
        // but suggests only once.
        let owners = orig_cp_map.entry(cp.to_lowercase()).or_default();
        if !owners.contains(&cp) {
            owners.push(cp);
        }
    }
    let matches = qualified_suggestion_matches(&target.to_lowercase(), &orig_cp_map);
    let tail = match matches.len() {
        0 => " nothing similar found.".to_string(),
        1 => format!("\nemerge: Maybe you meant {}?", matches[0]),
        _ => format!(
            "\nemerge: Maybe you meant any of these: {}?",
            matches.join(", ")
        ),
    };
    Some(format!("\n\nemerge: searching for similar names...{tail}"))
}

/// Portage `similar_name_search` over an already-built lowercase map
/// (`orig_cp_map`: lowered `cat/pkg` -> original-case owners): the close
/// matches of the lowered target, mapped back to original case in map
/// order. Unit tests pin Portage's exact winners on small oracle sets.
/// Portage: portage/dbapi/_similar_name_search.py
fn qualified_suggestion_matches(
    target_lower: &str,
    orig_cp_map: &std::collections::BTreeMap<String, Vec<String>>,
) -> Vec<String> {
    let lowered: Vec<String> = orig_cp_map.keys().cloned().collect();
    let mut matches: Vec<String> = Vec::new();
    for m in difflib::get_close_matches(target_lower, &lowered, 3, 0.6) {
        matches.extend(orig_cp_map[m.as_str()].iter().cloned());
    }
    matches
}

/// Portage's bare-name `similar_name_search` over an already-built lowercase
/// map: the close package names, each expanded to every original-case
/// `cat/pkg` carrying it. Unit tests pin Portage's exact winners on small
/// oracle sets.
// Portage: portage/dbapi/_similar_name_search.py
fn bare_name_matches(
    name: &str,
    orig_by_lower: &std::collections::BTreeMap<String, Vec<String>>,
) -> Vec<String> {
    let pkg = name.to_lowercase();
    let mut pkg_to_cp: std::collections::BTreeMap<String, Vec<String>> = Default::default();
    for (lower, owners) in orig_by_lower {
        let other = lower.split_once('/').map_or(lower.as_str(), |(_, p)| p);
        if other == pkg
            && owners
                .iter()
                .all(|o| o.split_once('/').map_or(o.as_str(), |(_, p)| p) == name)
        {
            continue;
        }
        pkg_to_cp
            .entry(other.to_string())
            .or_default()
            .extend(owners.iter().cloned());
    }
    let names: Vec<String> = pkg_to_cp.keys().cloned().collect();
    difflib::get_close_matches(&pkg, &names, 3, 0.6)
        .iter()
        .flat_map(|m| pkg_to_cp[m].clone())
        .collect()
}

/// The bare-name branch of `similar_name_search` (`cat == "null"`): the
/// close matches are package names, each expanded to every `cat/pkg` that
/// carries it. A name equal to the typed one is dropped only when every
/// original-case owner is case-identical to it (a pair differing solely by
/// case, like `cat/foo` + `cat/Foo` for `foo`, is kept).
// Portage: dbapi/_similar_name_search.py
fn bare_name_suggestion_block(
    name: &str,
    repos: &[portage_repo::RepoConfig],
    categories: &std::collections::BTreeSet<String>,
    root: &Path,
    dbs: SimilarNameDbs<'_>,
) -> Option<String> {
    let mut all_cp: std::collections::BTreeSet<String> = portage_repo::all_installed_packages(root)
        .iter()
        .map(|p| format!("{}/{}", p.category, p.package))
        .collect();
    if dbs.ebuild {
        all_cp.extend(portage_repo::all_cp(repos, categories));
    }
    // Group by lowered `cat/pkg` first: a lowered package name equal to the
    // typed one is dropped only when every original-case owner is
    // case-identical to it, i.e. the pair differs solely by case.
    // Portage: dbapi/_similar_name_search.py (the `identical` loop).
    let mut orig_by_lower: std::collections::BTreeMap<String, Vec<String>> = Default::default();
    for cp in all_cp {
        // Same set semantics as the qualified branch: one owner per
        // original-case spelling.
        let owners = orig_by_lower.entry(cp.to_lowercase()).or_default();
        if !owners.contains(&cp) {
            owners.push(cp);
        }
    }
    let matches = bare_name_matches(name, &orig_by_lower);
    let tail = match matches.len() {
        0 => " nothing similar found.".to_string(),
        1 => format!("\nemerge: Maybe you meant {}?", matches[0]),
        _ => format!(
            "\nemerge: Maybe you meant any of these: {}?",
            matches.join(", ")
        ),
    };
    Some(format!("\n\nemerge: searching for similar names...{tail}"))
}

#[cfg(test)]
mod similar_name_tests {
    use super::*;
    use std::collections::BTreeMap;

    fn lower_map(cps: &[&str]) -> BTreeMap<String, Vec<String>> {
        // Sorted like the production path, which iterates a BTreeSet.
        let mut sorted: Vec<&str> = cps.to_vec();
        sorted.sort_unstable();
        let mut m: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for cp in sorted {
            m.entry(cp.to_lowercase()).or_default().push(cp.to_string());
        }
        m
    }

    /// The qualified branch matches case-insensitively like Portage
    /// (`similar_name_search` lowercases every candidate and maps the winners back to original case), so
    /// `app-misc/Cor` competes as `app-misc/cor` but prints as `app-misc/Cor`.
    /// Oracle: host Portage 3.0.83 over the fixture+s511 candidate set
    /// (`python3` probe of `dbapi/_similar_name_search.py`).
    #[test]
    fn qualified_branch_matches_lowercased_and_restores_case() {
        let map = lower_map(&[
            "app-misc/E",
            "app-misc/foo",
            "app-misc/Cor",
            "app-misc/soreqb",
            "app-misc/bar",
            "app-misc/baz",
        ]);
        assert_eq!(
            qualified_suggestion_matches("app-misc/zznope1", &map),
            vec!["app-misc/E", "app-misc/foo", "app-misc/Cor"],
        );
    }

    /// The bare-name branch expands a near package name to its owners.
    /// Oracle: same probe (`Atom('null/soreqa')` -> `['app-misc/soreqb']`).
    #[test]
    fn bare_branch_expands_a_near_package_name() {
        let map = lower_map(&["app-misc/soreqb", "app-misc/bar"]);
        assert_eq!(bare_name_matches("soreqa", &map), vec!["app-misc/soreqb"],);
    }

    /// A name equal to the typed one is dropped only when every owner is
    /// case-identical to it; a pair differing solely by case is kept.
    /// Oracle: same probe (`Atom('null/foo')` over `cat/foo`+`cat/Foo` keeps
    /// both; over `cat/foo` alone drops it). Portage expands the kept pair
    /// in set order; portuale's map order is deterministic.
    #[test]
    fn bare_branch_keeps_a_pair_differing_only_by_case() {
        let map = lower_map(&["cat/foo", "cat/Foo"]);
        assert_eq!(bare_name_matches("foo", &map), vec!["cat/Foo", "cat/foo"],);
        let single = lower_map(&["cat/foo"]);
        assert!(bare_name_matches("foo", &single).is_empty());
    }
}
