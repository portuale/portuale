//! Why a binary package that is visible is not used after all, and the notice
//! that tells the user.

use crate::*;
use portage_profile::Config;

/// Why a visible binary is not used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BinaryRejection {
    /// Built with other USE flags: the ones that differ, as the binary has them.
    UseMismatch(Vec<String>),
    /// The ebuild has other dependencies now.
    ChangedDeps,
    /// Built with other user patches than the local ones, listed here.
    UserPatches(Vec<String>),
    /// `--use-ebuild-visibility` finds no usable ebuild of the same version.
    NoEbuild { masked: bool },
}

impl BinaryRejection {
    /// The words of a `(masked by: ...)` row.
    // Portage: lib/_emerge/depgraph.py, _show_unsatisfied_dep
    pub(crate) fn mask_reason(&self) -> &'static str {
        match self {
            BinaryRejection::UseMismatch(_) => "use flag configuration mismatch",
            BinaryRejection::ChangedDeps => "changed deps",
            BinaryRejection::UserPatches(_) => "user patches",
            BinaryRejection::NoEbuild { masked: true } => "ebuild masked",
            BinaryRejection::NoEbuild { masked: false } => "ebuild not available",
        }
    }
}

/// The checks a visible binary has to pass before it is used.
#[derive(Clone, Copy)]
pub(crate) struct BinaryGate<'a> {
    pub(crate) respect_use: bool,
    pub(crate) newuse: bool,
    pub(crate) changed_use: bool,
    /// `--binpkg-respect-user-patches`.
    pub(crate) user_patches: bool,
    /// The ebuilds whose USE the binary is compared with; none under
    /// `--usepkgonly`.
    pub(crate) ebuilds: &'a [Candidate],
    /// Set when the dependencies are compared with the ebuild's.
    pub(crate) changed_deps: Option<BinaryChangedDepsGate<'a>>,
    /// Set when a usable ebuild of the same version has to exist.
    pub(crate) ebuild_required: Option<CategoryGate<'a>>,
}

/// What [`binary_deps_changed`] needs to read the ebuild.
#[derive(Clone, Copy)]
pub(crate) struct BinaryChangedDepsGate<'a> {
    pub(crate) root: &'a Path,
    pub(crate) with_bdeps: bool,
    pub(crate) gate: CategoryGate<'a>,
}

impl<'a> BinaryGate<'a> {
    /// The checks of this run.
    pub(crate) fn of_ctx(ctx: &'a ResolveCtx<'a>, ebuilds: &'a [Candidate]) -> Self {
        BinaryGate {
            respect_use: ctx.binpkg_respect_use,
            newuse: ctx.newuse,
            changed_use: ctx.changed_use,
            user_patches: ctx.binpkg_respect_user_patches,
            ebuilds,
            changed_deps: binpkg_changed_deps_active(ctx.usepkgonly).then(|| {
                BinaryChangedDepsGate {
                    root: ctx.root,
                    with_bdeps: ctx.with_bdeps,
                    gate: ctx.gate(),
                }
            }),
            ebuild_required: use_ebuild_visibility().then(|| ctx.gate()),
        }
    }

    /// The first check `binary` fails. `asked_use` holds the USE values the
    /// dependency asks for, see [`BinpkgRespectUseOkArgs::asked_use`].
    // Portage: depgraph.py, _wrapped_select_pkg_highest_available_imp
    pub(crate) fn rejection(
        &self,
        binary: &Candidate,
        (category, package): (&str, &str),
        config: &Config,
        asked_use: &[String],
    ) -> Option<BinaryRejection> {
        if self.respect_use || self.newuse || self.changed_use {
            let args = BinpkgRespectUseOkArgs {
                candidate: binary,
                ebuild_at_version: ebuild_at(self.ebuilds, &binary.version),
                category,
                package,
                config,
                newuse: self.newuse,
                changed_use: self.changed_use,
                respect_use: self.respect_use,
                asked_use,
            };
            if !binpkg_respect_use_ok(args) {
                return Some(BinaryRejection::UseMismatch(binpkg_use_mismatch(args)));
            }
        }
        if let Some(deps) = &self.changed_deps
            && binary_deps_changed(BinaryDepsChangedArgs {
                root: deps.root,
                candidate: binary,
                category,
                package,
                with_bdeps: deps.with_bdeps,
                gate: deps.gate,
            })
        {
            return Some(BinaryRejection::ChangedDeps);
        }
        if self.user_patches && !binary_user_patches_ok(binary, category, package, config) {
            return Some(BinaryRejection::UserPatches(user_patch_files_for(
                config,
                category,
                package,
                &binary.version,
                &binary.slot,
            )));
        }
        let pool = self
            .ebuild_required?
            .repo_candidates(category, package)
            .ok()?;
        match ebuild_at(&pool, &binary.version) {
            Some(ebuild) if is_visible(ebuild, category, package, config) => None,
            found => Some(BinaryRejection::NoEbuild {
                masked: found.is_some(),
            }),
        }
    }
}

fn ebuild_at<'c>(pool: &'c [Candidate], version: &str) -> Option<&'c Candidate> {
    pool.iter()
        .find(|c| c.source == CandidateSource::Ebuild && c.version == version)
}

