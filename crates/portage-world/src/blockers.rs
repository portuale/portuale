//! The blockers of a fast plan: what its rows would unmerge, and what that
//! leaves unmet (owner rule 2026-11-29: the end state of a plan is consistent).

use crate::{DEP_KEYS, Options, Order, World, analyse_banned, load_config, seeds};
use portage_repo::{InstalledPackage, PlanEndFacts, PlanRemovals};
use portage_use_reduce::{MatchMode, use_reduce_flat};
use std::collections::{BTreeSet, HashSet};

/// A fast plan with the blocker rule applied.
pub struct BlockerPlan {
    pub world: World,
    /// The installed packages the plan unmerges, consumers before what they
    /// need: the blocked ones and the orphans a depclean would remove anyway.
    pub removals: Vec<InstalledPackage>,
    /// Why no plan can keep a blocked package's consumers: the text to print.
    pub refusal: Option<String>,
}

/// One installed package a planned row's blocker removes.
struct Blocked {
    target: InstalledPackage,
    /// `cat/pkg-ver` of the row that owns the blocker, or, for a blocker an
    /// installed package records (`held`), of the planned row it matches.
    owner: String,
    /// The target is an installed package whose own recorded blocker matches
    /// the planned row `owner`.
    held: bool,
}

/// A planned row whose blocker matches another row of the same plan.
struct Clash {
    /// `cat/pkg-ver` of the row that owns the blocker.
    owner: String,
    /// `cat/pkg-ver` of the planned row it blocks.
    blocked: String,
}

/// What the rows' blockers match.
struct Found {
    blocked: Vec<Blocked>,
    clashes: Vec<Clash>,
}

/// The refusal text for an installed package that blocks a planned row and
/// that a depclean keeps.
fn held_message(row: &str, holder: &str) -> String {
    let cp = portage_repo::split_cpv(row)
        .map(|(c, p, _)| format!("{c}/{p}"))
        .unwrap_or_default();
    format!(
        "!!! Cannot install {row}: the installed {holder} blocks it, and a depclean would keep {holder}.\n\
         !!! Unmerge {holder} to allow the move, or drop {cp} from the request."
    )
}

/// The refusal text for a planned row that blocks an installed package a
/// depclean would keep.
fn kept_target_message(row: &str, target: &str) -> String {
    let cp = portage_repo::split_cpv(row)
        .map(|(c, p, _)| format!("{c}/{p}"))
        .unwrap_or_default();
    format!(
        "!!! Cannot install {row}: it blocks the installed {target}, and a depclean would keep {target}.\n\
         !!! Unmerge {target} to allow the move, or drop {cp} from the request."
    )
}

/// The refusal text for a blocker that matches a package the plan installs.
fn clash_message(clash: &Clash) -> String {
    let cp = portage_repo::split_cpv(&clash.owner)
        .map(|(c, p, _)| format!("{c}/{p}"))
        .unwrap_or_default();
    format!(
        "!!! Cannot install {owner}: it blocks {blocked}, which this plan installs.\n\
         !!! Drop {cp} from the request.",
        owner = clash.owner,
        blocked = clash.blocked
    )
}

