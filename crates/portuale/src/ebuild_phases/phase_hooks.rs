//! Which hook files `ebuild.sh` sources, and which phases they could run.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

/// Function definitions in a saved environment, including eclass-exported
/// `pre_`/`post_` hooks.
// Portage: doebuild.py, _phase_func_re
static PHASE_FUNC_RE: LazyLock<regex::bytes::Regex> = LazyLock::new(|| {
    regex::bytes::Regex::new(r"(?m)^(?:pre_|post_)?pkg_(\w+)\s*\(\)")
        .expect("static regex is valid")
});

/// A non-comment line that sources another file, whose phases are unknown.
// Portage: doebuild.py, _sources_file_re
static SOURCES_FILE_RE: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r"(?:^|[\s;&|(){}])(?:source|\.)\s").expect("static regex is valid")
});

/// Arguments of [`phase_hook_files`].
pub(crate) struct PhaseHookFilesArgs<'a> {
    pub(crate) profile_bashrc: &'a [PathBuf],
    pub(crate) portage_bashrc: Option<&'a Path>,
    pub(crate) hook_dir: Option<&'a Path>,
    pub(crate) category: &'a str,
    pub(crate) pn: &'a str,
    pub(crate) pv: &'a str,
    pub(crate) pf: &'a str,
    pub(crate) slot: &'a str,
}

/// The hook files `ebuild.sh`'s `__source_all_bashrcs` would source for one
/// package: the profile/package bashrcs made for it, `PORTAGE_BASHRC`, and
/// the per-package files under `PM_EBUILD_HOOK_DIR/<category>/`.
/// Portage: doebuild.py, _phase_hook_files
pub(crate) fn phase_hook_files(args: PhaseHookFilesArgs<'_>) -> Vec<PathBuf> {
    let PhaseHookFilesArgs {
        profile_bashrc,
        portage_bashrc,
        hook_dir,
        category,
        pn,
        pv,
        pf,
        slot,
    } = args;
    let mut files: Vec<PathBuf> = profile_bashrc.to_vec();
    if let Some(bashrc) = portage_bashrc {
        files.push(bashrc.to_path_buf());
    }
    if let Some(hook_dir) = hook_dir {
        let category_dir = hook_dir.join(category);
        for name in [
            pn.to_string(),
            format!("{pn}:{slot}"),
            format!("{pn}-{pv}"),
            pf.to_string(),
        ] {
            files.push(category_dir.join(name));
        }
    }
    files
}

/// Arguments of [`package_hook_files`].
#[derive(Clone, Copy)]
pub(crate) struct PackageHookFilesArgs<'a> {
    pub(crate) config: Option<&'a portage_profile::Config>,
    pub(crate) config_root: &'a Path,
    pub(crate) category: &'a str,
    pub(crate) pf: &'a str,
    pub(crate) full_slot: &'a str,
}

/// The hook files the configuration gives one package, existing or not. The
/// profile files come first, `Config::bashrc_files_for` of them.
pub(crate) fn package_hook_files(args: PackageHookFilesArgs<'_>) -> Vec<PathBuf> {
    let PackageHookFilesArgs {
        config,
        config_root,
        category,
        pf,
        full_slot,
    } = args;
    let (pn, version) = portage_repo::split_pf(pf).unwrap_or_else(|| (pf.into(), String::new()));
    let (pv, _) = crate::remote_bundle::split_pvr(&version);
    let etc = config_root.join("etc/portage");
    phase_hook_files(PhaseHookFilesArgs {
        profile_bashrc: &config
            .map(|config| config.bashrc_files_for(&format!("{category}/{pf}:{full_slot}")))
            .unwrap_or_default(),
        portage_bashrc: Some(&etc.join("bashrc")),
        hook_dir: Some(&etc.join("env")),
        category,
        pn: &pn,
        pv: &pv,
        pf,
        slot: full_slot.split('/').next().unwrap_or(full_slot),
    })
}

/// `defined` (a binary package's `DEFINED_PHASES`) plus the install phases
/// only a hook file of the package mentions: its hook runs all the same.
pub(crate) fn defined_or_hooked(defined: &str, args: PackageHookFilesArgs<'_>) -> String {
    let install = ["setup", "preinst", "postinst"];
    let mut phases = phases_to_run(&[], &install, &package_hook_files(args));
    phases.extend(defined.split_whitespace().map(String::from));
    phases.into_iter().collect::<Vec<_>>().join(" ")
}

