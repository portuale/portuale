//! The environment variables and PATH a phase runs with.

use crate::ebuild_phases::*;

/// The env block every phase and every `misc-functions.sh` `__dyn_*` command needs,
/// as raw pairs. `Brush` formats them into `export` source (`phase_setup_script`);
/// `Bash` passes them as subprocess env (no quoting step, no expansion risk).
/// Shared by `run_one_phase`/`run_misc_functions`; `extra_env` appends verbatim.
/// `PORTAGE_ECLASS_LOCATIONS`: shell-single-quoted path tokens (as Portage's
/// `eclass_locations_string` builds them) for `inherit()` to search — own repo
/// first, then masters in declared order. Resolution failure degrades to the
/// containing repo alone; outside a repo the value is empty (nothing to look in).
/// Portage: config.py, eclass_cache.py, bin/ebuild.sh
pub(crate) fn eclass_locations_value(pkg_dir: &Path, config_root: &Path) -> String {
    let Some(repo_root) = repo_root_for(pkg_dir) else {
        return String::new();
    };

    let masters: Vec<PathBuf> = (|| -> Option<Vec<PathBuf>> {
        let repos = portage_repo::find_repos(config_root).ok()?;
        let repo = repos.iter().find(|r| r.location == repo_root)?;
        Some(repo.masters.clone())
    })()
    .unwrap_or_default();

    let mut locations = masters;
    if !locations.contains(&repo_root) {
        locations.push(repo_root);
    }
    locations.reverse();

    locations
        .iter()
        .map(|p| format!("'{}'", p.display().to_string().replace('\'', r"'\''")))
        .collect::<Vec<_>>()
        .join(" ")
}

/// `PORTUALE_BIN`: the `portuale` binary a phase re-execs (under test, the
/// `portuale` binary next to `deps/`, never the libtest harness).
pub(crate) fn portuale_bin_value() -> String {
    #[cfg(test)]
    {
        crate::self_exe::built_portuale_bin().display().to_string()
    }
    #[cfg(not(test))]
    {
        crate::self_exe::portuale_bin().display().to_string()
    }
}

/// `PORTAGE_PYTHON`: the `portuale-python` shim, or `/usr/bin/python` under the
/// oracle handle.
pub(crate) fn portage_python_value(bin_dir: &Path) -> String {
    if std::env::var("PORTUALE_PYTHON_HELPERS").as_deref() == Ok("real") {
        "/usr/bin/python".to_string()
    } else {
        bin_dir.join("portuale-python").display().to_string()
    }
}
pub(crate) struct PhaseEnvVarsArgs<'a> {
    pub(crate) env: &'a Environment,
    pub(crate) root: &'a Path,
    pub(crate) ebuild_phase_value: &'a str,
    pub(crate) debug: bool,
    pub(crate) bin_dir: &'a Path,
    pub(crate) helpers_dir: &'a Path,
    pub(crate) config_root: &'a Path,
    pub(crate) extra_env: &'a [(String, String)],
    /// Drop `EBUILD_PHASE` from the spawned env: Portage's
    /// `MiscFunctionsProcess._spawn` pops it so `bashrc` code (and `use()`'s
    /// `IUSE`-membership gate) doesn't treat the misc command as a real
    /// phase. `false` for real phases and `instprep` (a real `EbuildPhase`
    /// there keeps it).
    /// Portage: _emerge/EbuildPhase.py, MiscFunctionsProcess._spawn
    pub(crate) drop_ebuild_phase: bool,
}

