//! Co-upgrade: an installed holder of a pin that an upgrade breaks may follow
//! the upgrade instead of withholding it.
//!
//! The decision uses repo facts only (no solver state), so every solver can
//! share it. Charter property 1 (every kept package has its dependencies)
//! holds either way; withholding is only needed when a holder cannot follow.

use crate::resolve::cycle_report::DepTree;
use crate::resolve::feedback::*;
use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};

/// Arguments of [`holder_has_route`].
pub(crate) struct HolderRouteArgs<'a> {
    pub(crate) gate: CategoryGate<'a>,
    pub(crate) config: &'a portage_profile::Config,
    pub(crate) root: &'a Path,
    pub(crate) holder: &'a (String, String, String),
    pub(crate) provider: &'a (String, String),
    pub(crate) new_provider: &'a [String],
    pub(crate) with_bdeps: bool,
}

/// A holder that follows an upgrade: `(holder, provider)` as `(category, package)`.
pub(crate) type Followers = ((String, String), (String, String));

/// How an installed holder follows an upgrade.
pub(crate) struct Route {
    /// The version the holder moves to (its own for a rebuild).
    pub(crate) version: String,
    /// What the holder's `||` groups need merged so that no arm on the old
    /// provider is relied on.
    pub(crate) asks: Vec<String>,
}

/// Whether some visible ebuild satisfies `atom`.
pub(crate) fn can_merge(
    gate: CategoryGate<'_>,
    config: &portage_profile::Config,
    atom: &str,
) -> bool {
    let Some(parsed) = parse_dep_atom(atom, "co_upgrade") else {
        return false;
    };
    let (cat, pkg) = (&parsed.category, &parsed.package);
    gate.repo_candidates(cat, pkg).is_ok_and(|candidates| {
        candidates.iter().any(|c| {
            let found = c.match_str(cat, pkg);
            crate::visibility::is_visible(c, cat, pkg, config)
                && portage_dep::match_from_list(portage_dep::without_use(atom), &[found.as_str()])
                    .is_some_and(|m| !m.is_empty())
        })
    })
}

/// The version the installed holder `(category, package, version)` should move to so it can follow an
/// upgrade of `provider` to the versions rendered in `new_provider`
/// (`cat/pkg-ver:slot/sub::repo`): some visible candidate of the holder (a masked
/// version is not a route the user can install), in its installed slot and not older than it, whose `*DEPEND` names `provider`
/// only in ways the new versions satisfy. A rebuild of the same version
/// counts (its tree dependencies, not the vdb ones, are what binds).
///
/// A versioned atom on `provider` is a menu of acceptable versions (the
/// `virtual/perl-*` shape): one of them must match. Unversioned atoms
/// (`cat/pkg:=`, `cat/pkg:0`) must all match.
pub(crate) fn holder_has_route(args: HolderRouteArgs<'_>) -> Option<Route> {
    let HolderRouteArgs {
        gate,
        config,
        root,
        holder,
        provider,
        new_provider,
        with_bdeps,
    } = args;
    let (cat, pkg, ver) = holder;
    let installed_slot = crate::reinstall::read_vdb_slot(root, cat, pkg, ver).0;
    let use_flags: HashSet<String> = read_vdb_flag_set(root, cat, pkg, ver, "USE");
    let candidates = gate.repo_candidates(cat, pkg).ok()?;
    // Newest acceptable version first: the system stays as up to date as it can.
    let mut ordered: Vec<&Candidate> = candidates.iter().collect();
    ordered.sort_by(|a, b| {
        vercmp(&b.version, &a.version).map_or(std::cmp::Ordering::Equal, |o| o.cmp(&0))
    });
    ordered.into_iter().find_map(|c| {
        if (!installed_slot.is_empty() && installed_slot != c.slot)
            || vercmp(&c.version, ver).is_none_or(|o| o < 0)
            || !crate::visibility::is_visible(c, cat, pkg, config)
        {
            return None;
        }
        let Ok(meta) = repo_aux_metadata(&c.repo_location, cat, &format!("{pkg}-{}", c.version))
        else {
            return None;
        };
        let keys: &[&str] = if with_bdeps {
            &["RDEPEND", "DEPEND", "PDEPEND", "BDEPEND", "IDEPEND"]
        } else {
            &["RDEPEND", "PDEPEND", "IDEPEND"]
        };
        let texts: Vec<&str> = keys
            .iter()
            .filter_map(|k| meta.get(*k).map(String::as_str))
            .collect();
        let atoms = tree_route_atoms(&texts, &use_flags, provider);
        if !new_provider
            .iter()
            .all(|new| provider_atoms_accept(&atoms, new))
        {
            return None;
        }
        let mut asks: Vec<String> = new_provider
            .iter()
            .filter_map(|new| tree_follow_atoms(&texts, &use_flags, provider, new))
            .flatten()
            .filter(|a| !a.starts_with('!') && !atom_matches_installed(root, a, config))
            .collect();
        asks.sort();
        asks.dedup();
        asks.iter()
            .all(|a| can_merge(gate, config, a))
            .then(|| Route {
                version: c.version.clone(),
                asks,
            })
    })
}

/// Arguments of [`holder_follows`].
pub struct HolderFollowArgs<'a> {
    pub repos: &'a [crate::RepoConfig],
    pub config_root: &'a Path,
    pub config: &'a portage_profile::Config,
    pub root: &'a Path,
    /// The installed holder `(category, package, version)`.
    pub holder: &'a (String, String, String),
    /// The provider `(category, package)` the upgrade moves.
    pub provider: &'a (String, String),
    /// The version it moves to, `cat/pkg-ver:slot/sub`.
    pub new_provider: &'a str,
    pub with_bdeps: bool,
}

/// Whether the installed holder has a route to follow the upgrade (see [`holder_has_route`]),
/// for callers that do not run the resolver.
pub fn holder_follows(args: HolderFollowArgs<'_>) -> bool {
    let categories = crate::Categories::load_quiet(args.repos, args.config_root);
    holder_has_route(HolderRouteArgs {
        gate: CategoryGate::new(args.repos, &categories, args.config_root),
        config: args.config,
        root: args.root,
        holder: args.holder,
        provider: args.provider,
        new_provider: &[args.new_provider.to_string()],
        with_bdeps: args.with_bdeps,
    })
    .is_some()
}

