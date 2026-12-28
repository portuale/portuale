//! LICENSE parsing and ACCEPT_LICENSE acceptance.

use crate::*;

/// LICENSE's PMS 7.3.2 structure: plain tokens, `||` any-of groups, and the
/// bundle a conditional or plain sub-group contributes inside a `||` alternative
/// list (`AllOf`). A flat `use_reduce` can't be reused here: group boundaries
/// decide masking, unlike DEPEND/RDEPEND recursion.
// Portage: portage.dep.use_reduce with opconvert=True
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LicenseNode {
    License(String),
    AnyOf(Vec<LicenseNode>),
    AllOf(Vec<LicenseNode>),
}

/// What opened the bracket being collected; carried explicitly since the stack
/// holds `LicenseNode`s, which can't carry a pending marker like a flat token stack.
pub(crate) enum PendingBracket {
    None,
    Conditional(String),
    AnyOf,
}

/// Parses pre-split `LICENSE` tokens into their `||`/USE-conditional tree (see
/// `LicenseNode`). Bracket handling structurally mirrors `use_reduce_flat`,
/// building a tree instead of flattening.
// Portage: portage.dep.use_reduce with opconvert=True
pub(crate) fn parse_license_tree(
    tokens: &[String],
    use_flags: &HashSet<String>,
) -> Result<Vec<LicenseNode>, Error> {
    let mut stack: Vec<Vec<LicenseNode>> = vec![Vec::new()];
    let mut bracket_stack: Vec<PendingBracket> = Vec::new();
    let mut pending = PendingBracket::None;
    let mut need_bracket = false;

    for (pos, token) in tokens.iter().enumerate() {
        match token.as_str() {
            "(" => {
                if tokens.get(pos + 1).map(String::as_str) == Some(")") {
                    return Err(Error::LicenseExpectedDepString { token: pos + 2 });
                }
                need_bracket = false;
                stack.push(Vec::new());
                bracket_stack.push(std::mem::replace(&mut pending, PendingBracket::None));
            }
            ")" => {
                if need_bracket {
                    return Err(Error::LicenseExpectedOpen { token: pos + 1 });
                }
                if stack.len() <= 1 {
                    return Err(Error::LicenseNoMatchingOpen { token: pos + 1 });
                }
                let collected = stack.pop().unwrap();
                let opened_by = bracket_stack.pop().unwrap();
                // A group closed directly inside a `||` alternative list nests
                // (`AllOf`); anywhere else it flattens into its parent.
                let parent_is_any_of = matches!(bracket_stack.last(), Some(PendingBracket::AnyOf));
                match opened_by {
                    PendingBracket::AnyOf => {
                        stack
                            .last_mut()
                            .unwrap()
                            .push(LicenseNode::AnyOf(collected));
                    }
                    PendingBracket::Conditional(cond) => {
                        if portage_use_reduce::is_active(
                            &cond,
                            use_flags,
                            portage_use_reduce::MatchMode::Normal,
                        )? {
                            if parent_is_any_of {
                                stack
                                    .last_mut()
                                    .unwrap()
                                    .push(LicenseNode::AllOf(collected));
                            } else {
                                stack.last_mut().unwrap().extend(collected);
                            }
                        }
                    }
                    PendingBracket::None => {
                        if parent_is_any_of {
                            stack
                                .last_mut()
                                .unwrap()
                                .push(LicenseNode::AllOf(collected));
                        } else {
                            stack.last_mut().unwrap().extend(collected);
                        }
                    }
                }
            }
            "||" => {
                if need_bracket {
                    return Err(Error::LicenseExpectedOpenGotOr { token: pos + 1 });
                }
                need_bracket = true;
                pending = PendingBracket::AnyOf;
            }
            _ => {
                if need_bracket {
                    return Err(Error::LicenseExpectedOpenGotToken {
                        token: token.to_string(),
                        at: pos + 1,
                    });
                }
                if token.ends_with('?') {
                    need_bracket = true;
                    pending = PendingBracket::Conditional(token.clone());
                } else {
                    stack
                        .last_mut()
                        .unwrap()
                        .push(LicenseNode::License(token.clone()));
                }
            }
        }
    }

    if stack.len() != 1 {
        return Err(Error::LicenseMissingCloseParen);
    }
    if need_bracket {
        return Err(Error::LicenseMissingOpenParen);
    }
    Ok(stack.pop().unwrap())
}

/// The licenses of `nodes` that are not in `acceptable`, in order; empty when
/// the whole expression is accepted. A `||` group needs one accepted
/// alternative, and otherwise names the licenses of all of them.
// Portage: LicenseManager._getMaskedLicenses
fn unaccepted_names(nodes: &[LicenseNode], acceptable: &HashSet<String>) -> Vec<String> {
    nodes
        .iter()
        .flat_map(|node| match node {
            LicenseNode::License(name) if acceptable.contains(name) => Vec::new(),
            LicenseNode::License(name) => vec![name.clone()],
            LicenseNode::AllOf(members) => unaccepted_names(members, acceptable),
            LicenseNode::AnyOf(members) => {
                let alternatives: Vec<Vec<String>> = members
                    .iter()
                    .map(|m| unaccepted_names(std::slice::from_ref(m), acceptable))
                    .collect();
                if alternatives.iter().any(Vec::is_empty) {
                    Vec::new()
                } else {
                    alternatives.concat()
                }
            }
        })
        .collect()
}

