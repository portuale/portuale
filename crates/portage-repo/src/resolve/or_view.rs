//! The package set a `||` choice is judged against.

use crate::*;

/// One package of the post-merge set.
struct SetMember {
    version: String,
    slot: String,
    sub_slot: String,
    repo: String,
    /// A merge node's `(enabled USE, IUSE)`; `None` for an installed package
    /// (its vdb record holds them).
    use_state: Option<(HashSet<String>, HashSet<String>)>,
}

/// What the package tracker holds once the walk is done: the graph nodes plus
/// the installed packages no merge-bound node replaces.
// Portage: package_tracker.py, PackageTracker.match
pub(crate) struct PostMergeSet {
    root: PathBuf,
    nodes: HashMap<(String, String), Vec<SetMember>>,
    /// `(slot, version)` pairs of the merge-bound nodes, per package.
    replacing: HashMap<(String, String), Vec<(String, String)>>,
}

impl PostMergeSet {
    /// The set of one pass: `entries` are its graph nodes, `root` its installed packages.
    pub(crate) fn build(root: &Path, entries: &[GraphEntry]) -> Self {
        let mut nodes: HashMap<(String, String), Vec<SetMember>> = HashMap::new();
        let mut replacing: HashMap<(String, String), Vec<(String, String)>> = HashMap::new();
        for e in entries {
            let cp = (e.category.clone(), e.package.clone());
            let slot = e.slot.clone().unwrap_or_else(|| "0".to_string());
            let member = if let Some(version) = merge_bound_version(&e.outcome) {
                replacing
                    .entry(cp.clone())
                    .or_default()
                    .push((slot.clone(), version.clone()));
                SetMember {
                    version: version.clone(),
                    slot,
                    sub_slot: e.sub_slot.clone().unwrap_or_else(|| "0".to_string()),
                    repo: e.repo_name.clone().unwrap_or_default(),
                    use_state: Some((
                        e.use_flags_display
                            .iter()
                            .filter(|(_, on)| *on)
                            .map(|(f, _)| f.clone())
                            .collect(),
                        e.use_flags_display.iter().map(|(f, _)| f.clone()).collect(),
                    )),
                }
            } else if let PretendOutcome::AlreadyInstalled { version } = &e.outcome {
                let held = installed_refs(root, &e.category, &e.package)
                    .into_iter()
                    .find(|r| &r.version == version);
                SetMember {
                    version: version.clone(),
                    slot: held.as_ref().map_or(slot, |r| r.slot.clone()),
                    sub_slot: held.as_ref().map_or_else(
                        || e.sub_slot.clone().unwrap_or_else(|| "0".to_string()),
                        |r| r.sub_slot.clone(),
                    ),
                    repo: held.map(|r| r.repo).unwrap_or_default(),
                    use_state: None,
                }
            } else {
                continue;
            };
            nodes.entry(cp).or_default().push(member);
        }
        Self {
            root: root.to_path_buf(),
            nodes,
            replacing,
        }
    }

    /// The nodes of `category/package`, then the installed packages nothing replaces:
    /// a node replaces an installed package of its slot or of its version.
    fn members(&self, category: &str, package: &str) -> Vec<SetMember> {
        let cp = (category.to_string(), package.to_string());
        let mut out: Vec<SetMember> = Vec::new();
        for n in self.nodes.get(&cp).into_iter().flatten() {
            out.push(SetMember {
                version: n.version.clone(),
                slot: n.slot.clone(),
                sub_slot: n.sub_slot.clone(),
                repo: n.repo.clone(),
                use_state: n.use_state.clone(),
            });
        }
        let replacing = self.replacing.get(&cp).map_or(&[][..], Vec::as_slice);
        for r in installed_refs(&self.root, category, package) {
            let replaced = replacing
                .iter()
                .any(|(slot, version)| *slot == r.slot || *version == r.version);
            let listed = out
                .iter()
                .any(|m| m.version == r.version && m.slot == r.slot);
            if !replaced && !listed {
                out.push(SetMember {
                    version: r.version,
                    slot: r.slot,
                    sub_slot: r.sub_slot,
                    repo: r.repo,
                    use_state: None,
                });
            }
        }
        out
    }