/// A binary that was not used, for the notice after the merge list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IgnoredBinary {
    /// `category/package-version`.
    pub cpv: String,
    pub repo_name: String,
    pub reason: BinaryRejection,
}

/// Where [`ignored_binaries`] looks.
pub(crate) struct IgnoredBinariesArgs<'a> {
    pub(crate) entries: &'a [GraphEntry],
    pub(crate) index: &'a BinaryIndex,
    pub(crate) getbinpkg: bool,
    pub(crate) root: &'a Path,
    pub(crate) config: &'a Config,
    /// The checks; [`BinaryGate::ebuilds`] is filled in per package.
    pub(crate) checks: BinaryGate<'a>,
    pub(crate) gate: CategoryGate<'a>,
    /// `--usepkg-exclude` and `--usepkg-include`: what they leave out is no
    /// surprise to the user.
    pub(crate) filters: (&'a [String], &'a [String]),
}

/// The binaries of packages the plan builds from source: each has the version
/// being built, and would have saved the build.
// Portage: depgraph.py, _show_ignored_binaries
pub(crate) fn ignored_binaries(args: IgnoredBinariesArgs<'_>) -> Vec<IgnoredBinary> {
    let mut found = Vec::new();
    for entry in args.entries {
        let (category, package) = (entry.category.as_str(), entry.package.as_str());
        let Some(version) = merge_bound_version(&entry.outcome) else {
            continue;
        };
        if entry.source == CandidateSource::Binary {
            continue;
        }
        let mut binaries = list_binary_candidates(args.index, category, package);
        if args.getbinpkg {
            binaries.extend(list_remote_binary_candidates(
                &args.config.binrepos,
                args.root,
                args.index,
                category,
                package,
            ));
        }
        binaries.retain(|b| b.version == *version && is_visible(b, category, package, args.config));
        let (exclude, include) = args.filters;
        let binaries = filter_usepkg_exclude_include(binaries, category, package, exclude, include);
        if binaries.is_empty() {
            continue;
        }
        let ebuilds = args.gate.repo_candidates(category, package).ok();
        let checks = BinaryGate {
            ebuilds: ebuilds.as_deref().map_or(&[], Vec::as_slice),
            ..args.checks
        };
        for binary in &binaries {
            let cp = (category, package);
            let Some(reason) = checks.rejection(binary, cp, args.config, &[]) else {
                continue;
            };
            let ignored = IgnoredBinary {
                cpv: format!("{category}/{package}-{version}"),
                repo_name: binary.repo_name.clone(),
                reason,
            };
            if !found.contains(&ignored) {
                found.push(ignored);
            }
        }
    }
    found.sort_by(|a, b| a.cpv.cmp(&b.cpv));
    found
}

/// One block of the notice: its rows, and the option that decides the check.
struct IgnoredBlock {
    why: &'static str,
    option: &'static str,
    rows: Vec<String>,
}

/// The notice about binaries that were not used, one block per reason.
/// `verbose` also names the user patches.
// Portage: depgraph.py, _show_ignored_binaries_respect_use, _changed_deps, _user_patches
pub fn render_ignored_binaries<'a>(
    ignored: impl IntoIterator<Item = &'a IgnoredBinary>,
    verbose: bool,
) -> String {
    let block = |why, option| IgnoredBlock {
        why,
        option,
        rows: Vec::new(),
    };
    let mut other_use = block("non matching USE", "--binpkg-respect-use");
    let mut other_deps = block("changed dependencies", "--binpkg-changed-deps");
    let mut other_patches = block("user patches", "--binpkg-respect-user-patches");
    let mut patch_files: Vec<&str> = Vec::new();
    let suffix = display_root_suffix();
    for binary in ignored {
        let cpv = &binary.cpv;
        let named = format!("    {cpv}::{}{suffix}", binary.repo_name);
        match &binary.reason {
            // A line for package.use.
            BinaryRejection::UseMismatch(flags) => {
                let comment = if suffix.is_empty() { "" } else { " #" };
                let flags = flags.join(" ");
                other_use
                    .rows
                    .push(format!("    ={cpv} {flags}{comment}{suffix}"));
            }
            BinaryRejection::ChangedDeps => other_deps.rows.push(named),
            BinaryRejection::UserPatches(files) => {
                other_patches.rows.push(named);
                patch_files.extend(files.iter().map(String::as_str));
            }
            BinaryRejection::NoEbuild { .. } => {}
        }
    }
    let mut out = String::new();
    for mut block in [other_use, other_deps, other_patches] {
        if block.rows.is_empty() {
            continue;
        }
        block.rows.dedup();
        out.push_str(&format!(
            "\n!!! The following binary packages have been ignored due to {}:\n\n{}\n",
            block.why,
            block.rows.join("\n")
        ));
        if verbose && block.why == "user patches" {
            patch_files.sort_unstable();
            patch_files.dedup();
            out.push_str("\n!!! These user patches are triggering this warning:\n\n");
            for file in &patch_files {
                out.push_str(&format!("    {file}\n"));
            }
        }
        let option = block.option;
        out.push_str(&format!(
            "\nNOTE: The {option}=n option will prevent emerge\n      \
             from ignoring these binary packages if possible.\n      \
             Using {option}=y will silence this warning.\n"
        ));
    }
    out
}
