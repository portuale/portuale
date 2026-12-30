//! Eliminating unnecessary slot-operator rebuilds.

use crate::*;
use std::collections::BTreeMap;

/// The sonames of a vdb or `Packages` `PROVIDES`/`REQUIRES` value, per
/// architecture: `x86_64: libfoo.so.1 libbar.so.2 x86_32: libfoo.so.1`. The
/// order of the names is not significant.
// Portage: _emerge/Package.py, provides
fn sonames_by_arch(text: &str) -> BTreeMap<String, BTreeSet<String>> {
    let mut by_arch: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut arch = String::new();
    for token in text.split_whitespace() {
        if let Some(name) = token.strip_suffix(':') {
            arch = name.to_string();
            by_arch.entry(arch.clone()).or_default();
        } else {
            by_arch
                .entry(arch.clone())
                .or_default()
                .insert(token.to_string());
        }
    }
    by_arch
}

/// Arguments of [`slot_operator_eliminate_rebuilds`].
pub(crate) struct SlotOperatorEliminateRebuildsArgs<'a> {
    pub(crate) root: &'a Path,
    pub(crate) entries: &'a [GraphEntry],
    pub(crate) replace: &'a BTreeSet<(String, String)>,
    pub(crate) selective: bool,
    pub(crate) changed_slot: bool,
    pub(crate) top_level_cps: &'a HashSet<(String, String)>,
    pub(crate) empty: bool,
    pub(crate) config: &'a portage_profile::Config,
    pub(crate) gate: CategoryGate<'a>,
    /// The local `$PKGDIR` index; a binary entry's own record is read from it
    /// or from a binrepo index.
    pub(crate) local_binpkg: &'a BinaryIndex,
}

/// The USE-dependency conditionals (`[flag?]`, `[flag=]`) of every atom
/// resolved against `use_flags`, so a vdb atom (stored resolved) and an ebuild
/// atom (stored conditional) compare equal. Portage: `use_reduce` with
/// `token_class=Atom` evaluates them while reducing.
fn evaluate_conditionals(atoms: HashSet<String>, use_flags: &HashSet<String>) -> HashSet<String> {
    atoms
        .into_iter()
        .map(|a| portage_dep::evaluate_atom_conditionals(&a, use_flags).unwrap_or(a))
        .collect()
}

