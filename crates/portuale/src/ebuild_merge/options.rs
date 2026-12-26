//! Merge options and the xattr policy.

use crate::ebuild_merge::*;

/// Options for `run_merge`, bundled into a struct rather than more
/// positional parameters. Protect lists and `FEATURES` tokens are
/// env-var-sourced at the CLI boundary; `Default` matches `make.globals`.
#[derive(Clone)]
pub struct MergeOptions {
    pub debug: bool,
    pub config_protect: String,
    pub config_protect_mask: String,
    pub distdir: PathBuf,
    pub shell: ebuild_phases::ShellBackend,
    /// True when `FEATURES` carries `collision-protect` (off by default).
    pub collision_protect: bool,
    /// True when `FEATURES` carries `protect-owned` (on by default), a
    /// separate abort condition from `collision_protect`.
    pub protect_owned: bool,
    /// `COLLISION_IGNORE` patterns excluded from the collision check.
    /// Default is `make.globals`'s value; `apply_collision_ignore` takes
    /// the resolved scalar.
    /// Portage: dbapi/vartree.py, _collision_protect; cnf/make.globals:92
    pub collision_ignore: String,
    /// True when `PORTAGE_PACKAGE_EMPTY_ABORT` is `"1"`: a package that
    /// installs no files over an installed same-slot package with files
    /// aborts instead of removing them. Default off, like Portage.
    /// Portage: dbapi/vartree.py, dblink.treewalk
    pub package_empty_abort: bool,
    /// True when `FEATURES` carries `unmerge-orphans` (on by default):
    /// the unmerge orphan arm bypasses the `!mtime` staleness check.
    /// `from_env` folds the calling env over the default-on token;
    /// `set_resolved_features` re-derives it from the resolved list.
    /// Portage: dbapi/vartree.py, `"unmerge-orphans" in self.settings.features`
    pub unmerge_orphans: bool,
    /// `preserve-libs` in the resolved `FEATURES` (default token). The
    /// instances' `RESTRICT` half is checked per merge, see `preserve_libs_for_merge`.
    pub preserve_libs: bool,
    /// `UNINSTALL_IGNORE` paths the unmerge skips, fnmatch'd against the
    /// root-relative path. Default is Portage's `make.globals` value;
    /// `from_env` reads the calling env, `apply_uninstall_ignore` the
    /// resolved config (which carries the embedded `make.globals` values).
    /// `set_resolved_features` appends the
    /// packdebug tarball dir under `FEATURES=packdebug`.
    /// Portage: dbapi/vartree.py, _unmerge_pkgfiles; cnf/make.globals:93
    pub uninstall_ignore: String,
    /// Re-protect every already-offered update instead of reusing it
    /// (`NOCONFMEM` presence, off by default).
    pub noconfmem: bool,
    /// Apply the new content directly when the live file still matches
    /// the installed instance (on by default).
    pub protect_if_modified: bool,
    /// Root used for blocker config/USE resolution. An explicit field,
    /// not an ambient read, so tests never see host config: `Default`
    /// is an impossible path that degrades to an empty blocked set.
    pub config_root: PathBuf,
    /// Extra environment for every ebuild phase this merge runs.
    /// The `emerge <atom>` path sets `USE` per entry; empty otherwise.
    pub build_env: Vec<(String, String)>,
    /// The resolved config this merge's `build_env` came from, when one
    /// is in scope (`None` for standalone merges and tests).
    pub resolved_config: Option<std::sync::Arc<portage_profile::Config>>,
    /// Per-package extra env from `package.env`, matched by atom.
    pub package_env_vars: Vec<(String, Vec<(String, String)>)>,
    /// Build log receiving the merge hooks' output (`None` = terminal).
    pub log_file: Option<PathBuf>,
    /// `INSTALL_MASK` with the `no{man,info,doc}` `FEATURES` tokens
    /// folded in; empty masks nothing. See [`crate::install_mask`].
    /// Portage: bin/misc-functions.sh, preinst_mask
    pub install_mask: String,
    /// Also remove an emptied `ED/usr/share` after applying the mask.
    pub install_mask_prunes_usr_share: bool,
    /// Merge-time binpkg signature policy, resolved from `FEATURES`.
    pub gpg_verify: crate::binpkg::GpgVerify,
    /// Resolved merge-time `FEATURES` list, for the vdb env regeneration.
    /// `from_env`/`Default` carry the raw `$FEATURES`; empty keeps the
    /// phase env's own value.
    pub features: String,
    /// The calling environment's own `PORTAGE_TMPDIR`, when set.
    /// Outranks a per-package `package.env` value; `None` in tests.
    pub process_tmpdir: Option<PathBuf>,
    /// Print the per-file merge/unmerge listing to stdout: set only on
    /// the direct `ebuild <file> merge|qmerge|unmerge` path. The
    /// `emerge`-driven paths stay silent (their listing would go to the
    /// build log, which portuale does not reproduce).
    /// Portage: vartree.py, `dblink._display_merge` (foreground
    /// scheduler vs background task).
    pub direct: bool,
    /// Records one just-merged package's world atoms (the caller prints
    /// `>>> Recording ...` between `Installing` and `Completed`); `None`
    /// outside `emerge` runs.
    /// Portage: Scheduler.py, `_world_atom` (via `PackageMerge._install_exit`)
    pub world_recorder: Option<crate::pretend::WorldRecorder>,
    /// `--quiet`: the resume re-plan prints no `Calculating dependencies` notice.
    pub quiet: bool,
    /// `--quiet-fail`: no whole-log dump after a lone background failure.
    pub quiet_fail: bool,
    /// `--merge-wait-scope`: which merges barrier on idle builders.
    /// `Deep` is Portage's default.
    pub merge_wait_scope: crate::pretend::MergeWaitScope,
    /// The running root when it can differ from the merge root; `None`
    /// treats the merge root as the running root. Merge-wait holds a
    /// system package only when running jobs can see its merge root.
    /// `from_env` reads `PORTAGE_RUNNING_ROOT` (default `/`).
    // Portage: _emerge/Scheduler.py, _find_system_deps
    pub running_root: Option<PathBuf>,
    /// Test seam: the scheduler's system-deps gate acts as on `/` although
    /// the merge root is elsewhere.
    pub system_gate_forced: bool,
    /// The up-front `pkg_pretend` pass already ran it: binary merges skip
    /// their inline `pretend` hook and source merges start at `setup`
    /// (the per-entry `skip_pretend` plumbing covers the source direct
    /// path; this run-wide flag covers the `merge_binpkg` hook).
    /// Portage: _emerge/Scheduler.py, _run_pkg_pretend
    pub skip_pretend: bool,
    /// This merge is a transient `--cycle-break` build: its USE was not
    /// requested, so it is never recorded in the world file.
    pub(crate) cycle_break_transient: bool,
}