pub(crate) fn phase_env_vars(args: PhaseEnvVarsArgs<'_>) -> Vec<(String, String)> {
    let PhaseEnvVarsArgs {
        env,
        root,
        ebuild_phase_value,
        debug,
        bin_dir,
        helpers_dir,
        config_root,
        extra_env,
        drop_ebuild_phase,
    } = args;
    // No EPREFIX support: `ED` collapses to `D`'s value, no separate computation.
    let attrs = portage_dep::eapi::eapi_attrs(Some(&env.eapi))
        .or_else(|_| portage_dep::eapi::eapi_attrs(None))
        .expect("None always yields the permissive set");
    let d = eapi_path_var(
        attrs.path_variables_end_with_trailing_slash,
        &format!("{}/", env.d().display()),
    );
    let root_value = eapi_path_var(
        attrs.path_variables_end_with_trailing_slash,
        &format!("{}/", root.display()),
    );
    let resolved_features = features_string(extra_env);
    let path = phase_path(helpers_dir, extra_env, &resolved_features);
    // Config-derived base for standalone runs (USE + whole config env); `("", [])`
    // for merge builds (their `extra_env` carries everything) and the `depend` phase.
    let standalone_base_env =
        phase_standalone_base_env(env, config_root, root, ebuild_phase_value, extra_env);
    // Drops non-whitelisted config vars once `${T}/environment` exists, so an
    // earlier phase's `unset` sticks; see `filter_calling_env`.
    let calling_env_filtered = filter_calling_env(ebuild_phase_value, &env.t(), extra_env);
    // Computed values seed after the config base, so they win; `extra_env` wins last.
    let mut vars: Vec<(String, String)> = if calling_env_filtered {
        standalone_base_env
            .1
            .into_iter()
            .filter(|(k, _)| environ_whitelisted(k))
            .collect()
    } else {
        standalone_base_env.1
    };
    vars.extend(vec![
        ("EAPI".to_string(), env.eapi.clone()),
        ("PN".to_string(), env.split.pn.clone()),
        ("PV".to_string(), env.split.pv.clone()),
        ("PR".to_string(), env.split.pr.clone()),
        ("PVR".to_string(), env.split.pvr.clone()),
        ("P".to_string(), env.split.p.clone()),
        ("PF".to_string(), env.split.pf.clone()),
        ("CATEGORY".to_string(), env.category.clone()),
        ("EBUILD".to_string(), env.ebuild_abs.display().to_string()),
        ("ROOT".to_string(), root_value.clone()),
        ("EROOT".to_string(), root_value),
        (
            "PORTAGE_BUILDDIR".to_string(),
            env.portage_builddir.display().to_string(),
        ),
        ("WORKDIR".to_string(), env.workdir().display().to_string()),
        ("S".to_string(), env.s().display().to_string()),
        ("D".to_string(), d.clone()),
        ("ED".to_string(), d),
        ("T".to_string(), env.t().display().to_string()),
        ("HOME".to_string(), env.home().display().to_string()),
        ("FILESDIR".to_string(), env.filesdir().display().to_string()),
        (
            "PORTAGE_BIN_PATH".to_string(),
            bin_dir.display().to_string(),
        ),
        // Absolute so the shim never depends on `PATH`.
        ("PORTUALE_BIN".to_string(), portuale_bin_value()),
        (
            "PORTAGE_ECLASS_LOCATIONS".to_string(),
            eclass_locations_value(&env.pkg_dir, config_root),
        ),
        ("PORTAGE_PYTHON".to_string(), portage_python_value(bin_dir)),
        // Portage's colormap, for `elog`/`einfo` colours in bash.
        (
            "PORTAGE_COLORMAP".to_string(),
            crate::color::phase_colormap_export(),
        ),
        ("PATH".to_string(), path),
        (
            "PORTAGE_TMPDIR".to_string(),
            env.portage_tmpdir().display().to_string(),
        ),
        // Always set; `phase-functions.sh` deletes staleness, `sandbox` appends violations.
        (
            "SANDBOX_LOG".to_string(),
            env.t().join("sandbox.log").display().to_string(),
        ),
        // `"0"` only when this phase is actually `sandbox`-wrapped.
        (
            "SANDBOX_DISABLED".to_string(),
            if fs_sandbox_for_phase(ebuild_phase_value, &resolved_features) {
                "0"
            } else {
                "1"
            }
            .to_string(),
        ),
        // Package effective `USE`: merge builds override via `extra_env`, standalone
        // runs use the config-derived base (`("", [])` for `depend` and threaded `USE`).
        ("USE".to_string(), standalone_base_env.0.clone()),
        ("EPREFIX".to_string(), String::new()),
        ("EMERGE_FROM".to_string(), "ebuild".to_string()),
        // Portage marks the internal caller so `use()` enforces `IUSE`
        // membership (`phase-helpers.sh:270`); always set under
        // `bin/ebuild` and `emerge` alike.
        // Portage: config.py (`portage._internal_caller`)
        ("PORTAGE_INTERNAL_CALLER".to_string(), "1".to_string()),
        // `PORTAGE_QUIET` is never set here: Portage sets it only below the
        // `--quiet` noise floor (`doebuild.py`, `noiselimit < 0`), so the
        // `__vecho` markers print on every other run. A quiet merge threads
        // `PORTAGE_QUIET=1` through the build env, which wins last below.
        // Portage: doebuild.py (`if noiselimit < 0`)
        (
            "PORTAGE_DEBUG".to_string(),
            if debug { "1" } else { "0" }.to_string(),
        ),
        ("EBUILD_PHASE".to_string(), ebuild_phase_value.to_string()),
    ]);
    // A misc-functions spawn (`install_qa_check`, hooks) is not a real
    // phase: Portage's `MiscFunctionsProcess._spawn` pops `EBUILD_PHASE`,
    // so `use()`'s `IUSE`-membership gate stays off there.
    // Portage: _emerge/EbuildPhase.py, MiscFunctionsProcess._spawn
    if drop_ebuild_phase {
        vars.retain(|(k, _)| k != "EBUILD_PHASE");
    }

    // Resolved `FEATURES` when already in `vars` (the standalone folded
    // base); else the run's resolved list from `extra_env`, falling back
    // to the process env only with no config in scope. A raw literal
    // must not clobber the standalone folded base.
    if !vars.iter().any(|(k, _)| k == "FEATURES") {
        vars.push(("FEATURES".to_string(), resolved_features.clone()));
    }
    // `PORTAGE_CONFIGROOT` always carries its trailing slash, like
    // Portage's `LocationsManager` normalizes it (`config_root.rstrip(sep)
    // + sep`). The calling env passes through raw above; this computed
    // value wins.
    // Portage: LocationsManager.py, `self.config_root = ... + os.sep`
    vars.push((
        "PORTAGE_CONFIGROOT".to_string(),
        config_root_with_slash(config_root),
    ));
    // The user's bashrc and hook directory, under the config root; absent
    // files are skipped silently by `bin/ebuild.sh`.
    // Portage: doebuild.py:535-540 (`EBUILD_SH_ENV_FILE`, `EBUILD_SH_ENV_DIR`)
    vars.push((
        "PORTAGE_BASHRC".to_string(),
        format!("{}etc/portage/bashrc", config_root_with_slash(config_root)),
    ));
    vars.push((
        "PM_EBUILD_HOOK_DIR".to_string(),
        format!("{}etc/portage/env", config_root_with_slash(config_root)),
    ));
    // `PORTAGE_REPO_NAME` for the direct `ebuild` path: the repo the
    // file lives in (the emerge path threads the same value per entry).
    // Absent outside a repo checkout. Fixes the `die` `::repo` suffix.
    // Portage: doebuild.py, doebuild_environment
    if !vars.iter().any(|(k, _)| k == "PORTAGE_REPO_NAME")
        && let Some(repo_name) = crate::ebuild_merge::repository_name_for(&env.pkg_dir)
    {
        vars.push(("PORTAGE_REPO_NAME".to_string(), repo_name));
    }

    // `PORTAGE_RESTRICT`/`PORTAGE_PROPERTIES` for every phase, from the USE-reduced
    // fields; bash consumes them directly (never the raw values). `depend` reduces
    // on the config `USE` set, every other phase on the empty set.
    let restrict_use_set = if ebuild_phase_value == "depend" {
        depend_use_set(env, config_root, root)
    } else {
        std::collections::HashSet::new()
    };
    let (restrict, properties) = restrict_and_properties(env, &restrict_use_set);
    vars.push(("PORTAGE_RESTRICT".to_string(), restrict));
    vars.push(("PORTAGE_PROPERTIES".to_string(), properties));

    // `INHERITED` in every phase, so re-sourced ebuilds skip the illegal-inherit
    // QA notice. See `Environment::inherited`.
    if let Some(inherited) = &env.inherited {
        vars.push(("INHERITED".to_string(), inherited.clone()));
    }

    // Always set (`<checkout>/lib`, else `/`): upstream helpers `cd` into it
    // unconditionally, and `__dyn_clean` needs a valid cwd. The `empty`-dir
    // safe-cwd branch still wins (pre-created by `create_directories`).
    vars.push((
        "PORTAGE_PYM_PATH".to_string(),
        pym_path_value(&portage_checkout()),
    ));

    // The phase spawns with a cleared env, so the VDB selection and helpers mode
    // ride along explicitly (else `has_version` reads the files tree on other
    // backends). `phase-functions.sh` keeps `PORTUALE_*` out of the saved env.
    for k in [
        "PORTUALE_VDB_BACKEND",
        "PORTUALE_VDB_PATH",
        "PORTUALE_VDB_ROOT",
        "PORTUALE_PYTHON_HELPERS",
        crate::vdb_ipc::IPC_VAR,
    ] {
        if let Some(v) = std::env::var_os(k).filter(|v| !v.is_empty()) {
            vars.push((k.to_string(), v.to_string_lossy().into_owned()));
        }
    }
    // A merge or unmerge holds the VDB lock: what its hooks run must not wait
    // for it.
    if matches!(
        ebuild_phase_value,
        "preinst" | "postinst" | "prerm" | "postrm"
    ) && let Some(held) = portage_vdb::vdb_lock_env(&portage_vdb::vdb_dir_path(root))
    {
        vars.push((portage_vdb::VDB_LOCK_VAR.to_string(), held));
    }
    // No exported choice means the files tree (the default backend).
    if !vars.iter().any(|(k, _)| k == "PORTUALE_VDB_BACKEND") {
        vars.push(("PORTUALE_VDB_BACKEND".to_string(), "files".to_string()));
    }

    // `PATH` was consumed as the helper-dirs base above; a verbatim pair would drop them.
    vars.extend(
        extra_env
            .iter()
            .filter(|(k, _)| {
                k != "PATH"
                    && (!calling_env_filtered
                        || environ_whitelisted(k)
                        || gpkg_helper_setting(ebuild_phase_value, k))
            })
            .cloned(),
    );

    // `bin/ebuild` forces the test phase when `test` is in argv
    // (`EBUILD_FORCE_TEST=1`, `features.add("test")`): the marker arrives
    // via `extra_env` (the direct CLI threads it through `build_env`),
    // and the resolved `FEATURES`/`PORTAGE_FEATURES` gain the token here,
    // where the winning value is known — exactly what `features.add`
    // does to `tmpsettings`. `__dyn_test` then runs `src_test` (a
    // `RESTRICT=test` ebuild still skips there, like Portage).
    // Portage: bin/ebuild:296-302
    if extra_env
        .iter()
        .any(|(k, v)| k == "EBUILD_FORCE_TEST" && v == "1")
    {
        for key in ["FEATURES", "PORTAGE_FEATURES"] {
            if let Some((_, value)) = vars.iter_mut().find(|(k, _)| k == key)
                && !feature_token_present(value, "test")
            {
                if !value.is_empty() {
                    value.push(' ');
                }
                value.push_str("test");
            }
        }
    }

    // `PORTAGE_EBUILD_EXTRA_SOURCE` (EAPI 9+ PMS vars) and the
    // `config_root` env.d layer, then the per-EAPI export rules.
    if !calling_env_filtered {
        append_config_root_env_d(&mut vars, config_root);
    }
    // Portage `config.environ()`'s per-EAPI, per-phase export rules: the
    // `_eapi_attrs` gates plus the `doebuild_environment` dynamics the
    // callers don't thread (set-but-gated here, so every entry point —
    // direct `ebuild`, merge builds, saved-env hooks — shares them).
    apply_eapi_phase_env(ApplyEapiPhaseEnvArgs {
        vars: &mut vars,
        env,
        root,
        config_root,
        phase: ebuild_phase_value,
        extra_env,
        attrs: &attrs,
    });
    unexport_pms_vars(&mut vars, env, ebuild_phase_value, &attrs);

    finish_phase_env_vars(env, vars, extra_env)
}

