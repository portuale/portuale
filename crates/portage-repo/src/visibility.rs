//! Keyword, mask and license visibility of a candidate.

use crate::*;

/// Which accept lists a [`metadata_key_accepted`] call reads.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum MetadataKey {
    Properties,
    Restrict,
}

/// A key's accept lists: the global one, and the per-package entries.
type AcceptLists<'a> = (&'a [String], &'a [(String, Vec<String>)]);

impl MetadataKey {
    pub(crate) fn value(self, candidate: &Candidate) -> &str {
        match self {
            Self::Properties => &candidate.properties,
            Self::Restrict => &candidate.restrict,
        }
    }

    fn accept_lists(self, config: &portage_profile::Config) -> AcceptLists<'_> {
        match self {
            Self::Properties => (&config.accept_properties, &config.package_properties),
            Self::Restrict => (&config.accept_restrict, &config.package_accept_restrict),
        }
    }
}

pub(crate) struct MetadataKeyArgs<'a> {
    pub(crate) candidate: &'a Candidate,
    pub(crate) category: &'a str,
    pub(crate) package: &'a str,
    pub(crate) candidate_str: &'a str,
    pub(crate) config: &'a portage_profile::Config,
    pub(crate) which: MetadataKey,
}

/// Whether the configuration accepts all of a candidate's `PROPERTIES` and
/// `RESTRICT`.
fn restrictions_accepted(
    candidate: &Candidate,
    category: &str,
    package: &str,
    candidate_str: &str,
    config: &portage_profile::Config,
) -> bool {
    [MetadataKey::Properties, MetadataKey::Restrict]
        .into_iter()
        .all(|which| {
            metadata_key_accepted(&MetadataKeyArgs {
                candidate,
                category,
                package,
                candidate_str,
                config,
                which,
            })
        })
}

/// Whether [`refused_tokens`] refuses nothing; memoised.
pub(crate) fn metadata_key_accepted(args: &MetadataKeyArgs<'_>) -> bool {
    use std::hash::{Hash, Hasher};
    type MkaCache = HashMap<(MetadataKey, u64, String, String, u64), bool>;
    thread_local! {
        static MKA_CACHE: RefCell<MkaCache> = RefCell::new(HashMap::new());
    }
    let (candidate, config) = (args.candidate, args.config);
    let value = args.which.value(candidate);
    if value.trim().is_empty() {
        return true;
    }
    // `candidate_str` does not hold these fields, and a binary shares it with
    // its ebuild.
    let use_context = {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        use_context_fingerprint(config).hash(&mut h);
        candidate.iuse.hash(&mut h);
        candidate.keywords.hash(&mut h);
        candidate.eapi.hash(&mut h);
        candidate.masked_use.hash(&mut h);
        candidate.recorded_use().hash(&mut h);
        h.finish()
    };
    let key = (
        args.which,
        use_context,
        args.candidate_str.to_string(),
        value.to_string(),
        accept_lists_fingerprint(args.which.accept_lists(config)),
    );
    if let Some(hit) = MKA_CACHE.with(|c| c.borrow().get(&key).copied()) {
        return hit;
    }
    #[cfg(test)]
    MKA_UNCACHED_CALLS.with(|c| c.set(c.get() + 1));
    let result = refused_tokens(args).is_ok_and(|refused| refused.is_empty());
    MKA_CACHE.with(|c| {
        c.borrow_mut().insert(key, result);
    });
    result
}

/// A content fingerprint of a key's accept lists (the USE fingerprint does not
/// cover them).
fn accept_lists_fingerprint(lists: AcceptLists<'_>) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    lists.hash(&mut h);
    h.finish()
}