/// Arguments of [`holder_routes`].
pub(crate) struct WithheldProvider<'a> {
    pub(crate) gate: CategoryGate<'a>,
    pub(crate) config: &'a portage_profile::Config,
    pub(crate) root: &'a Path,
    pub(crate) with_bdeps: bool,
    pub(crate) provider: &'a (String, String),
    /// The version the upgrade moves to, `cat/pkg-ver:slot/sub`.
    pub(crate) new: &'a str,
    pub(crate) slot: &'a str,
    pub(crate) installed_version: &'a str,
    pub(crate) skipped_version: &'a str,
    /// The installed holders, each with the recorded atom that pins the old version.
    pub(crate) holders: &'a [((String, String, String), String)],
}

/// The route of each holder of one withheld provider, and the note that names
/// the holders without one (`None` when all can follow). Shared by every solver.
pub(crate) fn holder_routes(
    args: WithheldProvider<'_>,
) -> (Vec<Option<Route>>, Option<HeldBackNoRoute>) {
    let routes: Vec<Option<Route>> = args
        .holders
        .iter()
        .map(|(holder, _)| {
            holder_has_route(HolderRouteArgs {
                gate: args.gate,
                config: args.config,
                root: args.root,
                holder,
                provider: args.provider,
                new_provider: &[args.new.to_string()],
                with_bdeps: args.with_bdeps,
            })
        })
        .collect();
    let mut stuck: Vec<(String, String, String)> = args
        .holders
        .iter()
        .zip(&routes)
        .filter(|(_, route)| route.is_none())
        .map(|(((c, p, v), atom), _)| (format!("{c}/{p}"), v.clone(), atom.clone()))
        .collect();
    stuck.sort();
    let note = (!stuck.is_empty()).then(|| HeldBackNoRoute {
        category: args.provider.0.clone(),
        package: args.provider.1.clone(),
        slot: args.slot.to_string(),
        installed_version: args.installed_version.to_string(),
        skipped_version: args.skipped_version.to_string(),
        holders: stuck,
    });
    (routes, note)
}

/// Whether the request wants `provider` updated: it names the package itself
/// (a command-line atom or a set member), or it is an `--update` that walks
/// dependencies (`--deep`). Otherwise a withheld update stays withheld, the
/// smallest plan. Portage: depgraph.py, `_want_update_pkg`
/// (`arg_atoms or update`, within `--deep`).
pub(crate) fn request_updates(
    atoms: &[String],
    update: bool,
    deep: &Deep,
    provider: &(String, String),
) -> bool {
    (update && *deep != Deep::NotRequested)
        || atoms.iter().any(|a| {
            parse_dep_atom(a, "co_upgrade")
                .is_some_and(|p| (&p.category, &p.package) == (&provider.0, &provider.1))
        })
}

/// The request that lets every installed holder of a withheld provider follow
/// its upgrade, when each of them has a route: the walk is run again with the
/// holders as extra roots (`=cat/pkg-ver` for those that must move to a newer
/// version, a forced reinstall for those a rebuild mends). Providers with a
/// holder that cannot follow (or whose pin is a USE dependency) stay withheld.
/// `None` when nothing is withheld or nothing can follow. Next to the request
/// comes each `(holder, provider)` `(category, package)` pair, so the result of
/// the second walk can name why a holder is in the plan. The notes name
/// the holders that cannot follow, whether or not a second walk runs.
pub(crate) fn co_upgrade_request(
    ctx: &ResolveCtx<'_>,
    req: &ResolveRequest,
    first: &GraphResult,
) -> (
    Option<(ResolveRequest, Vec<Followers>)>,
    Vec<HeldBackNoRoute>,
) {
    // Without a world (no complete-graph seeds) nobody is protected and nobody
    // follows, as in the bridge.
    if ctx.config.complete_seed_atoms.is_empty() && ctx.config.blocker_retry_seed_atoms.is_empty() {
        return (None, Vec::new());
    }
    let mut slots: Vec<(String, String, String)> = first
        .skipped_updates
        .iter()
        .map(|row| (row.category.clone(), row.package.clone(), row.slot.clone()))
        .collect();
    slots.sort();
    slots.dedup();
    let installed = all_installed_packages(ctx.root);
    let mut extra = req.clone();
    let mut followers: Vec<Followers> = Vec::new();
    let mut notes: Vec<HeldBackNoRoute> = Vec::new();
    for (category, package, slot) in slots {
        let cp = (category, package);
        if !request_updates(&req.atoms, req.update, &req.deep, &cp) {
            continue;
        }
        let old = installed
            .iter()
            .find(|i| (&i.category, &i.package, &i.slot) == (&cp.0, &cp.1, &slot))
            .map(|i| i.version.as_str());
        let rows: Vec<&SkippedUpdate> = first
            .skipped_updates
            .iter()
            .filter(|r| (&r.category, &r.package, &r.slot) == (&cp.0, &cp.1, &slot))
            .collect();
        let Some(new) = rows.first().map(|r| {
            format!(
                // match-str-ok: skipped-update row (separate slot/sub-slot fields), not a Candidate
                "{}/{}-{}:{}/{}",
                r.category, r.package, r.skipped_version, r.slot, r.skipped_sub_slot
            )
        }) else {
            continue;
        };
        let mut holders: Vec<((String, String, String), String)> = Vec::new();
        let mut usable = true;
        for row in &rows {
            let head = row
                .consumer_cpv
                .split_once(':')
                .map_or(row.consumer_cpv.as_str(), |(h, _)| h);
            // An installed row may carry a trailing build id (`-<n>`) after its
            // version, so match by prefix against the vdb rather than parsing.
            let found = installed.iter().find(|i| {
                let cpv = i.cpv();
                head == cpv
                    || head
                        .strip_prefix(cpv.as_str())
                        .and_then(|rest| rest.strip_prefix('-'))
                        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
            });
            let found = found.map(|i| (i.category.clone(), i.package.clone(), i.version.clone()));
            match found {
                Some(holder) if row.consumer_installed && !row.atom.contains('[') => {
                    holders.push((holder, row.atom.clone()));
                }
                _ => usable = false,
            }
        }
        holders.sort();
        holders.dedup_by(|b, a| a.0 == b.0);
        if !usable || holders.is_empty() {
            continue;
        }
        let (routes, note) = holder_routes(WithheldProvider {
            gate: ctx.gate(),
            config: ctx.config,
            root: ctx.root,
            with_bdeps: ctx.with_bdeps,
            provider: &cp,
            new: &new,
            slot: &slot,
            installed_version: old.unwrap_or_default(),
            skipped_version: &rows[0].skipped_version,
            holders: &holders,
        });
        if let Some(note) = note {
            notes.push(note);
            continue;
        }
        for (((cat, pkg, ver), _), route) in holders.iter().zip(routes) {
            let route = route.expect("every holder has a route");
            for ask in route.asks {
                followers.extend(
                    parse_dep_atom(&ask, "co_upgrade")
                        .map(|a| ((a.category, a.package), cp.clone())),
                );
                extra.atoms.push(ask);
            }
            let target = route.version;
            if target == *ver {
                extra.atoms.push(format!("{cat}/{pkg}"));
                extra.reinstall_atoms.push(format!("{cat}/{pkg}"));
            } else {
                extra.atoms.push(format!("={cat}/{pkg}-{target}"));
            }
            followers.push(((cat.clone(), pkg.clone()), cp.clone()));
        }
    }
    // `--backtrack=0` asks for no second walk.
    let request = (ctx.backtrack_max != 0 && !followers.is_empty()).then_some((extra, followers));
    (request, notes)
}