/// [`crate::analyse`] followed by the blocker rule: an installed package that a
/// planned row blocks goes, with the consumers a depclean would remove anyway;
/// when a depclean would keep a consumer the blocker owner moves to its next
/// older version, and with none left the plan is refused.
///
/// # Errors
/// The repositories or the configuration cannot be read.
pub fn analyse_with_blockers(opts: &Options) -> Result<BlockerPlan, String> {
    let repos = portage_repo::find_repos_quiet(&opts.config_root).map_err(|e| e.to_string())?;
    let config = load_config(&opts.config_root, &opts.root, &repos)?;
    let seeds: Vec<String> = seeds(opts)?.into_iter().collect();
    let mut banned: BTreeSet<String> = BTreeSet::new();
    loop {
        let world = analyse_banned(opts, &banned)?;
        let Found { blocked, clashes } = planned_blocks(&world, opts);
        if let Some(clash) = clashes.first() {
            if moves_on(opts, &mut banned, &clash.owner, &seeds, &world)? {
                continue;
            }
            return Ok(BlockerPlan {
                world,
                removals: Vec::new(),
                refusal: Some(clash_message(clash)),
            });
        }
        if blocked.is_empty() || seeds.is_empty() {
            return Ok(BlockerPlan {
                world,
                removals: Vec::new(),
                refusal: None,
            });
        }
        let merged = merged_versions(&world);
        let walked: HashSet<(String, String)> = merged
            .iter()
            .filter_map(|m| portage_repo::split_cpv(m.split(':').next()?))
            .map(|(c, p, _)| (c, p))
            .collect();
        let mut targets: Vec<(InstalledPackage, Vec<(String, String)>)> = Vec::new();
        for b in &blocked {
            let owner = portage_repo::split_cpv(&b.owner).map(|(c, p, _)| (c, p));
            let anchors = owner.into_iter().collect();
            if !targets.iter().any(|(t, _)| t.cpv() == b.target.cpv()) {
                targets.push((b.target.clone(), anchors));
            }
        }
        // An installed package that blocks a planned row goes with the plan, unless
        // a depclean keeps it: then the row's version is banned, as an owner is.
        let holders: Vec<InstalledPackage> = blocked
            .iter()
            .filter(|b| b.held)
            .map(|b| b.target.clone())
            .collect();
        // No `--dynamic-deps` flag reaches this crate, so the keeps-check
        // uses the dispatch default (on): the live overlay, as `--depclean`.
        let (dynamic_deps, ignore_built_slot_operator_deps) = (true, false);
        // What a depclean keeps once this plan is done: it alone holds a plan.
        let end = world.end();
        let kept_at_end = portage_repo::kept_at_end_of(PlanEndFacts {
            root: &opts.root,
            config: &config,
            repos: &repos,
            dynamic_deps,
            ignore_built_slot_operator_deps,
            seeds: &end.seeds,
            replaced: &end.replaced,
            needed: &end.needed,
        });
        if let Some(kept) = holders.iter().find(|h| kept_at_end.contains(&h.cpv()))
            && let Some(row) = blocked
                .iter()
                .find(|b| b.held && b.target.cpv() == kept.cpv())
                .map(|b| b.owner.clone())
        {
            if moves_on(opts, &mut banned, &row, &seeds, &world)? {
                continue;
            }
            return Ok(BlockerPlan {
                world,
                removals: Vec::new(),
                refusal: Some(held_message(&row, &kept.cpv())),
            });
        }
        let orphans = portage_repo::plan_removal_orphans(PlanRemovals {
            root: &opts.root,
            config: &config,
            repos: &repos,
            dynamic_deps,
            ignore_built_slot_operator_deps,
            seeds: &end.seeds,
            merged: &merged,
            walked: &walked,
            removed: targets.clone(),
            replaced: end.replaced.clone(),
            needed: end.needed.clone(),
        });
        let removal_owners: BTreeSet<&str> = blocked
            .iter()
            .filter(|b| {
                orphans.removable.iter().any(|o| {
                    o.anchors
                        .first()
                        .is_some_and(|(c, p)| b.owner.starts_with(&format!("{c}/{p}-")))
                })
            })
            .map(|b| b.owner.as_str())
            .collect();
        if let Some(owner) = avoidable_owner(opts, &removal_owners, &banned, &seeds, &world)? {
            banned.insert(owner);
            continue;
        }
        let Some(kept) = orphans.kept.first() else {
            // What is left to keep the target is the world, @system or @profile itself.
            let targets_only: Vec<InstalledPackage> = blocked
                .iter()
                .filter(|b| !b.held)
                .map(|b| b.target.clone())
                .collect();
            if let Some(kept) = targets_only.iter().find(|t| kept_at_end.contains(&t.cpv()))
                && let Some(row) = blocked
                    .iter()
                    .find(|b| !b.held && b.target.cpv() == kept.cpv())
                    .map(|b| b.owner.clone())
            {
                if moves_on(opts, &mut banned, &row, &seeds, &world)? {
                    continue;
                }
                return Ok(BlockerPlan {
                    world,
                    removals: Vec::new(),
                    refusal: Some(kept_target_message(&row, &kept.cpv())),
                });
            }
            let removals = portage_repo::removal_order(
                targets.into_iter().map(|(t, _)| t).collect(),
                &orphans.removable,
            );
            return Ok(BlockerPlan {
                world,
                removals,
                refusal: None,
            });
        };
        let owner_of = |o: &portage_repo::Orphan| {
            blocked
                .iter()
                .find(|b| {
                    o.anchors
                        .first()
                        .is_some_and(|(c, p)| b.owner.starts_with(&format!("{c}/{p}-")))
                })
                .map_or_else(String::new, |b| b.owner.clone())
        };
        let owner = owner_of(kept);
        let triples: Vec<(String, String, String)> = orphans
            .kept
            .iter()
            .map(|o| (owner_of(o), o.consumer.cpv(), o.provider.clone()))
            .collect();
        let message = portage_repo::blocker_refusal(&triples).unwrap_or_default();
        // The owner's next older version: ban this one and walk again.
        if owner.is_empty() || !moves_on(opts, &mut banned, &owner, &seeds, &world)? {
            return Ok(BlockerPlan {
                world,
                removals: Vec::new(),
                refusal: Some(message),
            });
        }
    }
}

