//! Keeps installed packages that the walk does not visit working.
//!
//! A plan may move a provider away from what such a package recorded. Then the
//! package follows (its own update or rebuild joins the plan), or the provider
//! stays where it is, or the plan is refused.

use super::co_upgrade::{can_merge, refusal_text};
use super::*;

/// A provider the plan moves and its new version (`cat/pkg-ver:slot/sub`).
type ProviderMove = ((String, String), String);

/// An installed package a plan breaks, with the moves that break it.
type Broken = (InstalledPackage, Vec<ProviderMove>);

/// The installed packages a plan leaves without what they need.
struct BrokenPackages {
    /// The plan must keep these working.
    protected: Vec<Broken>,
    /// Only packages the plan replaces needed these. They do not hold an
    /// update back; the user is told and can unmerge them.
    orphaned: Vec<Broken>,
}

impl BrokenPackages {
    fn of(ctx: &ResolveCtx<'_>, entries: &[GraphEntry]) -> Self {
        let check = InstalledCheck::new(ctx, entries);
        let broken = check.broken();
        let dropped = if broken.is_empty() {
            HashSet::new()
        } else {
            ctx.dropped_slot_op_consumers(entries)
        };
        let (orphaned, protected) = broken
            .into_iter()
            .partition(|(i, _)| dropped.contains(&(i.category.clone(), i.package.clone())));
        Self {
            protected,
            orphaned,
        }
    }
}

/// Whether the plan breaks an installed package it must keep working.
pub(crate) fn breaks_installed(ctx: &ResolveCtx<'_>, result: &GraphResult) -> bool {
    !BrokenPackages::of(ctx, &result.entries)
        .protected
        .is_empty()
}

/// Whether a plan's entries leave an installed package with a recorded dependency
/// unmet, using the same installed-check rule without a full resolver context.
pub(crate) fn breaks_installed_entries(
    root: &Path,
    gate: CategoryGate<'_>,
    config: &portage_profile::Config,
    bindings: bool,
    entries: &[GraphEntry],
) -> bool {
    !InstalledCheck::from_parts(root, gate, config, bindings, entries)
        .broken()
        .is_empty()
}

/// Names in the plan's notes the orphaned packages it leaves broken.
pub(crate) fn note_orphaned(ctx: &ResolveCtx<'_>, result: &mut GraphResult) {
    for (consumer, moves) in BrokenPackages::of(ctx, &result.entries).orphaned {
        let (texts, use_flags) = recorded_runtime(ctx.root, &consumer);
        let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
        for (provider, new) in moves {
            let atoms = provider_atoms(&texts, &use_flags, &provider);
            let refused = atoms
                .into_iter()
                .find(|a| !provider_atoms_accept(std::slice::from_ref(a), &new));
            let row = StalePinRefusal {
                consumer: consumer.cpv(),
                atom: refused.unwrap_or_else(|| format!("{}/{}", provider.0, provider.1)),
                provider: new.split(':').next().unwrap_or(&new).to_string(),
                no_ebuild: false,
                tree_pin: false,
            };
            let known =
                |r: &StalePinRefusal| (&r.consumer, &r.provider) == (&row.consumer, &row.provider);
            if !result.stale_pin_refusals.iter().any(known) {
                result.stale_pin_refusals.push(row);
            }
        }
    }
}

/// Reads the installed packages of the target root against a plan.
struct InstalledCheck<'a> {
    root: &'a Path,
    gate: CategoryGate<'a>,
    config: &'a portage_profile::Config,
    /// Whether the sub-slot of a `:=` binding counts.
    bindings: bool,
    /// The rows of the target root.
    entries: Vec<&'a GraphEntry>,
    /// What those rows merge.
    providers: Vec<ProviderMove>,
}

impl<'a> InstalledCheck<'a> {
    fn new(ctx: &'a ResolveCtx<'_>, entries: &'a [GraphEntry]) -> Self {
        let entries: Vec<&GraphEntry> = entries
            .iter()
            .enumerate()
            .filter(|(i, e)| {
                !e.targets_running_root
                    && !(ctx.onlydeps && onlydeps_leaves_out(entries, *i, &ctx.top_level_cps))
            })
            .map(|(_, e)| e)
            .collect();
        Self::from_refs(
            ctx.root,
            ctx.gate(),
            ctx.config,
            ctx.rebuild_if_new_slot && !ctx.ignore_built_slot_operator_deps,
            entries,
        )
    }

