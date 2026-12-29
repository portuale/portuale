//! depclean, prune and clean selection.

use crate::*;

/// Cpv -> cpvs that must be unmerged before it.
pub(crate) type UnmergeDeps = std::collections::BTreeMap<String, BTreeSet<String>>;

/// Portage `emerge --depclean`'s removal list (`_calc_depclean` +
/// `create_cleanlist`): every installed package NOT reachable, over the
/// installed dependency graph (the live-overlay `*DEPEND` when
/// `--dynamic-deps` holds, else vdb `RDEPEND`/`PDEPEND`/`DEPEND`/`BDEPEND`,
/// flattened against vdb `USE`; a `||` group adds its first installed arm
/// only), from the required
/// roots. Roots, `args`-mode and lib-check details: see `DepcleanCleanlistArgs`.
///
/// **Narrowings** (Portage runs the full `depgraph` in "remove" mode):
/// slot-operator rebuild edges, `package.provided`, `--deselect=n`, and
/// `world_sets` `@`-refs are still out.
///
/// Result: packages to remove (already in unmerge order -- see
/// `topological_removal_order`), the required-set size (`required_count`),
/// and `ordered` -- true when edges exist *between* cleanlist members, so the
/// caller renders in `cleanlist` order rather than regrouping by `cat/pn`.
#[derive(Debug, Clone)]
pub struct DepcleanResult {
    pub cleanlist: Vec<InstalledPackage>,
    pub required_count: usize,
    pub ordered: bool,
    /// Portage `show_parents` lines for every *kept* package, rendered and
    /// sorted (`<parent> requires <atom>, <atom>` per line), cpv order.
    pub kept_parents: Vec<(InstalledPackage, Vec<String>)>,
    /// Portage `show_cycle_suggestion` for every *kept*, `args`-matched package
    /// that only a dependency cycle keeps (`args` mode of `--depclean` only;
    /// empty without `args` and for `--prune`). Shown after the package's own
    /// `kept_parents` block, in the same order.
    pub cycle_suggestions: Vec<CycleSuggestion>,
    /// `(atom, parent_cpv)` for every *kept* package's hard runtime dependency
    /// no installed package satisfies: the caller prints the unresolvable
    /// block and exits 1 without removing anything. Sorted, deduped.
    pub unresolved: Vec<(String, String)>,
    /// `(cpv, dependency key)` of every walked package whose stored dependency
    /// string could not be parsed. Its dependencies are unknown, so everything
    /// only it keeps would look removable: the caller halts, removing nothing.
    pub unreadable: Vec<(String, String)>,
    /// For an ordered cleanlist, each cpv -> the dependent cpvs that must be
    /// unmerged before it. `None` when the cleanlist is unordered.
    pub unmerge_deps: Option<UnmergeDeps>,
}

/// One dependency node with USE applied: an atom or a `||` group of arms,
/// each arm a conjunction of nodes.
enum AnyOfNode {
    Atom(String),
    AnyOf(Vec<Vec<AnyOfNode>>),
}

/// Splits `depstr` into its top-level conjunction of atoms and `||` groups,
/// keeping each arm apart so a caller can keep one arm instead of all of
/// them. `None` when `depstr` does not parse.
fn split_any_of(depstr: &str, use_flags: &HashSet<String>) -> Option<Vec<AnyOfNode>> {
    let tokens: Vec<String> = depstr.split_whitespace().map(String::from).collect();
    let reduced = portage_use_reduce::use_reduce_structured(
        &tokens,
        use_flags,
        portage_use_reduce::MatchMode::Normal,
    )
    .ok()?;
    let mut pos = 0;
    let nodes = parse_anyof_conjunction(&reduced, &mut pos)?;
    (pos == reduced.len()).then_some(nodes)
}

/// Reads one conjunction up to its closing `)` or the end.
fn parse_anyof_conjunction(tokens: &[String], pos: &mut usize) -> Option<Vec<AnyOfNode>> {
    let mut nodes = Vec::new();
    while let Some(tok) = tokens.get(*pos) {
        match tok.as_str() {
            ")" => break,
            "(" => {
                *pos += 1;
                let inner = parse_anyof_conjunction(tokens, pos)?;
                (*tokens.get(*pos)? == ")").then_some(())?;
                *pos += 1;
                nodes.extend(inner);
            }
            "||" => {
                *pos += 1;
                nodes.push(AnyOfNode::AnyOf(parse_anyof_group(tokens, pos)?));
            }
            _ => {
                nodes.push(AnyOfNode::Atom(tok.clone()));
                *pos += 1;
            }
        }
    }
    Some(nodes)
}

/// Reads a `|| ( ... )` group body into its arms.
fn parse_anyof_group(tokens: &[String], pos: &mut usize) -> Option<Vec<Vec<AnyOfNode>>> {
    (*tokens.get(*pos)? == "(").then_some(())?;
    *pos += 1;
    let mut arms = Vec::new();
    while tokens.get(*pos)? != ")" {
        if tokens[*pos] == "(" {
            *pos += 1;
            let arm = parse_anyof_conjunction(tokens, pos)?;
            (*tokens.get(*pos)? == ")").then_some(())?;
            *pos += 1;
            arms.push(arm);
        } else if tokens[*pos] == "||" {
            *pos += 1;
            arms.push(vec![AnyOfNode::AnyOf(parse_anyof_group(tokens, pos)?)]);
        } else {
            arms.push(vec![AnyOfNode::Atom(tokens[*pos].clone())]);
            *pos += 1;
        }
    }
    *pos += 1;
    arms.retain(|arm| !arm.is_empty());
    if arms.is_empty() { None } else { Some(arms) }
}

/// Whether every node of a conjunction is satisfied.
fn anyof_satisfied(nodes: &[AnyOfNode], satisfied: &dyn Fn(&str) -> bool) -> bool {
    nodes.iter().all(|node| match node {
        AnyOfNode::Atom(atom) => satisfied(atom),
        AnyOfNode::AnyOf(arms) => arms.iter().any(|arm| anyof_satisfied(arm, satisfied)),
    })
}

/// Whether a node is satisfied by `package.provided` alone: a `||` group
/// whose arm is all provided is satisfied and contributes no atoms.
fn anyof_provided_satisfied(nodes: &[AnyOfNode], provided: &dyn Fn(&str) -> bool) -> bool {
    nodes.iter().all(|node| match node {
        AnyOfNode::Atom(atom) => !atom.starts_with('!') && provided(atom),
        AnyOfNode::AnyOf(arms) => arms
            .iter()
            .any(|arm| anyof_provided_satisfied(arm, provided)),
    })
}

/// The atoms a conjunction keeps: its own atoms plus, for each `||` group
/// not satisfied by `package.provided`, the first arm all of whose packages
/// are healthy, else the first arm satisfied by the installed set.
fn collect_anyof_chosen(
    nodes: &[AnyOfNode],
    satisfied: &dyn Fn(&str) -> bool,
    healthy: &dyn Fn(&str) -> bool,
    provided: &dyn Fn(&str) -> bool,
    out: &mut Vec<String>,
) {
    for node in nodes {
        match node {
            AnyOfNode::Atom(atom) => out.push(atom.clone()),
            AnyOfNode::AnyOf(arms) => {
                if arms
                    .iter()
                    .any(|arm| anyof_provided_satisfied(arm, provided))
                {
                    continue;
                }
                let chosen = arms
                    .iter()
                    .find(|arm| anyof_satisfied(arm, healthy))
                    .or_else(|| arms.iter().find(|arm| anyof_satisfied(arm, satisfied)));
                if let Some(arm) = chosen {
                    collect_anyof_chosen(arm, satisfied, healthy, provided, out);
                }
            }
        }
    }
}

