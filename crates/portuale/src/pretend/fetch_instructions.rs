//! What the user must download by hand, printed under the merge list.

use crate::pretend::*;
use portage_repo::RepoConfig;

/// Arguments of [`show_fetch_instructions`].
pub(crate) struct FetchInstructionsArgs<'a> {
    pub(crate) entries: &'a [GraphEntry],
    pub(crate) top_level_pkgs: &'a HashSet<(String, String)>,
    pub(crate) opts: &'a EmergeOpts<'a>,
    pub(crate) repos: &'a [RepoConfig],
    pub(crate) root: &'a Path,
    pub(crate) config_root: &'a Path,
}

/// Runs `pkg_nofetch` of every planned package marked `F`: its files are
/// missing and no program may fetch them.
// Portage: output.py, Display.__call__ (restrict_fetch_list)
pub(crate) fn show_fetch_instructions(args: &FetchInstructionsArgs<'_>) {
    for (index, entry) in args.entries.iter().enumerate() {
        let left_out = args.opts.onlydeps
            && portage_repo::onlydeps_leaves_out(args.entries, index, args.top_level_pkgs);
        if !entry.fetch_restrict || entry.fetch_restrict_satisfied || left_out {
            continue;
        }
        if let Some(version) = merge_bound_version(entry)
            && let Err(e) = run_instructions(args, entry, version)
        {
            eprintln!(
                "emerge: {}/{}-{version}: {e}",
                entry.category, entry.package
            );
        }
    }
}

fn run_instructions(
    args: &FetchInstructionsArgs<'_>,
    entry: &GraphEntry,
    version: &str,
) -> Result<(), String> {
    let (category, package) = (&entry.category, &entry.package);
    let candidate = crate::emerge_build::locate_candidate(args.repos, category, package, version)
        .ok_or("its ebuild is not there any more")?;
    let ebuild = crate::emerge_build::ebuild_path(&candidate, category, package, version);
    // A preview leaves no build directory behind.
    let scratch = portage_util::TempDir::new("portuale-nofetch");
    let env = crate::ebuild_phases::compute_environment(&ebuild, scratch.path())?;
    println!("\nFetch instructions for {category}/{package}-{version}:");
    let shell = crate::ebuild_phases::ShellBackend::default();
    crate::ebuild_phases::shared_runtime()?.block_on(crate::ebuild_phases::run_nofetch(
        crate::ebuild_phases::RunNofetchArgs {
            env: &env,
            root: args.root,
            debug: false,
            config_root: args.config_root,
            shell,
            restrict_fetch: true,
        },
    ));
    Ok(())
}