/// The blocker owner whose rows make the plan unmerge consumers (the orphans a
/// depclean would remove) when a walk without that exact version unmerges
/// nothing and the owner does not come back: an `||` arm that forces no unmerge
/// wins over one that does (owner decision 2026-11-29, charter property 3). An
/// owner the world names, or an older version of the same owner, is not that.
fn avoidable_owner(
    opts: &Options,
    owners: &BTreeSet<&str>,
    banned: &BTreeSet<String>,
    seeds: &[String],
    before: &World,
) -> Result<Option<String>, String> {
    for &owner in owners {
        let Some(cp) = portage_repo::split_cpv(owner).map(|(c, p, _)| format!("{c}/{p}")) else {
            continue;
        };
        let named = seeds.iter().any(|a| {
            portage_repo::parse_dep_atom(a, "portage-world")
                .is_some_and(|a| format!("{}/{}", a.category, a.package) == cp)
        });
        if named || banned.contains(owner) {
            continue;
        }
        let mut trial = banned.clone();
        trial.insert(owner.to_string());
        let again = analyse_banned(opts, &trial)?;
        let unmet = |w: &World| w.unmatched.len() + w.invalid().count();
        let back = again
            .slots
            .iter()
            .any(|s| s.cp == cp && s.chosen().is_some());
        let found = planned_blocks(&again, opts);
        if !back
            && unmet(&again) <= unmet(before)
            && found.blocked.is_empty()
            && found.clashes.is_empty()
        {
            return Ok(Some(owner.to_string()));
        }
    }
    Ok(None)
}

/// Bans the blocker owner `cat/pkg-ver` and reports whether the plan still
/// stands without it: an owner the world names must keep a version, and the
/// walk may not gain an atom nothing satisfies (an alternative `||` arm or an
/// older version takes its place).
fn moves_on(
    opts: &Options,
    banned: &mut BTreeSet<String>,
    owner: &str,
    seeds: &[String],
    before: &World,
) -> Result<bool, String> {
    if !banned.insert(owner.to_string()) {
        return Ok(false);
    }
    let again = analyse_banned(opts, banned)?;
    let Some(cp) = portage_repo::split_cpv(owner).map(|(c, p, _)| format!("{c}/{p}")) else {
        return Ok(false);
    };
    let named = seeds.iter().any(|a| {
        portage_repo::parse_dep_atom(a, "portage-world")
            .is_some_and(|a| format!("{}/{}", a.category, a.package) == cp)
    });
    let kept = again
        .slots
        .iter()
        .any(|s| s.cp == cp && s.chosen().is_some());
    let unmet = |w: &World| w.unmatched.len() + w.invalid().count();
    Ok((kept || !named) && unmet(&again) <= unmet(before))
}

/// `cat/pkg-ver:slot/sub` of every row of the plan.
fn merged_versions(world: &World) -> Vec<String> {
    world
        .ordered(&Order::Alpha)
        .into_iter()
        .filter(|s| world.change(s).is_some())
        .filter_map(|s| {
            let c = s.chosen()?;
            // match-str-ok: a plan row (cat/pkg-ver:slot/sub), not a Candidate
            Some(format!("{}-{}:{}/{}", s.cp, c.version, s.slot, c.sub_slot))
        })
        .collect()
}

