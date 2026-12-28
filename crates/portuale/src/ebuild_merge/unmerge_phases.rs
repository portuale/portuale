//! Which unmerge hooks a package can run, from its saved environment and hooks.

use crate::ebuild_merge::*;
use crate::ebuild_phases;
use std::collections::BTreeSet;
use std::io::Read as _;

pub(crate) const UNMERGE_PHASES: [&str; 2] = ["prerm", "postrm"];

/// Every unmerge phase, the conservative answer when the saved environment
/// cannot be read or a hook file sources another file.
pub(crate) fn all_unmerge_phases() -> BTreeSet<String> {
    UNMERGE_PHASES.iter().map(|p| (*p).to_string()).collect()
}

/// Decode a saved `environment.bz2`: an empty file reads as an empty
/// environment, like Python's `bz2.decompress(b"")`; `None` for a stream
/// the decoder rejects.
pub(crate) fn decode_saved_environment(bytes: &[u8]) -> Option<Vec<u8>> {
    if bytes.is_empty() {
        return Some(Vec::new());
    }
    let mut decoder = bzip2::read::BzDecoder::new(bytes);
    let mut env = Vec::new();
    decoder.read_to_end(&mut env).ok().map(|_| env)
}

/// The phases `prerm` and `postrm` that would run anything for an installed
/// package, from its `environment.bz2` and the hook files `ebuild.sh` would
/// source. A missing or unreadable saved environment returns both phases;
/// a corrupt saved environment warns and is skipped by the caller.
/// Portage: dbapi/vartree.py, dblink._unmerge_phases_to_run
pub(crate) fn unmerge_phases_to_run(
    root: &Path,
    category: &str,
    pf: &str,
    options: &MergeOptions,
) -> BTreeSet<String> {
    let db = portage_vdb::for_root(root);
    let key = portage_vdb::EntryKey::new(category, pf);
    let Ok(Some(compressed)) = db.read_file(&key, "environment.bz2") else {
        return all_unmerge_phases();
    };
    if compressed.is_empty() {
        crate::ebuild_unmerge::warn_invalid_db_entry(root, category, pf);
    }
    let Some(env) = decode_saved_environment(&compressed) else {
        crate::ebuild_unmerge::warn_invalid_db_entry(root, category, pf);
        return all_unmerge_phases();
    };

    let full_slot = read_entry_text(root, category, pf, "SLOT")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "0".to_string());
    let hook_files = ebuild_phases::package_hook_files(ebuild_phases::PackageHookFilesArgs {
        config: options.resolved_config.as_deref(),
        config_root: Path::new(&ebuild_phases::config_root_with_slash(&options.config_root)),
        category,
        pf,
        full_slot: &full_slot,
    });
    ebuild_phases::phases_to_run(&env, &UNMERGE_PHASES, &hook_files)
}