#[cfg(test)]
thread_local! {
    pub(crate) static MKA_UNCACHED_CALLS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn metadata_key_accepted_uncached_calls() -> u64 {
    MKA_UNCACHED_CALLS.with(std::cell::Cell::get)
}

/// The tokens of a candidate's `PROPERTIES` or `RESTRICT` that the
/// configuration does not accept, in order. Unlike `LICENSE` there is no
/// any-of group: every token needs accepting.
///
/// # Errors
///
/// When the value does not parse.
// Portage: config.py _getMissingProperties/_getMissingRestrict
pub(crate) fn refused_tokens(args: &MetadataKeyArgs<'_>) -> Result<Vec<String>, Error> {
    let MetadataKeyArgs {
        candidate,
        category,
        package,
        candidate_str,
        config,
        which,
    } = *args;
    let value_str = which.value(candidate);
    let use_flags = use_flags_if_conditional(UseFlagsIfConditionalArgs {
        value_str,
        candidate,
        category,
        package,
        candidate_str,
        config,
    });
    let (global, per_package) = which.accept_lists(config);
    let accept_tokens =
        resolve_accept_tokens(global, per_package, candidate_str, category, package);
    let acceptable = resolve_acceptable_tokens(&accept_tokens, &all_mentioned_tokens(value_str)?);
    let tokens: Vec<String> = value_str.split_whitespace().map(String::from).collect();
    let mut refused = portage_use_reduce::use_reduce_flat(
        &tokens,
        &use_flags,
        portage_use_reduce::MatchMode::Normal,
    )?;
    let mut seen = HashSet::new();
    refused.retain(|token| !acceptable.contains(token) && seen.insert(token.clone()));
    Ok(refused)
}

/// Whether this machine takes a package built for `chost`. `ACCEPT_CHOSTS`
/// lists the accepted ones as regular expressions, `CHOST` is its default. An
/// ebuild, or a record without `CHOST`, is accepted.
// Portage: config.py, _accept_chost
pub(crate) fn chost_accepted(config: &portage_profile::Config, chost: &str) -> bool {
    if chost.is_empty() {
        return true;
    }
    let setting = |key| {
        portage_profile::env_over_config_scalar(config, key)
            .filter(|value| !value.trim().is_empty())
    };
    let Some(accepted) = setting("ACCEPT_CHOSTS").or_else(|| setting("CHOST")) else {
        return true;
    };
    let patterns: Vec<&str> = accepted.split_whitespace().collect();
    patterns.contains(&chost)
        || regex::Regex::new(&format!("^({})$", patterns.join("|")))
            .is_ok_and(|accepts| accepts.is_match(chost))
}

/// Whether no setting can make this candidate usable: its EAPI is unknown, or
/// it was built for a `CHOST` this machine does not take.
// Portage: getmaskingstatus.py
fn never_usable(candidate: &Candidate, config: &portage_profile::Config) -> bool {
    !md5_dict::eapi_is_supported(&candidate.eapi) || !chost_accepted(config, &candidate.chost)
}

/// The config side of the `is_visible` memo key: the frozen visibility
/// base plus the live `autounmask_use`. A post-resolve mutation fails
/// loudly in debug instead of poisoning the memo.
pub(crate) fn is_visible_fingerprint(config: &portage_profile::Config) -> u64 {
    use std::hash::{Hash, Hasher};
    let base = match config.is_visible_base {
        Some(base) => {
            debug_assert_eq!(
                base,
                portage_profile::is_visible_base_fingerprint(config),
                "a visibility field was mutated after resolve_config froze its digest"
            );
            base
        }
        None => portage_profile::is_visible_base_fingerprint(config),
    };
    let mut h = std::collections::hash_map::DefaultHasher::new();
    base.hash(&mut h);
    config.autounmask_use.hash(&mut h);
    h.finish()
}

/// A candidate is visible if it isn't `package.mask`ed (without
/// `package.unmask`), its KEYWORDS are accepted (global plus matching
/// `package.accept_keywords` entries; `"**"` accepts unconditionally),
/// and its `LICENSE`/`PROPERTIES`/`RESTRICT` are all fully accepted.
///
/// Memoised per (visibility fingerprint, candidate identity and full
/// metadata); thread-local, lock-free. The metadata joins the key
/// because a binary and the ebuild for the same string can differ: the
/// `invalid` verdict reads the instance's own dep keys (`repo_location`
/// for ebuilds, `binary_deps` for binaries) under its own `eapi`, so all
/// three join the key or a masked binary poisons its ebuild twin's lookup
/// (and vice versa).
/// Portage: Package.py, _masks
pub fn is_visible(
    candidate: &Candidate,
    category: &str,
    package: &str,
    config: &portage_profile::Config,
) -> bool {
    type IvCache = HashMap<(u64, u64, String), bool>;
    thread_local! {
        static IV_CACHE: RefCell<IvCache> = RefCell::new(HashMap::new());
    }
    let candidate_str = candidate.match_str(category, package);
    let key = {
        use std::hash::{Hash, Hasher};
        let config_fp = is_visible_fingerprint(config);
        let mut h = std::collections::hash_map::DefaultHasher::new();
        config_fp.hash(&mut h);
        category.hash(&mut h);
        package.hash(&mut h);
        candidate.version.hash(&mut h);
        candidate.slot.hash(&mut h);
        candidate.sub_slot.hash(&mut h);
        candidate.repo_name.hash(&mut h);
        candidate.license.hash(&mut h);
        candidate.properties.hash(&mut h);
        candidate.restrict.hash(&mut h);
        candidate.iuse.hash(&mut h);
        candidate.keywords.hash(&mut h);
        // The `invalid` verdict depends on the instance's own dep keys,
        // so same-version binary instances (distinct `BUILD_ID`s) must
        // not share a memo entry — and neither may an ebuild with its
        // binary twin: ebuild deps re-read from `repo_location` while
        // binary deps come from `binary_deps`, each under its own `eapi`.
        candidate.build_id.hash(&mut h);
        candidate.build_time.hash(&mut h);
        (candidate.source == CandidateSource::Binary).hash(&mut h);
        candidate.repo_location.hash(&mut h);
        candidate.eapi.hash(&mut h);
        candidate.masked_use.hash(&mut h);
        candidate.chost.hash(&mut h);
        candidate.recorded_use().hash(&mut h);
        // Sorted so iteration order never perturbs the key.
        let mut dep_keys: Vec<(&String, &String)> = candidate.binary_deps.iter().collect();
        dep_keys.sort_unstable();
        dep_keys.hash(&mut h);
        (config_fp, h.finish(), candidate_str.clone())
    };
    if let Some(hit) = IV_CACHE.with(|c| c.borrow().get(&key).copied()) {
        return hit;
    }
    let result = is_visible_uncached(candidate, category, package, config);
    IV_CACHE.with(|c| {
        c.borrow_mut().insert(key, result);
    });
    result
}

#[cfg(test)]
thread_local! {
    pub(crate) static IV_UNCACHED_CALLS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn is_visible_uncached_calls() -> u64 {
    IV_UNCACHED_CALLS.with(std::cell::Cell::get)
}

pub(crate) fn is_visible_uncached(
    candidate: &Candidate,
    category: &str,
    package: &str,
    config: &portage_profile::Config,
) -> bool {
    #[cfg(test)]
    IV_UNCACHED_CALLS.with(|c| c.set(c.get() + 1));
    if never_usable(candidate, config) {
        return false;
    }
    let candidate_str = candidate.match_str(category, package);

    // The mask check sees the candidate's binary build-id: an `=`+build-id
    // `package.mask` line masks only the equal instance (dep:2994-3008, S9).
    let masked = any_config_entry_matches_with_build_id(
        &config.package_mask,
        &candidate_str,
        candidate.build_id.as_deref(),
        category,
        package,
    ) && !any_config_entry_matches_with_build_id(
        &config.package_unmask,
        &candidate_str,
        candidate.build_id.as_deref(),
        category,
        package,
    );
    if masked {
        return false;
    }

    if !license_accepted(candidate, category, package, &candidate_str, config) {
        return false;
    }

    if !restrictions_accepted(candidate, category, package, &candidate_str, config) {
        return false;
    }

    if !keywords_accepted(KeywordsAcceptedArgs {
        keywords: &effective_keywords(
            config,
            &candidate_str,
            category,
            package,
            &candidate.keywords,
        ),
        candidate_str: &candidate_str,
        build_id: candidate.build_id.as_deref(),
        category,
        package,
        accept_keywords: &config.accept_keywords,
        package_accept_keywords: &config.package_accept_keywords,
    }) {
        return false;
    }

    // A candidate whose own dep conditionals reference flags outside
    // its effective IUSE is masked (`invalid`); checked last, never
    // relaxed (see `visible_with_relax`).
    invalid_dep_reasons(candidate, category, package, config).is_empty()
}

pub(crate) struct VisibleWithRelaxArgs<'a> {
    pub(crate) candidate: &'a Candidate,
    pub(crate) category: &'a str,
    pub(crate) package: &'a str,
    pub(crate) config: &'a portage_profile::Config,
    pub(crate) relax_license: bool,
    pub(crate) relax_keywords: bool,
    pub(crate) relax_masks: bool,
}

/// Whether `candidate` would pass [`is_visible`] once the named masking
/// categories are set aside. With all three `false` this is exactly
/// `is_visible`. `resolve_pretend` walks these levels in sequence, so a
/// candidate blocked by two categories still resolves once both relax.
/// Portage: _pkg_visibility_check with _AutounmaskLevel
pub(crate) fn visible_with_relax(args: VisibleWithRelaxArgs<'_>) -> bool {
    let VisibleWithRelaxArgs {
        candidate,
        category,
        package,
        config,
        relax_license,
        relax_keywords,
        relax_masks,
    } = args;
    if never_usable(candidate, config) {
        return false;
    }
    let candidate_str = candidate.match_str(category, package);

    if !relax_masks {
        // The mask check sees the candidate's binary build-id (S9), as in
        // [`is_visible_uncached`] above.
        let masked = any_config_entry_matches_with_build_id(
            &config.package_mask,
            &candidate_str,
            candidate.build_id.as_deref(),
            category,
            package,
        ) && !any_config_entry_matches_with_build_id(
            &config.package_unmask,
            &candidate_str,
            candidate.build_id.as_deref(),
            category,
            package,
        );
        if masked {
            return false;
        }
    }

    if !relax_license && !license_accepted(candidate, category, package, &candidate_str, config) {
        return false;
    }

    if !restrictions_accepted(candidate, category, package, &candidate_str, config) {
        return false;
    }

    // The `invalid` mask is never relaxed (Portage offers no autounmask
    // for it).
    if !invalid_dep_reasons(candidate, category, package, config).is_empty() {
        return false;
    }

    relax_keywords
        || keywords_accepted(KeywordsAcceptedArgs {
            keywords: &effective_keywords(
                config,
                &candidate_str,
                category,
                package,
                &candidate.keywords,
            ),
            candidate_str: &candidate_str,
            build_id: candidate.build_id.as_deref(),
            category,
            package,
            accept_keywords: &config.accept_keywords,
            package_accept_keywords: &config.package_accept_keywords,
        })
}

/// True iff `candidate` would be visible except for its own KEYWORDS.
/// Duplicates `is_visible`'s body rather than returning a reason enum
/// (only this one question is needed).
/// Portage: _get_masking_status (keywords-only slice)
pub(crate) fn keyword_masked_only(
    candidate: &Candidate,
    category: &str,
    package: &str,
    config: &portage_profile::Config,
) -> bool {
    if never_usable(candidate, config) {
        return false;
    }
    let candidate_str = candidate.match_str(category, package);

    // The mask check sees the candidate's binary build-id: an `=`+build-id
    // `package.mask` line masks only the equal instance (dep:2994-3008, S9).
    let masked = any_config_entry_matches_with_build_id(
        &config.package_mask,
        &candidate_str,
        candidate.build_id.as_deref(),
        category,
        package,
    ) && !any_config_entry_matches_with_build_id(
        &config.package_unmask,
        &candidate_str,
        candidate.build_id.as_deref(),
        category,
        package,
    );
    if masked {
        return false;
    }

    if !license_accepted(candidate, category, package, &candidate_str, config) {
        return false;
    }

    if !restrictions_accepted(candidate, category, package, &candidate_str, config) {
        return false;
    }

    if keywords_accepted(KeywordsAcceptedArgs {
        keywords: &effective_keywords(
            config,
            &candidate_str,
            category,
            package,
            &candidate.keywords,
        ),
        candidate_str: &candidate_str,
        build_id: candidate.build_id.as_deref(),
        category,
        package,
        accept_keywords: &config.accept_keywords,
        package_accept_keywords: &config.package_accept_keywords,
    }) {
        return false;
    }
    // "Masked by X alone" also requires the candidate not be `invalid`.
    invalid_dep_reasons(candidate, category, package, config).is_empty()
}

/// True iff `candidate` is masked by `package.mask` alone (every other
/// check passes). Only `--autounmask-keep-masks=n` unmasks (masks are
/// kept by default); the suggestion carries no source-file comments.
pub(crate) fn mask_masked_only(
    candidate: &Candidate,
    category: &str,
    package: &str,
    config: &portage_profile::Config,
) -> bool {
    if never_usable(candidate, config) {
        return false;
    }
    let candidate_str = candidate.match_str(category, package);
    // The mask check sees the candidate's binary build-id: an `=`+build-id
    // `package.mask` line masks only the equal instance (dep:2994-3008, S9).
    let masked = any_config_entry_matches_with_build_id(
        &config.package_mask,
        &candidate_str,
        candidate.build_id.as_deref(),
        category,
        package,
    ) && !any_config_entry_matches_with_build_id(
        &config.package_unmask,
        &candidate_str,
        candidate.build_id.as_deref(),
        category,
        package,
    );
    if !masked {
        return false;
    }
    if !keywords_accepted(KeywordsAcceptedArgs {
        keywords: &effective_keywords(
            config,
            &candidate_str,
            category,
            package,
            &candidate.keywords,
        ),
        candidate_str: &candidate_str,
        build_id: candidate.build_id.as_deref(),
        category,
        package,
        accept_keywords: &config.accept_keywords,
        package_accept_keywords: &config.package_accept_keywords,
    }) {
        return false;
    }
    if !license_accepted(candidate, category, package, &candidate_str, config) {
        return false;
    }
    if !restrictions_accepted(candidate, category, package, &candidate_str, config) {
        return false;
    }
    // "Masked by X alone" also requires the candidate not be `invalid`.
    invalid_dep_reasons(candidate, category, package, config).is_empty()
}

/// The best `--autounmask-keep-masks=n` candidate for
/// `category/package`, if any: the highest-versioned one masked by
/// `package.mask` alone.
pub(crate) fn suggested_mask_candidate(
    gate: CategoryGate<'_>,
    category: &str,
    package: &str,
    config: &portage_profile::Config,
) -> Option<String> {
    gate.repo_candidates(category, package)
        .ok()?
        .iter()
        .filter(|c| mask_masked_only(c, category, package, config))
        .max_by(|a, b| {
            vercmp_ordering(&a.version, &b.version).then(a.repo_priority.cmp(&b.repo_priority))
        })
        .map(|c| c.version.clone())
}

/// True iff `candidate` would be visible except for its own LICENSE
/// (the `license_masked_only` analogue of `keyword_masked_only`).
pub(crate) fn license_masked_only(
    candidate: &Candidate,
    category: &str,
    package: &str,
    config: &portage_profile::Config,
) -> bool {
    if never_usable(candidate, config) {
        return false;
    }
    let candidate_str = candidate.match_str(category, package);

    // The mask check sees the candidate's binary build-id: an `=`+build-id
    // `package.mask` line masks only the equal instance (dep:2994-3008, S9).
    let masked = any_config_entry_matches_with_build_id(
        &config.package_mask,
        &candidate_str,
        candidate.build_id.as_deref(),
        category,
        package,
    ) && !any_config_entry_matches_with_build_id(
        &config.package_unmask,
        &candidate_str,
        candidate.build_id.as_deref(),
        category,
        package,
    );
    if masked {
        return false;
    }

    if !keywords_accepted(KeywordsAcceptedArgs {
        keywords: &effective_keywords(
            config,
            &candidate_str,
            category,
            package,
            &candidate.keywords,
        ),
        candidate_str: &candidate_str,
        build_id: candidate.build_id.as_deref(),
        category,
        package,
        accept_keywords: &config.accept_keywords,
        package_accept_keywords: &config.package_accept_keywords,
    }) {
        return false;
    }

    if !restrictions_accepted(candidate, category, package, &candidate_str, config) {
        return false;
    }

    if license_accepted(candidate, category, package, &candidate_str, config) {
        return false;
    }
    // "Masked by X alone" also requires the candidate not be `invalid`.
    invalid_dep_reasons(candidate, category, package, config).is_empty()
}

/// The keyword `--autounmask` would suggest for `candidate`: its `~arch` when
/// that arch is accepted stable, `**` when no keyword of an accepted arch
/// exists, and `None` when it says `-arch`.
// Portage: getmaskingstatus.py, _getmaskingstatus (unmask_hint)
pub(crate) fn suggested_keyword(
    candidate: &Candidate,
    config: &portage_profile::Config,
) -> Option<String> {
    let accepted = |arch: &str| config.accept_keywords.iter().any(|a| a == arch);
    for keyword in &candidate.keywords {
        if keyword.strip_prefix('~').is_some_and(accepted) {
            return Some(keyword.clone());
        }
        if keyword.strip_prefix('-').is_some_and(accepted) {
            return None;
        }
    }
    Some("**".to_string())
}

/// The best `--autounmask` keyword suggestion for `category/package`,
/// if any: among the candidates masked by KEYWORDS alone, the
/// highest-versioned one (repo priority breaking ties) with its
/// `suggested_keyword`. Shared by the top-level and dependency
/// `NoVisibleCandidate` call sites.
pub(crate) fn suggested_keyword_candidate(
    gate: CategoryGate<'_>,
    category: &str,
    package: &str,
    config: &portage_profile::Config,
) -> Option<(String, String)> {
    let candidates = gate.repo_candidates(category, package).ok()?;
    candidates
        .iter()
        .filter(|c| keyword_masked_only(c, category, package, config))
        .filter_map(|c| suggested_keyword(c, config).map(|k| (c, k)))
        .max_by(|(a, _), (b, _)| {
            vercmp_ordering(&a.version, &b.version).then(a.repo_priority.cmp(&b.repo_priority))
        })
        .map(|(c, k)| (c.version.clone(), k))
}

/// The `--autounmask-license` analogue: among the candidates masked
/// by LICENSE alone, the highest-versioned one with its missing
/// licenses.
pub(crate) fn suggested_license_candidate(
    gate: CategoryGate<'_>,
    category: &str,
    package: &str,
    config: &portage_profile::Config,
) -> Option<(String, String)> {
    let candidates = gate.repo_candidates(category, package).ok()?;
    candidates
        .iter()
        .filter(|c| license_masked_only(c, category, package, config))
        .max_by(|a, b| {
            vercmp_ordering(&a.version, &b.version).then(a.repo_priority.cmp(&b.repo_priority))
        })
        .map(|c| {
            let cs = c.match_str(category, package);
            (
                c.version.clone(),
                missing_licenses(c, category, package, &cs, config)
                    .unwrap_or_default()
                    .join(" "),
            )
        })
}

/// True iff `candidate` is visible but the atom's use-deps don't match
/// its IUSE/effective-USE. A candidate also masked by KEYWORDS gets no
/// suggestion here (only a change that would actually fix it is
/// suggested).
/// Portage: --autounmask-use (candidate-side mechanism)
pub(crate) fn use_masked_only(
    candidate: &Candidate,
    category: &str,
    package: &str,
    use_deps: &[portage_dep::UseDep],
    config: &portage_profile::Config,
) -> bool {
    if !is_visible(candidate, category, package, config) {
        return false;
    }
    if use_deps.is_empty() {
        return false;
    }
    let Some((iuse, use_flags)) = candidate_iuse_and_use(candidate, category, package, config)
    else {
        return false;
    };
    !use_deps_satisfied_resolved(use_deps, &iuse, &use_flags, config)
}

/// Whether `candidate`'s resolved USE (the resolver's own `candidate_iuse_and_use`
/// plus `IUSE_EFFECTIVE`) satisfies `use_deps`; `true` when there are none.
/// Portage `dbapi._match_use` against a package's resolved USE
pub fn candidate_use_deps_satisfied(
    candidate: &Candidate,
    category: &str,
    package: &str,
    use_deps: &[portage_dep::UseDep],
    config: &portage_profile::Config,
) -> bool {
    if use_deps.is_empty() {
        return true;
    }
    let Some((iuse, use_flags)) = candidate_iuse_and_use(candidate, category, package, config)
    else {
        return false;
    };
    use_deps_satisfied_resolved(use_deps, &iuse, &use_flags, config)
}

/// The shared USE-dep predicate of [`candidate_use_deps_satisfied`] and
/// [`use_masked_only`]: resolved `USE` are the enabled flags, `IUSE` plus
/// `IUSE_EFFECTIVE` the valid ones.
fn use_deps_satisfied_resolved(
    use_deps: &[portage_dep::UseDep],
    iuse: &HashSet<String>,
    use_flags: &HashSet<String>,
    config: &portage_profile::Config,
) -> bool {
    portage_dep::use_deps_satisfied_union(use_deps, iuse, &[&config.iuse_effective], use_flags)
}

pub struct KeywordsAcceptedArgs<'a> {
    pub keywords: &'a [String],
    pub candidate_str: &'a str,
    /// The binary `BUILD_ID` (see [`EffectiveUseFlagsArgs::build_id`).
    pub build_id: Option<&'a str>,
    pub category: &'a str,
    pub package: &'a str,
    pub accept_keywords: &'a HashSet<String>,
    pub package_accept_keywords: &'a [(String, Vec<String>)],
}