/// Names the consumers that hold a provider the plan leaves behind: one that a
/// missed update requires, or, under `--deep`, one the plan reached and leaves
/// below the newest version of its slot. It changes no plan.
pub(crate) fn note_held_requirements(ctx: &ResolveCtx<'_>, result: &mut GraphResult) {
    let Some(consumers) = Consumers::new(ctx, &result.entries) else {
        return;
    };
    let mut notes: Vec<HeldBackNoRoute> = Vec::new();
    // Whether a skip row or an earlier note already names this installed slot.
    let said = |notes: &[HeldBackNoRoute], old: &InstalledPackage| {
        let key = (
            old.category.as_str(),
            old.package.as_str(),
            old.slot.as_str(),
        );
        result
            .skipped_updates
            .iter()
            .any(|r| (r.category.as_str(), r.package.as_str(), r.slot.as_str()) == key)
            || result
                .held_back_no_route
                .iter()
                .chain(notes)
                .any(|n| (n.category.as_str(), n.package.as_str(), n.slot.as_str()) == key)
    };
    for atom in result.skipped_missing_deps.iter().map(|s| &s.atom) {
        let Some(parsed) = parse_dep_atom(atom, "co_upgrade") else {
            continue;
        };
        let provider = (parsed.category, parsed.package);
        for old in consumers
            .installed
            .iter()
            .filter(|i| (&i.category, &i.package) == (&provider.0, &provider.1))
        {
            if said(&notes, old) {
                continue;
            }
            let Some((version, new)) = newest_wanted(ctx, old, &old.version, atom) else {
                continue;
            };
            if !consumers.stays(old) {
                continue;
            }
            let old_str = old.match_str(ctx.root);
            notes.extend(consumers.note(old, (&old_str, &new), &version));
        }
    }
    for old in consumers.installed.iter() {
        let provider = (old.category.clone(), old.package.clone());
        if ctx.deep == Deep::NotRequested
            || !consumers.reached(old)
            || !request_updates(ctx.atoms, ctx.update, &ctx.deep, &provider)
            || said(&notes, old)
        {
            continue;
        }
        let Some((version, end)) = consumers.final_instance(old) else {
            continue;
        };
        let any = format!("{}/{}", provider.0, provider.1);
        let Some((newest, new)) = newest_wanted(ctx, old, &version, &any) else {
            continue;
        };
        notes.extend(consumers.note(old, (&end, &new), &newest));
    }
    result.held_back_no_route.extend(notes);
}

/// Takes out of `missing_args` the set members that are not missing: those
/// installed from a visible ebuild, and those that need a provider a kept
/// consumer holds. The latter go to `held_args`. Each update listed in
/// `skipped_missing_deps` for that reason gets its holder. It changes no plan.
pub(crate) fn explain_dropped_args(ctx: &ResolveCtx<'_>, result: &mut GraphResult) {
    if result.missing_args.is_empty() && result.skipped_missing_deps.is_empty() {
        return;
    }
    let Some(consumers) = Consumers::new(ctx, &result.entries) else {
        return;
    };
    let held_args = &mut result.held_args;
    result.missing_args.retain(|atom| {
        let kept = installed_matches(ctx.root, atom)
            .unwrap_or_default()
            .iter()
            .any(|cpv| can_merge(ctx.gate(), ctx.config, &format!("={cpv}")));
        if kept {
            return false;
        }
        let held = consumers.held_dependency(atom);
        let missing = held.is_none();
        held_args.extend(held);
        missing
    });
    for row in &mut result.skipped_missing_deps {
        let skipped = format!("={}/{}-{}", row.category, row.package, row.version);
        row.held = consumers.held_dependency(&skipped);
    }
}

/// Lists, with their holders, the packages whose update a held provider stops,
/// for a plan from a solver that records no missed update. It changes no plan.
pub(crate) fn note_stopped_updates(ctx: &ResolveCtx<'_>, result: &mut GraphResult) {
    if !ctx.update || result.held_back_no_route.is_empty() {
        return;
    }
    let Some(consumers) = Consumers::new(ctx, &result.entries) else {
        return;
    };
    let mut rows: Vec<SkippedMissingDep> = Vec::new();
    for old in consumers.installed.iter() {
        let cp = (old.category.clone(), old.package.clone());
        let named = ctx.atoms.iter().find(|a| {
            parse_dep_atom(a, "co_upgrade")
                .is_some_and(|p| (&p.category, &p.package) == (&cp.0, &cp.1))
        });
        let wanted = named.is_some()
            || (consumers.reached(old) && request_updates(ctx.atoms, ctx.update, &ctx.deep, &cp));
        let key = (&old.category, &old.package, &old.slot);
        let said = result
            .skipped_missing_deps
            .iter()
            .map(|r| (&r.category, &r.package, &r.slot))
            .chain(
                result
                    .skipped_updates
                    .iter()
                    .map(|r| (&r.category, &r.package, &r.slot)),
            )
            .any(|k| k == key);
        if !wanted || said {
            continue;
        }
        let Some((version, _)) = consumers.final_instance(old) else {
            continue;
        };
        let any = format!("{}/{}", cp.0, cp.1);
        let Some((newest, _)) = newest_wanted(ctx, old, &version, named.unwrap_or(&any)) else {
            continue;
        };
        // Only a hold the notes already name.
        let Some(held) = consumers
            .held_dependency(&format!("={any}-{newest}"))
            .filter(|h| {
                parse_dep_atom(&h.needs, "co_upgrade").is_some_and(|p| {
                    result
                        .held_back_no_route
                        .iter()
                        .any(|n| (&n.category, &n.package) == (&p.category, &p.package))
                })
            })
        else {
            continue;
        };
        rows.push(SkippedMissingDep {
            category: cp.0,
            package: cp.1,
            slot: old.slot.clone(),
            version: newest,
            atom: held.needs.clone(),
            held: Some(held),
        });
    }
    result.skipped_missing_deps.extend(rows);
}

