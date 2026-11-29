//! The blockers of a fast plan: what its rows would unmerge, and what that
//! leaves unmet (owner rule 2026-11-29: the end state of a plan is consistent).

use crate::{DEP_KEYS, Options, Order, World, analyse_banned, load_config, seeds};
use portage_repo::{InstalledPackage, PlanRemovals};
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
    /// `cat/pkg-ver` of the row that owns the blocker.
    owner: String,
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
        let orphans = portage_repo::plan_removal_orphans(PlanRemovals {
            root: &opts.root,
            config: &config,
            seeds: &seeds,
            merged: &merged,
            walked: &walked,
            removed: targets.clone(),
        });
        let Some(kept) = orphans.kept.first() else {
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
        let owner = blocked
            .iter()
            .find(|b| {
                kept.anchors
                    .first()
                    .is_some_and(|(c, p)| b.owner.starts_with(&format!("{c}/{p}-")))
            })
            .map_or_else(String::new, |b| b.owner.clone());
        let message = portage_repo::blocker_refusal(&owner, &kept.consumer.cpv(), &kept.provider);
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
                        });
                    }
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