/// A candidate's effective `KEYWORDS`: its own tokens minus `-*`, then
/// each matching profile-node `package.keywords` entry folded in order
/// (`-*` clears, `-tok` discards, else appends once). Callers pass the
/// result as the `keywords` of [`keywords_accepted`]/[`is_stable`]/the
/// mask reason, never the raw metadata.
/// Portage: KeywordsManager.getKeywords (stack_lists, incremental). The
/// match carries no build-id: Portage builds a build-less `_pkg_str`
/// there, so an `=`+build-id line matches nothing (the rule).
pub fn effective_keywords(
    config: &portage_profile::Config,
    candidate_str: &str,
    category: &str,
    package: &str,
    keywords: &[String],
) -> Vec<String> {
    let mut out: Vec<String> = keywords
        .iter()
        .filter(|k| k.as_str() != "-*")
        .cloned()
        .collect();
    for (_, tokens) in config_entries_matching(
        &config.package_keywords_profile,
        candidate_str,
        category,
        package,
    ) {
        for tok in tokens {
            if tok == "-*" {
                out.clear();
            } else if let Some(rest) = tok.strip_prefix('-') {
                out.retain(|k| k != rest);
            } else if !out.contains(tok) {
                out.push(tok.clone());
            }
        }
    }
    out
}