/// Whether the installed `holder` has a version or rebuild that accepts `new`.
fn follows(
    ctx: &ResolveCtx<'_>,
    holder: &(String, String, String),
    provider: &(String, String),
    new: &str,
) -> bool {
    holder_has_route(HolderRouteArgs {
        gate: ctx.gate(),
        config: ctx.config,
        root: ctx.root,
        holder,
        provider,
        new_provider: &[new.to_string()],
        with_bdeps: ctx.with_bdeps,
    })
    .is_some()
}

/// Gives each held update a command that names only the installed packages
/// which cannot follow the provider. It changes no plan.
pub(crate) fn settle_hold_commands(ctx: &ResolveCtx<'_>, result: &mut GraphResult) {
    narrow_holders(ctx, result);
    name_skip_commands(ctx, result);
}

/// Drops the followers from the holders under a skipped update or set member,
/// unless a note about the provider already gives the command.
fn narrow_holders(ctx: &ResolveCtx<'_>, result: &mut GraphResult) {
    let notes = &result.held_back_no_route;
    let rows = result.skipped_missing_deps.iter_mut();
    for held in rows
        .filter_map(|r| r.held.as_mut())
        .chain(result.held_args.iter_mut())
    {
        let Some(needs) = parse_dep_atom(&held.needs, "co_upgrade") else {
            continue;
        };
        let provider = (needs.category, needs.package);
        if notes
            .iter()
            .any(|n| (&n.category, &n.package) == (&provider.0, &provider.1))
        {
            continue;
        }
        let Some(new) = installed_candidates(ctx.root, &provider.0, &provider.1)
            .iter()
            .filter_map(|(version, slot, _)| {
                let old = InstalledPackage {
                    category: provider.0.clone(),
                    package: provider.1.clone(),
                    version: version.clone(),
                    slot: slot.clone(),
                };
                newest_wanted(ctx, &old, version, &held.needs)
            })
            .max_by(|a, b| vercmp_ordering(&a.0, &b.0))
        else {
            continue;
        };
        let stuck = |(name, version, _): &(String, String, String)| {
            name.split_once('/').is_none_or(|(c, p)| {
                let holder = (c.to_string(), p.to_string(), version.clone());
                !follows(ctx, &holder, &provider, &new.1)
            })
        };
        // All of them able to follow means something else holds the provider.
        if held.holders.iter().any(&stuck) {
            held.holders.retain(stuck);
        }
    }
}

/// Records as pins of the provider the installed consumers that cannot follow a
/// skipped update, when no other report gives its command. The `WARNING` still
/// lists every consumer.
fn name_skip_commands(ctx: &ResolveCtx<'_>, result: &mut GraphResult) {
    let mut slots: Vec<(String, String, String)> = result
        .skipped_updates
        .iter()
        .map(|r| (r.category.clone(), r.package.clone(), r.slot.clone()))
        .collect();
    slots.sort();
    slots.dedup();
    for (category, package, slot) in slots {
        let provider = (category.clone(), package.clone());
        let told = result
            .held_back_no_route
            .iter()
            .any(|h| (&h.category, &h.package) == (&category, &package))
            || result
                .skipped_missing_deps
                .iter()
                .filter_map(|r| r.held.as_ref())
                .filter_map(|held| parse_dep_atom(&held.needs, "co_upgrade"))
                .any(|p| (&p.category, &p.package) == (&category, &package));
        let rows: Vec<&SkippedUpdate> = result
            .skipped_updates
            .iter()
            .filter(|r| (&r.category, &r.package, &r.slot) == (&category, &package, &slot))
            .collect();
        // A consumer that is not installed cannot be unmerged out of the way.
        if told || !rows.iter().all(|r| r.consumer_installed) {
            continue;
        }
        let mut stuck: Vec<String> = rows
            .iter()
            .filter_map(|r| {
                let cpv = r.consumer_cpv.split(':').next()?;
                let new = format!(
                    // match-str-ok: skipped-update row (separate slot/sub-slot fields), not a Candidate
                    "{category}/{package}-{}:{slot}/{}",
                    r.skipped_version, r.skipped_sub_slot
                );
                let holder = crate::split_cpv(cpv)?;
                (!follows(ctx, &holder, &provider, &new)).then(|| cpv.to_string())
            })
            .collect();
        stuck.sort();
        stuck.dedup();
        let name = format!("{category}/{package}");
        result
            .pin_holds
            .extend(stuck.into_iter().map(|c| (c, name.clone())));
    }
}

/// Adds to the skipped-update rows the installed consumers that hold the same
/// version back but were no parent in the walk.
pub(crate) fn name_other_holders(ctx: &ResolveCtx<'_>, result: &mut GraphResult) {
    if result.skipped_updates.is_empty() {
        return;
    }
    let Some(consumers) = Consumers::new(ctx, &result.entries) else {
        return;
    };
    let mut slots: HashSet<(&str, &str, &str)> = HashSet::new();
    let mut extra: Vec<SkippedUpdate> = Vec::new();
    for row in &result.skipped_updates {
        if !slots.insert((&row.category, &row.package, &row.slot)) {
            continue;
        }
        let provider = (row.category.clone(), row.package.clone());
        let Some(old) = consumers.instance(&provider, &row.slot) else {
            continue;
        };
        let Some((_, end)) = consumers.final_instance(old) else {
            continue;
        };
        let new = format!(
            // match-str-ok: skipped-update row (separate slot/sub-slot fields), not a Candidate
            "{}/{}-{}:{}/{}",
            row.category, row.package, row.skipped_version, row.slot, row.skipped_sub_slot
        );
        for ((cat, pkg, version), atom) in consumers.holders(&provider, (&end, &new)) {
            let prefix = format!("{cat}/{pkg}-{version}");
            let named = result.skipped_updates.iter().any(|r| {
                (&r.category, &r.package, &r.slot) == (&row.category, &row.package, &row.slot)
                    && r.consumer_cpv
                        .strip_prefix(&prefix)
                        .is_some_and(|rest| rest.starts_with([':', '-']))
            });
            if named {
                continue;
            }
            let (consumer_cpv, consumer_use) =
                installed_consumer(ctx.root, ctx.config, &cat, &pkg, &version);
            extra.push(SkippedUpdate {
                atom,
                consumer_cpv,
                consumer_use,
                consumer_build_id: None,
                consumer_installed: true,
                ..row.clone()
            });
        }
    }
    result.skipped_updates.extend(extra);
}

