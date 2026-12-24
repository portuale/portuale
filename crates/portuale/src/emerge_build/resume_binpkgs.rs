//! The binary package builds saved with a resume list, and their lookup at
//! `--resume`.

use crate::emerge_build::*;
use crate::mtimedb::ResumeBinpkg;
use std::collections::HashMap;

/// The saved build of one resumed row, found again in a binary index.
pub(crate) struct FoundBinpkg {
    pub(crate) candidate: portage_repo::Candidate,
    /// The `Packages` record the candidate was read from.
    pub(crate) record: HashMap<String, String>,
}

/// One resumed row's saved build.
pub(crate) struct SavedBinpkg {
    pub(crate) build_id: Option<i64>,
    /// `None` when the build is gone or has changed.
    pub(crate) found: Option<FoundBinpkg>,
}

/// `<cat>/<pf>` -> the saved build of that row. A row saved without a build
/// identity has no key.
pub(crate) type SavedBinpkgs = HashMap<String, SavedBinpkg>;

fn number(record: &HashMap<String, String>, key: &str) -> Option<i64> {
    record.get(key).and_then(|v| v.trim().parse().ok())
}

/// The identity of one `Packages` record. A scanned record spells `MTIME` as
/// `_mtime_`.
fn identity(cpv: &str, eroot: &str, record: &HashMap<String, String>) -> ResumeBinpkg {
    ResumeBinpkg {
        cpv: cpv.to_string(),
        build_id: number(record, "BUILD_ID"),
        build_time: number(record, "BUILD_TIME"),
        mtime: number(record, "MTIME").or_else(|| number(record, "_mtime_")),
        size: number(record, "SIZE"),
        eroot: eroot.to_string(),
    }
}

/// Whether `record` is the build `saved` names.
fn is_saved_build(saved: &ResumeBinpkg, record: &HashMap<String, String>) -> bool {
    identity(&saved.cpv, &saved.eroot, record) == *saved
}

/// The identity of the build chosen for each binary row of `entries`.
// Portage: Scheduler.py, _save_resume_list
pub(crate) fn saved_binpkgs(
    config: &portage_profile::Config,
    root: &Path,
    entries: &[GraphEntry],
) -> Vec<ResumeBinpkg> {
    let local = portage_repo::build_local_binpkg_index(config);
    let eroot = root.display().to_string();
    entries
        .iter()
        .filter_map(|entry| {
            let (kind, category, package, version) = resume_cpv(entry)?;
            if kind != crate::mtimedb::ResumeEntryKind::Binary {
                return None;
            }
            let cpv = format!("{category}/{package}-{version}");
            let build = portage_repo::BinaryBuild::of_entry(entry);
            let record = if entry.remote_binary {
                portage_repo::find_remote_binpkg_instance(
                    portage_repo::FindRemoteBinpkgInstanceArgs {
                        binrepos: &config.binrepos,
                        root,
                        category: &category,
                        package: &package,
                        version: &version,
                        build,
                    },
                )?
                .1
            } else {
                local
                    .instance(&category, &package, &version, build)?
                    .clone()
            };
            Some(identity(&cpv, &eroot, &record))
        })
        .collect()
}

/// Arguments of [`find_saved_binpkgs`].
pub(crate) struct FindSavedBinpkgsArgs<'a> {
    pub(crate) config: &'a portage_profile::Config,
    pub(crate) root: &'a Path,
    pub(crate) local: &'a portage_repo::BinaryIndex,
    pub(crate) saved: &'a [ResumeBinpkg],
    pub(crate) mergelist: &'a [crate::mtimedb::ResumeCpv],
}

/// Looks up the saved build of each binary row: in `$PKGDIR` first, then in
/// the binhost indexes. Only exactly that build counts.
pub(crate) fn find_saved_binpkgs(args: FindSavedBinpkgsArgs<'_>) -> SavedBinpkgs {
    let FindSavedBinpkgsArgs {
        config,
        root,
        local,
        saved,
        mergelist,
    } = args;
    let mut found = SavedBinpkgs::new();
    for (kind, category, package, version) in mergelist {
        if *kind != crate::mtimedb::ResumeEntryKind::Binary {
            continue;
        }
        let cpv = format!("{category}/{package}-{version}");
        let Some(saved) = saved.iter().find(|s| s.cpv == cpv) else {
            continue;
        };
        let id = saved.build_id.map(|id| id.to_string());
        let build = portage_repo::BinaryBuild {
            id: id.as_deref(),
            time: saved.build_time,
        };
        let in_pkgdir = local
            .instance(category, package, version, build)
            .filter(|record| is_saved_build(saved, record))
            .filter(|record| file_is_there(Path::new(&config.pkgdir), record))
            .map(|record| (record.clone(), false));
        let chosen = in_pkgdir.or_else(|| {
            portage_repo::find_remote_binpkg_instance(portage_repo::FindRemoteBinpkgInstanceArgs {
                binrepos: &config.binrepos,
                root,
                category,
                package,
                version,
                build,
            })
            .map(|(_, record)| (record, true))
            .filter(|(record, _)| is_saved_build(saved, record))
        });
        let chosen = chosen.and_then(|(record, remote)| {
            let index = portage_repo::BinaryIndex::from_entries(vec![record.clone()]);
            let mut candidate = portage_repo::list_binary_candidates(&index, category, package)
                .into_iter()
                .next()?;
            candidate.remote = remote;
            Some(FoundBinpkg { candidate, record })
        });
        found.insert(
            cpv,
            SavedBinpkg {
                build_id: saved.build_id,
                found: chosen,
            },
        );
    }
    found
}

/// Whether the file a `$PKGDIR` record names is there with the recorded size.
/// A record without `PATH` names no file.
fn file_is_there(pkgdir: &Path, record: &HashMap<String, String>) -> bool {
    let Some(path) = record.get("PATH").filter(|p| !p.is_empty()) else {
        return true;
    };
    std::fs::metadata(pkgdir.join(path)).is_ok_and(|meta| {
        number(record, "SIZE").is_none_or(|size| u64::try_from(size) == Ok(meta.len()))
    })
}