/// The licenses `license` (PMS 7.3.2) still needs accepting, sorted; empty
/// when it is accepted. `use_flags` decides its `flag?` groups.
///
/// # Errors
///
/// When `license` does not parse.
// Portage: LicenseManager.getMissingLicenses
pub(crate) fn unaccepted_licenses(
    license: &str,
    use_flags: &HashSet<String>,
    accept_tokens: &[String],
) -> Result<Vec<String>, Error> {
    let tokens: Vec<String> = license.split_whitespace().map(String::from).collect();
    let tree = parse_license_tree(&tokens, use_flags)?;
    let acceptable = resolve_acceptable_tokens(accept_tokens, &all_mentioned_tokens(license)?);
    let mut names = unaccepted_names(&tree, &acceptable);
    names.sort();
    names.dedup();
    Ok(names)
}

/// This candidate's effective symbolic accept list: `global_accept` layered with
/// every matching `package_accept` entry's tokens, in atom-specificity order.
/// Accept lists only ever extend, so unlike `package.use.mask`/`.force` no
/// profile-chain ordering is needed.
// Portage: _getPkgAcceptLicense, _getMissingProperties, _getMissingRestrict
pub(crate) fn resolve_accept_tokens(
    global_accept: &[String],
    package_accept: &[(String, Vec<String>)],
    candidate_str: &str,
    category: &str,
    package: &str,
) -> Vec<String> {
    let mut matching = config_entries_matching(package_accept, candidate_str, category, package);
    matching.sort_by_cached_key(|(atom, _)| atom_specificity(atom));

    let mut accept_tokens = global_accept.to_vec();
    for (_, tokens) in matching {
        accept_tokens.extend(tokens.iter().cloned());
    }
    accept_tokens
}

/// Every token `value_str` could mention, USE-conditionals included (every
/// conditional forced active). Needed to resolve a `"*"` accept-list token into
/// something concrete. Group boundaries don't matter for this flat question.
// Portage: matchall=1 semantics
pub(crate) fn all_mentioned_tokens(value_str: &str) -> Result<HashSet<String>, Error> {
    let tokens: Vec<String> = value_str.split_whitespace().map(String::from).collect();
    let flat = portage_use_reduce::use_reduce_flat(
        &tokens,
        &HashSet::new(),
        portage_use_reduce::MatchMode::All,
    )?;
    Ok(flat.into_iter().filter(|t| t != "||").collect())
}

/// Resolves symbolic accept tokens (`"*"`/`"-*"`/`"-token"`/`"token"`) into a
/// concrete acceptable set, given everything the value could mention.
/// Shared by `license_accepted`/`metadata_key_accepted`.
// Portage: getMissingLicenses, _getMissingProperties, _getMissingRestrict
pub(crate) fn resolve_acceptable_tokens(
    accept_tokens: &[String],
    all_mentioned: &HashSet<String>,
) -> HashSet<String> {
    let mut acceptable: HashSet<String> = HashSet::new();
    for token in accept_tokens {
        if token == "*" {
            acceptable.extend(all_mentioned.iter().cloned());
        } else if token == "-*" {
            acceptable.clear();
        } else if let Some(name) = token.strip_prefix('-') {
            acceptable.remove(name);
        } else {
            acceptable.insert(token.clone());
        }
    }
    acceptable
}

/// Whether `candidate`'s `LICENSE` is accepted by `ACCEPT_LICENSE` and
/// `package.license`. One that does not parse is not.
// Portage: config.py, _getMissingLicenses
pub(crate) fn license_accepted(
    candidate: &Candidate,
    category: &str,
    package: &str,
    candidate_str: &str,
    config: &portage_profile::Config,
) -> bool {
    missing_licenses(candidate, category, package, candidate_str, config)
        .is_ok_and(|missing| missing.is_empty())
}

/// The licenses `candidate` still needs accepting.
///
/// # Errors
///
/// When its `LICENSE` does not parse.
pub(crate) fn missing_licenses(
    candidate: &Candidate,
    category: &str,
    package: &str,
    candidate_str: &str,
    config: &portage_profile::Config,
) -> Result<Vec<String>, Error> {
    let license = &candidate.license;
    if license.trim().is_empty() {
        return Ok(Vec::new());
    }
    let use_flags = use_flags_if_conditional(UseFlagsIfConditionalArgs {
        value_str: license,
        candidate,
        category,
        package,
        candidate_str,
        config,
    });
    let accept_tokens = resolve_accept_tokens(
        &config.accept_license,
        &config.package_license,
        candidate_str,
        category,
        package,
    );
    unaccepted_licenses(license, &use_flags, &accept_tokens)
}

/// Whether an installed entry's recorded `LICENSE` is accepted.
// Portage: Package.py, _eval_masks (`LICENSE`)
pub fn installed_license_accepted(
    root: &Path,
    category: &str,
    package: &str,
    version: &str,
    config: &portage_profile::Config,
) -> bool {
    let Some(installed) = installed_masking_candidate(root, category, package, version) else {
        return true;
    };
    let candidate_str = installed.match_str(category, package);
    license_accepted(&installed, category, package, &candidate_str, config)
}