/// Portage's `_eliminate_rebuilds`: the undo path. For every cp in the replace
/// set whose walked entry is a `slot_operator_rebuild` reinstall at the
/// installed version, apply Portage's rules in its order and return the cps
/// whose rebuild is unnecessary (rules 6/8 keep a genuine ABI rebuild). Its
/// rule 4 (parent atoms) is left out: after rules 1 and 6 the rebuild and the
/// installed instance have one version and slot, so no atom tells them apart.
/// Skipped under `--emptytree` and under any live slot conflict.
// Portage: _emerge/depgraph.py, _eliminate_rebuilds
pub(crate) fn slot_operator_eliminate_rebuilds(
    args: SlotOperatorEliminateRebuildsArgs<'_>,
) -> BTreeSet<(String, String)> {
    let SlotOperatorEliminateRebuildsArgs {
        root,
        entries,
        replace,
        selective,
        changed_slot,
        top_level_cps,
        empty,
        config,
        gate,
        local_binpkg,
    } = args;
    let mut demoted: BTreeSet<(String, String)> = BTreeSet::new();
    if empty || replace.is_empty() {
        return demoted;
    }
    let installed_all = all_installed_packages(root);
    let libc_cps = libc_provider_cps(root);
    let dep_keys = ["BDEPEND", "DEPEND", "IDEPEND", "PDEPEND", "RDEPEND"];
    'replace: for cp in replace {
        let Some(entry) = entries
            .iter()
            .find(|e| e.category == cp.0 && e.package == cp.1)
        else {
            continue;
        };
        // Only a `slot_operator_rebuild` reinstall at the installed version
        // can be undone; an ordinary upgrade or USE reinstall keeps its
        // rebuild.
        let PretendOutcome::Reinstall {
            version,
            changed_flags,
            slot_operator_rebuild: true,
            ..
        } = &entry.outcome
        else {
            continue;
        };
        // A binary entry is judged by its own record in the index; one that
        // cannot be read keeps its rebuild.
        let binary_meta = match entry.source {
            CandidateSource::Ebuild => None,
            CandidateSource::Binary => {
                let Some(record) =
                    read_binary_metadata_any_instance(ReadBinaryMetadataAnyInstanceArgs {
                        config,
                        root,
                        local: local_binpkg,
                        category: &cp.0,
                        package: &cp.1,
                        version,
                        build: BinaryBuild::of_entry(entry),
                    })
                else {
                    continue;
                };
                Some(record)
            }
        };
        // The installed instance in the entry's own main slot.
        let entry_slot = entry.slot.as_deref().unwrap_or("0");
        let Some(installed) = installed_all
            .iter()
            .find(|p| p.category == cp.0 && p.package == cp.1 && p.slot == entry_slot)
        else {
            continue;
        };
        // Rule 1.
        if installed.version != *version {
            continue;
        }
        // Rule 2.
        if !changed_flags.is_empty() {
            continue;
        }
        // Rule 3: `--changed-slot` keeps a rebuild whose tree ebuild at the
        // same cpv moved (slot, sub_slot) vs the installed instance.
        if changed_slot && slot_changed(gate, root, &cp.0, &cp.1, version) {
            continue;
        }
        let (i_slot, i_sub) = read_vdb_slot(root, &cp.0, &cp.1, version);
        // Rule 5.
        if !selective && top_level_cps.contains(cp) {
            continue;
        }
        // Rule 6.
        let (Some(e_slot), Some(e_sub)) = (entry.slot.as_deref(), entry.sub_slot.as_deref()) else {
            continue;
        };
        if (i_slot.as_str(), i_sub.as_str()) != (e_slot, e_sub) {
            continue;
        }
        // Rule 7: a built package keeps its rebuild when the libraries it
        // provides or needs differ from the installed instance's.
        if let Some(record) = &binary_meta {
            for key in ["PROVIDES", "REQUIRES"] {
                if sonames_by_arch(record.get(key).map_or("", String::as_str))
                    != sonames_by_arch(&read_vdb_string(root, &cp.0, &cp.1, version, key))
                {
                    continue 'replace;
                }
            }
        }
        // Rule 8: the binary's baked USE and raw dependency strings, or the
        // tree ebuild's under the resolved USE with its `:=` bound to the graph.
        let (new_use, new_deps) = if let Some(record) = &binary_meta {
            let baked: HashSet<String> = record
                .get("USE")
                .map(|u| u.split_whitespace().map(String::from).collect())
                .unwrap_or_default();
            let deps: Vec<String> = dep_keys
                .iter()
                .map(|key| record.get(*key).cloned().unwrap_or_default())
                .collect();
            (baked, deps)
        } else {
            let Some(metadata) = tree_metadata_for(gate, cp, version) else {
                continue;
            };
            // The flags the entry displays plus the ones it hides (implicit arch
            // flags): `amd64? ( ... )` would otherwise read as off and the rebuild
            // would never look unnecessary.
            // Portage: pkg.use.enabled (via _pkg_use_enabled)
            let mut new_use: HashSet<String> = entry
                .use_flags_display
                .iter()
                .filter(|(_, on)| *on)
                .map(|(f, _)| f.clone())
                .collect();
            let keywords: Vec<String> = metadata
                .get("KEYWORDS")
                .map(|k| k.split_whitespace().map(String::from).collect())
                .unwrap_or_default();
            let repo = entry.repo_name.as_deref().unwrap_or_default();
            // match-str-ok: the entry carries its slot, sub-slot and repo separately
            let candidate_str = format!("{}/{}-{version}:{e_slot}/{e_sub}::{repo}", cp.0, cp.1);
            new_use.extend(
                effective_use_flags(EffectiveUseFlagsArgs {
                    config,
                    iuse: metadata.get("IUSE").map(String::as_str).unwrap_or_default(),
                    keywords: &keywords,
                    candidate_str: &candidate_str,
                    build_id: None,
                    category: &cp.0,
                    package: &cp.1,
                    eapi: metadata.get("EAPI").map(String::as_str).unwrap_or(""),
                    masked_use: metadata.get("MASKED_USE").map(String::as_str).unwrap_or(""),
                    restrict: metadata.get("RESTRICT").map(String::as_str).unwrap_or(""),
                    properties: metadata.get("PROPERTIES").map(String::as_str).unwrap_or(""),
                })
                .iter()
                .cloned(),
            );
            let deps: Vec<String> = dep_keys
                .iter()
                .map(|key| {
                    bind_slot_operator_deps(
                        metadata.get(*key).map(String::as_str).unwrap_or_default(),
                        entries,
                        root,
                    )
                })
                .collect();
            (new_use, deps)
        };
        let mut equal = true;
        for (key, bound) in dep_keys.into_iter().zip(&new_deps) {
            let installed_atoms =
                flat_dep_atoms(&read_vdb_string(root, &cp.0, &cp.1, version, key), &new_use).map(
                    |atoms| strip_libc_atoms(evaluate_conditionals(atoms, &new_use), &libc_cps),
                );
            let new_atoms = flat_dep_atoms(bound, &new_use)
                .map(|atoms| strip_libc_atoms(evaluate_conditionals(atoms, &new_use), &libc_cps));
            let key_equal = match (installed_atoms, new_atoms) {
                (Some(a), Some(b)) => a == b,
                // Either side's parse failure counts as "not equal", keeping
                // the rebuild.
                _ => false,
            };
            if !key_equal {
                equal = false;
                break;
            }
        }
        if !equal {
            continue;
        }
        demoted.insert(cp.clone());
    }
    demoted
}

/// Arguments of [`slot_operator_rebuild_entries`].
pub(crate) struct SlotOperatorRebuildEntriesArgs<'a> {
    pub(crate) root: &'a Path,
    pub(crate) entries: &'a [GraphEntry],
    pub(crate) reachable: &'a HashSet<(String, String)>,
    pub(crate) with_bdeps: bool,
    pub(crate) excluded: &'a [String],
    pub(crate) update: bool,
    pub(crate) top_level_cps: &'a HashSet<(String, String)>,
    pub(crate) top_level_atoms: &'a HashSet<String>,
    /// Installed packages the solve walked below a package it merges.
    pub(crate) walked_installed: &'a HashSet<(String, String)>,
    pub(crate) config: &'a portage_profile::Config,
    pub(crate) gate: CategoryGate<'a>,
    /// `--emptytree`: Portage files no slot-operator rebuild, so the stale-pin arm stays out.
    pub(crate) empty: bool,
    pub(crate) usepkg: bool,
}