/// The installed packages the blockers of the plan's rows match and the plan
/// does not replace.
fn planned_blocks(world: &World, opts: &Options) -> Found {
    let installed = portage_repo::all_installed_packages(&opts.root);
    let replaced: HashSet<String> = world
        .slots
        .iter()
        .filter(|s| world.change(s).is_some())
        .map(|s| s.node())
        .collect();
    let mut out = Vec::new();
    let mut clashes = Vec::new();
    let rows: Vec<(&crate::SlotSet, String)> = world
        .ordered(&Order::Alpha)
        .into_iter()
        .filter(|s| world.change(s).is_some())
        .filter_map(|s| {
            let c = s.chosen()?;
            // match-str-ok: a plan row (cat/pkg-ver:slot/sub), not a Candidate
            Some((
                s,
                format!("{}-{}:{}/{}", s.cp, c.version, s.slot, c.sub_slot),
            ))
        })
        .collect();
    for slot in world.ordered(&Order::Alpha) {
        if world.change(slot).is_none() {
            continue;
        }
        let Some(chosen) = slot.chosen() else {
            continue;
        };
        let Some((category, package)) = slot.cp.split_once('/') else {
            continue;
        };
        let pf = format!("{package}-{}", chosen.version);
        let Ok(meta) = portage_repo::repo_aux_metadata(&chosen.repo_location, category, &pf) else {
            continue;
        };
        let use_set: HashSet<String> = world
            .planned_use
            .get(&slot.node())
            .map(|u| u.iter().cloned().collect())
            .unwrap_or_default();
        for key in DEP_KEYS {
            let Some(text) = meta.get(key) else { continue };
            let tokens: Vec<String> = text.split_whitespace().map(String::from).collect();
            let Ok(flat) = use_reduce_flat(&tokens, &use_set, MatchMode::Normal) else {
                continue;
            };
            for tok in flat {
                let Some(atom) = portage_repo::parse_dep_atom(&tok, "portage-world") else {
                    continue;
                };
                if atom.blocker == portage_dep::Blocker::None {
                    continue;
                }
                let bare = tok.trim_start_matches('!');
                let bare = portage_dep::without_use(bare);
                for (other, text) in &rows {
                    if other.cp != slot.cp
                        && portage_dep::match_from_list(bare, &[text.as_str()])
                            .is_some_and(|m| !m.is_empty())
                    {
                        clashes.push(Clash {
                            owner: format!("{}-{}", slot.cp, chosen.version),
                            blocked: text.split(':').next().unwrap_or_default().to_string(),
                        });
                    }
                }
                for i in installed.iter() {
                    let node = format!("{}/{}:{}", i.category, i.package, main_slot(&i.slot));
                    if (&i.category, &i.package) == (&atom.category, &atom.package)
                        && slot.cp != format!("{}/{}", i.category, i.package)
                        && !replaced.contains(&node)
                        && portage_dep::match_from_list(bare, &[i.match_str(&opts.root).as_str()])
                            .is_some_and(|m| !m.is_empty())
                    {
                        out.push(Blocked {
                            target: i.clone(),
                            owner: format!("{}-{}", slot.cp, chosen.version),
                            held: false,
                        });
                    }
                }
            }
        }
    }
    for holder in installed.iter() {
        let node = format!(
            "{}/{}:{}",
            holder.category,
            holder.package,
            main_slot(&holder.slot)
        );
        if replaced.contains(&node) {
            continue;
        }
        for tok in portage_repo::installed_blockers(&opts.root, holder) {
            let Some(atom) = portage_repo::parse_dep_atom(&tok, "portage-world") else {
                continue;
            };
            let bare = tok.trim_start_matches('!');
            let bare = portage_dep::without_use(bare);
            for (other, text) in &rows {
                let row = text.split(':').next().unwrap_or_default();
                if other.cp != format!("{}/{}", holder.category, holder.package)
                    && other.cp == format!("{}/{}", atom.category, atom.package)
                    && portage_dep::match_from_list(bare, &[text.as_str()])
                        .is_some_and(|m| !m.is_empty())
                    && !out.iter().any(|b| b.held && b.target.cpv() == holder.cpv())
                {
                    out.push(Blocked {
                        target: holder.clone(),
                        owner: row.to_string(),
                        held: true,
                    });
                }
            }
        }
    }
    Found {
        blocked: out,
        clashes,
    }
}

/// The main slot of a `SLOT/SUBSLOT` string.
fn main_slot(slot: &str) -> &str {
    slot.split('/').next().unwrap_or_default()
}