/// Variables PMS keeps unexported from EAPI 9 on: the Defined Variables
/// (PMS 11.1, `ebuild-env-vars.tex` table `tab:defined-vars`), the magic
/// ebuild-defined variables (PMS 7.4), and the specific profile variables
/// (PMS 5.3.2). `SYSROOT`, `ESYSROOT`, `BROOT`, `TMPDIR` and `HOME` are
/// the always-exported exceptions.
// Portage: doebuild.py, _unexported_pms_vars
const UNEXPORTED_PMS_VARS: &[&str] = &[
    "P",
    "PF",
    "PN",
    "CATEGORY",
    "PV",
    "PR",
    "PVR",
    "A",
    "AA",
    "FILESDIR",
    "DISTDIR",
    "WORKDIR",
    "S",
    "PORTDIR",
    "ECLASSDIR",
    "ROOT",
    "EROOT",
    "T",
    "EPREFIX",
    "D",
    "ED",
    "DESTTREE",
    "INSDESTTREE",
    "USE",
    "EBUILD_PHASE",
    "EBUILD_PHASE_FUNC",
    "KV",
    "MERGE_TYPE",
    "REPLACING_VERSIONS",
    "REPLACED_BY_VERSION",
    "ECLASS",
    "INHERITED",
    "DEFINED_PHASES",
    "ARCH",
    "CONFIG_PROTECT",
    "CONFIG_PROTECT_MASK",
    "USE_EXPAND",
    "USE_EXPAND_UNPREFIXED",
    "USE_EXPAND_HIDDEN",
    "USE_EXPAND_IMPLICIT",
    "IUSE_IMPLICIT",
    "ENV_UNSET",
];