    /// The members of `category/package` that `atom_str` matches, USE deps ignored.
    fn matching(&self, category: &str, package: &str, atom_str: &str) -> Vec<SetMember> {
        let members = self.members(category, package);
        let strs: Vec<String> = members
            .iter()
            .map(|m| {
                format!(
                    // match-str-ok: post-merge set member (node or surviving vdb row), not a Candidate
                    "{category}/{package}-{}:{}/{}::{}",
                    m.version, m.slot, m.sub_slot, m.repo
                )
            })
            .collect();
        let refs: Vec<&str> = strs.iter().map(String::as_str).collect();
        let Some(matched) = portage_dep::match_from_list(portage_dep::without_use(atom_str), &refs)
        else {
            return Vec::new();
        };
        members
            .into_iter()
            .zip(strs.iter())
            .filter(|(_, s)| matched.contains(&s.as_str()))
            .map(|(m, _)| m)
            .collect()
    }

    /// Whether any member of the set matches the atom (a blocker always does).
    pub(crate) fn matches(&self, atom_str: &str) -> bool {
        let Some(atom) = parse_dep_atom(atom_str, "or_view") else {
            return false;
        };
        atom.blocker != portage_dep::Blocker::None
            || !self
                .matching(&atom.category, &atom.package, atom_str)
                .is_empty()
    }

    /// Whether a member matching the atom also satisfies its `[use]` deps: a merge
    /// node with its own USE, an installed package with its vdb USE.
    // Portage: dep_check.py, dep_zapdeps (avail_pkg_use, 492-495)
    pub(crate) fn use_matches(&self, atom_str: &str, config: &portage_profile::Config) -> bool {
        let Some(atom) = parse_dep_atom(atom_str, "or_view") else {
            return false;
        };
        let use_deps = atom.use_deps.clone().unwrap_or_default();
        self.matching(&atom.category, &atom.package, atom_str)
            .into_iter()
            .any(|m| {
                let (enabled, iuse) = m.use_state.unwrap_or_else(|| {
                    let (mut iuse, enabled) = installed_pkg_iuse_and_use(
                        &self.root,
                        &atom.category,
                        &atom.package,
                        &m.version,
                    );
                    iuse.extend(config.iuse_effective.iter().cloned());
                    (enabled, iuse)
                });
                !portage_dep::use_deps_violated(&use_deps, &HashSet::new(), &enabled, &iuse)
            })
    }

    /// Whether the set holds any version of the atom's package.
    pub(crate) fn has_cp(&self, atom_str: &str) -> bool {
        parse_dep_atom(atom_str, "or_view")
            .is_some_and(|a| !self.members(&a.category, &a.package).is_empty())
    }

    /// Whether a graph node (not a surviving installed package) matches the atom.
    pub(crate) fn node_matches(&self, atom_str: &str) -> bool {
        let Some(atom) = parse_dep_atom(atom_str, "or_view") else {
            return false;
        };
        let Some(nodes) = self
            .nodes
            .get(&(atom.category.clone(), atom.package.clone()))
        else {
            return false;
        };
        let strs: Vec<String> = nodes
            .iter()
            .map(|m| {
                format!(
                    // match-str-ok: post-merge graph node, not a Candidate
                    "{}/{}-{}:{}/{}::{}",
                    atom.category, atom.package, m.version, m.slot, m.sub_slot, m.repo
                )
            })
            .collect();
        let refs: Vec<&str> = strs.iter().map(String::as_str).collect();
        portage_dep::match_from_list(portage_dep::without_use(atom_str), &refs)
            .is_some_and(|m| !m.is_empty())
    }