/// Turns the skipped-update rows of a provider the plan moves part of the way
/// into the note, when no consumer in them can follow. It changes no plan.
pub(crate) fn note_part_way_updates(ctx: &ResolveCtx<'_>, result: &mut GraphResult) {
    if result.skipped_updates.is_empty() {
        return;
    }
    let Some(consumers) = Consumers::new(ctx, &result.entries) else {
        return;
    };
    let mut notes: Vec<HeldBackNoRoute> = Vec::new();
    for row in &result.skipped_updates {
        let provider = (row.category.clone(), row.package.clone());
        let Some(old) = consumers.instance(&provider, &row.slot) else {
            continue;
        };
        let Some((version, end)) = consumers.final_instance(old) else {
            continue;
        };
        if version == old.version {
            continue;
        }
        let new = format!(
            // match-str-ok: skipped-update row (separate slot/sub-slot fields), not a Candidate
            "{}/{}-{}:{}/{}",
            row.category, row.package, row.skipped_version, row.slot, row.skipped_sub_slot
        );
        let Some(note) = consumers.note(old, (&end, &new), &row.skipped_version) else {
            continue;
        };
        let all_named = result
            .skipped_updates
            .iter()
            .filter(|r| {
                (&r.category, &r.package, &r.slot) == (&row.category, &row.package, &row.slot)
            })
            .all(|r| {
                r.skipped_version == note.skipped_version
                    && note.holders.iter().any(|(cp, v, _)| {
                        r.consumer_cpv
                            .strip_prefix(&format!("{cp}-{v}"))
                            .is_some_and(|rest| rest.starts_with([':', '-']))
                    })
            });
        if all_named && !notes.contains(&note) {
            notes.push(note);
        }
    }
    result.skipped_updates.retain(|r| {
        !notes
            .iter()
            .any(|n| (&n.category, &n.package, &n.slot) == (&r.category, &r.package, &r.slot))
    });
    result.held_back_no_route.extend(notes);
}

/// For each package, who names it: the installed package's index and its atoms.
type Users = HashMap<(String, String), Vec<(usize, Vec<String>)>>;

/// The installed packages of the target root seen as consumers of one plan.
struct Consumers<'c, 'a> {
    ctx: &'c ResolveCtx<'a>,
    /// The world and the requested atoms: what a depclean keeps from.
    seeds: Vec<String>,
    /// The plan's rows of the target root.
    rows: Vec<GraphEntry>,
    installed: std::sync::Arc<Vec<InstalledPackage>>,
    /// Who records a runtime dependency on each package.
    users: OnceCell<Users>,
    kept: OnceCell<HashSet<String>>,
}

impl<'c, 'a> Consumers<'c, 'a> {
    /// `None` without a world: nobody is protected, as in `co_upgrade_request`.
    fn new(ctx: &'c ResolveCtx<'a>, entries: &[GraphEntry]) -> Option<Self> {
        let mut seeds = ctx.config.complete_seed_atoms.clone();
        seeds.extend(ctx.config.blocker_retry_seed_atoms.iter().cloned());
        if seeds.is_empty() {
            return None;
        }
        seeds.extend(ctx.atoms.iter().cloned());
        Some(Self {
            ctx,
            seeds,
            rows: entries_of_root(ctx, entries, false).into_owned(),
            installed: all_installed_packages(ctx.root),
            users: OnceCell::new(),
            kept: OnceCell::new(),
        })
    }

    fn instance(&self, cp: &(String, String), slot: &str) -> Option<&InstalledPackage> {
        self.installed
            .iter()
            .find(|i| (&i.category, &i.package) == (&cp.0, &cp.1) && i.slot == slot)
    }

    fn stays(&self, pkg: &InstalledPackage) -> bool {
        let rows: Vec<&GraphEntry> = self.rows.iter().collect();
        stays(&rows, pkg)
    }

    /// Whether the plan has a row for this installed package's slot.
    fn reached(&self, pkg: &InstalledPackage) -> bool {
        self.rows.iter().any(|e| {
            (&e.category, &e.package) == (&pkg.category, &pkg.package)
                && e.slot.as_deref().is_none_or(|slot| slot == pkg.slot)
        })
    }

    /// The version this slot holds once the plan is done, plain and as
    /// `cat/pkg-ver:slot/sub`; `None` when the plan unmerges it.
    fn final_instance(&self, pkg: &InstalledPackage) -> Option<(String, String)> {
        let merged = self.rows.iter().find_map(|e| {
            let version = merge_bound_version(&e.outcome)?;
            let slot = e.slot.as_deref().unwrap_or("0");
            let sub = e.sub_slot.as_deref().unwrap_or(slot);
            ((&e.category, &e.package) == (&pkg.category, &pkg.package) && slot == pkg.slot).then(
                || {
                    // match-str-ok: merge-list entry (Option slot/sub-slot), not a Candidate
                    let new = format!("{}/{}-{version}:{slot}/{sub}", e.category, e.package);
                    (version.clone(), new)
                },
            )
        });
        merged.or_else(|| {
            self.stays(pkg)
                .then(|| (pkg.version.clone(), pkg.match_str(self.ctx.root)))
        })
    }

    /// The installed packages a depclean keeps, which the plan leaves alone,
    /// whose recorded dependency on `provider` accepts `old` and rejects `new`,
    /// each with the atom that does.
    fn holders(
        &self,
        provider: &(String, String),
        (old, new): (&str, &str),
    ) -> Vec<((String, String, String), String)> {
        let users = self
            .users
            .get_or_init(|| runtime_users(self.ctx.root, &self.installed));
        let mut holders = Vec::new();
        for (index, atoms) in users.get(provider).into_iter().flatten() {
            let holder = &self.installed[*index];
            if !self.stays(holder)
                || !provider_atoms_accept(atoms, old)
                || provider_atoms_accept(atoms, new)
            {
                continue;
            }
            let accepts = |atom: &String, provider: &str| {
                provider_atoms_accept(std::slice::from_ref(atom), provider)
            };
            // Name the atom in use: another `||` arm may reject both.
            let pin = atoms
                .iter()
                .find(|a| accepts(a, old) && !accepts(a, new))
                .or_else(|| atoms.iter().find(|a| !accepts(a, new)));
            let id = (
                holder.category.clone(),
                holder.package.clone(),
                holder.version.clone(),
            );
            holders.push((id, pin.or(atoms.first()).cloned().unwrap_or_default()));
        }
        if holders.is_empty() {
            return holders;
        }
        let kept = self.kept.get_or_init(|| {
            kept_at_end(RemovalOrphansArgs {
                root: self.ctx.root,
                config: self.ctx.config,
                repos: &self.ctx.repos,
                dynamic_deps: self.ctx.dynamic_deps,
                ignore_built_slot_operator_deps: self.ctx.ignore_built_slot_operator_deps,
                seeds: &self.seeds,
                entries: &self.rows,
            })
        });
        holders.retain(|((c, p, v), _)| kept.contains(&format!("{c}/{p}-{v}")));
        holders
    }