/// Every variable an EAPI 9 phase keeps unexported: the static PMS set
/// plus the names declared by `USE_EXPAND` / `USE_EXPAND_UNPREFIXED` and
/// their `USE_EXPAND_VALUES_<v>` companions (PMS 5.3.2).
fn pms_unexport_names(vars: &[(String, String)]) -> Vec<String> {
    let last = |key: &str| {
        vars.iter()
            .rev()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.clone())
            .unwrap_or_default()
    };
    let mut names: Vec<String> = UNEXPORTED_PMS_VARS
        .iter()
        .map(|s| (*s).to_string())
        .collect();
    for key in ["USE_EXPAND", "USE_EXPAND_UNPREFIXED"] {
        names.extend(last(key).split_whitespace().map(String::from));
    }
    for v in last("USE_EXPAND_IMPLICIT").split_whitespace() {
        names.push(format!("USE_EXPAND_VALUES_{v}"));
    }
    names.sort();
    names.dedup();
    names
}

/// Move the PMS variables out of the exported phase environment when the
/// EAPI says they are not exported (PMS 11.1, `tab:export-vars`): the
/// values go to a `${T}` file `bin/ebuild.sh` sources, so the phase keeps
/// them as unexported shell variables and helpers get them too.
// Portage: doebuild.py, doebuild_environment
fn unexport_pms_vars(
    vars: &mut Vec<(String, String)>,
    env: &Environment,
    phase: &str,
    attrs: &portage_dep::eapi::EapiAttrs,
) {
    if attrs.exports_pms_vars {
        return;
    }
    let names = pms_unexport_names(vars);
    let moved: Vec<(String, String)> = names
        .iter()
        .filter_map(|name| {
            vars.iter()
                .rev()
                .find(|(k, _)| k == name)
                .map(|(_, v)| (name.clone(), v.clone()))
        })
        .collect();
    if moved.is_empty() {
        return;
    }
    let mut content = format!(
        "# portuale-unexported: {}\n",
        moved
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>()
            .join(" ")
    );
    for (name, value) in &moved {
        content.push_str(&format!("{name}={}\n", shell_single_quote(value)));
    }
    let path = env
        .t()
        .join(format!(".portage-ebuild-extra-source-{phase}"));
    if let Err(e) = std::fs::write(&path, content) {
        eprintln!(
            "warning: could not write {}: {e}; keeping PMS variables exported",
            path.display()
        );
        return;
    }
    let moved_names: std::collections::HashSet<&str> =
        moved.iter().map(|(name, _)| name.as_str()).collect();
    vars.retain(|(k, _)| !moved_names.contains(k.as_str()));
    vars.push((
        "PORTAGE_EBUILD_EXTRA_SOURCE".to_string(),
        path.display().to_string(),
    ));
}