/// The keyword-matching half of `is_visible` (everything except the
/// mask check), factored out so `is_stable` can reuse it against an
/// artificially-unstabilized keyword list. Takes pre-extracted fields
/// rather than a whole `Config` so `effective_use_flags` can call
/// `is_stable` without one.
///
/// A `package.accept_keywords` entry folds `-token`/`-*` removals over
/// the combined list (global first, then matching entries in order),
/// so it can revoke a globally-granted keyword, not just add new ones;
/// `"**"` folds like any other token and still means unconditional
/// accept. A bare entry with no keyword list arrives already substituted
/// with the `~`-unstable form of every accepted keyword (see
/// `parse_package_accept_keywords_lines`, portage-profile).
///
/// `"*"`/`"~*"` in the accepted set mean "any stable/testing keyword";
/// each candidate keyword is checked for a direct match first, `-`
/// tokens never match and don't count toward either class.
/// Portage: KeywordsManager.getMissingKeywords/_getEgroups
pub fn keywords_accepted(args: KeywordsAcceptedArgs<'_>) -> bool {
    let KeywordsAcceptedArgs {
        keywords,
        candidate_str,
        build_id,
        category,
        package,
        accept_keywords,
        package_accept_keywords,
    } = args;
    let accepted = specificity_ordered_flags(
        package_accept_keywords,
        candidate_str,
        build_id,
        category,
        package,
        accept_keywords.clone(),
    );
    if accepted.contains("**") {
        return true;
    }

    // Per-keyword loop: a `-`-prefixed token never matches and counts
    // toward neither class; a direct match wins immediately.
    let mut has_stable = false;
    let mut has_testing = false;
    for k in keywords {
        if k.starts_with('-') {
            continue;
        }
        if accepted.contains(k) {
            return true;
        }
        if k.starts_with('~') {
            has_testing = true;
        } else {
            has_stable = true;
        }
    }
    (has_testing && accepted.contains("~*")) || (has_stable && accepted.contains("*"))
}

