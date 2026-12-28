//! The `preserve-libs` gates: `FEATURES` and the installed instances' `RESTRICT`.

use crate::ebuild_merge::*;

/// Whether the installed `category/pf`'s `RESTRICT` (reduced with its own recorded
/// `USE`, as `setcpv(mydb=vardb)` does) names `preserve-libs`.
// Portage: vartree.py, dblink.treewalk and dblink.unmerge (`PORTAGE_RESTRICT`)
pub(crate) fn installed_restricts_preserve_libs(root: &Path, category: &str, pf: &str) -> bool {
    let Some(raw) = read_entry_text(root, category, pf, "RESTRICT") else {
        return false;
    };
    let use_set: std::collections::HashSet<String> = read_entry_text(root, category, pf, "USE")
        .unwrap_or_default()
        .split_whitespace()
        .map(String::from)
        .collect();
    crate::ebuild_phases::flat_field_on(&raw, &use_set)
        .split_whitespace()
        .any(|token| token == "preserve-libs")
}

/// The installed instances of `category/package` this merge replaces,
/// as vdb `pf` names: same main slot, or the same `pf` being merged.
pub(crate) fn installed_same_slot_pfs(
    root: &Path,
    category: &str,
    package: &str,
    new_pf: &str,
    slot: &str,
) -> Vec<String> {
    let Ok(names) = portage_vdb::for_root(root).category_entries(category) else {
        return Vec::new();
    };
    names
        .into_iter()
        .filter(|name| {
            name.strip_prefix(&format!("{package}-"))
                .is_some_and(|version| version.starts_with(|c: char| c.is_ascii_digit()))
        })
        .filter(|name| {
            let version = &name[package.len() + 1..];
            is_replaced_instance(
                name,
                read_installed_slot(root, category, package, version).as_deref(),
                new_pf,
                slot,
            )
        })
        .collect()
}

/// Arguments of [`preserve_libs_for_merge`].
pub(crate) struct PreserveLibsForMergeArgs<'a> {
    pub(crate) features_enabled: bool,
    pub(crate) root: &'a Path,
    pub(crate) category: &'a str,
    pub(crate) package: &'a str,
    pub(crate) new_pf: &'a str,
    pub(crate) main_slot: &'a str,
}

/// `dblink._preserve_libs` for a merge: `preserve-libs` in `FEATURES` and no replaced
/// instance restricted it. One restricted instance restricts them all.
/// `features_enabled` is the `FEATURES` half; the new package's own `RESTRICT` is never read.
// Portage: vartree.py, dblink.__init__ and dblink.treewalk
pub(crate) fn preserve_libs_for_merge(args: PreserveLibsForMergeArgs<'_>) -> bool {
    let PreserveLibsForMergeArgs {
        features_enabled,
        root,
        category,
        package,
        new_pf,
        main_slot,
    } = args;
    features_enabled
        && !installed_same_slot_pfs(root, category, package, new_pf, main_slot)
            .iter()
            .any(|pf| installed_restricts_preserve_libs(root, category, pf))
}