/// Names moved to the `PORTAGE_EBUILD_EXTRA_SOURCE` file of the phase
/// variables `vars` (the marker line the writer adds). Used to keep a
/// pre-existing exported value from leaving the variable exported.
pub(crate) fn extra_source_unexported_names(vars: &[(String, String)]) -> Vec<String> {
    let mut last_first = vars.iter().rev();
    let Some((_, path)) = last_first.find(|(k, _)| k == "PORTAGE_EBUILD_EXTRA_SOURCE") else {
        return Vec::new();
    };
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    text.lines()
        .find_map(|line| line.strip_prefix("# portuale-unexported: "))
        .map(|names| names.split_whitespace().map(String::from).collect())
        .unwrap_or_default()
}

/// Add `<config_root>/etc/profile.env` variables the resolved config did
/// not carry: the config's `env.d` read covers the target root only, while
/// Portage also reads the build root's `profile.env` (PMS 11.1 env.d layer).
// Portage: config.py, _get_env_d
fn append_config_root_env_d(vars: &mut Vec<(String, String)>, config_root: &Path) {
    let Ok(text) = std::fs::read_to_string(config_root.join("etc/profile.env")) else {
        return;
    };
    let (parsed, _) = crate::env_d::parse_env_d(&text);
    for (key, value) in parsed {
        if !env_d_phase_key(&key) || vars.iter().any(|(k, _)| *k == key) {
            continue;
        }
        vars.push((key, value));
    }
}

/// Whether one `profile.env` key may enter the phase environment directly:
/// the same filters `phase_environ` applies, plus the config-derived
/// variables it computes from `USE_ORDER` rather than copying.
fn env_d_phase_key(key: &str) -> bool {
    !portage_profile::ENVIRON_FILTER.contains(&key)
        && !portage_profile::ENV_BLACKLIST.contains(&key)
        && !portage_profile::PORTUALE_COMPUTED.contains(&key)
        && !matches!(
            key,
            "USE"
                | "USE_EXPAND"
                | "USE_EXPAND_UNPREFIXED"
                | "USE_EXPAND_IMPLICIT"
                | "IUSE_IMPLICIT"
                | "ENV_UNSET"
                | "PROFILE_ONLY_VARIABLES"
        )
}

/// Apply the distdir split, drop `LC_ALL` and `PORTAGE_IPC_DAEMON`, and fan a set `LC_ALL` out to the `LC_*` categories.
pub(crate) fn finish_phase_env_vars(
    env: &Environment,
    mut vars: Vec<(String, String)>,
    extra_env: &[(String, String)],
) -> Vec<(String, String)> {
    // The actual dir moves to `PORTAGE_ACTUAL_DISTDIR`; `DISTDIR` becomes the
    // per-package fake. No `DISTDIR` at all leaves both untouched.
    // Portage: config.py, config.environ
    if let Some(actual) = vars
        .iter()
        .rev()
        .find(|(k, _)| k == "DISTDIR")
        .map(|(_, v)| v.clone())
    {
        vars.retain(|(k, _)| k != "DISTDIR" && k != "PORTAGE_ACTUAL_DISTDIR");
        vars.push(("PORTAGE_ACTUAL_DISTDIR".to_string(), actual));
        vars.push((
            "DISTDIR".to_string(),
            env.fake_distdir().display().to_string(),
        ));
    }

    // A set `LC_ALL` fans out to every `LC_*` and is itself dropped; the phase
    // never sees `LC_ALL`. The `extra_env` value wins over the process env.
    // Portage: EbuildPhase.py, _start; portage/util/locale.py, split_LC_ALL
    vars.retain(|(k, _)| k != "LC_ALL");
    // No IPC daemon: drop the whitelisted var or `has_version` takes the `ebuild-ipc` branch.
    vars.retain(|(k, _)| k != "PORTAGE_IPC_DAEMON");
    let lc_all = extra_env
        .iter()
        .rev()
        .find(|(k, _)| k == "LC_ALL")
        .map(|(_, v)| v.clone())
        .or_else(|| std::env::var("LC_ALL").ok())
        .unwrap_or_default();
    if !lc_all.is_empty() {
        for category in [
            "LC_COLLATE",
            "LC_CTYPE",
            "LC_MONETARY",
            "LC_MESSAGES",
            "LC_NUMERIC",
            "LC_TIME",
            "LC_ADDRESS",
            "LC_IDENTIFICATION",
            "LC_MEASUREMENT",
            "LC_NAME",
            "LC_PAPER",
            "LC_TELEPHONE",
        ] {
            vars.push((category.to_string(), lc_all.clone()));
        }
    }

    vars
}

/// Portage's `_phase_func_map`: the ebuild function each `EBUILD_PHASE`
/// runs (`doebuild.py:143-159`). Internal phases (`clean`, `depend`,
/// `instprep`, `fetch`, …) map to nothing, so `EBUILD_PHASE_FUNC` stays
/// unset for them, like Portage's `config.environ()`.
// Portage: doebuild.py, _phase_func_map
pub(crate) fn phase_func_name(phase: &str) -> Option<&'static str> {
    match phase {
        "config" => Some("pkg_config"),
        "setup" => Some("pkg_setup"),
        "nofetch" => Some("pkg_nofetch"),
        "unpack" => Some("src_unpack"),
        "prepare" => Some("src_prepare"),
        "configure" => Some("src_configure"),
        "compile" => Some("src_compile"),
        "test" => Some("src_test"),
        "install" => Some("src_install"),
        "preinst" => Some("pkg_preinst"),
        "postinst" => Some("pkg_postinst"),
        "prerm" => Some("pkg_prerm"),
        "postrm" => Some("pkg_postrm"),
        "info" => Some("pkg_info"),
        "pretend" => Some("pkg_pretend"),
        _ => None,
    }
}