    /// The highest member matching the atom, as `(version, slot)`.
    pub(crate) fn best_matching(&self, atom_str: &str) -> Option<(String, String)> {
        let atom = parse_dep_atom(atom_str, "or_view")?;
        self.matching(&atom.category, &atom.package, atom_str)
            .into_iter()
            .max_by(|a, b| vercmp_ordering(&a.version, &b.version))
            .map(|m| (m.version, m.slot))
    }

    /// The highest version any member holds in `slot` of `category/package`.
    pub(crate) fn highest_in_slot(
        &self,
        category: &str,
        package: &str,
        slot: &str,
    ) -> Option<String> {
        self.members(category, package)
            .into_iter()
            .filter(|m| m.slot == slot)
            .map(|m| m.version)
            .max_by(|a, b| vercmp_ordering(a, b))
    }
}

/// The view a `||` choice is made in. `Normal` is the walk's own (the tree and the
/// vdb as they are); `PostMerge` is the package set after the merge.
// Portage: depgraph.py, _filtered_trees / _graph_trees
#[derive(Clone, Copy)]
pub(crate) enum OrView<'a> {
    Normal,
    PostMerge(&'a PostMergeSet),
}

/// What a view's probes read besides the set: the tree gate, the vdb root and the config.
#[derive(Clone, Copy)]
pub(crate) struct OrProbe<'a> {
    pub(crate) gate: CategoryGate<'a>,
    pub(crate) root: &'a Path,
    pub(crate) config: &'a portage_profile::Config,
    pub(crate) update: bool,
}

/// What the `||` availability probe counts as installable: ebuilds unless
/// `--usepkgonly`, and binaries under `--usepkg`/`--usepkgonly`.
#[derive(Clone, Copy, Default)]
pub(crate) struct OrBinaries<'a> {
    pub(crate) usepkg: bool,
    pub(crate) usepkgonly: bool,
    pub(crate) getbinpkg: bool,
    pub(crate) local_binpkg: Option<&'a BinaryIndex>,
}

impl<'a> ResolveCtx<'a> {
    /// The binary availability the walk's `||` choices see.
    pub(crate) fn or_binaries(&self) -> OrBinaries<'_> {
        OrBinaries {
            usepkg: self.usepkg,
            usepkgonly: self.usepkgonly,
            getbinpkg: self.getbinpkg,
            local_binpkg: Some(self.local_binpkg.as_ref()),
        }
    }
}

/// Whether `atom_str` has a visible candidate in the run's binary pool.
// Portage: depgraph.py, _dep_check_composite_db (the binary db half)
fn binary_atom_satisfiable(
    probe: OrProbe<'_>,
    binaries: OrBinaries<'_>,
    atom_str: &str,
    extra: &[String],
) -> bool {
    if !(binaries.usepkg || binaries.usepkgonly) {
        return false;
    }
    let Some(index) = binaries.local_binpkg else {
        return false;
    };
    let Some(atom) = parse_dep_atom(atom_str, "or_view") else {
        return false;
    };
    let mut candidates = list_binary_candidates(index, &atom.category, &atom.package);
    if binaries.getbinpkg {
        candidates.extend(list_remote_binary_candidates(
            &probe.config.binrepos,
            probe.root,
            index,
            &atom.category,
            &atom.package,
        ));
    }
    let visible: Vec<&Candidate> = candidates
        .iter()
        .filter(|c| is_visible(c, &atom.category, &atom.package, probe.config))
        .collect();
    if visible.is_empty() {
        return false;
    }
    let strs: Vec<String> = visible
        .iter()
        .map(|c| c.match_str(&atom.category, &atom.package))
        .collect();
    let refs: Vec<&str> = strs.iter().map(String::as_str).collect();
    let Some(matched) = portage_dep::match_from_list(atom_str, &refs) else {
        return false;
    };
    matched
        .iter()
        .any(|m| extra.iter().all(|c| extra_constraint_admits(c, m)))
}