    /// The first dependency under `arg` that needs a newer provider than a
    /// kept consumer accepts.
    fn held_dependency(&self, arg: &str) -> Option<HeldArg> {
        let mut queue = vec![arg.to_string()];
        let mut seen = HashSet::new();
        while let Some(atom) = queue.pop() {
            for needs in self.newest_dependencies(&atom) {
                if needs.starts_with('!')
                    || !seen.insert(needs.clone())
                    || atom_matches_installed(self.ctx.root, &needs, self.ctx.config)
                {
                    continue;
                }
                let Some(parsed) = parse_dep_atom(&needs, "co_upgrade") else {
                    continue;
                };
                let provider = (parsed.category, parsed.package);
                let mut holders: Vec<(String, String, String)> = self
                    .installed
                    .iter()
                    .filter(|i| (&i.category, &i.package) == (&provider.0, &provider.1))
                    .filter_map(|old| {
                        let (_, new) = newest_wanted(self.ctx, old, &old.version, &needs)?;
                        Some(self.holders(&provider, (&old.match_str(self.ctx.root), &new)))
                    })
                    .flatten()
                    .map(|((c, p, v), pin)| (format!("{c}/{p}"), v, pin))
                    .collect();
                if !holders.is_empty() {
                    holders.sort();
                    holders.dedup();
                    return Some(HeldArg {
                        atom: arg.to_string(),
                        needs,
                        holders,
                    });
                }
                queue.push(needs);
            }
        }
        None
    }

    /// The dependency atoms of the newest visible ebuild that matches `atom`,
    /// reduced with its configured USE; sorted.
    fn newest_dependencies(&self, atom: &str) -> Vec<String> {
        let Some(parsed) = parse_dep_atom(atom, "co_upgrade") else {
            return Vec::new();
        };
        let (cat, pkg) = (&parsed.category, &parsed.package);
        let Ok(candidates) = self.ctx.gate().repo_candidates(cat, pkg) else {
            return Vec::new();
        };
        let Some(c) = candidates
            .iter()
            .filter(|c| {
                let found = c.match_str(cat, pkg);
                crate::visibility::is_visible(c, cat, pkg, self.ctx.config)
                    && portage_dep::match_from_list(
                        portage_dep::without_use(atom),
                        &[found.as_str()],
                    )
                    .is_some_and(|m| !m.is_empty())
            })
            .max_by(|a, b| vercmp_ordering(&a.version, &b.version))
        else {
            return Vec::new();
        };
        let pf = format!("{pkg}-{}", c.version);
        let Ok(meta) = repo_aux_metadata(&c.repo_location, cat, &pf) else {
            return Vec::new();
        };
        let use_flags = effective_use_flags(EffectiveUseFlagsArgs {
            config: self.ctx.config,
            iuse: &c.iuse,
            keywords: &c.keywords,
            candidate_str: &c.match_str(cat, pkg),
            build_id: c.build_id.as_deref(),
            category: cat,
            package: pkg,
            eapi: &c.eapi,
            masked_use: &c.masked_use,
            restrict: &c.restrict,
            properties: &c.properties,
        });
        let build: &[&str] = if self.ctx.with_bdeps {
            &["DEPEND", "BDEPEND"]
        } else {
            &[]
        };
        let mut atoms: Vec<String> = ["RDEPEND", "PDEPEND", "IDEPEND"]
            .iter()
            .chain(build)
            .filter_map(|key| meta.get(*key))
            .filter_map(|text| flat_dep_atoms(text, &use_flags))
            .flatten()
            .collect();
        atoms.sort();
        atoms
    }

    /// The note for the provider `installed` kept below `new` (version
    /// `skipped`), when a consumer of it cannot follow.
    fn note(
        &self,
        installed: &InstalledPackage,
        (old, new): (&str, &str),
        skipped: &str,
    ) -> Option<HeldBackNoRoute> {
        let provider = (installed.category.clone(), installed.package.clone());
        let holders = self.holders(&provider, (old, new));
        if holders.is_empty() {
            return None;
        }
        holder_routes(WithheldProvider {
            gate: self.ctx.gate(),
            config: self.ctx.config,
            root: self.ctx.root,
            with_bdeps: self.ctx.with_bdeps,
            provider: &provider,
            new,
            slot: &installed.slot,
            installed_version: &installed.version,
            skipped_version: skipped,
            holders: &holders,
        })
        .1
    }
}

/// For each package, the installed packages (by index) whose recorded runtime
/// dependencies name it, with the atoms they name it by.
fn runtime_users(root: &Path, installed: &[InstalledPackage]) -> Users {
    let mut users = Users::new();
    for (index, pkg) in installed.iter().enumerate() {
        let (texts, use_flags) = recorded_runtime(root, pkg);
        let mut named: HashMap<(String, String), Vec<String>> = HashMap::new();
        for atom_str in texts
            .iter()
            .filter_map(|text| flat_dep_atoms(text, &use_flags))
            .flatten()
        {
            let Some(atom) = parse_dep_atom(&atom_str, "co_upgrade") else {
                continue;
            };
            if atom.blocker == portage_dep::Blocker::None {
                named
                    .entry((atom.category, atom.package))
                    .or_default()
                    .push(atom_str);
            }
        }
        for (provider, mut atoms) in named {
            atoms.sort();
            atoms.dedup();
            users.entry(provider).or_default().push((index, atoms));
        }
    }
    users
}