    fn from_parts(
        root: &'a Path,
        gate: CategoryGate<'a>,
        config: &'a portage_profile::Config,
        bindings: bool,
        entries: &'a [GraphEntry],
    ) -> Self {
        let entries: Vec<&GraphEntry> =
            entries.iter().filter(|e| !e.targets_running_root).collect();
        Self::from_refs(root, gate, config, bindings, entries)
    }

    fn from_refs(
        root: &'a Path,
        gate: CategoryGate<'a>,
        config: &'a portage_profile::Config,
        bindings: bool,
        entries: Vec<&'a GraphEntry>,
    ) -> Self {
        let mut providers: Vec<ProviderMove> =
            entries.iter().filter_map(|e| moved_provider(e)).collect();
        providers.sort();
        Self {
            root,
            gate,
            config,
            bindings,
            entries,
            providers,
        }
    }

    /// Every installed package that stays and whose recorded dependencies the plan breaks.
    fn broken(&self) -> Vec<Broken> {
        let mut installed = all_installed_packages(self.root).to_vec();
        installed.sort_by_key(InstalledPackage::cpv);
        installed
            .into_iter()
            .filter(|_| !self.providers.is_empty())
            .filter(|i| stays(&self.entries, i))
            .filter_map(|consumer| {
                let moves = self.breaking_moves(&consumer);
                (!moves.is_empty()).then_some((consumer, moves))
            })
            .collect()
    }

    /// The moves away from what the consumer's record needs: the installed
    /// versions met it, those left at the end of the plan do not.
    fn breaking_moves(&self, consumer: &InstalledPackage) -> Vec<ProviderMove> {
        let (texts, use_flags) = recorded_runtime(self.root, consumer);
        // The plan has rebuilt what it could: a stale `:=` binding left over
        // holds the provider like a pin. Without a visible ebuild it is only named to
        // the user.
        let name = format!("{}/{}", consumer.category, consumer.package);
        let bindings = self.bindings && can_merge(self.gate, self.config, &name);
        let breaks = |provider: &(String, String)| {
            let name = format!("{}/{}", provider.0, provider.1);
            // Most packages do not name the provider at all.
            if !texts.iter().any(|t| t.contains(&name)) {
                return false;
            }
            let record = recorded_tree(&texts, &use_flags, provider);
            let meets = |versions: Vec<String>| {
                let versions = ProviderVersions {
                    provider,
                    versions,
                    bindings,
                };
                record.iter().all(|node| versions.meet(node))
            };
            let (before, after) = self.versions(provider);
            meets(before) && !meets(after)
        };
        let moves = self
            .providers
            .iter()
            .filter(|(provider, _)| breaks(provider));
        moves.cloned().collect()
    }

    /// The installed versions of `provider`, and those at the end of the plan.
    fn versions(&self, provider: &(String, String)) -> (Vec<String>, Vec<String>) {
        let mut before = Vec::new();
        let mut after = Vec::new();
        for i in installed_refs(self.root, &provider.0, &provider.1) {
            let pkg = InstalledPackage {
                category: provider.0.clone(),
                package: provider.1.clone(),
                version: i.version,
                slot: i.slot,
            };
            // match-str-ok: installed ref fields, not a Candidate
            let text = format!("{}:{}/{}", pkg.cpv(), pkg.slot, i.sub_slot);
            if stays(&self.entries, &pkg) {
                after.push(text.clone());
            }
            before.push(text);
        }
        let merged = self.providers.iter();
        after.extend(merged.filter(|m| m.0 == *provider).map(|m| m.1.clone()));
        (before, after)
    }
}