/// Whether the installed entry matches the atom and is available to `||`
/// preference: Portage's composite db reads the vardb too. Under `--update`
/// a masked installed entry needs an equivalent visible tree ebuild.
// Portage: depgraph.py, _dep_check_composite_db._visible
fn installed_atom_available(probe: OrProbe<'_>, atom_str: &str, extra: &[String]) -> bool {
    let Some(atom) = parse_dep_atom(atom_str, "or_view") else {
        return false;
    };
    let Some(version) = best_installed_matching(probe.root, atom_str, probe.config) else {
        return false;
    };
    let Some((_, slot, sub_slot)) = installed_candidates(probe.root, &atom.category, &atom.package)
        .into_iter()
        .find(|(v, _, _)| v == &version)
    else {
        return false;
    };
    let repo = installed_pkg_repo(probe.root, &atom.category, &atom.package, &version);
    let probe_str = format!(
        // match-str-ok: installed instance (vdb slot/repo), not a Candidate
        "{}/{}-{version}:{slot}/{sub_slot}::{repo}",
        atom.category, atom.package
    );
    if installed_version_masked(extra, &atom.category, &atom.package, &version)
        || !extra.iter().all(|c| extra_constraint_admits(c, &probe_str))
    {
        return false;
    }
    if !probe.update {
        return true;
    }
    installed_version_visible(probe.root, &atom, &version, probe.config)
        || ebuild_visible_at(
            probe.gate,
            &atom.category,
            &atom.package,
            &version,
            probe.config,
        )
}

/// Whether an installed package passes visibility on its own vdb metadata
/// (Portage's `Package.visible` for an installed entry).
fn installed_version_visible(
    root: &Path,
    atom: &portage_dep::Atom,
    version: &str,
    config: &portage_profile::Config,
) -> bool {
    let Some((_, slot, sub_slot)) = installed_candidates(root, &atom.category, &atom.package)
        .into_iter()
        .find(|(v, _, _)| v == version)
    else {
        return false;
    };
    let vdb = |key: &str| {
        crate::installed::vdb_aux_get(root, &atom.category, &atom.package, version, key)
    };
    let eapi = {
        let e = vdb("EAPI");
        if e.trim().is_empty() {
            "0".to_string()
        } else {
            e
        }
    };
    let candidate = Candidate {
        version: version.to_string(),
        keywords: vdb("KEYWORDS")
            .split_whitespace()
            .map(str::to_string)
            .collect(),
        slot,
        sub_slot,
        repo_location: PathBuf::new(),
        repo_priority: 0,
        repo_name: installed_pkg_repo(root, &atom.category, &atom.package, version),
        license: vdb("LICENSE"),
        iuse: vdb("IUSE"),
        properties: vdb("PROPERTIES"),
        restrict: vdb("RESTRICT"),
        masked_use: String::new(),
        source: CandidateSource::Ebuild,
        binary_use: None,
        remote: false,
        build_id: None,
        build_time: None,
        eapi,
        binary_deps: HashMap::new(),
        user_patches: String::new(),
        chost: String::new(),
    };
    is_visible(&candidate, &atom.category, &atom.package, config)
}