/// `_parent_atoms` of the depclean walk: child key -> `(parent cpv or set label, atom)`.
type ParentAtoms = HashMap<(String, String, String), Vec<(String, String)>>;

/// The live ebuild view per installed `(category, package, version)`: `None`
/// when the version is gone from the vdb-recorded repo.
type LiveView = HashMap<(String, String, String), Option<std::sync::Arc<HashMap<String, String>>>>;

/// The installed-metadata view the depclean walks read one package through:
/// the live ebuild overlay (`InstalledMetaLayer::Effective`) when
/// `dynamic_deps` holds, else the vdb snapshot (`Raw`). One cache serves the
/// whole pass — Portage applies the overlay once per instance and keeps it
/// (`FakeVartree.dynamic_deps_applied`).
struct DepMetaCache<'a> {
    root: &'a Path,
    repos: &'a [RepoConfig],
    dynamic_deps: bool,
    ignore_built_slot_operator_deps: bool,
    live: LiveView,
    memo: crate::MetaMemo,
}

impl<'a> DepMetaCache<'a> {
    fn dep_string(&mut self, category: &str, package: &str, version: &str, key: &str) -> String {
        // Only the overlay reads the ebuild: the vdb snapshot needs none.
        let live = self.dynamic_deps.then(|| {
            self.live
                .entry((
                    category.to_string(),
                    package.to_string(),
                    version.to_string(),
                ))
                .or_insert_with(|| {
                    crate::resolve::live_metadata_from_recorded_repo(
                        self.repos, self.root, category, package, version,
                    )
                })
                .clone()
        });
        let layer = if self.dynamic_deps {
            crate::resolve::InstalledMetaLayer::Effective
        } else {
            crate::resolve::InstalledMetaLayer::Raw
        };
        crate::resolve::installed_dep_string(crate::resolve::InstalledDepStringArgs {
            root: self.root,
            dynamic_deps: self.dynamic_deps,
            ignore_built_slot_operator_deps: self.ignore_built_slot_operator_deps,
            category,
            package,
            version,
            live: live.flatten().as_deref(),
            key,
            layer,
            memo: &mut self.memo,
        })
    }
}

/// One `--depclean` cycle notice: `pkg` is kept only because the packages in
/// `members` require each other (`members` holds `pkg` and at least one more).
#[derive(Debug, Clone)]
pub struct CycleSuggestion {
    pub pkg: InstalledPackage,
    pub members: Vec<InstalledPackage>,
}

/// Portage `_calc_depclean`'s unmerge-order pass (Portage actions):
/// topologically sorts the cleanlist digraph so each package unmerges *before*
/// what it depends on. Returns `(ordered, cleanlist)`: with no edges `ordered`
/// is `false` and the input order stands; otherwise the order is Portage's
/// repeated-root-node pop (all current roots at once, cpv-descending).
///
/// Each edge carries its `*DEPEND` key's `UnmergeDepPriority` (higher = harder;
/// `RDEPEND` bumps to -1 for a `slot_operator_built` atom, bug 916135). Cycles
/// break via the `ignore_priority_range` scan, popping just the cpv-max node.
/// One narrowing: `flat_dep_atoms` keeps every `||` branch (the walk above
/// keeps one), adding extra ordering edges -- the conservative direction.
#[cfg(test)]
pub(crate) fn topological_removal_order(
    root: &Path,
    repos: &[RepoConfig],
    dynamic_deps: bool,
    ignore_built_slot_operator_deps: bool,
    cleanlist: Vec<InstalledPackage>,
) -> (bool, Vec<InstalledPackage>) {
    let (ordered, cleanlist, _) = topological_removal_order_with_deps(
        root,
        repos,
        dynamic_deps,
        ignore_built_slot_operator_deps,
        cleanlist,
    );
    (ordered, cleanlist)
}

/// [`topological_removal_order`], also returning each package's dependents
/// that come earlier in the cleanlist (the ones that must unmerge first).
/// Portage: _emerge/actions.py, _calc_depclean
pub(crate) fn topological_removal_order_with_deps(
    root: &Path,
    repos: &[RepoConfig],
    dynamic_deps: bool,
    ignore_built_slot_operator_deps: bool,
    cleanlist: Vec<InstalledPackage>,
) -> (bool, Vec<InstalledPackage>, Option<UnmergeDeps>) {
    let n = cleanlist.len();
    if n < 2 {
        return (false, cleanlist, None);
    }
    let cand_strs: Vec<String> = cleanlist.iter().map(|p| p.match_str(root)).collect();
    // `deps[i]` = indices `j` that `cleanlist[i]` depends on (`i` unmerges
    // before `j`); `edge_prio[(i, j)]` = the highest priority seen for it.
    let mut deps: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut edge_prio: HashMap<(usize, usize), i32> = HashMap::new();
    let mut meta = DepMetaCache {
        root,
        repos,
        dynamic_deps,
        ignore_built_slot_operator_deps,
        live: HashMap::new(),
        memo: HashMap::new(),
    };
    for (i, p) in cleanlist.iter().enumerate() {
        let use_flags = read_vdb_flag_set(root, &p.category, &p.package, &p.version, "USE");
        for dep_key in ["DEPEND", "RDEPEND", "BDEPEND", "PDEPEND", "IDEPEND"] {
            let depstr = meta.dep_string(&p.category, &p.package, &p.version, dep_key);
            if depstr.trim().is_empty() {
                continue;
            }
            let Some(atoms) = flat_dep_atoms(&depstr, &use_flags) else {
                continue;
            };
            let base_prio = match dep_key {
                "IDEPEND" => 0,
                "RDEPEND" => -2,
                "PDEPEND" => -3,
                _ => -4, // DEPEND / BDEPEND
            };
            for atom_str in &atoms {
                let Some(atom) = portage_dep::parse_atom(atom_str) else {
                    continue;
                };
                // A blocker is no dependency: it orders nothing.
                if atom.blocker != portage_dep::Blocker::None {
                    continue;
                }
                // Portage `Atom.slot_operator_built`: `:=` with a sub-slot.
                let slot_op_built = atom.slot_operator == Some(portage_dep::SlotOperator::Equals)
                    && atom.sub_slot.is_some();
                let prio = if dep_key == "RDEPEND" && slot_op_built {
                    -1
                } else {
                    base_prio
                };
                for (j, q) in cleanlist.iter().enumerate() {
                    if i == j || q.category != atom.category || q.package != atom.package {
                        continue;
                    }
                    if portage_dep::match_from_list(atom_str, &[cand_strs[j].as_str()])
                        .is_some_and(|m| !m.is_empty())
                    {
                        if !deps[i].contains(&j) {
                            deps[i].push(j);
                        }
                        let e = edge_prio.entry((i, j)).or_insert(i32::MIN);
                        *e = (*e).max(prio);
                    }
                }
            }
        }
    }
    if deps.iter().all(|d| d.is_empty()) {
        return (false, cleanlist, None);
    }

    // `rev[j]` = the dependers `i` of `j` (its incoming edges).
    let mut rev: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut indeg = vec![0usize; n];
    for (i, d) in deps.iter().enumerate() {
        for &j in d {
            indeg[j] += 1;
            rev[j].push(i);
        }
    }
    let cpv_cmp = |a: &InstalledPackage, b: &InstalledPackage| {
        a.category
            .cmp(&b.category)
            .then_with(|| a.package.cmp(&b.package))
            .then_with(|| vercmp_ordering(&a.version, &b.version))
    };
    let mut done = vec![false; n];
    let mut result: Vec<InstalledPackage> = Vec::with_capacity(n);
    let remove =
        |k: usize, done: &mut [bool], indeg: &mut [usize], result: &mut Vec<InstalledPackage>| {
            done[k] = true;
            for &j in &deps[k] {
                if !done[j] {
                    indeg[j] -= 1;
                }
            }
            result.push(cleanlist[k].clone());
        };
    while result.len() < n {
        let mut ready: Vec<usize> = (0..n).filter(|&k| !done[k] && indeg[k] == 0).collect();
        if !ready.is_empty() {
            // Portage `nodes.sort(reverse=True)`: cpv descending; emit all.
            ready.sort_by(|&a, &b| cpv_cmp(&cleanlist[b], &cleanlist[a]));
            for k in ready {
                remove(k, &mut done, &mut indeg, &mut result);
            }
            continue;
        }
        // Genuine cycle -- Portage `ignore_priority_range` scan. Pop ONE.
        let mut popped = false;
        for ignore in [-4i32, -3, -2, -1, 0] {
            let mut cand: Vec<usize> = (0..n)
                .filter(|&k| {
                    !done[k]
                        && rev[k]
                            .iter()
                            .filter(|&&i| !done[i])
                            .all(|&i| edge_prio[&(i, k)] <= ignore)
                })
                .collect();
            if cand.is_empty() {
                continue;
            }
            cand.sort_by(|&a, &b| cpv_cmp(&cleanlist[b], &cleanlist[a]));
            remove(cand[0], &mut done, &mut indeg, &mut result);
            popped = true;
            break;
        }
        debug_assert!(popped, "ignore_priority == 0 must always yield a node");
        if !popped {
            break;
        }
    }
    let position: HashMap<String, usize> = result
        .iter()
        .enumerate()
        .map(|(idx, pkg)| (pkg.cpv(), idx))
        .collect();
    let cpv_of: Vec<String> = cleanlist.iter().map(InstalledPackage::cpv).collect();
    let unmerge_deps: UnmergeDeps = (0..n)
        .map(|i| {
            let cpv = cpv_of[i].clone();
            let earlier: BTreeSet<String> = rev[i]
                .iter()
                .filter(|&&dependent| position[&cpv_of[dependent]] < position[&cpv])
                .map(|&dependent| cpv_of[dependent].clone())
                .collect();
            (cpv, earlier)
        })
        .collect();
    (true, result, Some(unmerge_deps))
}