/// What [`slot_operator_rebuild_entries`] settles on: the synthesised rebuild entries, the
/// `(provider, consumer)` display pairs, and the stale pins the last scan refused to repair.
pub(crate) struct SlotOperatorRebuilds {
    pub(crate) entries: Vec<GraphEntry>,
    pub(crate) abi_rebuilds: Vec<(String, String)>,
    pub(crate) refused: Vec<StalePinRefusal>,
}

/// Legacy path for the `--solver=pubgrub` bridge only:
/// the engine re-drives no pass, so it keeps the post-pass synthesiser --
/// one `slot_operator_rebuild` reinstall entry per scheduled consumer,
/// iterated until the set stops growing. These rows are not walked nodes (the
/// default solver seeds the consumer as one instead); the bridge passes the
/// installed packages its solve walked, and the scan runs with
/// `tree_pin_refuses` set: a consumer whose own tree ebuild rejects the
/// provider the run leaves behind is not rebuilt.
pub(crate) fn slot_operator_rebuild_entries(
    args: SlotOperatorRebuildEntriesArgs<'_>,
) -> SlotOperatorRebuilds {
    let SlotOperatorRebuildEntriesArgs {
        root,
        entries,
        reachable,
        with_bdeps,
        excluded,
        update,
        top_level_cps,
        top_level_atoms,
        walked_installed,
        config,
        gate,
        empty,
        usepkg,
    } = args;
    let installed = all_installed_packages(root);
    let mut scheduled: BTreeSet<(String, String)> = BTreeSet::new();
    // Per consumer, the slots it is rebuilt in; `None` for any slot.
    let mut slots: BTreeMap<(String, String), Option<BTreeSet<String>>> = BTreeMap::new();
    let mut out: Vec<GraphEntry> = Vec::new();
    let mut abi_rebuilds: Vec<(String, String)>;
    let mut refused: Vec<StalePinRefusal>;
    loop {
        let mut combined: Vec<GraphEntry> = entries.to_vec();
        combined.extend(out.iter().cloned());
        let scan = slot_operator_rebuild_scan(SlotOperatorRebuildScanArgs {
            effective: None,
            root,
            entries: &combined,
            reachable,
            scope: None,
            walked_installed,
            already: &scheduled,
            undone: &BTreeSet::new(),
            with_bdeps,
            update,
            top_level_cps,
            top_level_atoms,
            excluded,
            config,
            gate,
            empty,
            usepkg,
            tree_pin_refuses: true,
            dropped: &HashSet::new(),
        });
        abi_rebuilds = scan.abi_rebuilds;
        refused = scan.refused;
        if scan.scheduled == scheduled {
            break;
        }
        scheduled = scan.scheduled;
        for (cp, new) in scan.slots {
            let merged = slots.entry(cp).or_insert_with(|| Some(BTreeSet::new()));
            match merged {
                Some(limit) if !new.is_empty() => limit.extend(new),
                _ => *merged = None,
            }
        }
        out = installed
            .iter()
            .filter(|pkg| {
                let cp = (pkg.category.clone(), pkg.package.clone());
                // A consumer is rebuilt in the slot whose binding is stale only.
                scheduled.contains(&cp)
                    && slots
                        .get(&cp)
                        .and_then(Option::as_ref)
                        .is_none_or(|limit| limit.contains(&pkg.slot))
            })
            // An upgraded provider that joined the set is already a merge.
            .filter(|pkg| {
                !entries.iter().any(|e| {
                    e.category == pkg.category
                        && e.package == pkg.package
                        && !matches!(
                            e.outcome,
                            PretendOutcome::AlreadyInstalled { .. }
                                | PretendOutcome::NoVisibleCandidate
                                | PretendOutcome::Uninstall { .. }
                        )
                })
            })
            .map(|pkg| {
                // The rebuild lands at the tree ebuild's SLOT, not the vdb's.
                let (v_slot, v_sub) =
                    read_vdb_slot(root, &pkg.category, &pkg.package, &pkg.version);
                let (slot, sub_slot, tree_repo, deps) = gate
                    .repo_candidates(&pkg.category, &pkg.package)
                    .ok()
                    .and_then(|cands| {
                        cands.iter().find(|c| c.version == pkg.version).map(|c| {
                            // The rebuild's own dependencies order it after the
                            // provider it is rebuilt for (a leaf would sort first).
                            let deps = repo_aux_metadata(
                                &c.repo_location,
                                &pkg.category,
                                &format!("{}-{}", pkg.package, c.version),
                            )
                            .map(|meta| {
                                let use_flags = read_vdb_flag_set(
                                    root,
                                    &pkg.category,
                                    &pkg.package,
                                    &pkg.version,
                                    "USE",
                                );
                                crate::merge_order::dep_edges_from_metadata(
                                    &meta,
                                    &use_flags,
                                    &["RDEPEND", "IDEPEND", "PDEPEND", "DEPEND", "BDEPEND"],
                                    false,
                                )
                            })
                            .unwrap_or_default();
                            (
                                c.slot.clone(),
                                c.sub_slot.clone(),
                                c.repo_name.clone(),
                                deps,
                            )
                        })
                    })
                    .map(|(slot, sub_slot, repo, deps)| (slot, sub_slot, Some(repo), deps))
                    .unwrap_or_else(|| (v_slot.clone(), v_sub.clone(), None, Vec::new()));
                // The installed repo, `__unknown__` when the vdb records none.
                let installed_repo =
                    installed_pkg_repo(root, &pkg.category, &pkg.package, &pkg.version);
                // The rebuilt cpv is already installed, so the `[oldver]`
                // bracket shows when the rebuild lands at a different
                // slot/sub-slot or repo than the installed instance.
                let repo_drift = tree_repo
                    .as_deref()
                    .is_some_and(|tree| tree != installed_repo.as_str());
                let oldbest = if (slot.as_str(), sub_slot.as_str())
                    != (v_slot.as_str(), v_sub.as_str())
                    || repo_drift
                {
                    vec![InstalledRef {
                        version: pkg.version.clone(),
                        slot: v_slot,
                        sub_slot: v_sub,
                        repo: installed_repo.clone(),
                    }]
                } else {
                    Vec::new()
                };
                // The entry is the tree package being merged, not the installed
                // instance.
                let entry_repo = tree_repo
                    .filter(|tree| !tree.is_empty())
                    .or_else(|| (installed_repo != "__unknown__").then(|| installed_repo.clone()));
                GraphEntry {
                    slot: Some(slot),
                    sub_slot: Some(sub_slot),
                    repo_name: entry_repo,
                    oldbest,
                    deps,
                    ..GraphEntry::bare(
                        pkg.category.clone(),
                        pkg.package.clone(),
                        PretendOutcome::Reinstall {
                            version: pkg.version.clone(),
                            changed_flags: Vec::new(),
                            deps_changed: false,
                            slot_changed: false,
                            rebuilt_binary: false,
                            new_repo: false,
                            slot_operator_rebuild: true,
                        },
                    )
                }
            })
            .collect();
    }
    SlotOperatorRebuilds {
        entries: out,
        abi_rebuilds,
        refused,
    }
}

