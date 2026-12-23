//! Fill entry required_by and drop shadowed installed entries.

use crate::resolve::pass::*;

/// Fill entry required_by and drop shadowed installed entries.
pub(crate) fn finish_required_by(state: &mut PassState, ctx: &ResolveCtx<'_>) {
    for entry in &mut state.entries {
        if let Some(owners) = state
            .required_by_map
            .get(&(entry.category.clone(), entry.package.clone()))
        {
            let mut owners: Vec<(String, String)> = owners.iter().cloned().collect();
            owners.sort();
            entry.required_by = owners;
        }
    }

    // An installed package also merged in the same slot of the same root is
    // one node, not two: drop the redundant `AlreadyInstalled` entry (the merge
    // already carries the union `required_by`, filled just above).
    let slot_of = |e: &GraphEntry, version: &str| {
        let root = match ctx.cross_root() {
            Some(running) if e.targets_running_root => running,
            _ => ctx.root,
        };
        read_vdb_slot(root, &e.category, &e.package, version).0
    };
    let mergebound_cp_slots: HashSet<(bool, String, String, String)> = state
        .entries
        .iter()
        .filter_map(|e| {
            let ver = merge_bound_version(&e.outcome)?;
            let slot = e.slot.clone().unwrap_or_else(|| slot_of(e, ver));
            let running = e.targets_running_root;
            Some((running, e.category.clone(), e.package.clone(), slot))
        })
        .collect();
    state.entries.retain(|e| {
        let PretendOutcome::AlreadyInstalled { version } = &e.outcome else {
            return true;
        };
        let node = (
            e.targets_running_root,
            e.category.clone(),
            e.package.clone(),
            slot_of(e, version),
        );
        !mergebound_cp_slots.contains(&node)
    });
}