/// Portage `show_parents`' per-package rendering (Portage actions): one
/// `"<parent> requires <atom>, <atom>"` line per parent (atoms sorted by atom
/// package-name descending, then by text), then the lines sorted. Shared by both
/// cleanlists.
pub(crate) fn render_show_parents(edges: &[(String, String)]) -> Vec<String> {
    let mut by_parent: HashMap<&str, Vec<&str>> = HashMap::new();
    for (par, atom) in edges {
        let v = by_parent.entry(par.as_str()).or_default();
        if !v.contains(&atom.as_str()) {
            v.push(atom.as_str());
        }
    }
    let mut lines: Vec<String> = by_parent
        .into_iter()
        .map(|(par, mut atoms)| {
            atoms.sort_by(|a, b| {
                let pa = portage_dep::parse_atom(a)
                    .map(|x| x.package)
                    .unwrap_or_default();
                let pb = portage_dep::parse_atom(b)
                    .map(|x| x.package)
                    .unwrap_or_default();
                pb.cmp(&pa).then_with(|| a.cmp(b))
            });
            format!("{par} requires {}", atoms.join(", "))
        })
        .collect();
    lines.sort();
    lines
}

/// `package.provided` (`pkgsettings.pprovideddict`): true when `atom_str`'s
/// `cat/pkg` is listed and its constraint matches one of that cp's provided
/// CPVs (Portage `match_from_list(atom, pprovided)`). Same check the main
/// resolver's `pprovided_refs` logic performs.
/// Portage: depgraph, dep_check
pub(crate) fn pprovided_matches(atom_str: &str, package_provided: &[String]) -> bool {
    !package_provided.is_empty()
        && portage_dep::match_from_list(
            atom_str,
            &package_provided
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>(),
        )
        .is_some_and(|m| !m.is_empty())
}

/// Portage `_calc_depclean`'s `unresolved_deps()` check (Portage actions),
/// narrowed: a *kept* package's hard runtime dependency (`RDEPEND`/`PDEPEND` --
/// Portage `dep.priority > UnmergeDepPriority.SOFT`) that no *installed*
/// package satisfies. Non-empty halts with the unresolvable-dependencies block.
///
/// **Documented narrowings**: atoms inside `||` groups are not checked (the
/// reachability walk already keeps every alternative); libc-provider atoms are
/// never flagged (`strip_libc_deps` treats implicit libc deps as noise); the
/// "show the unevaluated atom" readability case is not reproduced.
/// Portage: actions, `find_libc_deps`
/// Arguments of [`unresolved_runtime_deps`].
pub(crate) struct UnresolvedRuntimeDepsArgs<'a> {
    pub(crate) root: &'a Path,
    pub(crate) repos: &'a [RepoConfig],
    pub(crate) dynamic_deps: bool,
    pub(crate) ignore_built_slot_operator_deps: bool,
    pub(crate) kept: &'a [&'a InstalledPackage],
    pub(crate) installed: &'a [InstalledPackage],
    pub(crate) libc_cps: &'a HashSet<(String, String)>,
    pub(crate) package_provided: &'a [String],
}