/// Every installed package reachable over the installed dependency graph from
/// the required sets (`@world` ∪ `@selected` ∪ `@system`). Gates
/// `slot_operator_rebuild_entries`: Portage only slot-op-rebuilds a consumer
/// that is in the graph.
// Portage: _emerge/depgraph.py, _complete_graph
pub fn required_set_reachable_cps(
    root: &Path,
    world_selected_atoms: &[String],
    system_atoms: &[String],
) -> HashSet<(String, String)> {
    InstalledReachability::new(root).reachable(world_selected_atoms, system_atoms)
}

type Cp = (String, String);

/// The installed dependency graph of one `root`, with each package's outgoing
/// `cat/pkg` edges parsed once. Several [`reachable`](Self::reachable) walks
/// (the seed sets differ, the edges do not) share the `USE` and four `*DEPEND`
/// reads. Lives for one caller; nothing is cached across calls.
pub struct InstalledReachability {
    installed: std::sync::Arc<Vec<InstalledPackage>>,
    /// Every installed instance of a package, in vdb order.
    by_cp: HashMap<Cp, Vec<usize>>,
    root: PathBuf,
    edges: RefCell<HashMap<usize, Vec<Cp>>>,
    /// Follow `DEPEND`/`BDEPEND` edges too (the default).
    build_deps: bool,
}

impl InstalledReachability {
    /// Index the installed packages of `root` by `cat/pkg`.
    pub fn new(root: &Path) -> Self {
        let installed = all_installed_packages(root);
        let mut by_cp: HashMap<Cp, Vec<usize>> = HashMap::new();
        for (i, p) in installed.iter().enumerate() {
            let cp = (p.category.clone(), p.package.clone());
            by_cp.entry(cp).or_default().push(i);
        }
        Self {
            installed,
            by_cp,
            root: root.to_path_buf(),
            edges: RefCell::new(HashMap::new()),
            build_deps: true,
        }
    }

    /// The installed index with the edges a run walks: build-time edges only
    /// under `--with-bdeps`, else a build-only tool no package needs at run
    /// time (cargo-c) is not reachable and cannot hold a runtime update back.
    // Portage: depgraph.py, _add_pkg_deps (built packages, bdeps unset)
    #[must_use]
    pub fn for_run(root: &Path, with_bdeps: bool) -> Self {
        let graph = Self::new(root);
        if with_bdeps {
            graph
        } else {
            graph.runtime_edges_only()
        }
    }

    /// Drop the `DEPEND`/`BDEPEND` edges: an installed package's build-time
    /// deps are not graph edges without `--with-bdeps`.
    // Portage: depgraph.py, _add_pkg_deps (built pkgs, `--with-bdeps=n`)
    #[must_use]
    pub fn runtime_edges_only(mut self) -> Self {
        self.build_deps = false;
        self
    }

    fn matches_cp(&self, atom_str: &str) -> Option<Cp> {
        let a = parse_dep_atom(atom_str, "eliminate_matches_cp")?;
        let cp = (a.category, a.package);
        // A slot/version-constrained seed still only needs cp-level
        // reachability here.
        self.by_cp.contains_key(&cp).then_some(cp)
    }

