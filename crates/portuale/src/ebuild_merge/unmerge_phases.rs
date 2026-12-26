//! Which unmerge hooks a package can run, from its saved environment and hooks.

use crate::ebuild_merge::*;
use crate::ebuild_phases;
use std::collections::BTreeSet;
use std::io::Read as _;
use std::path::PathBuf;

pub(crate) const UNMERGE_PHASES: [&str; 2] = ["prerm", "postrm"];

/// Every unmerge phase, the conservative answer when the saved environment
/// cannot be read or a hook file sources another file.
pub(crate) fn all_unmerge_phases() -> BTreeSet<String> {
    UNMERGE_PHASES.iter().map(|p| (*p).to_string()).collect()
}

/// `PV` without the `-r<digits>` revision, Portage's `mysplit[1]`.
fn version_without_revision(version: &str) -> &str {
    if let Some((base, revision)) = version.rsplit_once("-r")
        && !revision.is_empty()
        && revision.bytes().all(|b| b.is_ascii_digit())
    {
        base
    } else {
        version
    }
}

/// Arguments of [`unmerge_phases_to_run`].
pub(crate) struct UnmergePhasesToRunArgs<'a> {
    pub(crate) root: &'a Path,
    pub(crate) category: &'a str,
    pub(crate) package: &'a str,
    pub(crate) version: &'a str,
    pub(crate) pf: &'a str,
    pub(crate) options: &'a MergeOptions,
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
pub(crate) fn unmerge_phases_to_run(args: UnmergePhasesToRunArgs<'_>) -> BTreeSet<String> {
    let UnmergePhasesToRunArgs {
        root,
        category,
        package,
        version,
        pf,
        options,
    } = args;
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
    let main_slot = full_slot.split('/').next().unwrap_or("0").to_string();
    let profile_bashrc: Vec<PathBuf> = options
        .resolved_config
        .as_deref()
        .map(|config| config.bashrc_files_for(&format!("{category}/{pf}:{full_slot}")))
        .unwrap_or_default();
    let config_root = &options.config_root;
    let config_root = ebuild_phases::config_root_with_slash(config_root);
    let portage_bashrc = PathBuf::from(format!("{config_root}etc/portage/bashrc"));
    let hook_dir = PathBuf::from(format!("{config_root}etc/portage/env"));
    let hook_files = ebuild_phases::phase_hook_files(ebuild_phases::PhaseHookFilesArgs {
        profile_bashrc: &profile_bashrc,
        portage_bashrc: Some(&portage_bashrc),
        hook_dir: Some(&hook_dir),
        category,
        pn: package,
        pv: version_without_revision(version),
        pf,
        slot: &main_slot,
    });
    ebuild_phases::phases_to_run(&env, &UNMERGE_PHASES, &hook_files)
}