pub(crate) struct IsStableArgs<'a> {
    pub(crate) keywords: &'a [String],
    pub(crate) candidate_str: &'a str,
    /// The binary `BUILD_ID` (see [`EffectiveUseFlagsArgs::build_id`).
    pub(crate) build_id: Option<&'a str>,
    pub(crate) category: &'a str,
    pub(crate) package: &'a str,
    pub(crate) accept_keywords: &'a HashSet<String>,
    pub(crate) package_accept_keywords: &'a [(String, Vec<String>)],
}

/// Whether a candidate's KEYWORDS count as "stable" for the
/// `use.stable.mask`/`.force` purposes: stable iff replacing every
/// keyword with its `~`-unstable form would make it invisible (so
/// force/mask settings don't change on stabilization). Reuses
/// `keywords_accepted` against that unstabilized list.
/// Portage: KeywordsManager.isStable
pub(crate) fn is_stable(args: IsStableArgs<'_>) -> bool {
    let IsStableArgs {
        keywords,
        candidate_str,
        build_id,
        category,
        package,
        accept_keywords,
        package_accept_keywords,
    } = args;
    let unstable: Vec<String> = keywords
        .iter()
        .map(|k| {
            if k.starts_with('~') {
                k.clone()
            } else {
                format!("~{k}")
            }
        })
        .collect();
    !keywords_accepted(KeywordsAcceptedArgs {
        keywords: &unstable,
        candidate_str,
        build_id,
        category,
        package,
        accept_keywords,
        package_accept_keywords,
    })
}

pub(crate) fn vercmp_ordering(a: &str, b: &str) -> Ordering {
    match vercmp(a, b) {
        Some(n) if n > 0 => Ordering::Greater,
        Some(n) if n < 0 => Ordering::Less,
        _ => Ordering::Equal,
    }
}