impl Default for MergeOptions {
    fn default() -> Self {
        Self {
            debug: false,
            config_protect: "/etc".to_string(),
            config_protect_mask: "/etc/env.d".to_string(),
            distdir: PathBuf::from("/var/cache/distfiles"),
            shell: ebuild_phases::ShellBackend::default(),
            collision_protect: false,
            resolved_config: None,
            protect_owned: true,
            collision_ignore: "/lib/modules/* *.py[co] *$py.class".to_string(),
            package_empty_abort: false,
            unmerge_orphans: true,
            preserve_libs: true,
            uninstall_ignore: "/lib/modules/*".to_string(),
            noconfmem: false,
            protect_if_modified: true,
            // Impossible path: blocker resolution then degrades to empty
            // instead of reading host config.
            config_root: PathBuf::from("/dev/null/no-config-root-configured"),
            build_env: Vec::new(),
            package_env_vars: Vec::new(),
            log_file: None,
            install_mask: String::new(),
            install_mask_prunes_usr_share: false,
            gpg_verify: crate::binpkg::GpgVerify::default(),
            features: String::new(),
            process_tmpdir: None,
            direct: false,
            world_recorder: None,
            quiet: false,
            quiet_fail: false,
            merge_wait_scope: crate::pretend::MergeWaitScope::default(),
            running_root: None,
            system_gate_forced: false,
            skip_pretend: false,
            cycle_break_transient: false,
        }
    }
}