pub(crate) fn unresolved_runtime_deps(
    args: UnresolvedRuntimeDepsArgs<'_>,
) -> Vec<(String, String)> {
    let UnresolvedRuntimeDepsArgs {
        root,
        repos,
        dynamic_deps,
        ignore_built_slot_operator_deps,
        kept,
        installed,
        libc_cps,
        package_provided,
    } = args;
    // Sub-slot included: Portage `_match_slot` checks it whenever the atom
    // specifies one -- a built `foo:2/3=` dep needs slot 2 sub-slot 3.
    let installed_set = InstalledSet::new(installed, root, repos);

    let mut out: Vec<(String, String)> = Vec::new();
    let mut meta = DepMetaCache {
        root,
        repos,
        dynamic_deps,
        ignore_built_slot_operator_deps,
        live: HashMap::new(),
        memo: HashMap::new(),
    };
    for pkg in kept {
        let use_flags = read_vdb_flag_set(root, &pkg.category, &pkg.package, &pkg.version, "USE");
        let parent_cpv = pkg.cpv();
        for dep_key in ["RDEPEND", "PDEPEND", "IDEPEND"] {
            let depstr = meta.dep_string(&pkg.category, &pkg.package, &pkg.version, dep_key);
            if depstr.trim().is_empty() {
                continue;
            }
            let tokens: Vec<String> = depstr.split_whitespace().map(String::from).collect();
            let Ok(stream) = portage_use_reduce::use_reduce_structured(
                &tokens,
                &use_flags,
                portage_use_reduce::MatchMode::Normal,
            ) else {
                continue;
            };
            // Track `||`-group nesting: an atom under any `|| ( ... )` is
            // skipped (see the doc comment).
            let mut pending_anyof = false;
            let mut group_stack: Vec<bool> = Vec::new();
            for tok in stream {
                match tok.as_str() {
                    "||" => pending_anyof = true,
                    "(" => {
                        group_stack.push(pending_anyof);
                        pending_anyof = false;
                    }
                    ")" => {
                        group_stack.pop();
                    }
                    atom_str => {
                        if group_stack.iter().any(|&x| x) {
                            continue;
                        }
                        let Some(atom) = portage_dep::parse_atom(atom_str) else {
                            continue;
                        };
                        if atom.blocker != portage_dep::Blocker::None {
                            continue;
                        }
                        if libc_cps.contains(&(atom.category.clone(), atom.package.clone())) {
                            continue;
                        }
                        if pprovided_matches(atom_str, package_provided) {
                            continue;
                        }
                        if installed_set.matching(atom_str).is_empty() {
                            let edge = (atom_str.to_string(), parent_cpv.clone());
                            if !out.contains(&edge) {
                                out.push(edge);
                            }
                        }
                    }
                }
            }
        }
    }
    out.sort();
    out
}
/// Arguments of [`depclean_cleanlist`].
pub struct DepcleanCleanlistArgs<'a> {
    pub root: &'a Path,
    /// The `repos.conf` repos, for the dynamic-deps overlay: an installed
    /// package's `*DEPEND` is read through the live ebuild from the
    /// vdb-recorded repo when it still carries the version (Portage
    /// `FakeVartree._apply_dynamic_deps`, bug #368725 — a no-revbump
    /// `RDEPEND` change is visible to depclean without a reinstall).
    pub repos: &'a [RepoConfig],
    /// `--dynamic-deps` (default y): walk the live overlay above. With
    /// `--nodeps` the walk is off and the vdb snapshot stands.
    pub dynamic_deps: bool,
    /// `--ignore-built-slot-operator-deps`: the live string stands alone,
    /// without the vdb's own built `:=` atoms appended.
    pub ignore_built_slot_operator_deps: bool,
    /// `(atom, set_label)` -- the `@world` closure's seeds and which set token
    /// Portage `show_parents` would name as their parent (`@selected` for a
    /// `world` line, `@<name>` for a nested `world_sets` set). Display only.
    pub world_seeds: &'a [(String, String)],
    pub system_atoms: &'a [String],
    /// `@profile` atoms (the profile's unstarred `packages` lines): roots in
    /// every mode, like `@system`, and unaffected by `--deselect`.
    pub profile_atoms: &'a [String],
    pub args: &'a [String],
    /// Portage `action_depclean`'s `deselect` (default `true`): in `args` mode
    /// the `@selected`/`world` set is emptied (Portage actions), so a named
    /// package also in `world` is still removed. `--deselect=n` keeps `world`
    /// as a protection root instead. No effect without `args`.
    pub deselect: bool,
    /// `--depclean-lib-check` feedback: packages the caller's `NEEDED.ELF.2`
    /// soname scan found still needed at link level. Seeded as extra roots;
    /// empty on the first pass (and always with `--depclean-lib-check=n`).
    pub lib_protected_providers: &'a [InstalledPackage],
    /// `package.provided` (`config.package_provided`). See `pprovided_matches`.
    pub package_provided: &'a [String],
}

/// What a plan changes before a depclean looks at it.
pub struct DepcleanPlanEnd<'a> {
    /// Installed `cat/pkg-ver`s the plan replaces: they stay in the tree for
    /// matching, but their dependencies keep nothing.
    pub replaced: &'a HashSet<String>,
    /// Installed `cat/pkg-ver`s the plan's walk still needs (kept rows): extra roots.
    pub needed: &'a HashSet<String>,
}

/// The installed packages by `cat/pkg`, for matching dependency atoms.
struct InstalledSet<'a> {
    by_cp: HashMap<(&'a str, &'a str), Vec<(String, &'a InstalledPackage)>>,
    root: &'a Path,
    repos: &'a [RepoConfig],
}

impl<'a> InstalledSet<'a> {
    fn new(installed: &'a [InstalledPackage], root: &'a Path, repos: &'a [RepoConfig]) -> Self {
        let mut by_cp: HashMap<_, Vec<_>> = HashMap::new();
        for p in installed {
            by_cp
                .entry((p.category.as_str(), p.package.as_str()))
                .or_default()
                .push((p.match_str(root), p));
        }
        Self { by_cp, root, repos }
    }

    /// Every installed package `atom_str` matches. When no recorded slot is
    /// the one the atom names, the slot in the package's ebuild decides: the
    /// tree changed it and the consumer already asks for the new one. An atom
    /// written at build time (`:slot/sub=`) names what was there then, so it
    /// is not read that way.
    // Portage: depgraph.py, _iter_match_pkgs_atom
    fn matching(&self, atom_str: &str) -> Vec<&'a InstalledPackage> {
        let Some(atom) = portage_dep::parse_atom(atom_str) else {
            return Vec::new();
        };
        let cp = (atom.category.as_str(), atom.package.as_str());
        let Some(versions) = self.by_cp.get(&cp) else {
            return Vec::new();
        };
        let matches = |candidate: &str| {
            portage_dep::match_from_list(atom_str, &[candidate]).is_some_and(|m| !m.is_empty())
        };
        let recorded = versions.iter().filter(|(candidate, _)| matches(candidate));
        let found: Vec<_> = recorded.map(|(_, p)| *p).collect();
        let built = atom.slot_operator == Some(portage_dep::SlotOperator::Equals)
            && atom.sub_slot.is_some();
        if !found.is_empty() || atom.slot.is_none() || built {
            return found;
        }
        let in_tree = versions.iter().filter(|(_, p)| {
            self.tree_slot(p)
                .is_some_and(|slot| matches(&format!("{}:{slot}", p.cpv())))
        });
        in_tree.map(|(_, p)| *p).collect()
    }

    /// The packages a dependency atom requires. An atom naming a slot (or an
    /// exact version) requires what it matches; an atom without a slot is met
    /// by one package, the highest version, so an older slot nobody names
    /// stays removable (Portage's depclean resolves such an atom to one
    /// package).
    fn required_by(&self, atom_str: &str) -> Vec<&'a InstalledPackage> {
        let mut found = self.matching(atom_str);
        let unslotted = portage_dep::parse_atom(atom_str).is_some_and(|a| a.slot.is_none());
        if unslotted && found.len() > 1 {
            found.sort_by(|a, b| vercmp_ordering(&a.version, &b.version));
            found.drain(..found.len() - 1);
        }
        found
    }

    /// Whether `package.provided` or installed packages that all pass `good`
    /// meet the atom. A blocker asks for nothing.
    fn meets(
        &self,
        atom_str: &str,
        package_provided: &[String],
        good: &dyn Fn(&InstalledPackage) -> bool,
    ) -> bool {
        if atom_str.starts_with('!') || pprovided_matches(atom_str, package_provided) {
            return true;
        }
        let needed = self.required_by(atom_str);
        !needed.is_empty() && needed.into_iter().all(good)
    }

    /// `SLOT` in the ebuild of the installed version, from the repository it
    /// was installed from.
    fn tree_slot(&self, p: &InstalledPackage) -> Option<String> {
        let metadata = crate::resolve::live_metadata_from_recorded_repo(
            self.repos,
            self.root,
            &p.category,
            &p.package,
            &p.version,
        )?;
        let slot = metadata.get("SLOT")?.trim();
        (!slot.is_empty()).then(|| slot.to_string())
    }
}

/// The cpvs whose runtime dependencies are met by packages that are in the
/// result too: everything installed, less what is broken, less what needs
/// that. A package with unreadable dependencies counts as broken.
fn healthy_installed(
    meta: &mut DepMetaCache<'_>,
    installed: &InstalledSet<'_>,
    replaced: &HashSet<String>,
    package_provided: &[String],
) -> HashSet<String> {
    let mut healthy: HashMap<String, Vec<AnyOfNode>> = HashMap::new();
    for (_, p) in installed.by_cp.values().flatten() {
        // The dependencies of a package about to be replaced bind nothing.
        let needs = if replaced.contains(&p.cpv()) {
            Some(Vec::new())
        } else {
            runtime_needs(meta, p)
        };
        if let Some(needs) = needs {
            healthy.insert(p.cpv(), needs);
        }
    }
    loop {
        let good = |p: &InstalledPackage| healthy.contains_key(&p.cpv());
        let met = |atom: &str| installed.meets(atom, package_provided, &good);
        let broken: Vec<String> = healthy
            .iter()
            .filter(|(_, needs)| !anyof_satisfied(needs, &met))
            .map(|(cpv, _)| cpv.clone())
            .collect();
        if broken.is_empty() {
            return healthy.into_keys().collect();
        }
        for cpv in broken {
            healthy.remove(&cpv);
        }
    }
}

