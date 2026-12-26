//! ACCEPT_LICENSE, ACCEPT_PROPERTIES, ACCEPT_RESTRICT and their package.* files.

use crate::resolve::*;

/// ACCEPT_LICENSE, ACCEPT_PROPERTIES, ACCEPT_RESTRICT and their package.* files.
pub(crate) fn fold_licenses_and_accepts(
    all_repos: &[(String, PathBuf)],
    config_root: &Path,
    config: &mut Config,
    warnings: &mut Vec<ProfileWarning>,
) -> Result<(), Error> {
    // `license_groups` lives in each repo's `profiles/` dir (extend, don't replace),
    // read before ACCEPT_LICENSE/package.license expand `@group`.
    let mut license_groups: HashMap<String, Vec<String>> = HashMap::new();
    for (_name, location) in all_repos {
        for (name, members) in parse_license_groups_lines(&read_config_lines(
            &location.join("profiles").join("license_groups"),
        )?) {
            license_groups.entry(name).or_default().extend(members);
        }
    }
    for (name, members) in parse_license_groups_lines(&read_config_lines(
        &config_root.join("etc/portage/license_groups"),
    )?) {
        license_groups.entry(name).or_default().extend(members);
    }
    config.license_groups = license_groups;
    fold_accept_values(config, warnings);

    // package.license: user-level only (no profile format replicated).
    // Lines validate with `eapi=None`, wildcards and repo on, but WITHOUT
    // build-ids (Portage never passes `allow_build_id` there); use-dep
    // lines are kept (the LicenseManager takes any atom).
    // Portage: LicenseManager.py:37-42, oracle Q2e
    let package_license_lines = filter_atom_lines(
        &read_config_lines_with_sources(&config_root.join("etc/portage/package.license"))?,
        &user_atom_rules(true, false),
        AtomLineKind::Dict { allow_use: true },
        WARN_RANK_LICENSE,
        warnings,
    );
    config.package_license = parse_package_license_lines(&package_license_lines)
        .into_iter()
        .map(|(atom, tokens)| {
            (
                atom,
                expand_license_tokens_reporting(&tokens, &config.license_groups, warnings),
            )
        })
        .collect();

    // ACCEPT_PROPERTIES/ACCEPT_RESTRICT: same stack, no `@group` expansion.
    // package.properties/package.accept_restrict: user-level only, same shape.
    // Both validate with `eapi=None`, wildcards, repo and build-ids on;
    // use-dep lines are kept (config.py takes any atom).
    // Portage: config.py:857-902, oracle Q2e
    let accept_rules = user_atom_rules(true, true);
    let license_dict = AtomLineKind::Dict { allow_use: true };
    config.package_properties = parse_package_license_lines(&filter_atom_lines(
        &read_config_lines_with_sources(&config_root.join("etc/portage/package.properties"))?,
        &accept_rules,
        license_dict,
        WARN_RANK_LICENSE,
        warnings,
    ));
    config.package_accept_restrict = parse_package_license_lines(&filter_atom_lines(
        &read_config_lines_with_sources(&config_root.join("etc/portage/package.accept_restrict"))?,
        &accept_rules,
        license_dict,
        WARN_RANK_LICENSE,
        warnings,
    ));
    Ok(())
}

fn stack_accept_value(config: &Config, key: &str) -> Vec<String> {
    stack_accept_token_layers(&accept_value_layers(
        &config.accept_raw_layers,
        key,
        &ACCEPT_RAW_ORDER,
    ))
}

/// Stack raw `ACCEPT_*` layers into the resolved symbolic lists. A lone
/// `-token` stays in the list for the per-candidate check to remove only that
/// token; `ACCEPT_LICENSE` defaults to `* -@EULA` and the other two to `*`.
// Portage: config.py, regenerate (ACCEPT_LICENSE, ACCEPT_PROPERTIES, ACCEPT_RESTRICT)
fn fold_accept_values(config: &mut Config, warnings: &mut Vec<ProfileWarning>) {
    let license = stack_accept_value(config, "ACCEPT_LICENSE");
    let license = if license.is_empty() {
        vec!["*".to_string(), "-@EULA".to_string()]
    } else {
        license
    };
    config.accept_license =
        expand_license_tokens_reporting(&license, &config.license_groups, warnings);
    config.accept_properties = nonempty_or_star(stack_accept_value(config, "ACCEPT_PROPERTIES"));
    config.accept_restrict = nonempty_or_star(stack_accept_value(config, "ACCEPT_RESTRICT"));
}

fn nonempty_or_star(tokens: Vec<String>) -> Vec<String> {
    if tokens.is_empty() {
        vec!["*".to_string()]
    } else {
        tokens
    }
}