/// The newest visible version of `old`'s slot that is newer than `above` and
/// meets `atom`, with its `cat/pkg-ver:slot/sub` form.
fn newest_wanted(
    ctx: &ResolveCtx<'_>,
    old: &InstalledPackage,
    above: &str,
    atom: &str,
) -> Option<(String, String)> {
    let (cat, pkg) = (&old.category, &old.package);
    let candidates = ctx.gate().repo_candidates(cat, pkg).ok()?;
    candidates
        .iter()
        .filter(|c| {
            c.slot == old.slot
                && vercmp(&c.version, above).is_some_and(|o| o > 0)
                && crate::visibility::is_visible(c, cat, pkg, ctx.config)
        })
        .map(|c| (c.version.clone(), c.match_str(cat, pkg)))
        .filter(|(_, new)| provider_atoms_accept(&[atom.to_string()], new))
        .max_by(|a, b| vercmp_ordering(&a.0, &b.0))
}

/// The recorded runtime dependency texts of an installed package and its USE.
pub(crate) fn recorded_runtime(
    root: &Path,
    pkg: &InstalledPackage,
) -> (Vec<String>, HashSet<String>) {
    let texts = ["RDEPEND", "PDEPEND", "IDEPEND"]
        .iter()
        .map(|key| read_vdb_string(root, &pkg.category, &pkg.package, &pkg.version, key))
        .collect();
    let use_flags = read_vdb_flag_set(root, &pkg.category, &pkg.package, &pkg.version, "USE");
    (texts, use_flags)
}

/// The refusal text for a package no version of which can be installed
/// while `consumer` keeps `provider`; names both and the one action.
pub fn hold_message(dropped: &str, consumer: &str, provider: &str) -> String {
    refusal_text(
        dropped,
        Some(dropped),
        &[consumer],
        provider,
        &format!("no visible version of {dropped} works with it"),
    )
}

/// [`hold_message`] for a package the user did not name: nothing to drop from
/// the request.
#[must_use]
pub fn left_out_message(dropped: &str, consumer: &str, provider: &str) -> String {
    refusal_text(
        dropped,
        None,
        &[consumer],
        provider,
        &format!("no visible version of {dropped} works with it"),
    )
}

/// The one form of every refusal that leaves installed `consumers` unmet: what
/// cannot be installed, the consumers, the provider they need, why, and the
/// action. `request` is what to drop from the request, `None` when the user
/// named nothing to drop. Several consumers are
/// listed once, one per line, and share the provider and the action line.
pub(crate) fn refusal_text(
    subject: &str,
    request: Option<&str>,
    consumers: &[&str],
    provider: &str,
    why: &str,
) -> String {
    let or_drop = request.map_or_else(String::new, |r| format!(", or drop {r} from the request"));
    if let [consumer] = consumers {
        return format!(
            "!!! Cannot install {subject} without leaving {consumer} unsatisfied: it needs the installed\n\
             !!! {provider} and {why}.\n\
             !!! Unmerge {consumer} to allow the move{or_drop}."
        );
    }
    let list: String = consumers.iter().map(|c| format!("!!!   {c}\n")).collect();
    format!(
        "!!! Cannot install {subject} without leaving these installed packages unsatisfied:\n\
         {list}\
         !!! They need the installed {provider} and {why}.\n\
         !!! Unmerge all of them to allow the move{or_drop}."
    )
}