    /// The dependency atoms installed package `i` records, in dep-string order.
    fn atoms_of(&self, i: usize) -> Vec<String> {
        let p = &self.installed[i];
        let root = self.root.as_path();
        let use_flags = read_vdb_flag_set(root, &p.category, &p.package, &p.version, "USE");
        let mut out = Vec::new();
        for dep_key in ["RDEPEND", "PDEPEND", "DEPEND", "BDEPEND"] {
            if !self.build_deps && matches!(dep_key, "DEPEND" | "BDEPEND") {
                continue;
            }
            let depstr = read_vdb_string(root, &p.category, &p.package, &p.version, dep_key);
            if depstr.trim().is_empty() {
                continue;
            }
            let Some(atoms) = flat_dep_atoms(&depstr, &use_flags) else {
                continue;
            };
            out.extend(atoms);
        }
        out
    }

    /// Installed `cat/pkg` edges out of package `i`, in dep-string order.
    fn edges_of(&self, i: usize) -> Vec<Cp> {
        if let Some(found) = self.edges.borrow().get(&i) {
            return found.clone();
        }
        let out: Vec<Cp> = self
            .atoms_of(i)
            .iter()
            .filter_map(|a| self.matches_cp(a))
            .collect();
        self.edges.borrow_mut().insert(i, out.clone());
        out
    }

    /// The installed package at `i`, as returned by [`Self::reachable_instances`].
    pub(crate) fn instance(&self, i: usize) -> &InstalledPackage {
        &self.installed[i]
    }

    /// The installed instances still in the graph after a run: those `stays`
    /// keeps and the required sets reach through kept instances. An atom on a
    /// package in `moving` (the run merges one of its slots) reaches only the
    /// instances it selects. On any other package it reaches every instance.
    // Portage: depgraph.py, _complete_graph (only graph nodes pull their deps in)
    pub(crate) fn reachable_instances(
        &self,
        seeds: &[String],
        system: &[String],
        moving: &HashSet<Cp>,
        stays: impl Fn(&InstalledPackage) -> bool,
    ) -> Vec<usize> {
        let mut reached = BTreeSet::new();
        let mut queue: Vec<String> = seeds.iter().chain(system).cloned().collect();
        while let Some(atom) = queue.pop() {
            let Some(cp) = self.matches_cp(&atom) else {
                continue;
            };
            for &i in &self.by_cp[&cp] {
                let p = &self.installed[i];
                let selected = !moving.contains(&cp) || atom_selects(&atom, p);
                if selected && stays(p) && reached.insert(i) {
                    queue.extend(self.atoms_of(i));
                }
            }
        }
        reached.into_iter().collect()
    }

    /// Every `cat/pkg` that one of the installed instances in `from` depends on,
    /// other than itself. Blockers (`!atom`) are not dependencies.
    pub(crate) fn targets_of(&self, from: &[usize]) -> HashSet<Cp> {
        let mut out = HashSet::new();
        for &i in from {
            let p = &self.installed[i];
            out.extend(
                self.atoms_of(i)
                    .iter()
                    .filter(|a| !a.starts_with('!'))
                    .filter_map(|a| self.matches_cp(a))
                    .filter(|target| (&target.0, &target.1) != (&p.category, &p.package)),
            );
        }
        out
    }

    /// The dependency atoms the installed packages in `from` record on `target`
    /// (blockers excluded), as `(consumer, atom)` pairs with USE conditionals
    /// evaluated against the consumer's own USE.
    // Portage: depgraph.py, _slot_operator_check_reverse_dependencies (_parent_atoms)
    pub fn atoms_on(&self, from: &HashSet<Cp>, target: &Cp) -> Vec<(Cp, String)> {
        let mut out = Vec::new();
        for cp in from {
            let Some(&i) = self.by_cp.get(cp).and_then(|found| found.last()) else {
                continue;
            };
            let p = &self.installed[i];
            let root = self.root.as_path();
            let use_flags = read_vdb_flag_set(root, &p.category, &p.package, &p.version, "USE");
            for dep_key in ["RDEPEND", "PDEPEND", "DEPEND", "BDEPEND"] {
                let depstr = read_vdb_string(root, &p.category, &p.package, &p.version, dep_key);
                let Some(atoms) = flat_dep_atoms(&depstr, &use_flags) else {
                    continue;
                };
                for atom in atoms.iter().filter(|a| !a.starts_with('!')) {
                    if let Some(a) = parse_dep_atom(atom, "eliminate_dep_atoms")
                        && (&a.category, &a.package) == (&target.0, &target.1)
                    {
                        out.push((cp.clone(), atom.clone()));
                    }
                }
            }
        }
        out
    }

    /// Whether the installed `parent` has a `||` group in its dependency
    /// metadata that names `atom` in some but not all alternatives.
    // Portage: depgraph.py, _atom_has_any_of_alternative
    pub fn atom_has_any_of_alternative(&self, parent: &Cp, atom: &str) -> bool {
        let Some(&i) = self.by_cp.get(parent).and_then(|found| found.last()) else {
            return false;
        };
        let p = &self.installed[i];
        let root = self.root.as_path();
        let use_flags = read_vdb_flag_set(root, &p.category, &p.package, &p.version, "USE");
        let dep_strings: Vec<String> = ["BDEPEND", "DEPEND", "IDEPEND", "PDEPEND", "RDEPEND"]
            .iter()
            .map(|key| read_vdb_string(root, &p.category, &p.package, &p.version, key))
            .collect();
        atom_has_any_of_alternative(&dep_strings, &use_flags, atom)
    }

