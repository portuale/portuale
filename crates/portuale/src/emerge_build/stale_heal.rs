//! Rebuilding what a failed build was compiled against.

use crate::emerge_build::*;
use crate::portage_lock::BuildDirLock;

/// The flat `DEPEND`, `BDEPEND` and `RDEPEND` tokens `entry` was resolved
/// with. Empty when the entry carries no resolved metadata.
fn dep_tokens(entry: &GraphEntry) -> Vec<String> {
    let Some(input) = entry.dep_input.as_ref() else {
        return Vec::new();
    };
    let tokens: Vec<String> = ["DEPEND", "BDEPEND", "RDEPEND"]
        .iter()
        .filter_map(|key| input.metadata.get(*key))
        .flat_map(|value| value.split_whitespace().map(String::from))
        .collect();
    portage_use_reduce::use_reduce_flat(
        &tokens,
        &input.use_flags,
        portage_use_reduce::MatchMode::Normal,
    )
    .unwrap_or_default()
}

/// After `entry` failed to build, rebuilds from source every installed package
/// it is pinned to that was made before the dependency it pins, then reports
/// whether anything was rebuilt (so the caller tries `entry` once more).
///
/// Such a package satisfies every dependency and still carries files compiled
/// against another build (a `~llvm-23.1.7` clang whose CMake config asks for
/// LLVM 23.1.6), so only the failure can show it. A rebuild that itself fails
/// stops the heal, and the caller reports the original failure.
pub(crate) fn heal_stale_pins(args: &BuildOneSourceEntryArgs<'_>, failure: &str) -> bool {
    let tokens = dep_tokens(args.entry);
    let stale = portage_repo::stale_pinned_closure(args.root, &tokens);
    if stale.is_empty() {
        return false;
    }
    eprintln!(
        "!!! {failure}\n!!! Rebuilding {} installed package(s) built before a dependency they \
         are pinned to, then trying again: {}",
        stale.len(),
        stale.iter().map(|p| p.cpv()).collect::<Vec<_>>().join(" ")
    );
    rebuild_stale(args, stale)
}

/// Before any build starts, rebuilds the stale pinned dependencies of every
/// source entry of the plan, so the first build does not have to fail to find
/// them. A package the plan itself builds is left to the plan. A rebuild that
/// fails is reported and the plan goes on: the build that needs the package
/// fails and heals again.
pub(crate) fn heal_stale_pins_before_plan(
    args: &BuildOneSourceEntryArgs<'_>,
    entries: &[GraphEntry],
) {
    let in_plan: std::collections::HashSet<(&str, &str)> = entries
        .iter()
        .map(|e| (e.category.as_str(), e.package.as_str()))
        .collect();
    let mut seen = std::collections::HashSet::new();
    let mut stale = Vec::new();
    for entry in entries.iter().filter(|e| scheduler_needs_build(e)) {
        for p in portage_repo::stale_pinned_closure(args.root, &dep_tokens(entry)) {
            if !in_plan.contains(&(p.category.as_str(), p.package.as_str())) && seen.insert(p.cpv())
            {
                stale.push(p);
            }
        }
    }
    if stale.is_empty() {
        return;
    }
    eprintln!(
        ">>> Rebuilding {} installed package(s) built before a dependency they are pinned to, \
         before the plan starts: {}",
        stale.len(),
        stale.iter().map(|p| p.cpv()).collect::<Vec<_>>().join(" ")
    );
    rebuild_stale(args, stale);
}

/// Builds and merges each of `stale` again, dependencies first. Stops and
/// returns `false` at the first one that fails.
fn rebuild_stale(
    args: &BuildOneSourceEntryArgs<'_>,
    stale: Vec<portage_repo::InstalledPackage>,
) -> bool {
    let max = stale.len();
    for (done, p) in stale.into_iter().enumerate() {
        // Counted by themselves: they are no part of the plan.
        let progress = mrg_director::MergeProgress { cur: done + 1, max };
        let rebuild = GraphEntry::installed_rebuild(
            p.category.clone(),
            p.package.clone(),
            p.version.clone(),
            p.slot.clone(),
        );
        let attempt = BuildOneSourceEntryArgs {
            entry: &rebuild,
            buildpkg: None,
            skip_pretend: false,
            progress,
            ..*args
        };
        // Held until the rebuild has merged.
        let lock = entry_portage_tmpdir(args.options, &rebuild, &p.version, args.portage_tmpdir)
            .and_then(|tmpdir| {
                BuildDirLock::acquire(&builddir_path(&tmpdir, &rebuild, &p.version))
            });
        let built = lock
            .as_ref()
            .map_err(Clone::clone)
            .and_then(|_| build_source_attempt(&attempt))
            .and_then(|path| {
                merge_one_built_entry(MergeOneBuiltEntryArgs {
                    entry: &rebuild,
                    repos: args.repos,
                    ebuild_path: &path,
                    root: args.root,
                    portage_tmpdir: args.portage_tmpdir,
                    options: args.options,
                    progress,
                    display: args.display,
                })
            });
        if let Err(e) = built {
            eprintln!("!!! Rebuilding {} failed: {e}", p.cpv());
            return false;
        }
    }
    true
}