/// Every non-blocker atom the dependency strings `texts` (flattened against
/// `use_flags`) name on `provider`.
pub(crate) fn provider_atoms(
    texts: &[&str],
    use_flags: &HashSet<String>,
    provider: &(String, String),
) -> Vec<String> {
    let mut out = Vec::new();
    for text in texts {
        let Some(atoms) = flat_dep_atoms(text, use_flags) else {
            continue;
        };
        for atom_str in atoms {
            let Some(atom) = parse_dep_atom(&atom_str, "co_upgrade") else {
                continue;
            };
            if atom.blocker == portage_dep::Blocker::None
                && atom.category == provider.0
                && atom.package == provider.1
            {
                out.push(atom_str);
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

/// The atoms on `provider` that a candidate's tree dependencies *require*: every
/// atom outside a `||` group, and for a `||` group the atoms of its arms only
/// when every arm names `provider`. A group with an arm on another package can
/// be met without the provider, so it constrains nothing.
pub(crate) fn tree_route_atoms(
    texts: &[&str],
    use_flags: &HashSet<String>,
    provider: &(String, String),
) -> Vec<String> {
    fn walk(nodes: &[DepTree], provider: &(String, String), out: &mut Vec<String>) -> bool {
        // Returns whether the nodes name the provider at all.
        let mut named = false;
        for node in nodes {
            match node {
                DepTree::Atom(text) => {
                    let hit = parse_dep_atom(text, "co_upgrade").is_some_and(|a| {
                        a.blocker == portage_dep::Blocker::None
                            && a.category == provider.0
                            && a.package == provider.1
                    });
                    if hit {
                        out.push(text.clone());
                        named = true;
                    }
                }
                DepTree::AllOf(children) => named |= walk(children, provider, out),
                DepTree::AnyOf(arms) => {
                    let mut group = Vec::new();
                    let all_name = arms
                        .iter()
                        .all(|arm| walk(std::slice::from_ref(arm), provider, &mut group));
                    if all_name {
                        out.extend(group);
                        named = true;
                    }
                }
            }
        }
        named
    }
    let mut out = Vec::new();
    for text in texts {
        let tokens: Vec<String> = text.split_whitespace().map(String::from).collect();
        // A string that does not reduce keeps the flat reading (the conservative direction).
        match crate::resolve::cycle_report::reduced_dep_tree(&tokens, use_flags) {
            Some(tree) => {
                walk(&tree, provider, &mut out);
            }
            None => out.extend(provider_atoms(&[text], use_flags, provider)),
        }
    }
    out.sort();
    out.dedup();
    out
}

/// Drops, from the skip rows, an installed consumer's atom that sits in a `||`
/// menu with an arm off the provider: such a menu holds nothing back (the tree
/// decides, as in [`tree_route_atoms`]), so naming it only lengthens the message.
/// A provider keeps at least one row.
pub(crate) fn drop_menu_rows(root: &Path, rows: &mut Vec<SkippedUpdate>) {
    let installed = all_installed_packages(root);
    let in_menu = |row: &SkippedUpdate| -> bool {
        if !row.consumer_installed {
            return false;
        }
        let head = row
            .consumer_cpv
            .split_once(':')
            .map_or(row.consumer_cpv.as_str(), |(h, _)| h);
        let Some(consumer) = installed.iter().find(|i| i.cpv() == head) else {
            return false;
        };
        let provider = (row.category.clone(), row.package.clone());
        let (texts, use_flags) = recorded_runtime(root, consumer);
        let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
        provider_atoms(&texts, &use_flags, &provider).contains(&row.atom)
            && !tree_route_atoms(&texts, &use_flags, &provider).contains(&row.atom)
    };
    let menu: Vec<bool> = rows.iter().map(in_menu).collect();
    let other_row = |row: &SkippedUpdate, rows: &[SkippedUpdate]| {
        rows.iter().zip(&menu).any(|(o, m)| {
            !m && (&o.category, &o.package, &o.slot) == (&row.category, &row.package, &row.slot)
        })
    };
    let all = rows.clone();
    let mut index = 0;
    rows.retain(|row| {
        index += 1;
        !(menu[index - 1] && other_row(row, &all))
    });
}

/// What the consumer's tree needs for the provider to be `new`
/// (`cat/pkg-ver:slot/sub::repo`): `None` when an atom outside any `||` group, or
/// a group whose arms all name the provider, rejects it; otherwise the atoms to
/// ask for so that each group is met without a rejecting arm (the first arm
/// that accepts the provider, else the first arm on other packages).
pub(crate) fn tree_follow_atoms(
    texts: &[&str],
    use_flags: &HashSet<String>,
    provider: &(String, String),
    new: &str,
) -> Option<Vec<String>> {
    let on_provider = |text: &str| {
        parse_dep_atom(text, "co_upgrade").is_some_and(|a| {
            a.blocker == portage_dep::Blocker::None
                && a.category == provider.0
                && a.package == provider.1
        })
    };
    // `Some((names_provider, atoms off the provider))` when the nodes accept `new`.
    fn walk(
        nodes: &[DepTree],
        on_provider: &dyn Fn(&str) -> bool,
        new: &str,
        in_arm: bool,
    ) -> Option<(bool, Vec<String>)> {
        let (mut named, mut asks) = (false, Vec::new());
        for node in nodes {
            match node {
                DepTree::Atom(text) if on_provider(text) => {
                    let ok = portage_dep::match_from_list(portage_dep::without_use(text), &[new])
                        .is_some_and(|m| !m.is_empty());
                    if !ok {
                        return None;
                    }
                    named = true;
                }
                DepTree::Atom(text) => {
                    if in_arm {
                        asks.push(text.clone());
                    }
                }
                DepTree::AllOf(children) => {
                    let (n, a) = walk(children, on_provider, new, in_arm)?;
                    named |= n;
                    asks.extend(a);
                }
                DepTree::AnyOf(arms) => {
                    let ok: Vec<(bool, Vec<String>)> = arms
                        .iter()
                        .filter_map(|arm| walk(std::slice::from_ref(arm), on_provider, new, true))
                        .collect();
                    let pick = ok
                        .iter()
                        .find(|(n, _)| *n)
                        .or_else(|| ok.iter().find(|(_, a)| !a.is_empty()))?;
                    named |= pick.0;
                    // Only a group with a rejecting arm needs asking; a menu
                    // that already accepts the provider is met as it stands.
                    if !pick.0 {
                        asks.extend(pick.1.iter().cloned());
                    }
                }
            }
        }
        Some((named, asks))
    }
    let mut out = Vec::new();
    for text in texts {
        let tokens: Vec<String> = text.split_whitespace().map(String::from).collect();
        let tree = crate::resolve::cycle_report::reduced_dep_tree(&tokens, use_flags)?;
        let (_, asks) = walk(&tree, &on_provider, new, false)?;
        out.extend(asks);
    }
    out.sort();
    out.dedup();
    Some(out)
}

/// Whether `atoms` (as returned by [`provider_atoms`]) accept the provider
/// rendered `new` (`cat/pkg-ver:slot/sub::repo`). Versioned atoms are a menu
/// (one must match); unversioned ones (`:=`, `:0`) must all match.
pub fn provider_atoms_accept(atoms: &[String], new: &str) -> bool {
    let accepts =
        |atom: &&String| portage_dep::match_from_list(atom, &[new]).is_some_and(|m| !m.is_empty());
    let (versioned, plain): (Vec<&String>, Vec<&String>) = atoms
        .iter()
        .partition(|a| parse_dep_atom(a, "co_upgrade").is_some_and(|p| p.version.is_some()));
    plain.iter().all(accepts) && (versioned.is_empty() || versioned.iter().any(accepts))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn atoms(text: &str) -> Vec<String> {
        let prov = ("dev-libs".to_string(), "prov".to_string());
        tree_route_atoms(&[text], &HashSet::new(), &prov)
    }

    #[test]
    fn or_group_with_an_arm_off_the_provider_constrains_nothing() {
        // The `p569virt` shape, a version menu plus another package.
        assert_eq!(
            atoms("|| ( =dev-libs/prov-5.42* dev-libs/core ) dev-libs/prov:="),
            ["dev-libs/prov:="]
        );
    }

    #[test]
    fn or_group_naming_only_the_provider_stays_a_menu() {
        assert_eq!(
            atoms("|| ( =dev-libs/prov-5.42* =dev-libs/prov-5.40* )"),
            ["=dev-libs/prov-5.40*", "=dev-libs/prov-5.42*"]
        );
    }

    fn follow(text: &str) -> Option<Vec<String>> {
        let prov = ("dev-libs".to_string(), "prov".to_string());
        tree_follow_atoms(&[text], &HashSet::new(), &prov, "dev-libs/prov-5.44:0/5.44")
    }

    #[test]
    fn follow_asks_for_the_arm_off_the_provider() {
        // The rejecting arm is skipped, the other package is asked for.
        assert_eq!(
            follow("|| ( =dev-libs/prov-5.42* dev-libs/other ) dev-libs/prov:="),
            Some(vec!["dev-libs/other".to_string()])
        );
    }

    #[test]
    fn follow_asks_nothing_when_a_provider_arm_accepts() {
        assert_eq!(
            follow("|| ( =dev-libs/prov-5.44* dev-libs/other ) dev-libs/prov:="),
            Some(Vec::new())
        );
    }

    #[test]
    fn follow_is_none_for_a_pin_no_arm_escapes() {
        assert_eq!(follow("=dev-libs/prov-5.42* dev-libs/prov:="), None);
        assert_eq!(
            follow("|| ( =dev-libs/prov-5.42* =dev-libs/prov-5.40* )"),
            None
        );
    }

    #[test]
    fn plain_atoms_still_pin() {
        assert_eq!(
            atoms("=dev-libs/prov-5.42* dev-libs/other"),
            ["=dev-libs/prov-5.42*"]
        );
    }
}