/// Whether `ESYSROOT` survives `config.environ()` for `phase`: only
/// `setup` and the `src_*` phases carry it (`eapi_has_sysroot` gates the
/// value itself).
// Portage: config.py, environ (`src_like_phase`)
pub(crate) fn is_src_like_phase(phase: &str) -> bool {
    phase == "setup" || phase_func_name(phase).is_some_and(|f| f.starts_with("src_"))
}

/// The name of the `___in_portage_iuse` export Portage threads through
/// `configdict["env"]` (`config.py:2185`).
const IN_PORTAGE_IUSE_FUNC: &str = "BASH_FUNC____in_portage_iuse%%";

/// Portage `config.environ()`'s per-EAPI, per-phase export rules for one
/// phase, applied after the caller's `extra_env` (whose values win when
/// present — the same last-wins layering `config.environ()` gets from
/// its configdict stack). Every decision reads `attrs`
/// (`portage_dep::eapi::eapi_attrs`, S1), never a hard-coded EAPI
/// threshold: at the floor (EAPI 7/8) every gate below is open, so the
/// saved-env and merge paths that already thread a value see no change.
///
/// Rules mirrored (`config.py`, `environ`; `doebuild.py`,
/// `doebuild_environment`):
/// - `EBUILD_PHASE_FUNC` is (re)set from [`phase_func_name`] when
///   `exports_ebuild_phase_func` (E1).
/// - `MERGE_TYPE`/`REPLACING_VERSIONS`/`REPLACED_BY_VERSION` that fail
///   their `exports_merge_type`/`exports_replace_vars` or phase gate are
///   dropped; a missing `REPLACING_VERSIONS` defaults to the installed
///   same-slot versions (`""` fresh) for
///   pretend/setup/preinst/postinst (E3).
/// - `SYSROOT`/`ESYSROOT`/`BROOT` default to `""` under their
///   `sysroot`/`broot` gates (`ESYSROOT` only for
///   [`is_src_like_phase`]) (E4).
/// - `SLOT` defaults to the md5-cache value (E5).
/// - `A` defaults to the USE-reduced distfile list (`""` without
///   `SRC_URI`, like Portage's `InvalidDependString` fallbacks) for
///   every phase but `depend` (E2).
/// - `IUSE_EFFECTIVE` defaults to the standalone pair (declared `IUSE`
///   plus the profile implicit set) with its `___in_portage_iuse` body;
///   when any path already carries `IUSE_EFFECTIVE`, only a missing
///   function body is synthesized from it (E6).
/// - `PKGUSE` defaults to the package's matching user `package.use`
///   tokens (`getPUSE` order) on the standalone path; the merge drivers
///   thread it instead (a threaded `USE` means a merge build), and binary
///   merges stay empty (E7).
///
/// Arguments of [`apply_eapi_phase_env`].
/// Portage: config.py, environ; doebuild.py, doebuild_environment
pub(crate) struct ApplyEapiPhaseEnvArgs<'a> {
    pub(crate) vars: &'a mut Vec<(String, String)>,
    pub(crate) env: &'a Environment,
    pub(crate) root: &'a Path,
    pub(crate) config_root: &'a Path,
    pub(crate) phase: &'a str,
    pub(crate) extra_env: &'a [(String, String)],
    pub(crate) attrs: &'a portage_dep::eapi::EapiAttrs,
}