/// Whether no row of the plan replaces or removes this installed package.
fn stays(entries: &[&GraphEntry], i: &InstalledPackage) -> bool {
    !entries.iter().any(|e| {
        (&e.category, &e.package) == (&i.category, &i.package)
            && match &e.outcome {
                PretendOutcome::Uninstall { version } => *version == i.version,
                outcome => {
                    merge_bound_version(outcome).is_some()
                        && e.slot.as_deref().unwrap_or("0") == i.slot
                }
            }
    })
}

/// The package a row merges and its rendered new version.
fn moved_provider(e: &GraphEntry) -> Option<ProviderMove> {
    let version = merge_bound_version(&e.outcome)?;
    let slot = e.slot.as_deref().unwrap_or("0");
    let sub = e.sub_slot.as_deref().unwrap_or(slot);
    Some((
        (e.category.clone(), e.package.clone()),
        // match-str-ok: merge-list entry (Option slot/sub-slot), not a Candidate
        format!("{}/{}-{version}:{slot}/{sub}", e.category, e.package),
    ))
}

/// The recorded dependency strings as one conjunction. A string that does not
/// reduce asks for every atom it has on the provider.
fn recorded_tree(
    texts: &[String],
    use_flags: &HashSet<String>,
    provider: &(String, String),
) -> Vec<DepTree> {
    let mut out = Vec::new();
    for text in texts {
        let tokens: Vec<String> = text.split_whitespace().map(String::from).collect();
        match crate::resolve::cycle_report::reduced_dep_tree(&tokens, use_flags) {
            Some(tree) => out.extend(tree),
            None => {
                let atoms = provider_atoms(&[text], use_flags, provider);
                out.extend(atoms.into_iter().map(DepTree::Atom));
            }
        }
    }
    out
}

/// Versions of one provider (`cat/pkg-ver:slot/sub`) to read a record against.
struct ProviderVersions<'a> {
    provider: &'a (String, String),
    versions: Vec<String>,
    /// Whether the sub-slot of a `:=` binding counts.
    bindings: bool,
}

impl ProviderVersions<'_> {
    /// Whether the record holds as far as this provider goes: everything that
    /// names another package counts as met.
    fn meet(&self, node: &DepTree) -> bool {
        match node {
            DepTree::AllOf(all) => all.iter().all(|n| self.meet(n)),
            DepTree::AnyOf(any) => any.iter().any(|n| self.meet(n)),
            DepTree::Atom(text) => {
                let Some(atom) = parse_dep_atom(text, "co_upgrade") else {
                    return true;
                };
                let named = (&atom.category, &atom.package) == (&self.provider.0, &self.provider.1);
                if !named || atom.blocker != portage_dep::Blocker::None {
                    return true;
                }
                let mut wanted = portage_dep::without_use(text).to_string();
                if !self.bindings
                    && atom.sub_slot.is_some()
                    && let Some((slot, _)) = wanted.rsplit_once('/')
                {
                    wanted = slot.to_string();
                }
                let atom = [wanted];
                self.versions
                    .iter()
                    .any(|v| provider_atoms_accept(&atom, v))
            }
        }
    }
}

/// A walk that keeps the broken packages working: its request, and what it
/// does for them.
pub(crate) struct PinHold {
    pub(crate) request: ResolveRequest,
    /// The providers that stay where they are.
    pub(crate) providers: Vec<(String, String)>,
    /// `(consumer cpv, provider cp)` per held pin, for the refusal message.
    pub(crate) pins: Vec<(String, String)>,
    /// `(consumer cp, provider cp)` per consumer that moves along.
    pub(crate) followers: Vec<Followers>,
}

impl PinHold {
    /// `None` when `result` breaks no installed package, or without a world:
    /// then nobody is protected.
    pub(crate) fn new(
        ctx: &ResolveCtx<'_>,
        req: &ResolveRequest,
        result: &GraphResult,
        follow: bool,
    ) -> Option<Self> {
        let mut hold = Self {
            request: req.clone(),
            providers: Vec::new(),
            pins: Vec::new(),
            followers: Vec::new(),
        };
        (!ctx.config.complete_seed_atoms.is_empty() && hold.extend(ctx, result, follow))
            .then_some(hold)
    }