/// The runtime dependencies of an installed package; `None` when one of its
/// dependency strings cannot be read.
fn runtime_needs(meta: &mut DepMetaCache<'_>, p: &InstalledPackage) -> Option<Vec<AnyOfNode>> {
    let use_flags = read_vdb_flag_set(meta.root, &p.category, &p.package, &p.version, "USE");
    let mut needs = Vec::new();
    for key in ["RDEPEND", "PDEPEND", "IDEPEND"] {
        let depstr = meta.dep_string(&p.category, &p.package, &p.version, key);
        needs.extend(split_any_of(&depstr, &use_flags)?);
    }
    Some(needs)
}

/// Arguments of [`follow_dependencies`].
struct FollowDependenciesArgs<'a, 'm, 'w> {
    meta: &'w mut DepMetaCache<'m>,
    installed: &'w InstalledSet<'a>,
    /// The roots still to walk.
    queue: Vec<InstalledPackage>,
    reachable: &'w mut HashSet<(String, String, String)>,
    parent_atoms: &'w mut ParentAtoms,
    /// The `(parent, dependency key)` pairs that could not be read.
    unreadable: &'w mut Vec<(String, String)>,
    /// Packages whose dependencies keep nothing.
    replaced: &'w HashSet<String>,
    package_provided: &'w [String],
    /// Where an atom without a slot picks the highest version, keep its slot
    /// mates too (`--prune`).
    keep_slot_mates: bool,
}

/// Adds everything the queued packages depend on to `reachable`: the one walk
/// `--depclean` and `--prune` share. A `||` group keeps its first arm that
/// installed packages satisfy, as Portage's `dep_zapdeps` does for the
/// installed tree; later arms are not required by it.
// Portage: depgraph.py, _complete_graph
fn follow_dependencies(args: FollowDependenciesArgs<'_, '_, '_>) {
    let FollowDependenciesArgs {
        meta,
        installed,
        mut queue,
        reachable,
        parent_atoms,
        unreadable,
        replaced,
        package_provided,
        keep_slot_mates,
    } = args;
    let root = meta.root;
    let slot_of = |p: &InstalledPackage| read_vdb_slot(root, &p.category, &p.package, &p.version).0;
    let key = |p: &InstalledPackage| (p.category.clone(), p.package.clone(), p.version.clone());
    let healthy_cpvs = healthy_installed(meta, installed, replaced, package_provided);
    while let Some(p) = queue.pop() {
        if replaced.contains(&p.cpv()) {
            continue;
        }
        let use_flags = read_vdb_flag_set(root, &p.category, &p.package, &p.version, "USE");
        let parent_cpv = p.cpv();
        for dep_key in ["RDEPEND", "PDEPEND", "DEPEND", "BDEPEND", "IDEPEND"] {
            let depstr = meta.dep_string(&p.category, &p.package, &p.version, dep_key);
            if depstr.trim().is_empty() {
                continue;
            }
            let Some(nodes) = split_any_of(&depstr, &use_flags) else {
                unreadable.push((parent_cpv.clone(), dep_key.to_string()));
                continue;
            };
            let satisfied = |a: &str| installed.meets(a, package_provided, &|_| true);
            let healthy = |a: &str| {
                installed.meets(a, package_provided, &|p| healthy_cpvs.contains(&p.cpv()))
            };
            let provided = |a: &str| pprovided_matches(a, package_provided);
            let mut chosen = Vec::new();
            collect_anyof_chosen(&nodes, &satisfied, &healthy, &provided, &mut chosen);
            for atom_str in &chosen {
                // A blocker is no dependency: it keeps nothing.
                // `package.provided`: satisfied without adding a graph edge to the
                // installed provider (Portage dep_check intercept).
                if atom_str.starts_with('!') || pprovided_matches(atom_str, package_provided) {
                    continue;
                }
                let mut needed = installed.required_by(atom_str);
                if keep_slot_mates && let [highest] = needed[..] {
                    let slot = slot_of(highest);
                    needed.extend(
                        installed
                            .matching(atom_str)
                            .into_iter()
                            .filter(|p| p.version != highest.version && slot_of(p) == slot),
                    );
                }
                // Listed as the parent's USE makes it; matching ignores use deps.
                let shown = portage_dep::evaluate_atom_conditionals(atom_str, &use_flags)
                    .unwrap_or_else(|| atom_str.clone());
                for dep in needed {
                    parent_atoms
                        .entry(key(dep))
                        .or_default()
                        .push((parent_cpv.clone(), shown.clone()));
                    if reachable.insert(key(dep)) {
                        queue.push(dep.clone());
                    }
                }
            }
        }
    }
}

pub fn depclean_cleanlist(args: DepcleanCleanlistArgs<'_>) -> DepcleanResult {
    let none = HashSet::new();
    depclean_cleanlist_after(
        args,
        &DepcleanPlanEnd {
            replaced: &none,
            needed: &none,
        },
    )
}

