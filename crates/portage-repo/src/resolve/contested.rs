//! Newer versions the finished plan leaves out because its packages disagree.

use crate::*;

/// Reports each newer version that one requester accepts and another refuses.
///
/// This is read from the finished plan alone. The search keeps a record of only
/// some of these, depending on the order it met the requests in; for the same
/// package the rows found here replace that record.
pub(crate) fn add_contested_updates(
    ctx: &ResolveCtx<'_>,
    config: &portage_profile::Config,
    pass: &mut PassResult,
) {
    let mut rows = pass.skipped_updates.clone();
    for entry in &pass.entries {
        let Some(chosen) = merge_bound_version(&entry.outcome) else {
            continue;
        };
        let (category, package) = (&entry.category, &entry.package);
        let slot = entry.slot.as_deref().unwrap_or("0");
        // What an installed package refuses is not among the plan's requests.
        if pass
            .skipped_updates
            .iter()
            .any(|r| r.consumer_installed && is_for(r, entry, slot))
        {
            continue;
        }
        let requests = requests_of(pass, entry);
        if requests.len() < 2 {
            continue;
        }
        let newest = ctx
            .usable_candidates(category, package, config)
            .into_iter()
            .filter(|c| c.slot == slot && vercmp_ordering(&c.version, chosen).is_gt())
            .filter(|c| some_owner_accepts(&requests, c, category, package))
            .max_by(|a, b| vercmp_ordering(&a.version, &b.version));
        let Some(newest) = newest else {
            continue;
        };
        let mut found: Vec<SkippedUpdate> = requests
            .iter()
            .filter(|r| !r.accepts(&newest, category, package))
            .map(|r| r.skip_row(ctx, config, entry, &newest))
            .collect();
        found.sort_by(|a, b| (&a.atom, &a.consumer_cpv).cmp(&(&b.atom, &b.consumer_cpv)));
        let place = rows.iter().position(|r| is_for(r, entry, slot));
        rows.retain(|r| !is_for(r, entry, slot));
        let place = place.unwrap_or(rows.len());
        rows.splice(place..place, found);
    }
    pass.skipped_updates = rows;
}

/// Whether `row` speaks about the package and slot of `entry`.
fn is_for(row: &SkippedUpdate, entry: &GraphEntry, slot: &str) -> bool {
    row.category == entry.category
        && row.package == entry.package
        && row.slot == slot
        && row.missed_targets_running_root == entry.targets_running_root
}

/// One atom that asks for a package, and the planned package it comes from:
/// `None` for the command line and the sets.
struct Request<'a> {
    owner: Option<&'a GraphEntry>,
    atom: &'a str,
}

/// The distinct requests the plan's packages and the arguments make for `entry`.
fn requests_of<'a>(pass: &'a PassResult, entry: &GraphEntry) -> Vec<Request<'a>> {
    let key = (entry.category.clone(), entry.package.clone());
    let mut seen: HashSet<(&str, &str, &str, &str)> = HashSet::new();
    let mut requests = Vec::new();
    for (category, package, version, atom) in pass.slot_pullers.get(&key).into_iter().flatten() {
        if !seen.insert((category, package, version, atom)) {
            continue;
        }
        if category.is_empty() {
            if !entry.targets_running_root {
                requests.push(Request { owner: None, atom });
            }
            continue;
        }
        let owner = pass.entries.iter().find(|e| {
            &e.category == category
                && &e.package == package
                && merge_bound_version(&e.outcome) == Some(version)
        });
        let Some(owner) = owner else {
            continue;
        };
        let (asked_root, _) = skipped_update_roots(
            &pass.entries,
            (&key.0, &key.1),
            (category, package, version),
            atom,
        );
        if asked_root == entry.targets_running_root {
            requests.push(Request {
                owner: Some(owner),
                atom,
            });
        }
    }
    requests
}

/// Whether a requester exists none of whose atoms refuses `candidate`. The two
/// ends of one package's version range are not a disagreement.
fn some_owner_accepts(
    requests: &[Request<'_>],
    candidate: &Candidate,
    category: &str,
    package: &str,
) -> bool {
    let same_owner = |a: &Request<'_>, b: &Request<'_>| match (a.owner, b.owner) {
        (Some(x), Some(y)) => std::ptr::eq(x, y),
        // Every argument is a requester of its own.
        (None, None) => a.atom == b.atom,
        _ => false,
    };
    requests.iter().any(|r| {
        requests
            .iter()
            .filter(|other| same_owner(r, other))
            .all(|other| other.accepts(candidate, category, package))
    })
}

impl Request<'_> {
    /// Whether the version and slot of `candidate` are what the atom asks for.
    /// The USE part is not looked at: it does not choose the version.
    fn accepts(&self, candidate: &Candidate, category: &str, package: &str) -> bool {
        let cpv = candidate.match_str(category, package);
        portage_dep::match_from_list(portage_dep::without_use(self.atom), &[cpv.as_str()])
            .is_some_and(|m| !m.is_empty())
    }

    fn skip_row(
        &self,
        ctx: &ResolveCtx<'_>,
        config: &portage_profile::Config,
        entry: &GraphEntry,
        newest: &Candidate,
    ) -> SkippedUpdate {
        let (category, package) = (entry.category.as_str(), entry.package.as_str());
        let use_of =
            |c: &str, p: &str, v: &str| skipped_update_use_display_for(ctx.gate(), config, c, p, v);
        let owner = self
            .owner
            .and_then(|o| Some((o, merge_bound_version(&o.outcome)?)));
        SkippedUpdate {
            category: category.to_string(),
            package: package.to_string(),
            slot: newest.slot.clone(),
            skipped_version: newest.version.clone(),
            skipped_sub_slot: newest.sub_slot.clone(),
            skipped_repo: newest.repo_name.clone(),
            skipped_use: use_of(category, package, &newest.version),
            skipped_build_id: None,
            atom: self.atom.to_string(),
            consumer_cpv: owner.map_or_else(String::new, |(o, version)| {
                slot_conflict_puller_cpv(ctx.gate(), &o.category, &o.package, version)
            }),
            consumer_installed: false,
            consumer_build_id: owner
                .filter(|(o, _)| o.source == CandidateSource::Binary)
                .and_then(|(o, _)| o.build_id.clone()),
            consumer_use: owner.map_or_else(Vec::new, |(o, version)| {
                use_of(&o.category, &o.package, version)
            }),
            missed_targets_running_root: entry.targets_running_root,
            consumer_targets_running_root: owner.is_some_and(|(o, _)| o.targets_running_root),
        }
    }
}

/// Mark the skipped instances that would have come from a binary package.
pub(crate) fn mark_skipped_binaries(
    ctx: &ResolveCtx<'_>,
    config: &portage_profile::Config,
    rows: &mut [SkippedUpdate],
) {
    if !(ctx.usepkg || ctx.usepkgonly || ctx.getbinpkg) {
        return;
    }
    for row in rows.iter_mut().filter(|r| r.skipped_build_id.is_none()) {
        row.skipped_build_id = ctx
            .usable_candidates(&row.category, &row.package, config)
            .into_iter()
            .find(|c| {
                c.source == CandidateSource::Binary
                    && c.version == row.skipped_version
                    && c.slot == row.slot
            })
            .map(|c| c.build_id.unwrap_or_default());
    }
}