    /// Adds the packages `result` breaks; false when it breaks none. With
    /// `follow`, a package with a version for the new provider is asked to move
    /// along. Any other becomes a root of the complete graph (as a world member
    /// is), so the walk keeps the provider and the skip block names the pin. No
    /// request atom lifts the hold.
    pub(crate) fn extend(
        &mut self,
        ctx: &ResolveCtx<'_>,
        result: &GraphResult,
        follow: bool,
    ) -> bool {
        let broken = BrokenPackages::of(ctx, &result.entries).protected;
        if broken.is_empty() {
            return false;
        }
        let mut followers = Vec::new();
        for (consumer, moves) in broken {
            if follow && let Some(routes) = follow_routes(ctx, &consumer, &moves) {
                followers.push((consumer, moves, routes));
                continue;
            }
            seed_consumer(&mut self.request, &consumer);
            for (provider, _) in moves {
                self.pins
                    .push((consumer.cpv(), format!("{}/{}", provider.0, provider.1)));
                self.providers.push(provider);
            }
        }
        // Nobody follows a provider that stays where it is.
        for (consumer, moves, routes) in followers {
            if !moves.iter().any(|(p, _)| self.providers.contains(p)) {
                self.follow(&consumer, moves, routes);
            }
        }
        self.providers.sort();
        self.providers.dedup();
        self.pins.sort();
        self.pins.dedup();
        true
    }

    /// Asks for `consumer` at the version that accepts the new providers.
    fn follow(
        &mut self,
        consumer: &InstalledPackage,
        moves: Vec<ProviderMove>,
        routes: Vec<Route>,
    ) {
        let name = format!("{}/{}", consumer.category, consumer.package);
        for route in routes {
            self.request.atoms.extend(route.asks);
            if route.version == consumer.version {
                self.request.atoms.push(name.clone());
                self.request.reinstall_atoms.push(name.clone());
            } else {
                self.request
                    .atoms
                    .push(format!("={name}-{}", route.version));
            }
        }
        self.request.atoms.dedup();
        let cp = (consumer.category.clone(), consumer.package.clone());
        let followed = moves
            .into_iter()
            .map(|(provider, _)| (cp.clone(), provider));
        self.followers.extend(followed);
    }
}

/// How `consumer` can follow every one of `moves`, or `None`.
fn follow_routes(
    ctx: &ResolveCtx<'_>,
    consumer: &InstalledPackage,
    moves: &[ProviderMove],
) -> Option<Vec<Route>> {
    let holder = (
        consumer.category.clone(),
        consumer.package.clone(),
        consumer.version.clone(),
    );
    let route = |(provider, new): &ProviderMove| {
        holder_has_route(HolderRouteArgs {
            gate: ctx.gate(),
            config: ctx.config,
            root: ctx.root,
            holder: &holder,
            provider,
            new_provider: std::slice::from_ref(new),
            with_bdeps: ctx.with_bdeps,
        })
    };
    moves.iter().map(route).collect()
}

/// Makes the consumer a root of the complete graph, as a world member is.
fn seed_consumer(request: &mut ResolveRequest, consumer: &InstalledPackage) {
    let seed = format!("{}/{}", consumer.category, consumer.package);
    if !request.config.complete_seed_atoms.contains(&seed) {
        request.config.complete_seed_atoms.push(seed);
    }
}

/// The refusal when no walk found a plan that keeps every installed package working.
pub(crate) fn no_sound_plan(ctx: &ResolveCtx<'_>, result: &GraphResult) -> Option<String> {
    let broken = BrokenPackages::of(ctx, &result.entries).protected;
    let (consumer, moves) = broken.first()?;
    let ((category, package), new) = moves.first()?;
    let new = new.split(':').next().unwrap_or(new);
    let consumer = consumer.cpv();
    Some(format!(
        "!!! No plan found that keeps {consumer} working: it needs the installed\n\
         !!! {category}/{package}, which the update would replace with {new}.\n\
         !!! Unmerge {consumer}, or leave the package alone with --exclude {category}/{package}."
    ))
}