    /// The closure of `world_selected_atoms` ∪ `system_atoms` over the edges.
    pub fn reachable(
        &self,
        world_selected_atoms: &[String],
        system_atoms: &[String],
    ) -> HashSet<Cp> {
        self.reachable_without(world_selected_atoms, system_atoms, &HashSet::new())
    }

    /// Like [`Self::reachable`], but a `skip` member (an installed package this
    /// run replaces, so no graph node) is listed without following its edges.
    // Portage: depgraph.py, _complete_graph (only graph nodes pull their deps in)
    pub fn reachable_without(
        &self,
        world_selected_atoms: &[String],
        system_atoms: &[String],
        skip: &HashSet<Cp>,
    ) -> HashSet<Cp> {
        let mut reachable: HashSet<Cp> = HashSet::new();
        let mut queue: Vec<Cp> = Vec::new();
        for atom_str in world_selected_atoms.iter().chain(system_atoms) {
            if let Some(cp) = self.matches_cp(atom_str)
                && reachable.insert(cp.clone())
            {
                queue.push(cp);
            }
        }
        while let Some(cp) = queue.pop() {
            if skip.contains(&cp) {
                continue;
            }
            for &i in self.by_cp.get(&cp).into_iter().flatten() {
                for next in self.edges_of(i) {
                    if reachable.insert(next.clone()) {
                        queue.push(next);
                    }
                }
            }
        }
        reachable
    }
}

/// Whether a dependency atom selects this installed instance, by version and
/// slot. A recorded sub-slot that has moved and a repository do not count.
fn atom_selects(atom_str: &str, p: &InstalledPackage) -> bool {
    let Some(atom) = parse_dep_atom(atom_str, "eliminate_atom_selects") else {
        return false;
    };
    if atom.blocker != portage_dep::Blocker::None {
        return false;
    }
    let sub_slot = atom.sub_slot.as_deref().unwrap_or(&p.slot);
    // match-str-ok: partial form (no ::repo) with the atom's own sub-slot, so only version and slot are judged
    let candidate = format!("{}:{}/{sub_slot}", p.cpv(), p.slot);
    let bare = atom_str.split_once("::").map_or(atom_str, |(a, _)| a);
    portage_dep::match_from_list(bare, &[candidate.as_str()]).is_some_and(|m| !m.is_empty())
}

/// `<version>` with a trailing `-r<digits>` revision suffix removed.
/// Returns the input unchanged when there is no such suffix.
pub(crate) fn strip_revision(version: &str) -> &str {
    match version.rsplit_once("-r") {
        Some((base, rev)) if !rev.is_empty() && rev.bytes().all(|b| b.is_ascii_digit()) => base,
        _ => version,
    }
}

/// One merged ebuild dependency as the `--rebuild-if-*` trigger reads it.
struct RebuildIfMergedDep {
    version: String,
    candidate: String,
}

/// The ebuild merges of one pass keyed by `(running root, cat, pkg)`. A parent
/// an earlier restart already seeded is left out: Portage keeps it in
/// `orig_rebuild_list`, so rebuilding it never cascades to its own dependents.
// Portage: _emerge/depgraph.py, _rebuild_config._needs_rebuild
fn rebuild_if_merged_deps(
    entries: &[GraphEntry],
    already: &BTreeSet<(String, String)>,
) -> HashMap<(bool, String, String), RebuildIfMergedDep> {
    let mut merged = HashMap::new();
    for e in entries {
        if e.source != CandidateSource::Ebuild {
            continue;
        }
        let cp = (e.category.clone(), e.package.clone());
        if already.contains(&cp) {
            continue;
        }
        let version = match &e.outcome {
            PretendOutcome::New { version } | PretendOutcome::Reinstall { version, .. } => {
                Some(version)
            }
            PretendOutcome::Upgrade { to, .. } | PretendOutcome::Downgrade { to, .. } => Some(to),
            PretendOutcome::AlreadyInstalled { .. }
            | PretendOutcome::NoVisibleCandidate
            | PretendOutcome::Uninstall { .. } => None,
        };
        if let Some(version) = version {
            let slot = e.slot.as_deref().unwrap_or("0");
            let sub_slot = e.sub_slot.as_deref().unwrap_or("0");
            let repo = e.repo_name.as_deref().unwrap_or("gentoo");
            merged.insert(
                (
                    e.targets_running_root,
                    e.category.clone(),
                    e.package.clone(),
                ),
                RebuildIfMergedDep {
                    version: version.clone(),
                    candidate: format!(
                        // match-str-ok: the entry's own version, slot, sub-slot and repo
                        "{}/{}-{version}:{slot}/{sub_slot}::{repo}",
                        e.category, e.package
                    ),
                },
            );
        }
    }
    merged
}

/// The values [`rebuild_if_edge_triggers`] reads from its caller.
struct RebuildIfEdgeCheck<'a> {
    root: &'a Path,
    running_root: &'a Path,
    merged: &'a HashMap<(bool, String, String), RebuildIfMergedDep>,
    unbuilt: bool,
    new_rev: bool,
    rebuild_ignore: &'a [String],
}