/// [`depclean_cleanlist`] as it stands at the end of a plan.
// Portage: depgraph.py, _calc_depclean (the graph a depclean walks is the final tree)
pub fn depclean_cleanlist_after(
    args: DepcleanCleanlistArgs<'_>,
    end: &DepcleanPlanEnd<'_>,
) -> DepcleanResult {
    let DepcleanCleanlistArgs {
        root,
        repos,
        dynamic_deps,
        ignore_built_slot_operator_deps,
        world_seeds,
        system_atoms,
        profile_atoms,
        args,
        deselect,
        lib_protected_providers,
        package_provided,
    } = args;
    let installed = all_installed_packages(root);
    let installed_set = InstalledSet::new(&installed, root, repos);
    let key = |p: &InstalledPackage| (p.category.clone(), p.package.clone(), p.version.clone());
    let matched_by_args = |p: &InstalledPackage| -> bool {
        let cs = p.match_str(root);
        args.iter().any(|a| {
            portage_dep::parse_atom(a)
                .is_some_and(|pa| pa.category == p.category && pa.package == p.package)
                && portage_dep::match_from_list(a, &[cs.as_str()]).is_some_and(|m| !m.is_empty())
        })
    };

    // Roots.
    let mut reachable: HashSet<(String, String, String)> = HashSet::new();
    let mut queue: Vec<InstalledPackage> = Vec::new();
    // Portage `_dynamic_config._parent_atoms`: child key -> [(parent, atom)],
    // recording every resolving dep edge, not just the first puller.
    let mut parent_atoms: HashMap<(String, String, String), Vec<(String, String)>> = HashMap::new();
    let mut unreadable: Vec<(String, String)> = Vec::new();
    for (atom_str, label) in system_atoms
        .iter()
        .map(|a| (a.as_str(), "@system"))
        .chain(profile_atoms.iter().map(|a| (a.as_str(), "@profile")))
        .chain(
            // `args` mode drops the `@world` seeds (Portage empties `selected_set`)
            // unless `--deselect=n`; `@system` seeds in every mode.
            world_seeds
                .iter()
                .filter(|_| args.is_empty() || !deselect)
                .map(|(a, l)| (a.as_str(), l.as_str())),
        )
    {
        // `package.provided`: a seed atom this covers never becomes a graph root
        // (Portage intercepts before `_add_pkg`; the `-pc` "removed even if
        // in world" case). See `pprovided_matches`.
        if pprovided_matches(atom_str, package_provided) {
            continue;
        }
        for p in installed_set.required_by(atom_str) {
            parent_atoms
                .entry(key(p))
                .or_default()
                .push((label.to_string(), atom_str.to_string()));
            if reachable.insert(key(p)) {
                queue.push(p.clone());
            }
        }
    }
    if !args.is_empty() {
        // `args` mode: every installed package the args *don't* match is a
        // protected root (Portage `protected_set`); no edge is recorded for
        // the seed itself, since `show_parents` filters that parent out.
        for p in installed.iter() {
            if !matched_by_args(p) && reachable.insert(key(p)) {
                queue.push(p.clone());
            }
        }
    }
    // A package the plan's walk still needs is a root, as an installed package
    // the plan replaces no longer carries edges (see the queue loop).
    for p in installed.iter().filter(|p| end.needed.contains(&p.cpv())) {
        if reachable.insert(key(p)) {
            queue.push(p.clone());
        }
    }
    // `--depclean-lib-check` feedback: a still-needed provider becomes a root,
    // dropping it and its closure out of the cleanlist (Portage re-adds via
    // `_add_pkg` + `_complete_graph`). No parent edge for the provider itself.
    for p in lib_protected_providers {
        if reachable.insert(key(p)) {
            queue.push(p.clone());
        }
    }
    // A `||` group keeps its first arm that installed packages satisfy, as
    // Portage's `dep_zapdeps` does for the installed tree; later arms are not
    // required by it.
    let mut meta = DepMetaCache {
        root,
        repos,
        dynamic_deps,
        ignore_built_slot_operator_deps,
        live: HashMap::new(),
        memo: HashMap::new(),
    };
    follow_dependencies(FollowDependenciesArgs {
        meta: &mut meta,
        installed: &installed_set,
        queue,
        reachable: &mut reachable,
        parent_atoms: &mut parent_atoms,
        unreadable: &mut unreadable,
        replaced: end.replaced,
        package_provided,
        keep_slot_mates: false,
    });

    let mut cleanlist: Vec<InstalledPackage> = installed
        .iter()
        .filter(|p| !reachable.contains(&key(p)))
        .filter(|p| args.is_empty() || matched_by_args(p))
        .cloned()
        .collect();
    cleanlist.sort_by(|a, b| {
        a.category
            .cmp(&b.category)
            .then_with(|| a.package.cmp(&b.package))
            .then_with(|| vercmp_ordering(&a.version, &b.version))
    });

    // Portage `show_parents` for every *kept* package, cpv-sorted (no-args: all
    // reachable; args: only `args`-matched reachable ones).
    let mut kept: Vec<&InstalledPackage> = installed
        .iter()
        .filter(|p| reachable.contains(&key(p)))
        .filter(|p| args.is_empty() || matched_by_args(p))
        .collect();
    kept.sort_by(|a, b| {
        a.category
            .cmp(&b.category)
            .then_with(|| a.package.cmp(&b.package))
            .then_with(|| vercmp_ordering(&a.version, &b.version))
    });
    // Portage `show_cycle_suggestion`: only `args` mode asks, and only for the
    // packages the args name (`kept` above).
    let cycle_suggestions = if args.is_empty() {
        Vec::new()
    } else {
        // A cycle that `world` still wants through a package not named here is
        // needed by the user, not only by itself.
        let in_world: HashSet<_> = world_seeds
            .iter()
            .flat_map(|(atom, _)| installed_set.required_by(atom))
            .filter(|p| !matched_by_args(p))
            .map(key)
            .collect();
        cycle_suggestions(&kept, &parent_atoms, &reachable, &installed, &in_world)
    };

    let mut kept_parents: Vec<(InstalledPackage, Vec<String>)> = Vec::new();
    for p in kept {
        let Some(edges) = parent_atoms.get(&key(p)) else {
            continue;
        };
        let lines = render_show_parents(edges);
        if !lines.is_empty() {
            kept_parents.push((p.clone(), lines));
        }
    }

    // Portage `unresolved_deps()`, over *every* kept package (the full required
    // set, not just the `args`-matched ones).
    let all_kept: Vec<&InstalledPackage> = installed
        .iter()
        .filter(|p| reachable.contains(&key(p)))
        .collect();
    let unresolved = unresolved_runtime_deps(UnresolvedRuntimeDepsArgs {
        root,
        repos,
        dynamic_deps,
        ignore_built_slot_operator_deps,
        kept: &all_kept,
        installed: &installed,
        libc_cps: &libc_provider_cps(root),
        package_provided,
    });

    let required_count = reachable.len();
    let (ordered, cleanlist, unmerge_deps) = topological_removal_order_with_deps(
        root,
        repos,
        dynamic_deps,
        ignore_built_slot_operator_deps,
        cleanlist,
    );
    DepcleanResult {
        cleanlist,
        required_count,
        ordered,
        kept_parents,
        cycle_suggestions,
        unresolved,
        unreadable,
        unmerge_deps,
    }
}

/// Portage `show_cycle_suggestion` (`_calc_depclean`, `action == "depclean"`
/// with `args_set`) for each `kept` package. The graph is the reachable set with
/// one edge per recorded parent (`parent_atoms`); a package gets a notice when
/// its strongly connected component has at least two members and no member is
/// required by anything outside the component. `parent_atoms` records the
/// `@system` set as a parent and the protected packages as parents, but no
/// `@selected` parent in `args` mode, so `in_world` holds those members.
fn cycle_suggestions(
    kept: &[&InstalledPackage],
    parent_atoms: &ParentAtoms,
    reachable: &HashSet<(String, String, String)>,
    installed: &[InstalledPackage],
    in_world: &HashSet<(String, String, String)>,
) -> Vec<CycleSuggestion> {
    // One owned key per reachable node; the edge lookups below borrow these
    // instead of cloning three strings per probe.
    let nodes: Vec<(&InstalledPackage, (String, String, String))> = installed
        .iter()
        .map(|p| {
            (
                p,
                (p.category.clone(), p.package.clone(), p.version.clone()),
            )
        })
        .filter(|(_, key)| reachable.contains(key))
        .collect();
    let index_of: HashMap<&(String, String, String), usize> = nodes
        .iter()
        .enumerate()
        .map(|(i, (_, key))| (key, i))
        .collect();
    let cpv_index: HashMap<String, usize> = nodes
        .iter()
        .enumerate()
        .map(|(i, (p, _))| (p.cpv(), i))
        .collect();
    // `adj[parent]` lists every `child` that `parent` resolves.
    let mut adj: Vec<Vec<usize>> = vec![Vec::new(); nodes.len()];
    for (child_key, edges) in parent_atoms {
        let Some(&child) = index_of.get(child_key) else {
            continue;
        };
        for (parent_cpv, _) in edges {
            if let Some(&parent) = cpv_index.get(parent_cpv) {
                adj[parent].push(child);
            }
        }
    }
    let comp = strongly_connected_components(&adj);

    let mut out = Vec::new();
    for pkg in kept {
        let key = (
            pkg.category.clone(),
            pkg.package.clone(),
            pkg.version.clone(),
        );
        let Some(&me) = index_of.get(&key) else {
            continue;
        };
        let members: Vec<usize> = (0..nodes.len()).filter(|&i| comp[i] == comp[me]).collect();
        if members.len() < 2 {
            continue;
        }
        let member_cpvs: HashSet<String> = members.iter().map(|&i| nodes[i].0.cpv()).collect();
        let outside_parent = members.iter().any(|&i| {
            parent_atoms
                .get(&nodes[i].1)
                .is_some_and(|edges| edges.iter().any(|(p, _)| !member_cpvs.contains(p)))
        });
        if outside_parent || members.iter().any(|&i| in_world.contains(&nodes[i].1)) {
            continue;
        }
        out.push(CycleSuggestion {
            pkg: (*pkg).clone(),
            members: members.iter().map(|&i| nodes[i].0.clone()).collect(),
        });
    }
    out
}

