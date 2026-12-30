//! Keeps installed packages that the walk does not visit working.
//!
//! A plan may move a provider away from what such a package recorded. Then the
//! package follows (its own update or rebuild joins the plan), or the provider
//! stays where it is, or the plan is refused.

use super::co_upgrade::{can_merge, refusal_text};
use super::running_plan::build_atoms;
use super::*;

/// A provider the plan moves and its new version (`cat/pkg-ver:slot/sub`).
type ProviderMove = ((String, String), String);

/// An installed package a plan breaks, with the moves that break it.
type Broken = (InstalledPackage, Vec<ProviderMove>);

/// The installed packages a plan leaves without what they need.
#[derive(Default)]
pub(super) struct BrokenPackages {
    /// A depclean keeps these: the plan must keep them working.
    protected: Vec<Broken>,
    /// Nothing needs these, before this plan already.
    abandoned: Vec<Broken>,
    /// Nothing needs these once the packages the plan replaces are gone.
    dropped: Vec<Broken>,
}

impl BrokenPackages {
    /// Those of the target root.
    fn of(ctx: &ResolveCtx<'_>, entries: &[GraphEntry]) -> Self {
        let broken = InstalledCheck::new(ctx, entries, false).broken();
        let mut sets = ctx.config.complete_seed_atoms.clone();
        sets.extend(ctx.config.blocker_retry_seed_atoms.iter().cloned());
        // Without a world nobody can tell what a depclean would remove.
        if broken.is_empty() || sets.is_empty() {
            return Self {
                protected: broken,
                ..Self::default()
            };
        }
        sets.extend(ctx.atoms.iter().cloned());
        let rows = entries_of_root(ctx, entries, false);
        let mut found = Self::split(ctx, ctx.root, &sets, &rows, broken);
        let dropped = ctx.dropped_slot_op_consumers(entries);
        (found.dropped, found.abandoned) = found
            .abandoned
            .into_iter()
            .partition(|(i, _)| dropped.contains(&(i.category.clone(), i.package.clone())));
        found
    }

    /// Parts `broken` into what a depclean keeps at the end of `rows` and the rest.
    fn split(
        ctx: &ResolveCtx<'_>,
        root: &Path,
        sets: &[String],
        rows: &[GraphEntry],
        broken: Vec<Broken>,
    ) -> Self {
        let kept = kept_at_end(RemovalOrphansArgs {
            root,
            config: ctx.config,
            repos: &ctx.repos,
            dynamic_deps: ctx.dynamic_deps,
            ignore_built_slot_operator_deps: ctx.ignore_built_slot_operator_deps,
            seeds: sets,
            entries: rows,
        });
        let (protected, abandoned) = broken
            .into_iter()
            .partition(|(i, _)| kept.contains(&i.cpv()));
        Self {
            protected,
            abandoned,
            dropped: Vec::new(),
        }
    }

    /// Those of a separate running root, judged by that root's sets and by what
    /// the builds need there. All protected when it has no sets.
    pub(super) fn of_running_root(ctx: &ResolveCtx<'_>, entries: &[GraphEntry]) -> Option<Self> {
        let running = ctx.cross_root()?;
        let mut sets = ctx.config.running_seed_atoms.clone();
        if sets.is_empty() {
            return None;
        }
        let broken = InstalledCheck::new(ctx, entries, true).broken();
        if broken.is_empty() {
            return None;
        }
        sets.extend(build_atoms(ctx, entries));
        let rows = entries_of_root(ctx, entries, true);
        Some(Self::split(ctx, running, &sets, &rows, broken))
    }

    /// The message that refuses the plan for its first broken package; `place`
    /// names its root when there are two.
    pub(super) fn refusal(&self, place: &str) -> Option<String> {
        let (consumer, moves) = self.protected.first()?;
        let ((category, package), new) = moves.first()?;
        let new = new.split(':').next().unwrap_or(new);
        let consumer = consumer.cpv();
        Some(format!(
            "!!! No plan found that keeps {consumer} working{place}: it needs the installed\n\
             !!! {category}/{package}, which the update would replace with {new}.\n\
             !!! Unmerge {consumer}, or leave the package alone with --exclude {category}/{package}."
        ))
    }
}

/// The consumers no slot-operator scan may rebuild: those only replaced packages
/// reached, and those a depclean removes that no rebuild of theirs would mend.
pub(crate) fn unrebuildable(
    ctx: &ResolveCtx<'_>,
    entries: &[GraphEntry],
) -> HashSet<(String, String)> {
    let mut out = ctx.dropped_slot_op_consumers(entries);
    for (consumer, moves) in BrokenPackages::of(ctx, entries).abandoned {
        let mends = follow_routes(ctx, &consumer, &moves)
            .is_some_and(|routes| routes.iter().all(|r| r.version == consumer.version));
        if !mends {
            out.insert((consumer.category, consumer.package));
        }
    }
    out
}