/// The merged dep an edge atom resolves to in its child root, when the atom
/// accepts the merged instance.
fn rebuild_if_edge_target<'a>(
    check: &'a RebuildIfEdgeCheck<'a>,
    parent_running: bool,
    key: u8,
    atom_text: &str,
) -> Option<(bool, portage_dep::Atom, &'a RebuildIfMergedDep)> {
    let atom = parse_dep_atom(atom_text, "rebuild_if_edge")?;
    if atom.blocker != portage_dep::Blocker::None {
        return None;
    }
    let dep_running = dep_child_root(parent_running, key);
    let lookup = |running: bool| {
        check
            .merged
            .get(&(running, atom.category.clone(), atom.package.clone()))
    };
    let found = lookup(dep_running).or_else(|| {
        (check.root == check.running_root)
            .then(|| lookup(!dep_running))
            .flatten()
    })?;
    portage_dep::match_from_list(atom_text, &[found.candidate.as_str()])
        .is_some_and(|matches| !matches.is_empty())
        .then_some((dep_running, atom, found))
}

/// Whether an installed parent's build-time edge on `atom_text` lands on a dep
/// this run merges and one of `--rebuild-if-*` treats as needing the parent
/// rebuilt. A kept instance in another slot does not trigger the edge.
// Portage: _emerge/depgraph.py, _rebuild_config.trigger_rebuilds
fn rebuild_if_edge_triggers(
    check: &RebuildIfEdgeCheck<'_>,
    parent_running: bool,
    key: u8,
    atom_text: &str,
) -> bool {
    let Some((dep_running, atom, dep)) =
        rebuild_if_edge_target(check, parent_running, key, atom_text)
    else {
        return false;
    };
    let dep_cpv = format!("{}/{}-{}", atom.category, atom.package, dep.version);
    if check
        .rebuild_ignore
        .iter()
        .any(|a| matches_cli_option_atom(a, &dep_cpv))
    {
        return false;
    }
    if check.unbuilt {
        return true;
    }
    let dep_root = if dep_running {
        check.running_root
    } else {
        check.root
    };
    let installed = installed_versions(dep_root, &atom.category, &atom.package);
    if check.new_rev {
        return !installed.iter().any(|v| v == &dep.version);
    }
    // new_ver: revision ignored on both sides.
    let want = strip_revision(&dep.version);
    !installed.iter().any(|v| strip_revision(v) == want)
}

/// Arguments of [`rebuild_if_restart_parents`].
pub(crate) struct RebuildIfRestartParentsArgs<'a> {
    pub(crate) root: &'a Path,
    /// The running root build-time edges resolve against when it differs from
    /// `root`; its own vdb answers `_needs_rebuild` for a running-root merge.
    pub(crate) running_root: &'a Path,
    pub(crate) entries: &'a [GraphEntry],
    /// Parents a previous pass already seeded: naming one again would
    /// restart forever (Portage's `rebuild_list` membership check in
    /// `_trigger_rebuild`).
    pub(crate) already: &'a BTreeSet<(String, String)>,
    pub(crate) unbuilt: bool,
    pub(crate) new_rev: bool,
    pub(crate) new_ver: bool,
    pub(crate) rebuild_exclude: &'a [String],
    pub(crate) rebuild_ignore: &'a [String],
}

/// Portage's `_rebuild_config.trigger_rebuilds`
/// (`--rebuild-if-unbuilt` / `--rebuild-if-new-rev` /
/// `--rebuild-if-new-ver`): over the walk's reached set (merges *and*
/// kept-installed nodes), name the built parents (kept installed, or merged
/// from a binary) whose buildtime edge lands on a dep this run merges. The
/// caller restarts the walk with those parents rebuilt from source; only
/// `RDEPEND`/`PDEPEND` edges never qualify, `--rebuild-exclude` matches the
/// parent, `--rebuild-ignore` the dep.
/// // Portage: _emerge/depgraph.py, _rebuild_config
pub(crate) fn rebuild_if_restart_parents(
    args: RebuildIfRestartParentsArgs<'_>,
) -> BTreeSet<(String, String)> {
    let RebuildIfRestartParentsArgs {
        root,
        running_root,
        entries,
        already,
        unbuilt,
        new_rev,
        new_ver,
        rebuild_exclude,
        rebuild_ignore,
    } = args;
    if !(unbuilt || new_rev || new_ver) {
        return BTreeSet::new();
    }
    let merged = rebuild_if_merged_deps(entries, already);
    if merged.is_empty() {
        return BTreeSet::new();
    }
    let check = RebuildIfEdgeCheck {
        root,
        running_root,
        merged: &merged,
        unbuilt,
        new_rev,
        rebuild_ignore,
    };
    let mut out: BTreeSet<(String, String)> = BTreeSet::new();
    for e in entries {
        let Some(version) = rebuild_if_built_parent_version(e) else {
            continue;
        };
        let cp = (e.category.clone(), e.package.clone());
        if already.contains(&cp) {
            continue;
        }
        let parent_cpv = format!("{}/{}-{version}", e.category, e.package);
        if rebuild_exclude
            .iter()
            .any(|a| matches_cli_option_atom(a, &parent_cpv))
        {
            continue;
        }
        // The walked buildtime (`DEPEND`/`BDEPEND`) edges, as the pass
        // recorded them -- the parent's own expansion, not the vdb snapshot.
        let triggered =
            e.deps.iter().filter(|d| d.priority.buildtime).any(|d| {
                rebuild_if_edge_triggers(&check, e.targets_running_root, d.key, &d.evaluated)
            }) || rebuild_if_metadata_triggers(&check, e);
        if triggered {
            out.insert(cp);
        }
    }
    out
}