/// Portage `emerge --prune`'s removal list (`_calc_depclean` with
/// `action="prune"`): seed the closure from every installed package *except*
/// non-highest versions matched by `args_set` (given atoms, or every
/// multi-version cp); the cleanlist is what the closure doesn't reach. Same
/// closure and order as `depclean_cleanlist`, same lib-check wiring.
///
/// **Deliberately out**: `--prune --nodeps`, the `--deselect` world-file
/// rewrite, and slot-operator rebuild edges.
/// Portage: actions, unmerge `_unmerge_display` prune branch
/// Arguments of [`prune_cleanlist`].
pub struct PruneCleanlistArgs<'a> {
    pub root: &'a Path,
    pub repos: &'a [RepoConfig],
    pub dynamic_deps: bool,
    pub ignore_built_slot_operator_deps: bool,
    pub args: &'a [String],
    // `--depclean-lib-check` feedback and `package.provided`: see
    // `depclean_cleanlist`'s params. `--prune` has no atom-seeded roots, so
    // `package.provided` only reaches the walk and `unresolved_deps()`.
    pub lib_protected_providers: &'a [InstalledPackage],
    pub package_provided: &'a [String],
}

pub fn prune_cleanlist(args: PruneCleanlistArgs<'_>) -> DepcleanResult {
    let PruneCleanlistArgs {
        root,
        repos,
        dynamic_deps,
        ignore_built_slot_operator_deps,
        args,
        lib_protected_providers,
        package_provided,
    } = args;
    let installed = all_installed_packages(root);
    let key = |p: &InstalledPackage| (p.category.clone(), p.package.clone(), p.version.clone());

    // Highest installed version per cp (Portage `pkgs_for_cp[-1]`).
    let mut highest: HashMap<(String, String), String> = HashMap::new();
    for p in installed.iter() {
        let cp = (p.category.clone(), p.package.clone());
        match highest.get(&cp) {
            Some(v) if vercmp_ordering(&p.version, v) != Ordering::Greater => {}
            _ => {
                highest.insert(cp, p.version.clone());
            }
        }
    }
    let is_highest = |p: &InstalledPackage| {
        highest
            .get(&(p.category.clone(), p.package.clone()))
            .is_some_and(|v| v == &p.version)
    };

    // `args_set`: the given atoms, or every multi-version cp with none
    // (Portage actions).
    let multi_version: HashSet<(String, String)> = {
        let mut counts: HashMap<(String, String), usize> = HashMap::new();
        for p in installed.iter() {
            *counts
                .entry((p.category.clone(), p.package.clone()))
                .or_default() += 1;
        }
        counts
            .into_iter()
            .filter(|(_, n)| *n > 1)
            .map(|(cp, _)| cp)
            .collect()
    };
    let matched_by_args = |p: &InstalledPackage| -> bool {
        if args.is_empty() {
            return multi_version.contains(&(p.category.clone(), p.package.clone()));
        }
        let cs = p.match_str(root);
        args.iter().any(|a| {
            portage_dep::parse_atom(a)
                .is_some_and(|pa| pa.category == p.category && pa.package == p.package)
                && portage_dep::match_from_list(a, &[cs.as_str()]).is_some_and(|m| !m.is_empty())
        })
    };

    // A candidate for pruning = a non-highest version its args_set matches;
    // everything else seeds the closure.
    let is_candidate = |p: &InstalledPackage| !is_highest(p) && matched_by_args(p);

    let mut reachable: HashSet<(String, String, String)> = HashSet::new();
    let mut queue: Vec<InstalledPackage> = Vec::new();
    // Portage `_parent_atoms`: only dep-walk edges here (the prune seeds come
    // from the internal protected-set roots, which `show_parents` filters out).
    let mut parent_atoms: HashMap<(String, String, String), Vec<(String, String)>> = HashMap::new();
    for p in installed.iter() {
        if !is_candidate(p) && reachable.insert(key(p)) {
            queue.push(p.clone());
        }
    }
    // `--depclean-lib-check` feedback -- see `depclean_cleanlist`.
    for p in lib_protected_providers {
        if reachable.insert(key(p)) {
            queue.push(p.clone());
        }
    }
    let mut meta = DepMetaCache {
        root,
        repos,
        dynamic_deps,
        ignore_built_slot_operator_deps,
        live: HashMap::new(),
        memo: HashMap::new(),
    };
    let installed_set = InstalledSet::new(&installed, root, repos);
    follow_dependencies(FollowDependenciesArgs {
        meta: &mut meta,
        installed: &installed_set,
        queue,
        reachable: &mut reachable,
        parent_atoms: &mut parent_atoms,
        // `--prune` seeds every other package as a root: nothing hangs on a
        // dependency string it cannot read.
        unreadable: &mut Vec::new(),
        replaced: &HashSet::new(),
        package_provided,
        keep_slot_mates: true,
    });

    let mut cleanlist: Vec<InstalledPackage> = installed
        .iter()
        .filter(|p| is_candidate(p) && !reachable.contains(&key(p)))
        .cloned()
        .collect();
    cleanlist.sort_by(|a, b| {
        a.category
            .cmp(&b.category)
            .then_with(|| a.package.cmp(&b.package))
            .then_with(|| vercmp_ordering(&a.version, &b.version))
    });

    // Portage `create_cleanlist`'s prune branch: `show_parents(pkg)` for every
    // `args_set`-matched *kept* version with a non-protected-set parent edge.
    let mut kept: Vec<&InstalledPackage> = installed
        .iter()
        .filter(|p| reachable.contains(&key(p)) && matched_by_args(p))
        .collect();
    kept.sort_by(|a, b| {
        a.category
            .cmp(&b.category)
            .then_with(|| a.package.cmp(&b.package))
            .then_with(|| vercmp_ordering(&a.version, &b.version))
    });
    let mut kept_parents: Vec<(InstalledPackage, Vec<String>)> = Vec::new();
    for p in kept {
        let Some(edges) = parent_atoms.get(&key(p)) else {
            continue;
        };
        let lines = render_show_parents(edges);
        if !lines.is_empty() {
            kept_parents.push((p.clone(), lines));
        }
    }

    let all_kept: Vec<&InstalledPackage> = installed
        .iter()
        .filter(|p| reachable.contains(&key(p)))
        .collect();
    let unresolved = unresolved_runtime_deps(UnresolvedRuntimeDepsArgs {
        root,
        repos,
        dynamic_deps,
        ignore_built_slot_operator_deps,
        kept: &all_kept,
        installed: &installed,
        libc_cps: &libc_provider_cps(root),
        package_provided,
    });

    let required_count = reachable.len();
    let (ordered, cleanlist, unmerge_deps) = topological_removal_order_with_deps(
        root,
        repos,
        dynamic_deps,
        ignore_built_slot_operator_deps,
        cleanlist,
    );
    DepcleanResult {
        cleanlist,
        required_count,
        ordered,
        kept_parents,
        cycle_suggestions: Vec::new(),
        unresolved,
        // `--prune` seeds every installed package as a root: nothing hangs on a
        // dependency string it cannot read.
        unreadable: Vec::new(),
        unmerge_deps,
    }
}

/// One cp's `emerge --prune --nodeps` split: `best_version` is
/// `protected` (kept), `other_versions` (ascending) are all `selected`
/// for removal.
#[derive(Debug, Clone)]
pub struct PruneNodepsCp {
    pub category: String,
    pub package: String,
    pub best_version: String,
    pub other_versions: Vec<String>,
}