pub(crate) fn apply_eapi_phase_env(args: ApplyEapiPhaseEnvArgs<'_>) {
    let ApplyEapiPhaseEnvArgs {
        vars,
        env,
        root,
        config_root,
        phase,
        extra_env,
        attrs,
    } = args;
    let has = |vars: &Vec<(String, String)>, key: &str| vars.iter().any(|(k, _)| k == key);
    let drop_here = |vars: &mut Vec<(String, String)>, key: &str| {
        vars.retain(|(k, _)| k != key);
    };

    // E1: always (re)set when the EAPI exports it; internal phases keep
    // no function at all.
    drop_here(vars, "EBUILD_PHASE_FUNC");
    if attrs.exports_ebuild_phase_func
        && let Some(func) = phase_func_name(phase)
    {
        vars.push(("EBUILD_PHASE_FUNC".to_string(), func.to_string()));
    }

    // E3 gates: `MERGE_TYPE` needs `exports_merge_type`;
    // `REPLACING_VERSIONS` only reaches pretend/setup/preinst/postinst and
    // `REPLACED_BY_VERSION` only prerm/postrm, both under
    // `exports_replace_vars`.
    if !attrs.exports_merge_type {
        drop_here(vars, "MERGE_TYPE");
    }
    if !attrs.exports_replace_vars || !matches!(phase, "pretend" | "setup" | "preinst" | "postinst")
    {
        drop_here(vars, "REPLACING_VERSIONS");
    } else if !has(vars, "REPLACING_VERSIONS") {
        // Callers thread the merge-time value (merge drivers, binpkg);
        // otherwise the installed same-slot versions (`""` fresh).
        let slot = vars
            .iter()
            .rev()
            .find(|(k, _)| k == "SLOT")
            .map(|(_, v)| v.clone())
            .or_else(|| md5_slot(env))
            .unwrap_or_default();
        vars.push((
            "REPLACING_VERSIONS".to_string(),
            phase_replacing_versions(root, &env.category, &env.split.pn, &slot),
        ));
    }
    if !attrs.exports_replace_vars || !matches!(phase, "prerm" | "postrm") {
        drop_here(vars, "REPLACED_BY_VERSION");
    }
    // `AA` never reaches EAPI 7/8 phases (`exports_AA` ends at 3).
    if !attrs.exports_aa {
        drop_here(vars, "AA");
    }

    // E4: always exported in non-cross builds (`""`); `ESYSROOT` only
    // for `setup`/`src_*` under `sysroot`, `BROOT` under `broot`.
    if !has(vars, "SYSROOT") {
        vars.push(("SYSROOT".to_string(), String::new()));
    }
    if !(is_src_like_phase(phase) && attrs.sysroot) {
        drop_here(vars, "ESYSROOT");
    } else if !has(vars, "ESYSROOT") {
        vars.push(("ESYSROOT".to_string(), String::new()));
    }
    if !attrs.broot {
        drop_here(vars, "BROOT");
    } else if !has(vars, "BROOT") {
        vars.push(("BROOT".to_string(), String::new()));
    }

    // E5: the merge drivers thread `SLOT`; standalone phases read the
    // md5-cache (absent outside a repo, as in Portage).
    if !has(vars, "SLOT")
        && let Some(slot) = md5_slot(env)
    {
        vars.push(("SLOT".to_string(), slot));
    }

    // E2: every non-`depend` phase exports `A`, reduced against the same
    // `USE` the fetch path uses (empty for standalone runs); an
    // unparsable `SRC_URI` yields `""`, like Portage's
    // `InvalidDependString` fallbacks.
    if !has(vars, "A") && phase != "depend" {
        let use_flags = extra_env
            .iter()
            .rev()
            .find(|(k, _)| k == "USE")
            .map(|(_, v)| v.as_str())
            .unwrap_or("");
        let a = package_a(env, use_flags).unwrap_or_default().join(" ");
        vars.push(("A".to_string(), a));
    }

    // E6: standalone phases carry the package's `IUSE_EFFECTIVE`; the
    // merge drivers already thread it, so only a missing value is
    // computed (never for `depend`, which keeps its empty base).
    if !has(vars, "IUSE_EFFECTIVE") && phase != "depend" && attrs.iuse_effective {
        let needs_iuse = !extra_env.iter().any(|(k, _)| k == "USE");
        if needs_iuse && let Some((effective, _)) = standalone_iuse_pair(env, config_root, root) {
            vars.push(("IUSE_EFFECTIVE".to_string(), effective));
        }
    }
    // The `___in_portage_iuse` gate, synthesized from whatever
    // `IUSE_EFFECTIVE` won (merge-threaded or standalone-computed), so
    // `use()` enforces `IUSE` membership on every path. `ebuild.sh:11`
    // un-exports it on entry, so phases see the function but never the
    // variable — exactly like Portage.
    if !has(vars, IN_PORTAGE_IUSE_FUNC)
        && attrs.iuse_effective
        && let Some(effective) = vars
            .iter()
            .rev()
            .find(|(k, _)| k == "IUSE_EFFECTIVE")
            .map(|(_, v)| v.clone())
    {
        let flags = effective
            .split_whitespace()
            .map(String::from)
            .collect::<Vec<_>>();
        vars.push((
            IN_PORTAGE_IUSE_FUNC.to_string(),
            portage_profile::in_portage_iuse_body(&flags),
        ));
    }

    // E7: standalone phases carry the package's `PKGUSE` (the user
    // `package.use` tokens matching it, `getPUSE` order). A threaded
    // `USE` means a merge build, which already threads the value (or
    // deliberately threads none); `MERGE_TYPE=binary` never gains one.
    // `PKGUSE` is env-blacklisted in Portage, so the computed value
    // replaces any calling-env one.
    let merge_threaded = extra_env.iter().any(|(k, _)| k == "USE");
    let binary = vars
        .iter()
        .chain(extra_env.iter())
        .any(|(k, v)| k == "MERGE_TYPE" && v == "binary");
    if phase != "depend" && !merge_threaded && !binary {
        drop_here(vars, "PKGUSE");
        if let Some(pkg_use) = standalone_pkg_use(env, config_root, root)
            && !pkg_use.is_empty()
        {
            vars.push(("PKGUSE".to_string(), pkg_use));
        }
    }
}

/// Trailing `/` on `D`/`ED`/`ROOT`/`EROOT` only while
/// `path_variables_end_with_trailing_slash` (EAPI 6 and below); later
/// EAPIs strip it (so `ROOT=/` exports `""`). `value` arrives with its
/// slash. `SYSROOT` is always stripped (bug 654600), so it never comes
/// through here.
// Portage: config.py, eapi.py
pub(crate) fn eapi_path_var(trailing_slash: bool, value: &str) -> String {
    let base = value.trim_end_matches('/');
    if trailing_slash {
        format!("{base}/")
    } else {
        base.to_string()
    }
}