/// The refusal text when the held walk had to drop a package the user wants
/// installed (a world or requested package the first walk would newly merge)
/// because no visible version of it accepts the provider staying put. `None`
/// when the held plan is consistent. Never end with a package left unmet.
pub(crate) fn hold_refusal(
    req: &ResolveRequest,
    result: &GraphResult,
    held: &GraphResult,
    hold: &PinHold,
) -> Option<String> {
    let wanted = |cat: &str, pkg: &str| {
        req.atoms
            .iter()
            .chain(&req.config.complete_seed_atoms)
            .filter_map(|a| parse_dep_atom(a, "co_upgrade"))
            .any(|a| (a.category.as_str(), a.package.as_str()) == (cat, pkg))
    };
    let dropped: Vec<String> = result
        .entries
        .iter()
        .filter(|e| {
            matches!(e.outcome, PretendOutcome::New { .. }) && wanted(&e.category, &e.package)
        })
        .filter(|e| {
            !held
                .entries
                .iter()
                .any(|h| (&h.category, &h.package) == (&e.category, &e.package))
        })
        .map(|e| format!("{}/{}", e.category, e.package))
        .collect();
    if dropped.is_empty() {
        return held_conflict_message(result, held, hold);
    }
    let (consumer, provider) = hold.pins.first()?;
    Some(hold_message(&dropped.join(", "), consumer, provider))
}

/// The refusal text when something in the held walk still demands another
/// version of a held provider.
fn held_conflict_message(
    result: &GraphResult,
    held: &GraphResult,
    hold: &PinHold,
) -> Option<String> {
    let conflict = held.slot_conflicts.iter().find(|c| {
        let same = |o: &SlotConflict| (&o.category, &o.package) == (&c.category, &c.package);
        hold.providers
            .contains(&(c.category.clone(), c.package.clone()))
            && !result.slot_conflicts.iter().any(same)
    })?;
    let provider = format!("{}/{}", conflict.category, conflict.package);
    let consumers: Vec<&str> = hold
        .pins
        .iter()
        .filter(|(_, held)| *held == provider)
        .map(|(consumer, _)| consumer.as_str())
        .collect();
    // A parent the installed version suits asks for nothing else.
    let suits = |atom: &str| {
        let kept = conflict.instances.iter().filter(|i| i.installed);
        kept.into_iter().any(|i| {
            // match-str-ok: a conflict instance's fields, not a Candidate
            let version = format!("{provider}-{}:{}/{}", i.version, conflict.slot, i.sub_slot);
            provider_atoms_accept(&[atom.to_string()], &version)
        })
    };
    let mut wanted_by: Vec<&str> = conflict
        .instances
        .iter()
        .filter(|i| !i.installed)
        .flat_map(|i| &i.parents)
        .filter(|p| !p.installed && !suits(&p.atom))
        .map(|p| match p.parent_cpv.split_once(':') {
            Some((cpv, _)) => cpv,
            None => p.atom.as_str(),
        })
        .collect();
    wanted_by.sort_unstable();
    wanted_by.dedup();
    let wanted_by = wanted_by.join(", ");
    (!consumers.is_empty() && !wanted_by.is_empty()).then(|| {
        refusal_text(
            &wanted_by,
            &wanted_by,
            &consumers,
            &provider,
            &format!("{wanted_by} asks for another version"),
        )
    })
}

/// Whether the held walk may replace the first one: it holds back nothing the
/// first walk did not, apart from the held providers.
pub(crate) fn hold_is_clean(
    result: &GraphResult,
    again: &GraphResult,
    held: &[(String, String)],
) -> bool {
    again.skipped_updates.iter().all(|row| {
        held.contains(&(row.category.clone(), row.package.clone()))
            || result.skipped_updates.iter().any(|old| {
                (&old.category, &old.package, &old.slot, &old.atom)
                    == (&row.category, &row.package, &row.slot, &row.atom)
            })
    })
}