impl MergeOptions {
    /// Merge configuration from the process environment, falling back
    /// to `make.globals` defaults. Shared by `ebuild <file> merge`,
    /// `qmerge` and `emerge <atom>`.
    pub fn from_env(shell: ebuild_phases::ShellBackend, debug: bool) -> Self {
        let d = Self::default();
        let has_feature = |tok: &str| {
            std::env::var("FEATURES")
                .map(|f| f.split_whitespace().any(|t| t == tok))
                .unwrap_or(false)
        };
        let env_features: Vec<String> = std::env::var("FEATURES")
            .map(|f| f.split_whitespace().map(String::from).collect())
            .unwrap_or_default();
        let (install_mask, install_mask_prunes_usr_share) = crate::install_mask::resolve(
            &std::env::var("INSTALL_MASK").unwrap_or_default(),
            &env_features,
        );
        // `unmerge-orphans` is default-on: fold the calling env over the
        // default token (see `ebuild_unmerge::unmerge_orphans_from_env`).
        let unmerge_orphans = crate::ebuild_unmerge::unmerge_orphans_from_env();
        // `UNINSTALL_IGNORE` is a scalar with a `make.globals` default, not
        // an incremental: the env value replaces it when set.
        let uninstall_ignore = crate::ebuild_unmerge::uninstall_ignore_with_packdebug(
            &std::env::var("UNINSTALL_IGNORE").unwrap_or_else(|_| "/lib/modules/*".to_string()),
            &env_features.join(" "),
        );
        Self {
            debug,
            shell,
            resolved_config: None,
            config_protect: std::env::var("CONFIG_PROTECT").unwrap_or(d.config_protect),
            config_protect_mask: std::env::var("CONFIG_PROTECT_MASK")
                .unwrap_or(d.config_protect_mask),
            distdir: std::env::var_os("DISTDIR")
                .map(PathBuf::from)
                .unwrap_or(d.distdir),
            collision_protect: has_feature("collision-protect"),
            protect_owned: std::env::var("FEATURES")
                .map(|f| f.split_whitespace().any(|t| t == "protect-owned"))
                .unwrap_or(d.protect_owned),
            collision_ignore: std::env::var("COLLISION_IGNORE")
                .unwrap_or_else(|_| d.collision_ignore.clone()),
            package_empty_abort: std::env::var("PORTAGE_PACKAGE_EMPTY_ABORT")
                .map(|v| v == "1")
                .unwrap_or(d.package_empty_abort),
            unmerge_orphans,
            preserve_libs: std::env::var("FEATURES")
                .map(|f| f.split_whitespace().any(|t| t == "preserve-libs"))
                .unwrap_or(d.preserve_libs),
            uninstall_ignore,
            protect_if_modified: std::env::var("FEATURES")
                .map(|f| {
                    f.split_whitespace()
                        .any(|t| t == "config-protect-if-modified")
                })
                .unwrap_or(d.protect_if_modified),
            noconfmem: std::env::var_os("NOCONFMEM").is_some(),
            config_root: portage_repo::config_root_from_env(),
            build_env: Vec::new(),
            package_env_vars: Vec::new(),
            log_file: d.log_file,
            install_mask,
            install_mask_prunes_usr_share,
            gpg_verify: crate::binpkg::GpgVerify::from_env(),
            features: std::env::var("FEATURES").unwrap_or_default(),
            process_tmpdir: std::env::var_os("PORTAGE_TMPDIR").map(PathBuf::from),
            direct: false,
            world_recorder: None,
            quiet: false,
            quiet_fail: false,
            merge_wait_scope: crate::pretend::MergeWaitScope::default(),
            running_root: Some(portage_repo::running_root_from_env()),
            system_gate_forced: false,
            skip_pretend: false,
            cycle_break_transient: false,
        }
    }
}

impl MergeOptions {
    /// The added world atoms for one just-merged package, through the
    /// run's per-entry recorder; empty outside `emerge` runs.
    pub(crate) fn record_merged_world(
        &self,
        category: &str,
        package: &str,
        slot: Option<&str>,
    ) -> Vec<String> {
        if self.cycle_break_transient {
            return Vec::new();
        }
        self.world_recorder
            .as_ref()
            .map_or_else(Vec::new, |record| {
                record(&crate::pretend::MergedPackage {
                    category,
                    package,
                    slot,
                })
            })
    }