/// Portage `emerge --prune --nodeps` (Portage unmerge, routed *instead of*
/// `_calc_depclean`): no dependency check -- per matched cp, protect the "best"
/// version (highest; highest `COUNTER` on a same-slot collision, never hit in
/// fixtures), select the rest. With `args` the split is over each atom's match
/// set; without, over every installed cp (Portage `vardb.cp_all()`), skipping
/// single-version cps.
pub fn prune_nodeps_selection(root: &Path, args: &[String]) -> Vec<PruneNodepsCp> {
    let installed = all_installed_packages(root);
    let matched: Vec<&InstalledPackage> = if args.is_empty() {
        installed.iter().collect()
    } else {
        installed
            .iter()
            .filter(|p| {
                let cs = p.match_str(root);
                args.iter().any(|a| {
                    portage_dep::parse_atom(a)
                        .is_some_and(|pa| pa.category == p.category && pa.package == p.package)
                        && portage_dep::match_from_list(a, &[cs.as_str()])
                            .is_some_and(|m| !m.is_empty())
                })
            })
            .collect()
    };

    let mut by_cp: HashMap<(String, String), Vec<String>> = HashMap::new();
    for p in matched {
        by_cp
            .entry((p.category.clone(), p.package.clone()))
            .or_default()
            .push(p.version.clone());
    }
    let mut out: Vec<PruneNodepsCp> = Vec::new();
    for ((category, package), mut versions) in by_cp {
        versions.sort_by(|a, b| vercmp_ordering(a, b));
        versions.dedup();
        if versions.len() < 2 {
            continue;
        }
        let best_version = versions.pop().unwrap();
        out.push(PruneNodepsCp {
            category,
            package,
            best_version,
            other_versions: versions,
        });
    }
    out.sort_by(|a, b| a.category.cmp(&b.category).then(a.package.cmp(&b.package)));
    out
}

/// Portage `emerge --clean`'s selection (Portage unmerge): like
/// `--prune --nodeps` but **per slot** -- for every `(cp, slot)` keep only the
/// highest version. Same `COUNTER`-tiebreak narrowing as
/// [`prune_nodeps_selection`], and no `sys-apps/portage` self-skip (Portage
/// `unmerge` explicitly skips it for `--clean`).
pub fn clean_selection(root: &Path, args: &[String]) -> Vec<PruneNodepsCp> {
    let installed = all_installed_packages(root);
    let matched: Vec<&InstalledPackage> = if args.is_empty() {
        installed.iter().collect()
    } else {
        installed
            .iter()
            .filter(|p| {
                let cs = p.match_str(root);
                args.iter().any(|a| {
                    portage_dep::parse_atom(a)
                        .is_some_and(|pa| pa.category == p.category && pa.package == p.package)
                        && portage_dep::match_from_list(a, &[cs.as_str()])
                            .is_some_and(|m| !m.is_empty())
                })
            })
            .collect()
    };

    let mut by_cp_slot: HashMap<(String, String, String), Vec<String>> = HashMap::new();
    for p in matched {
        by_cp_slot
            .entry((p.category.clone(), p.package.clone(), p.slot.clone()))
            .or_default()
            .push(p.version.clone());
    }
    // Collapse back to one entry per cp (Portage regroups by cp), unioning
    // the per-slot removal sets.
    let mut by_cp: HashMap<(String, String), (String, Vec<String>)> = HashMap::new();
    for ((category, package, _slot), mut versions) in by_cp_slot {
        versions.sort_by(|a, b| vercmp_ordering(a, b));
        versions.dedup();
        if versions.len() < 2 {
            continue;
        }
        let best = versions.pop().unwrap();
        let entry = by_cp
            .entry((category, package))
            .or_insert_with(|| (best.clone(), Vec::new()));
        entry.1.extend(versions);
        if vercmp_ordering(&best, &entry.0) == std::cmp::Ordering::Greater {
            entry.0 = best;
        }
    }
    let mut out: Vec<PruneNodepsCp> = by_cp
        .into_iter()
        .map(|((category, package), (best_version, mut other))| {
            other.sort_by(|a, b| vercmp_ordering(a, b));
            other.dedup();
            PruneNodepsCp {
                category,
                package,
                best_version,
                other_versions: other,
            }
        })
        .collect();
    out.sort_by(|a, b| a.category.cmp(&b.category).then(a.package.cmp(&b.package)));
    out
}

/// Portage `strip_slots` (Portage dep) for one atom:
/// rewrites a "built" slot-operator atom (`cat/pkg:2=`, the concrete slot
/// Portage records in the vdb) back to `cat/pkg:=`, so `deps_changed`'s
/// vdb-vs-ebuild comparison doesn't flag every `:=` dep as changed. Only
/// `slot_operator == "="` with an explicit slot; the slot expression is unique
/// in an atom string, so a single leftmost replacement is safe.
pub(crate) fn strip_slot_operator_one(tok: &str) -> String {
    let Some(atom) = portage_dep::parse_atom(tok) else {
        return tok.to_string();
    };
    if atom.slot_operator != Some(portage_dep::SlotOperator::Equals) {
        return tok.to_string();
    }
    let Some(slot) = atom.slot.as_deref() else {
        return tok.to_string();
    };
    let slot_text = match atom.sub_slot.as_deref() {
        Some(sub) => format!(":{slot}/{sub}="),
        None => format!(":{slot}="),
    };
    tok.replacen(&slot_text, ":=", 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chosen_with_health(
        depstr: &str,
        installed: &[&str],
        healthy: &[&str],
        provided: &[&str],
    ) -> Vec<String> {
        let nodes = split_any_of(depstr, &HashSet::new()).unwrap();
        let provided_refs: Vec<String> = provided.iter().map(|p| (*p).to_string()).collect();
        let satisfied = |a: &str| installed.contains(&a) || pprovided_matches(a, &provided_refs);
        let is_healthy = |a: &str| healthy.contains(&a) || pprovided_matches(a, &provided_refs);
        let is_provided = |a: &str| pprovided_matches(a, &provided_refs);
        let mut out = Vec::new();
        collect_anyof_chosen(&nodes, &satisfied, &is_healthy, &is_provided, &mut out);
        out
    }

    fn chosen(depstr: &str, installed: &[&str], provided: &[&str]) -> Vec<String> {
        chosen_with_health(depstr, installed, installed, provided)
    }

    #[test]
    fn nested_or_arm_resolves_its_inner_group_first() {
        let dep = "|| ( ( app/a || ( app/b app/c ) ) app/d )";
        assert_eq!(
            chosen(dep, &["app/a", "app/b", "app/d"], &[]),
            ["app/a", "app/b"]
        );
        assert_eq!(
            chosen(
                "|| ( ( app/a app/b ) app/d )",
                &["app/a", "app/b", "app/d"],
                &[]
            ),
            ["app/a", "app/b"]
        );
    }

    #[test]
    fn an_arm_satisfied_by_package_provided_contributes_nothing() {
        let dep = "|| ( app/a app/b )";
        assert_eq!(chosen(dep, &["app/a"], &["app/b-1"]), Vec::<String>::new());
        assert_eq!(chosen(dep, &["app/a"], &[]), ["app/a"]);
    }

    #[test]
    fn a_broken_arm_gives_way_to_a_healthy_one_and_falls_back_when_none_is_healthy() {
        let dep = "|| ( virtual/v app/a )";
        assert_eq!(
            chosen_with_health(dep, &["virtual/v", "app/a"], &["app/a"], &[]),
            ["app/a"]
        );
        assert_eq!(
            chosen_with_health(dep, &["virtual/v", "app/a"], &[], &[]),
            ["virtual/v"]
        );
    }
}