/// Whether a solved engine plan leaves an installed package or a planned
/// build without a dependency it needs. Such a plan goes to the default walk,
/// which follows, holds or refuses the broken installed package and solves
/// build deps.
pub(crate) fn plan_leaves_dependency_unmet(
    req: &ResolveRequest,
    repos: &[RepoConfig],
    entries: &[GraphEntry],
) -> bool {
    if req.onlydeps
        || !entries.iter().any(|entry| {
            crate::merge_bound_version(&entry.outcome).is_some()
                || matches!(entry.outcome, PretendOutcome::Uninstall { .. })
        })
    {
        return false;
    }
    let installed = all_installed_packages(&req.root);
    let categories = req
        .categories
        .clone()
        .unwrap_or_else(|| std::rc::Rc::new(super::Categories::load(repos, &req.config_root)));
    let gate = super::CategoryGate::new(repos, &categories, &req.config_root);
    let bindings = req.rebuild_if_new_slot && !req.ignore_built_slot_operator_deps;
    super::breaks_installed_entries(&req.root, gate, &req.config, bindings, entries)
        || planned_build_deps_unmet(req, &installed, entries)
}

/// One package in the installed state a plan passes through while it builds.
enum PlanPkg<'a> {
    Installed(&'a InstalledPackage),
    Planned(&'a GraphEntry),
}

/// Whether a merge-bound row's active build-time dependency is unmet by the
/// packages present when that row is built.
fn planned_build_deps_unmet(
    req: &ResolveRequest,
    installed: &[InstalledPackage],
    entries: &[GraphEntry],
) -> bool {
    if req.onlydeps
        || !entries.iter().any(|entry| {
            crate::merge_bound_version(&entry.outcome).is_some()
                && entry.deps.iter().any(|edge| {
                    edge.priority.buildtime && !edge.priority.optional && !edge.disjunctive
                })
        })
    {
        return false;
    }
    let mut state: HashMap<(String, String), Vec<PlanPkg<'_>>> = HashMap::new();
    for inst in installed {
        state
            .entry((inst.category.clone(), inst.package.clone()))
            .or_default()
            .push(PlanPkg::Installed(inst));
    }
    for entry in entries {
        if crate::merge_bound_version(&entry.outcome).is_some() && !entry.targets_running_root {
            for edge in &entry.deps {
                if !edge.priority.buildtime || edge.priority.optional || edge.disjunctive {
                    continue;
                }
                let atom_text = &edge.evaluated;
                let Some(atom) = parse_dep_atom(atom_text, "pubgrub_plan") else {
                    continue;
                };
                if atom.blocker != portage_dep::Blocker::None {
                    continue;
                }
                let key = (edge.category.clone(), edge.package.clone());
                let met = state.get(&key).is_some_and(|pkgs| {
                    pkgs.iter().any(|pkg| match pkg {
                        PlanPkg::Installed(inst) => {
                            super::super::pass_helpers::installed_instance_accepts(
                                super::super::pass_helpers::InstalledInstanceAcceptsArgs {
                                    root: &req.root,
                                    config: &req.config,
                                    key: &key,
                                    version: &inst.version,
                                    slot: &inst.slot,
                                    atom_text,
                                    atom: &atom,
                                },
                            )
                        }
                        PlanPkg::Planned(other) => {
                            super::super::cycle_break::atom_matches_entry(atom_text, other)
                        }
                    })
                });
                if !met {
                    return true;
                }
            }
            let cp = (entry.category.clone(), entry.package.clone());
            let slot = entry.slot.as_deref().unwrap_or("0");
            let list = state.entry(cp).or_default();
            list.retain(|pkg| match pkg {
                PlanPkg::Installed(inst) => inst.slot != slot,
                PlanPkg::Planned(other) => other.slot.as_deref().unwrap_or("0") != slot,
            });
            list.push(PlanPkg::Planned(entry));
        } else if let PretendOutcome::Uninstall { version } = &entry.outcome {
            let key = (entry.category.clone(), entry.package.clone());
            if let Some(list) = state.get_mut(&key) {
                list.retain(|pkg| match pkg {
                    PlanPkg::Installed(inst) => &inst.version != version,
                    PlanPkg::Planned(other) => {
                        crate::merge_bound_version(&other.outcome) != Some(version)
                    }
                });
            }
        }
    }
    false
}