/// Tool directories a phase needs even when `env.d` sets `PATH` without them.
const BASIC_TOOL_DIRS: [&str; 2] = ["/usr/bin", "/bin"];

/// Helper dir first, then the base `PATH` entries; the `xattr` dir goes in front
/// under `FEATURES=xattr`. Missing basic tool directories are appended so a
/// package's `env.d` `PATH` cannot hide `/usr/bin` or `/bin`. The base is the
/// threaded config `PATH` when present (only when `env.d` sets it), else the
/// process env.
/// Portage: doebuild.py, _doebuild_path
pub(crate) fn phase_path(
    helpers_dir: &Path,
    extra_env: &[(String, String)],
    features: &str,
) -> String {
    let base = extra_env
        .iter()
        .rev()
        .find(|(k, _)| k == "PATH")
        .map(|(_, v)| v.clone())
        .unwrap_or_else(|| std::env::var("PATH").unwrap_or_default());
    let helpers = helpers_dir.display().to_string();
    let xattr = helpers_dir.join("xattr").display().to_string();
    let mut parts = Vec::new();
    if feature_token_present(features, "xattr") {
        parts.push(xattr.as_str());
    }
    parts.push(helpers.as_str());
    let mut seen: std::collections::HashSet<&str> = parts.iter().copied().collect();
    for p in base.split(':') {
        if seen.insert(p) {
            parts.push(p);
        }
    }
    for dir in BASIC_TOOL_DIRS {
        if seen.insert(dir) {
            parts.push(dir);
        }
    }
    parts.join(":")
}

/// Arguments of [`phase_setup_script`].
pub(crate) struct PhaseSetupScriptArgs<'a> {
    pub(crate) env: &'a Environment,
    pub(crate) root: &'a Path,
    pub(crate) ebuild_phase_value: &'a str,
    pub(crate) debug: bool,
    pub(crate) bin_dir: &'a Path,
    pub(crate) helpers_dir: &'a Path,
    pub(crate) config_root: &'a Path,
    pub(crate) extra_env: &'a [(String, String)],
    /// Drop `EBUILD_PHASE` from the spawned env: Portage's
    /// `MiscFunctionsProcess._spawn` pops it so `bashrc` code (and `use()`'s
    /// `IUSE`-membership gate) doesn't treat the misc command as a real
    /// phase. `false` for real phases and `instprep` (a real `EbuildPhase`
    /// there keeps it).
    /// Portage: _emerge/EbuildPhase.py, MiscFunctionsProcess._spawn
    pub(crate) drop_ebuild_phase: bool,
}

/// `Brush`-only: `phase_env_vars` as single-quote-escaped `export` text (config
/// values can be arbitrary text). `Bash` passes the pairs directly as env vars,
/// needing no quoting step.
pub(crate) fn phase_setup_script(args: PhaseSetupScriptArgs<'_>) -> String {
    let PhaseSetupScriptArgs {
        env,
        root,
        ebuild_phase_value,
        debug,
        bin_dir,
        helpers_dir,
        config_root,
        extra_env,
        drop_ebuild_phase,
    } = args;
    let vars = phase_env_vars(PhaseEnvVarsArgs {
        env,
        root,
        ebuild_phase_value,
        debug,
        bin_dir,
        helpers_dir,
        config_root,
        extra_env,
        drop_ebuild_phase,
    });
    let mut script = String::new();
    // Brush inherits the process env: drop what the whitelist wouldn't keep first.
    let set_here: std::collections::HashSet<&str> = vars.iter().map(|(k, _)| k.as_str()).collect();
    for (name, _) in std::env::vars() {
        if !environ_whitelisted(&name)
            && !set_here.contains(name.as_str())
            && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            && !name.is_empty()
            && !name.as_bytes()[0].is_ascii_digit()
        {
            script.push_str(&format!("unset {name}\n"));
        }
    }
    // Variables moved to `PORTAGE_EBUILD_EXTRA_SOURCE` must not stay
    // exported from an inherited environment when bash sources them back.
    for name in extra_source_unexported_names(&vars) {
        script.push_str(&format!("unset {name}\n"));
    }
    for (name, value) in vars {
        // Exported shell functions (`BASH_FUNC_foo%%`) are not valid
        // `export` identifiers: emitting one would abort the setup under
        // brush. Define the function directly instead — the same shape
        // bash's own `BASH_FUNC_foo%%` import takes.
        if let Some(func) = name
            .strip_prefix("BASH_FUNC_")
            .and_then(|s| s.strip_suffix("%%"))
            && value.starts_with("()")
        {
            script.push_str(&format!("{func}{value}\n"));
        } else {
            script.push_str(&format!("export {name}={}\n", shell_single_quote(&value)));
        }
    }
    script
}

/// A POSIX single-quoted word: everything inside is literal; an embedded `'` is
/// the `'\''` dance. Used for every brush `export` value.
pub(crate) fn shell_single_quote(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('\'');
    for c in value.chars() {
        if c == '\'' {
            out.push_str("'\\''");
        } else {
            out.push(c);
        }
    }
    out.push('\'');
    out
}
