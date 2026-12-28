//! Decides when complete mode switches itself on.

use crate::*;

/// Arguments of [`complete_graph_auto_enable`].
pub struct CompleteGraphAutoEnableArgs<'a> {
    pub entries: &'a [GraphEntry],
    pub if_new_use: bool,
    pub if_new_ver: bool,
    pub if_new_slot: bool,
    pub root: &'a Path,
    pub config: &'a portage_profile::Config,
    pub gate: CategoryGate<'a>,
}

/// Whether a first pass that merged or reinstalled anything installed
/// requires a second, complete-mode resolve.
// Portage: depgraph.py, _complete_graph
pub fn complete_graph_auto_enable(args: CompleteGraphAutoEnableArgs<'_>) -> bool {
    let CompleteGraphAutoEnableArgs {
        entries,
        if_new_use,
        if_new_ver,
        if_new_slot,
        root,
        config,
        gate,
    } = args;
    entries.iter().any(|e| {
        entry_auto_enables(EntryAutoEnableArgs {
            entry: e,
            if_new_use,
            if_new_ver,
            if_new_slot,
            root,
            config,
            gate,
        })
    })
}

/// The values [`entry_auto_enables`] reads from its caller.
struct EntryAutoEnableArgs<'a> {
    entry: &'a GraphEntry,
    if_new_use: bool,
    if_new_ver: bool,
    if_new_slot: bool,
    root: &'a Path,
    config: &'a portage_profile::Config,
    gate: CategoryGate<'a>,
}

/// Whether one merge entry triggers complete mode under the switches.
fn entry_auto_enables(args: EntryAutoEnableArgs<'_>) -> bool {
    let EntryAutoEnableArgs {
        entry: e,
        if_new_use,
        if_new_ver,
        if_new_slot,
        root,
        config,
        gate,
    } = args;
    let use_changed = |version: &str, installed_version: &str| {
        merge_use_changed_vs_installed(MergeUseChangedVsInstalledArgs {
            root,
            config,
            category: &e.category,
            package: &e.package,
            version,
            installed_version,
            gate,
        })
        .unwrap_or(false)
    };
    match &e.outcome {
        PretendOutcome::Upgrade { from, to } | PretendOutcome::Downgrade { from, to } => {
            if_new_ver
                || (if_new_slot && slot_moved_vs_vdb(root, e, from))
                || (if_new_use && use_changed(to, from))
        }
        PretendOutcome::New { .. } if e.new_slot => if_new_ver || if_new_slot,
        PretendOutcome::Reinstall {
            version,
            changed_flags,
            slot_changed,
            ..
        } => {
            let slot_moved = slot_moved_vs_vdb(root, e, version);
            (if_new_ver && (*slot_changed || slot_moved))
                || (if_new_slot && slot_moved)
                || (if_new_use && (!changed_flags.is_empty() || use_changed(version, version)))
        }
        _ => false,
    }
}

/// Whether the entry's slot or sub-slot differs from the vdb record of
/// `vdb_version`.
fn slot_moved_vs_vdb(root: &Path, e: &GraphEntry, vdb_version: &str) -> bool {
    let (vdb_slot, vdb_sub) = read_vdb_slot(root, &e.category, &e.package, vdb_version);
    e.slot.as_deref().is_some_and(|slot| {
        slot != vdb_slot || e.sub_slot.as_deref().is_some_and(|sub| sub != vdb_sub)
    })
}