impl OrView<'_> {
    /// Whether `atom_str` (USE deps already stripped) has an available package.
    pub(crate) fn satisfiable(
        self,
        probe: OrProbe<'_>,
        atom_str: &str,
        extra: &[String],
        binaries: OrBinaries<'_>,
    ) -> bool {
        match self {
            OrView::Normal => {
                if parse_dep_atom(atom_str, "or_view")
                    .is_some_and(|a| a.blocker != portage_dep::Blocker::None)
                {
                    return true;
                }
                (!binaries.usepkgonly
                    && atom_currently_satisfiable(probe.gate, atom_str, probe.config, extra))
                    || installed_atom_available(probe, atom_str, extra)
                    || binary_atom_satisfiable(probe, binaries, atom_str, extra)
            }
            OrView::PostMerge(set) => set.matches(atom_str),
        }
    }

    /// Whether the atom's `[use]` deps hold on an available package: the tree or the
    /// vdb in `Normal`, the merge node's own USE (or a kept installed package's) in
    /// `PostMerge`.
    pub(crate) fn use_satisfiable(self, p: OrProbe<'_>, atom_str: &str, extra: &[String]) -> bool {
        match self {
            OrView::Normal => {
                atom_currently_satisfiable(p.gate, atom_str, p.config, extra)
                    || atom_matches_installed(p.root, atom_str, p.config)
            }
            OrView::PostMerge(set) => set.use_matches(atom_str, p.config),
        }
    }

    /// Whether the atom is satisfied by what is installed.
    pub(crate) fn matches_installed(
        self,
        root: &Path,
        atom_str: &str,
        config: &portage_profile::Config,
    ) -> bool {
        match self {
            OrView::Normal => atom_matches_installed(root, atom_str, config),
            OrView::PostMerge(set) => set.matches(atom_str),
        }
    }

    /// The cp-level installed test (`all_installed`).
    pub(crate) fn cp_installed(self, root: &Path, atom_str: &str) -> bool {
        match self {
            OrView::Normal => atom_cp_installed(root, atom_str),
            OrView::PostMerge(set) => parse_dep_atom(atom_str, "or_view").is_some_and(|a| {
                a.blocker != portage_dep::Blocker::None
                    || a.category == "virtual"
                    || set.has_cp(atom_str)
            }),
        }
    }

    /// Whether the package has any installed version at all (the fuzzy cp-level fallback).
    pub(crate) fn any_cp_installed(self, root: &Path, category: &str, package: &str) -> bool {
        match self {
            OrView::Normal => !installed_candidates(root, category, package).is_empty(),
            OrView::PostMerge(set) => !set.members(category, package).is_empty(),
        }
    }

    /// Whether the slot the atom would pull in is installed (`all_installed_slots`).
    pub(crate) fn installed_in_slot_of(
        self,
        p: OrProbe<'_>,
        atom_str: &str,
        extra: &[String],
    ) -> bool {
        match self {
            OrView::Normal => atom_installed_in_slot_of(p.gate, p.root, p.config, atom_str, extra),
            OrView::PostMerge(set) => parse_dep_atom(atom_str, "or_view").is_some_and(|a| {
                a.blocker != portage_dep::Blocker::None
                    || a.category == "virtual"
                    || set.matches(atom_str)
            }),
        }
    }

    /// Whether every non-blocker atom is already a graph node (`all_in_graph`).
    pub(crate) fn all_in_graph(
        self,
        atoms: &[String],
        entries: &[GraphEntry],
        config: &portage_profile::Config,
        queued: &[QueueItem],
    ) -> bool {
        match self {
            OrView::Normal => atoms_all_in_graph(atoms, entries, config, queued),
            OrView::PostMerge(set) => {
                let non_blocker: Vec<&String> = atoms
                    .iter()
                    .filter(|a| {
                        parse_dep_atom(a, "or_view")
                            .is_some_and(|p| p.blocker == portage_dep::Blocker::None)
                    })
                    .collect();
                !non_blocker.is_empty() && non_blocker.iter().all(|a| set.node_matches(a))
            }
        }
    }

    /// The highest package the atom could pull in, as `(version, slot)`, USE deps ignored.
    pub(crate) fn highest_available(
        self,
        p: OrProbe<'_>,
        atom: &portage_dep::Atom,
        atom_str: &str,
        extra: &[String],
    ) -> Option<(String, String)> {
        match self {
            OrView::Normal => {
                highest_available_candidate_ignoring_use(HighestAvailableCandidateIgnoringUseArgs {
                    atom_str,
                    category: &atom.category,
                    package: &atom.package,
                    config: p.config,
                    extra_constraints: extra,
                    gate: p.gate,
                })
                .and_then(|(candidate_str, _, _, _, slot, _)| {
                    candidate_version(&candidate_str, &atom.category, &atom.package)
                        .map(|version| (version, slot))
                })
            }
            OrView::PostMerge(set) => set.best_matching(atom_str),
        }
    }
}
