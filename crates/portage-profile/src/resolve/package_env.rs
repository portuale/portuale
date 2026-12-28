//! `package.env` and the `etc/portage/env` files it names.

use crate::resolve::*;

/// `package.env` and the `etc/portage/env` files it names.
pub(crate) fn fold_package_env(
    config_root: &Path,
    config: &mut Config,
    scalars: &HashMap<String, String>,
    warnings: &mut Vec<ProfileWarning>,
) -> Result<(), Error> {
    // package.env (real config.py:894 `grabdict_package` +
    // `_grab_pkg_env`): `/etc/portage/package.env` maps an atom to one or
    // more env-file names under `/etc/portage/env/`; each file is a
    // `make.conf`-style `KEY=value` snippet (with `source`) layered onto
    // a matching package's config. Same `<atom> <token...>` line grammar
    // as `package.accept_keywords` (real `grabdict` for both). The `USE=`
    // half of each file lands in `package_env_use` (the `pkg` `USE_ORDER`
    // layer, before user `package.use`); the non-`USE` scalar half lands
    // in `package_env_vars` (a per-package build-phase env override).
    //
    // Lines validate with `eapi=None`, wildcards, repo and build-ids on;
    // use-dep lines are kept: Portage's reader accepts them (the later
    // `AssertionError: setcpv recursion detected` when one matches is a
    // Portage bug, not behaviour to copy — no pin covers that cell).
    // Portage: config.py:894-902, oracle Q2e
    let package_env_lines = filter_atom_lines(
        &read_config_lines_with_sources(&config_root.join("etc/portage/package.env"))?,
        &user_atom_rules(true, true),
        AtomLineKind::Dict { allow_use: true },
        WARN_RANK_LICENSE,
        warnings,
    );
    config.package_env = parse_package_accept_keywords_lines(&package_env_lines)
        .into_iter()
        .filter(|(_, files)| !files.is_empty())
        .collect();
    // Portage applies package.env entries through
    // `ordered_by_atom_specificity`: least specific atom first, so the more
    // specific atom wins whatever its line; equal specificity keeps file
    // order.
    // Portage: config.py, setcpv (`_penv`), _config/helper.py,
    // ordered_by_atom_specificity
    config
        .package_env
        .sort_by_key(|(atom, _)| portage_dep::atom_specificity(atom));
    let env_dir = config_root.join("etc/portage/env");
    // Each `package.env` entry's files share one expand-map copy (see
    // `expand_package_env_files`); the two halves split it afterwards.
    let mut package_env_expanded = Vec::with_capacity(config.package_env.len());
    for (atom, files) in &config.package_env {
        warn_missing_package_env_files(config_root, &env_dir, files, warnings);
        let pairs = expand_package_env_files(&env_dir, files, config_root, scalars)?;
        package_env_expanded.push((atom.clone(), pairs));
    }
    config.package_env_use = package_env_expanded
        .iter()
        .filter_map(|(atom, pairs)| {
            let mut tokens: Vec<String> = pairs
                .iter()
                .filter(|(k, _)| k == "USE")
                .flat_map(|(_, v)| v.split_whitespace().map(String::from).collect::<Vec<_>>())
                .collect();
            let mut expands: std::collections::BTreeMap<String, String> =
                std::collections::BTreeMap::new();
            for (key, value) in pairs {
                if config.use_expand.contains(key) {
                    expands.insert(key.clone(), value.clone());
                }
            }
            for (var, value) in &expands {
                tokens.extend(use_expand_flag_tokens(var, value, true));
            }
            (!tokens.is_empty()).then(|| (atom.clone(), tokens))
        })
        .collect();
    config.package_env_vars = package_env_expanded
        .iter()
        .filter_map(|(atom, pairs)| {
            let vars: Vec<(String, String)> =
                pairs.iter().filter(|(k, _)| k != "USE").cloned().collect();
            (!vars.is_empty()).then(|| (atom.clone(), vars))
        })
        .collect();
    fold_package_env_accepts(config, &package_env_expanded, warnings);
    Ok(())
}

/// Report each file named by `package.env` that does not exist under
/// `<config_root>/etc/portage/env/`.
// Portage: package/ebuild/config.py, _grab_pkg_env
fn warn_missing_package_env_files(
    config_root: &Path,
    env_dir: &Path,
    files: &[String],
    warnings: &mut Vec<ProfileWarning>,
) {
    let package_env_file = config_root.join("etc/portage/package.env");
    for name in files {
        let env_file = env_dir.join(name);
        if !env_file.exists() {
            warnings.push(ProfileWarning {
                rank: WARN_RANK_LICENSE,
                text: format!(
                    "!!! {} references non-existent file: {}",
                    package_env_file.display(),
                    env_file.display()
                ),
            });
        }
    }
}

/// Add matching `package.env` files' `ACCEPT_*` values as per-package accept
/// layers. Just like a scalar assignment in an env file, the last assignment
/// for a key wins within one package's expanded files.
fn fold_package_env_accepts(
    config: &mut Config,
    expanded: &[(String, Vec<(String, String)>)],
    warnings: &mut Vec<ProfileWarning>,
) {
    let mut license_entries = Vec::new();
    let mut property_entries = Vec::new();
    let mut restrict_entries = Vec::new();
    // The calling environment is stronger than `package.env`.
    let mut stacked = expanded.to_vec();
    for (_, pairs) in &mut stacked {
        for key in ["ACCEPT_LICENSE", "ACCEPT_PROPERTIES", "ACCEPT_RESTRICT"] {
            if let Some(called) = config_env_var(key)
                && let Some((_, value)) = pairs.iter_mut().rev().find(|(k, _)| k == key)
            {
                value.push(' ');
                value.push_str(&called);
            }
        }
    }
    for (atom, pairs) in &stacked {
        let last = |key: &str| {
            pairs
                .iter()
                .rev()
                .find(|(k, _)| k == key)
                .map(|(_, value)| value.as_str())
        };
        if let Some(value) = last("ACCEPT_LICENSE") {
            let tokens: Vec<String> = value.split_whitespace().map(String::from).collect();
            if !tokens.is_empty() {
                license_entries.push((
                    atom.clone(),
                    expand_license_tokens_reporting(&tokens, &config.license_groups, warnings),
                ));
            }
        }
        if let Some(value) = last("ACCEPT_PROPERTIES") {
            let tokens: Vec<String> = value.split_whitespace().map(String::from).collect();
            if !tokens.is_empty() {
                property_entries.push((atom.clone(), tokens));
            }
        }
        if let Some(value) = last("ACCEPT_RESTRICT") {
            let tokens: Vec<String> = value.split_whitespace().map(String::from).collect();
            if !tokens.is_empty() {
                restrict_entries.push((atom.clone(), tokens));
            }
        }
    }
    license_entries.append(&mut config.package_license);
    config.package_license = license_entries;
    property_entries.append(&mut config.package_properties);
    config.package_properties = property_entries;
    restrict_entries.append(&mut config.package_accept_restrict);
    config.package_accept_restrict = restrict_entries;
}