/// The subset of `phases` that would run anything if spawned: a phase is
/// included when the saved environment defines its function or a
/// `pre_`/`post_` hook, or a hook file mentions it. A hook file sourcing
/// another file returns every phase, since the sourced file is not followed.
/// Portage: doebuild.py, _phases_to_run
pub(crate) fn phases_to_run(
    env: &[u8],
    phases: &[&str],
    hook_files: &[PathBuf],
) -> BTreeSet<String> {
    let mut run: BTreeSet<String> = PHASE_FUNC_RE
        .captures_iter(env)
        .filter_map(|caps| {
            let phase = String::from_utf8_lossy(caps.get(1)?.as_bytes()).into_owned();
            phases.contains(&phase.as_str()).then_some(phase)
        })
        .collect();
    for path in hook_files {
        if run.len() == phases.len() {
            break;
        }
        let Ok(bytes) = std::fs::read(path) else {
            continue;
        };
        let content = String::from_utf8_lossy(&bytes);
        if content
            .lines()
            .filter(|line| !line.trim_start().starts_with('#'))
            .any(|line| SOURCES_FILE_RE.is_match(line))
        {
            return phases.iter().map(|p| (*p).to_string()).collect();
        }
        for phase in phases {
            if content.contains(phase) {
                run.insert((*phase).to_string());
            }
        }
    }
    run
}

#[cfg(test)]
mod tests {
    use super::*;
    use portage_util::TempDir;

    fn file(path: &Path, content: &str) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, content).unwrap();
    }

    #[test]
    fn hook_files_cover_every_ebuild_sh_source_in_order() {
        let dir = TempDir::new("phase-hook-files");
        let profile = dir.join("profile.bashrc");
        let package = dir.join("package.bashrc");
        let bashrc = dir.join("etc/portage/bashrc");
        let hook_dir = dir.join("etc/portage/env");
        let files = phase_hook_files(PhaseHookFilesArgs {
            profile_bashrc: &[profile.clone(), package.clone()],
            portage_bashrc: Some(&bashrc),
            hook_dir: Some(&hook_dir),
            category: "dev-libs",
            pn: "E",
            pv: "1.2.3",
            pf: "E-1.2.3-r4",
            slot: "2",
        });
        assert_eq!(
            files,
            vec![
                profile,
                package,
                bashrc,
                hook_dir.join("dev-libs/E"),
                hook_dir.join("dev-libs/E:2"),
                hook_dir.join("dev-libs/E-1.2.3"),
                hook_dir.join("dev-libs/E-1.2.3-r4"),
            ]
        );
    }

    #[test]
    fn saved_environment_defines_only_exported_phase_functions() {
        let env = b"pkg_prerm () \n{\n    :\n}\nxdg_pkg_postrm () \n{\n    :\n}\n";
        let run = phases_to_run(env, &["prerm", "postrm"], &[]);
        assert_eq!(run.into_iter().collect::<Vec<_>>(), vec!["prerm"]);
    }

    #[test]
    fn eclass_hook_function_counts_for_its_phase() {
        let env = b"post_pkg_postrm () \n{\n    :\n}\n";
        let run = phases_to_run(env, &["prerm", "postrm"], &[]);
        assert_eq!(run.into_iter().collect::<Vec<_>>(), vec!["postrm"]);
    }

    #[test]
    fn hook_file_mentioning_a_phase_runs_only_that_phase() {
        let dir = TempDir::new("phase-hook-mention");
        let hook = dir.join("hooks/dev-libs/A");
        file(&hook, "pre_pkg_prerm() { :; }\n");
        let run = phases_to_run(b"", &["prerm", "postrm"], &[hook]);
        assert_eq!(run.into_iter().collect::<Vec<_>>(), vec!["prerm"]);
    }

    #[test]
    fn hook_file_sourcing_another_file_runs_every_phase() {
        let dir = TempDir::new("phase-hook-source");
        let hook = dir.join("bashrc");
        file(
            &hook,
            "# source anything here\nif true; then\n\t. \"/etc/portage/hook.sh\"\nfi\n",
        );
        let run = phases_to_run(b"", &["prerm", "postrm"], &[hook]);
        assert_eq!(run.into_iter().collect::<Vec<_>>(), vec!["postrm", "prerm"]);
    }

    #[test]
    fn commented_source_line_does_not_run_a_phase() {
        let dir = TempDir::new("phase-hook-comment");
        let hook = dir.join("bashrc");
        file(&hook, "# source /etc/portage/hook.sh\n");
        let run = phases_to_run(b"", &["prerm", "postrm"], &[hook]);
        assert!(run.is_empty());
    }
}