/// The version of a parent that can need a rebuild: a kept installed one, or
/// one merged from a binary (Portage's built parents).
fn rebuild_if_built_parent_version(e: &GraphEntry) -> Option<&str> {
    match &e.outcome {
        PretendOutcome::AlreadyInstalled { version } => Some(version),
        PretendOutcome::New { version } if e.source == CandidateSource::Binary => Some(version),
        PretendOutcome::Upgrade { to, .. } if e.source == CandidateSource::Binary => Some(to),
        PretendOutcome::Downgrade { to, .. } if e.source == CandidateSource::Binary => Some(to),
        PretendOutcome::Reinstall { version, .. } if e.source == CandidateSource::Binary => {
            Some(version)
        }
        _ => None,
    }
}

/// Whether a built parent's metadata build-time deps land on a merged dep.
/// Portage keeps them for rebuild mode even when `--with-bdeps=n` did not
/// walk them.
fn rebuild_if_metadata_triggers(check: &RebuildIfEdgeCheck<'_>, e: &GraphEntry) -> bool {
    let Some(input) = e.dep_input.as_deref() else {
        return false;
    };
    ["DEPEND", "BDEPEND"]
        .iter()
        .enumerate()
        .any(|(offset, key)| {
            let Some(depstr) = input.metadata.get(*key) else {
                return false;
            };
            flat_dep_atoms(depstr, &input.use_flags).is_some_and(|atoms| {
                atoms.iter().any(|t| {
                    rebuild_if_edge_triggers(check, e.targets_running_root, 3 + offset as u8, t)
                })
            })
        })
}

/// Arguments of [`rebuild_if_closure_parents`].
pub(crate) struct RebuildIfClosureParentsArgs<'a> {
    pub(crate) root: &'a Path,
    pub(crate) running_root: &'a Path,
    pub(crate) entries: &'a [GraphEntry],
    pub(crate) reachable: &'a HashSet<(String, String)>,
    pub(crate) already: &'a BTreeSet<(String, String)>,
    pub(crate) unbuilt: bool,
    pub(crate) new_rev: bool,
    pub(crate) new_ver: bool,
    pub(crate) rebuild_exclude: &'a [String],
    pub(crate) rebuild_ignore: &'a [String],
}

/// Installed parents in the required-set closure the walk did not record as
/// entries: read their vdb buildtime deps and name those whose edge lands on a
/// dep this run merges. Walked parents are [`rebuild_if_restart_parents`]'s job.
// Portage: _emerge/depgraph.py, _rebuild_config
pub(crate) fn rebuild_if_closure_parents(
    args: RebuildIfClosureParentsArgs<'_>,
) -> BTreeSet<(String, String)> {
    let RebuildIfClosureParentsArgs {
        root,
        running_root,
        entries,
        reachable,
        already,
        unbuilt,
        new_rev,
        new_ver,
        rebuild_exclude,
        rebuild_ignore,
    } = args;
    let mut out = BTreeSet::new();
    if !(unbuilt || new_rev || new_ver) || reachable.is_empty() {
        return out;
    }
    let merged = rebuild_if_merged_deps(entries, already);
    if merged.is_empty() {
        return out;
    }
    let present: HashSet<_> = entries
        .iter()
        .map(|e| (e.category.clone(), e.package.clone()))
        .collect();
    let check = RebuildIfEdgeCheck {
        root,
        running_root,
        merged: &merged,
        unbuilt,
        new_rev,
        rebuild_ignore,
    };
    let parent_check = RebuildIfClosureParentCheck {
        root,
        check: &check,
        rebuild_exclude,
    };
    for pkg in all_installed_packages(root).iter() {
        let cp = (pkg.category.clone(), pkg.package.clone());
        if already.contains(&cp) || present.contains(&cp) || !reachable.contains(&cp) {
            continue;
        }
        if rebuild_if_closure_parent_triggers(&parent_check, pkg) {
            out.insert(cp);
        }
    }
    out
}

/// The values [`rebuild_if_closure_parent_triggers`] reads from its caller.
struct RebuildIfClosureParentCheck<'a> {
    root: &'a Path,
    check: &'a RebuildIfEdgeCheck<'a>,
    rebuild_exclude: &'a [String],
}

/// Whether one unwalked installed parent has a vdb build-time dep this run
/// merges and `--rebuild-if-*` treats as needing the parent rebuilt.
fn rebuild_if_closure_parent_triggers(
    args: &RebuildIfClosureParentCheck<'_>,
    pkg: &InstalledPackage,
) -> bool {
    let parent_cpv = pkg.cpv();
    if args
        .rebuild_exclude
        .iter()
        .any(|a| matches_cli_option_atom(a, &parent_cpv))
    {
        return false;
    }
    let built_use = read_vdb_flag_set(args.root, &pkg.category, &pkg.package, &pkg.version, "USE");
    ["DEPEND", "BDEPEND"]
        .iter()
        .enumerate()
        .any(|(offset, key)| {
            let depstr = read_vdb_string(args.root, &pkg.category, &pkg.package, &pkg.version, key);
            let Some(tokens) = flat_dep_atoms(&depstr, &built_use) else {
                return false;
            };
            tokens
                .iter()
                .any(|t| rebuild_if_edge_triggers(args.check, false, 3 + offset as u8, t))
        })
}