    /// Re-derive every `FEATURES`-following token from the resolved list.
    /// The `emerge` paths call this right after `from_env`.
    pub fn set_resolved_features(&mut self, features: &str) {
        let has = |token: &str| features.split_whitespace().any(|t| t == token);
        self.collision_protect = has("collision-protect");
        self.protect_owned = has("protect-owned");
        self.protect_if_modified = has("config-protect-if-modified");
        self.unmerge_orphans = has("unmerge-orphans");
        self.preserve_libs = has("preserve-libs");
        self.uninstall_ignore = crate::ebuild_unmerge::uninstall_ignore_with_packdebug(
            &self.uninstall_ignore,
            features,
        );
        self.gpg_verify = crate::binpkg::GpgVerify::from_features(features);
        self.features = features.to_string();
    }

    /// Replace the protect lists from the resolved incremental fold,
    /// when some layer assigns the key; an empty fold protects nothing.
    /// Portage: lib/portage/dbapi/vartree.py, dblink._get_protect_obj
    pub fn apply_config_protect(&mut self, config: &portage_profile::Config) {
        if let Some(v) = config.resolved_incremental("CONFIG_PROTECT") {
            self.config_protect = v.join(" ");
        }
        if let Some(v) = config.resolved_incremental("CONFIG_PROTECT_MASK") {
            self.config_protect_mask = v.join(" ");
        }
    }

    /// Replace the unmerge ignore list from the resolved scalar, when some
    /// layer assigns the key. The embedded `make.globals` already seeded
    /// the default, so a literal assignment
    /// replaces it and `${UNINSTALL_IGNORE} …` appends through it.
    /// Portage: lib/portage/dbapi/vartree.py, dblink._unmerge_pkgfiles
    pub fn apply_uninstall_ignore(&mut self, config: &portage_profile::Config) {
        if let Some(v) = config.other_vars.get("UNINSTALL_IGNORE") {
            self.uninstall_ignore = v.clone();
        }
    }

    /// Replace the collision-ignore patterns from the calling environment,
    /// else the resolved scalar (the embedded `make.globals` value plus any
    /// `make.conf` assignment), like Portage's env layer winning over files.
    /// Portage: dbapi/vartree.py, _collision_protect
    pub fn apply_collision_ignore(&mut self, config: &portage_profile::Config) {
        if let Some(v) = std::env::var("COLLISION_IGNORE")
            .ok()
            .or_else(|| config.other_vars.get("COLLISION_IGNORE").cloned())
        {
            self.collision_ignore = v;
        }
    }

    /// Read `PORTAGE_PACKAGE_EMPTY_ABORT` from the calling environment, else
    /// the resolved config.
    /// Portage: dbapi/vartree.py, dblink.treewalk
    pub fn apply_package_empty_abort(&mut self, config: &portage_profile::Config) {
        if let Some(v) = std::env::var("PORTAGE_PACKAGE_EMPTY_ABORT")
            .ok()
            .or_else(|| {
                config
                    .other_vars
                    .get("PORTAGE_PACKAGE_EMPTY_ABORT")
                    .cloned()
            })
        {
            self.package_empty_abort = v == "1";
        }
    }

    /// Set `distdir` from the calling environment, else the resolved config,
    /// else `make.globals`' default.
    /// Portage: config.py; cnf/make.globals:30
    pub fn apply_distdir(&mut self, config: &portage_profile::Config) {
        self.distdir = portage_repo::distdir_from_env_or_config(config);
    }
}

pub use portage_binpkg::XattrPolicy;

impl MergeOptions {
    /// The xattr policy from the merge's resolved `FEATURES` and
    /// `PORTAGE_XATTR_EXCLUDE`.
    pub(crate) fn xattr_policy(&self) -> XattrPolicy {
        let options = self;
        let features = if options.features.is_empty() {
            std::env::var("FEATURES").unwrap_or_default()
        } else {
            options.features.clone()
        };
        let exclude = options
            .resolved_config
            .as_deref()
            .and_then(|c| c.other_vars.get("PORTAGE_XATTR_EXCLUDE").cloned())
            .or_else(|| std::env::var("PORTAGE_XATTR_EXCLUDE").ok())
            .unwrap_or_default();
        XattrPolicy {
            enabled: features.split_whitespace().any(|t| t == "xattr"),
            exclude,
        }
    }
}