/// Whether the plan breaks an installed package it must keep working.
pub(crate) fn breaks_installed(ctx: &ResolveCtx<'_>, result: &GraphResult) -> bool {
    !BrokenPackages::of(ctx, &result.entries)
        .protected
        .is_empty()
}

/// The installed instance of `provider` in the slot of `new`, as a match string.
fn replaced_instance(root: &Path, provider: &(String, String), new: &str) -> Option<String> {
    let slot = new.split(':').nth(1)?.split('/').next()?;
    all_installed_packages(root)
        .iter()
        .find(|i| {
            (&i.category, &i.package) == (&provider.0, &provider.1)
                && i.slot.split('/').next() == Some(slot)
        })
        .map(|i| i.match_str(root))
}

/// Names in the plan's notes the abandoned packages it leaves broken.
pub(crate) fn note_orphaned(ctx: &ResolveCtx<'_>, result: &mut GraphResult) {
    let target = BrokenPackages::of(ctx, &result.entries);
    let running = BrokenPackages::of_running_root(ctx, &result.entries).unwrap_or_default();
    let found = target.abandoned.into_iter().chain(target.dropped);
    let rows = found.map(|broken| (ctx.root, broken));
    let running_root = ctx.node_root(true);
    let rows = rows.chain(running.abandoned.into_iter().map(|b| (running_root, b)));
    for (root, (consumer, moves)) in rows {
        let (texts, use_flags) = recorded_runtime(root, &consumer);
        let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
        for (provider, new) in moves {
            let mut atoms = provider_atoms(&texts, &use_flags, &provider);
            // Only the atoms the replaced slot met are about this move.
            if let Some(old) = replaced_instance(root, &provider, &new)
                && !atoms.is_empty()
            {
                atoms.retain(|a| provider_atoms_accept(std::slice::from_ref(a), &old));
                if atoms.is_empty() {
                    continue;
                }
            }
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

/// Reads the installed packages of one root against a plan.
pub(super) struct InstalledCheck<'a> {
    root: &'a Path,
    gate: CategoryGate<'a>,
    pub(super) config: &'a portage_profile::Config,
    /// Whether the sub-slot of a `:=` binding counts.
    bindings: bool,
    /// The rows of that root.
    pub(super) entries: Vec<&'a GraphEntry>,
    /// What those rows merge.
    providers: Vec<ProviderMove>,
}

impl<'a> InstalledCheck<'a> {
    /// For the target root, or with `running` for the running root.
    pub(super) fn new(ctx: &'a ResolveCtx<'_>, entries: &'a [GraphEntry], running: bool) -> Self {
        let left_out =
            |i| ctx.onlydeps && !running && onlydeps_leaves_out(entries, i, &ctx.top_level_cps);
        let entries: Vec<&GraphEntry> = (0..entries.len())
            .filter(|&i| entries[i].targets_running_root == running && !left_out(i))
            .map(|i| &entries[i])
            .collect();
        let mut providers: Vec<ProviderMove> =
            entries.iter().filter_map(|e| moved_provider(e)).collect();
        providers.sort();
        Self {
            root: ctx.node_root(running),
            gate: ctx.gate(),
            config: ctx.config,
            bindings: ctx.rebuild_if_new_slot && !ctx.ignore_built_slot_operator_deps,
            entries,
            providers,
        }
    }

    /// The installed packages the plan leaves alone and breaks, by name.
    fn broken(&self) -> Vec<Broken> {
        if self.providers.is_empty() {
            return Vec::new();
        }
        let mut installed = all_installed_packages(self.root).to_vec();
        installed.sort_by_key(InstalledPackage::cpv);
        installed
            .into_iter()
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
            let meets = |instances: Vec<Instance>| {
                let versions = ProviderVersions {
                    provider,
                    instances,
                    bindings,
                    parent_use: &use_flags,
                };
                record.iter().all(|node| versions.meet(node))
            };
            meets(self.instances(provider, &[])) && !meets(self.instances(provider, &self.entries))
        };
        let moves = self
            .providers
            .iter()
            .filter(|(provider, _)| breaks(provider));
        moves.cloned().collect()
    }

    /// The instances of `provider` once `done`, some rows of the plan, are merged.
    pub(super) fn instances(
        &self,
        provider: &(String, String),
        done: &[&GraphEntry],
    ) -> Vec<Instance> {
        let mut out = Vec::new();
        for i in installed_refs(self.root, &provider.0, &provider.1) {
            let pkg = InstalledPackage {
                category: provider.0.clone(),
                package: provider.1.clone(),
                version: i.version,
                slot: i.slot,
            };
            if !stays(done, &pkg) {
                continue;
            }
            let (iuse, enabled) =
                installed_pkg_iuse_and_use(self.root, &pkg.category, &pkg.package, &pkg.version);
            out.push(Instance {
                // match-str-ok: installed ref fields, not a Candidate
                version: format!("{}:{}/{}", pkg.cpv(), pkg.slot, i.sub_slot),
                valid: iuse.union(&enabled).cloned().collect(),
                iuse,
                enabled,
            });
        }
        out.extend(done.iter().filter_map(|e| {
            let (moved, version) = moved_provider(e)?;
            (moved == *provider).then(|| self.merged_instance(e, version))
        }));
        out
    }

    fn merged_instance(&self, e: &GraphEntry, version: String) -> Instance {
        let shown = e.use_flags_display.iter();
        let iuse: HashSet<String> = shown.clone().map(|(flag, _)| flag.clone()).collect();
        let on = shown.filter(|(_, on)| *on).map(|(flag, _)| flag.clone());
        // The implicit flags (`elibc_glibc`) are not among the shown ones.
        let implicit = &self.config.iuse_effective;
        let implied = implicit.intersection(&self.config.use_flags).cloned();
        Instance {
            version,
            valid: iuse.union(implicit).cloned().collect(),
            enabled: on.chain(implied.filter(|f| !iuse.contains(f))).collect(),
            iuse,
        }
    }
}

/// Whether no row of the plan replaces or removes this installed package.
pub(crate) fn stays(entries: &[&GraphEntry], i: &InstalledPackage) -> bool {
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
pub(super) fn recorded_tree(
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

/// One installed or merged instance of a provider.
#[derive(Clone)]
pub(super) struct Instance {
    /// `cat/pkg-ver:slot/sub`.
    version: String,
    iuse: HashSet<String>,
    /// The flags a dependency may ask for without a default.
    valid: HashSet<String>,
    enabled: HashSet<String>,
}

impl Instance {
    /// Version and flags for a message.
    pub(super) fn describe(&self) -> String {
        let version = self.version.split(':').next().unwrap_or(&self.version);
        let mut flags: Vec<String> = self
            .iuse
            .iter()
            .map(|f| match self.enabled.contains(f) {
                true => f.clone(),
                false => format!("-{f}"),
            })
            .collect();
        flags.sort_unstable();
        if flags.is_empty() {
            return version.to_string();
        }
        format!("{version} (USE=\"{}\")", flags.join(" "))
    }
}

/// The instances of one provider to read a record against.
pub(super) struct ProviderVersions<'a> {
    pub(super) provider: &'a (String, String),
    pub(super) instances: Vec<Instance>,
    /// The consumer's own flags, for `[flag?]` and the like.
    pub(super) parent_use: &'a HashSet<String>,
    /// Whether the sub-slot of a `:=` binding counts.
    pub(super) bindings: bool,
}

impl ProviderVersions<'_> {
    /// Whether the record holds as far as this provider goes: everything that
    /// names another package counts as met.
    pub(super) fn meet(&self, node: &DepTree) -> bool {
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
                let use_deps = portage_dep::evaluate_use_dep_conditionals(
                    atom.use_deps.as_deref().unwrap_or_default(),
                    self.parent_use,
                );
                let wanted = [wanted];
                self.instances.iter().any(|i| {
                    provider_atoms_accept(&wanted, &i.version)
                        && portage_dep::use_deps_satisfied(&use_deps, &i.valid, &i.enabled)
                })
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

    /// Asks the packages nothing needed already before `result` to follow it.
    /// `None` when none of them can, or without a world.
    pub(crate) fn abandoned(
        ctx: &ResolveCtx<'_>,
        req: &ResolveRequest,
        result: &GraphResult,
    ) -> Option<Self> {
        if ctx.config.complete_seed_atoms.is_empty() {
            return None;
        }
        let mut hold = Self {
            request: req.clone(),
            providers: Vec::new(),
            pins: Vec::new(),
            followers: Vec::new(),
        };
        for (consumer, moves) in BrokenPackages::of(ctx, &result.entries).abandoned {
            if let Some(routes) = follow_routes(ctx, &consumer, &moves) {
                hold.follow(&consumer, moves, routes);
            }
        }
        (!hold.followers.is_empty()).then_some(hold)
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

/// Whether `again` does everything `plan` does and holds, skips and unmerges
/// nothing more.
pub(crate) fn costs_nothing(plan: &GraphResult, again: &GraphResult) -> bool {
    let has = |r: &GraphResult, e: &GraphEntry| {
        r.entries.iter().any(|other| {
            (&other.category, &other.package) == (&e.category, &e.package)
                && merge_bound_version(&other.outcome) == merge_bound_version(&e.outcome)
        })
    };
    let unmerges = |e: &&GraphEntry| matches!(e.outcome, PretendOutcome::Uninstall { .. });
    let merges = |e: &&GraphEntry| merge_bound_version(&e.outcome).is_some();
    plan.entries.iter().filter(merges).all(|e| has(again, e))
        && again.entries.iter().filter(unmerges).count()
            <= plan.entries.iter().filter(unmerges).count()
        && again.slot_conflicts.len() <= plan.slot_conflicts.len()
        && hold_is_clean(plan, again, &[])
}

/// The refusal when no walk found a plan that keeps every installed package working.
pub(crate) fn no_sound_plan(ctx: &ResolveCtx<'_>, result: &GraphResult) -> Option<String> {
    BrokenPackages::of(ctx, &result.entries).refusal("")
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
            Some(&wanted_by),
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
