//! Effective USE and USE mask/force resolution.

use crate::*;

pub struct EffectiveUseFlagsArgs<'a> {
    pub config: &'a portage_profile::Config,
    pub iuse: &'a str,
    pub keywords: &'a [String],
    pub candidate_str: &'a str,
    /// The binary `BUILD_ID`, if the candidate is a binpkg instance: an
    /// `=`+build-id `package.use` line applies only to the equal build
    /// (Portage `_pkg_str` comparison, dep:2994-3008). `None`
    /// for ebuilds, which carry no build-id.
    pub build_id: Option<&'a str>,
    /// The candidate's EAPI: gates `MASKED_USE`.
    pub eapi: &'a str,
    /// Raw `MASKED_USE` metadata; ignored unless `eapi` supports it.
    pub masked_use: &'a str,
    pub category: &'a str,
    pub package: &'a str,
    /// Raw `RESTRICT` metadata; `test` (with `FEATURES=test`) is turned off
    /// at the `pkginternal` tier when tests are restricted.
    pub restrict: &'a str,
    /// Raw `PROPERTIES` metadata; `ALLOW_TEST=network`/`privileged` lift a
    /// `test_network`/`test_privileged` restriction.
    pub properties: &'a str,
}

/// One allocation per distinct flag set. Many candidates have equal
/// sets, and both memos keep theirs for the whole run.
fn shared(set: HashSet<String>) -> Rc<HashSet<String>> {
    use std::hash::{Hash, Hasher};
    thread_local! {
        static SETS: RefCell<HashMap<u64, Vec<Rc<HashSet<String>>>>> = RefCell::default();
    }
    // A sum of the flag hashes does not depend on iteration order.
    let key = set.iter().fold(set.len() as u64, |sum, flag| {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        flag.hash(&mut hasher);
        sum.wrapping_add(hasher.finish())
    });
    SETS.with(|sets| {
        let mut sets = sets.borrow_mut();
        let bucket = sets.entry(key).or_default();
        if let Some(hit) = bucket.iter().find(|candidate| ***candidate == set) {
            return Rc::clone(hit);
        }
        let rc = Rc::new(set);
        bucket.push(Rc::clone(&rc));
        rc
    })
}

/// The USE flags in effect for one package: one continuous incremental
/// walk over the modelled `USE_ORDER` layers, weakest first: `env.d`,
/// `repo`, `features`, `pkginternal` (IUSE `+`/`-` markers), `defaults`
/// (per profile level), `conf`, `pkg`, `env`, then `autounmask_use`.
///
/// Every layer replays ordered raw tokens, never a pre-flattened union,
/// so a later `-flag` cancels an earlier `+flag`. `_*` wildcards expand
/// against this candidate's IUSE afterwards; force/mask apply last,
/// per-level interleaved (see `resolved_use_mask_or_force`).
///
/// Only the candidate's identity (`iuse`, `keywords`, `candidate_str`,
/// `category`, `package`) and its raw `RESTRICT`/`PROPERTIES` metadata are
/// passed separately.
/// Portage: ebuild/config.py, regenerate over USE_ORDER
pub fn effective_use_flags(args: EffectiveUseFlagsArgs<'_>) -> Rc<HashSet<String>> {
    let EffectiveUseFlagsArgs {
        config,
        iuse,
        keywords,
        candidate_str,
        build_id,
        eapi,
        masked_use,
        category,
        package,
        restrict,
        properties,
    } = args;
    // Most callers cannot be affected by these two; out of the key, they do
    // not split the memo between callers that read them from different places.
    let restricts_test = restrict.split_whitespace().any(|token| token == "test");
    let (restrict, properties) = if restricts_test && features_name_test(config) {
        (restrict, properties)
    } else {
        ("", "")
    };
    // Memoised per (config USE context, candidate): the reference
    // workload calls this ~20k times for a few hundred distinct
    // candidates. Pure in its arguments; thread-local, lock-free.
    // `category`/`package`/`iuse`/`keywords` all join the key even
    // though `candidate_str` usually implies them (`--dynamic-deps=n`
    // can pass vdb-built metadata for a tree cpv). `build_id` joins too:
    // same-string binary instances differ only by build.
    type EufCache = HashMap<(u64, Option<String>, String), Rc<HashSet<String>>>;
    thread_local! {
        static EUF_CACHE: RefCell<EufCache> = RefCell::new(HashMap::new());
    }
    let key = {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        use_context_fingerprint(config).hash(&mut h);
        iuse.hash(&mut h);
        keywords.hash(&mut h);
        eapi.hash(&mut h);
        masked_use.hash(&mut h);
        restrict.hash(&mut h);
        properties.hash(&mut h);
        (
            h.finish(),
            build_id.map(str::to_string),
            candidate_str.to_string(),
        )
    };
    if let Some(hit) = EUF_CACHE.with(|c| c.borrow().get(&key).cloned()) {
        // The shared set, not a clone: callers only read (the per-call
        // clone was ~14 M `String` clones on a deep `emerge -pu`).
        return hit;
    }
    let result = shared(effective_use_flags_uncached(
        EffectiveUseFlagsUncachedArgs {
            config,
            iuse,
            keywords,
            candidate_str,
            build_id,
            eapi,
            masked_use,
            category,
            package,
            restrict,
            properties,
        },
    ));
    EUF_CACHE.with(|c| {
        c.borrow_mut().insert(key, Rc::clone(&result));
    });
    result
}

/// A content fingerprint of every `Config` field
/// [`effective_use_flags`] reads: the frozen `use_context_base` plus
/// the live `autounmask_use` (production), or the full content hash
/// (hand-built configs). A post-freeze mutation fails loudly in debug.
pub(crate) fn use_context_fingerprint(config: &portage_profile::Config) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    let base = match config.use_context_base {
        Some(base) => {
            debug_assert_eq!(
                base,
                portage_profile::use_context_base_fingerprint(config),
                "a USE-context field was mutated after resolve_config froze its digest"
            );
            base
        }
        None => portage_profile::use_context_base_fingerprint(config),
    };
    base.hash(&mut h);
    config.autounmask_use.hash(&mut h);
    h.finish()
}

/// Whether some `FEATURES` names `test`: the global value, a `package.env`
/// file or the calling environment. No package has tests on otherwise.
/// Asked for every candidate, so the last configuration's answer is kept.
fn features_name_test(config: &portage_profile::Config) -> bool {
    thread_local! {
        static LAST: std::cell::Cell<Option<(u64, bool)>> = const { std::cell::Cell::new(None) };
    }
    if let Some((base, answer)) = LAST.get()
        && config.use_context_base == Some(base)
    {
        return answer;
    }
    let names_test = |value: &str| value.split_whitespace().any(|token| token == "test");
    let answer = config.features_use.iter().any(|flag| flag == "test")
        || (config.package_env_vars.iter().flat_map(|(_, vars)| vars))
            .any(|(key, value)| key == "FEATURES" && names_test(value))
        || (config.pkgindex_env_raw.get("FEATURES")).is_some_and(|value| names_test(value));
    LAST.set(config.use_context_base.map(|base| (base, answer)));
    answer
}

/// The candidate's `features` USE tokens: global `FEATURES=test` folded
/// with matching `package.env` `FEATURES=` assignments, the calling
/// environment last. Only `test` is modelled, as in Portage.
// Portage: config.py, _grab_pkg_env; setcpv
fn candidate_features_use(config: &portage_profile::Config, candidate_str: &str) -> Vec<String> {
    if !features_name_test(config) {
        return Vec::new();
    }
    let mut flags: HashSet<String> = config.features_use.iter().cloned().collect();
    if !config.package_env_vars.is_empty() {
        for (atom, vars) in &config.package_env_vars {
            if !portage_dep::match_from_list(atom, &[candidate_str]).is_some_and(|m| !m.is_empty())
            {
                continue;
            }
            for (key, value) in vars {
                if key == "FEATURES" {
                    portage_profile::apply_incremental(value, &mut flags);
                }
            }
        }
        if let Some(calling) = config.pkgindex_env_raw.get("FEATURES") {
            portage_profile::apply_incremental(calling, &mut flags);
        }
    }
    flags.retain(|flag| flag == "test");
    flags.into_iter().collect()
}

/// Whether the evaluated `RESTRICT` forbids tests for this candidate,
/// honoring the `ALLOW_TEST` exceptions.
// Portage: config.py, setcpv (`restrict_test`)
fn test_restricted(
    config: &portage_profile::Config,
    iuse: &str,
    use_flags: &HashSet<String>,
    restrict: &str,
    properties: &str,
) -> bool {
    if restrict.trim().is_empty() {
        return false;
    }
    let valid = implicit_iuse_set(iuse, config);
    let uselist: HashSet<String> = use_flags
        .iter()
        .filter(|flag| valid.contains(*flag))
        .cloned()
        .collect();
    let reduce = |raw: &str| -> HashSet<String> {
        if raw.trim().is_empty() {
            return HashSet::new();
        }
        let tokens: Vec<String> = raw.split_whitespace().map(String::from).collect();
        portage_use_reduce::use_reduce_flat(
            &tokens,
            &uselist,
            portage_use_reduce::MatchMode::Normal,
        )
        .map(|flat| flat.into_iter().filter(|t| t != "||").collect())
        .unwrap_or_default()
    };
    if !reduce(restrict).contains("test") {
        return false;
    }
    let allow: HashSet<String> = config
        .other_vars
        .get("ALLOW_TEST")
        .map(|v| v.split_whitespace().map(String::from).collect())
        .unwrap_or_default();
    if allow.contains("all") {
        return false;
    }
    let props = reduce(properties);
    !(props.contains("test_network") && allow.contains("network")
        || props.contains("test_privileged") && allow.contains("privileged"))
}

pub(crate) struct EffectiveUseFlagsUncachedArgs<'a> {
    pub(crate) config: &'a portage_profile::Config,
    pub(crate) iuse: &'a str,
    pub(crate) keywords: &'a [String],
    pub(crate) candidate_str: &'a str,
    pub(crate) build_id: Option<&'a str>,
    pub(crate) eapi: &'a str,
    pub(crate) masked_use: &'a str,
    pub(crate) category: &'a str,
    pub(crate) package: &'a str,
    pub(crate) restrict: &'a str,
    pub(crate) properties: &'a str,
}

pub(crate) fn effective_use_flags_uncached(
    args: EffectiveUseFlagsUncachedArgs<'_>,
) -> HashSet<String> {
    let EffectiveUseFlagsUncachedArgs {
        config,
        iuse,
        keywords,
        candidate_str,
        build_id,
        eapi,
        masked_use,
        category,
        package,
        restrict,
        properties,
    } = args;
    // The per-package walk, weakest layer first (see the fn doc):
    // env.d -> repo -> features -> pkginternal -> defaults -> conf ->
    // pkg -> env, then autounmask_use and the force/mask step.
    let features_use = candidate_features_use(config, candidate_str);
    let iuse_defaults: String = iuse
        .split_whitespace()
        .filter(|tok| tok.starts_with('+') || tok.starts_with('-'))
        .collect::<Vec<_>>()
        .join(" ");
    let apply_matching = |flags: &mut HashSet<String>, entries: &[(String, Vec<String>)]| {
        let mut matching = config_entries_matching_with_build_id(
            entries,
            candidate_str,
            build_id,
            category,
            package,
        );
        matching.sort_by_cached_key(|(atom, _)| atom_specificity(atom));
        for (_, tokens) in matching {
            portage_profile::apply_use_incremental_iter(tokens, flags);
        }
    };
    let walk = |drop_test: bool| -> HashSet<String> {
        let mut use_flags: HashSet<String> = HashSet::new();

        // `env.d`: the lowest tier (see `Config::envd_use_tokens`).
        for token in &config.envd_use_tokens {
            portage_profile::apply_use_incremental(token, &mut use_flags);
        }

        // `repo`: `make.defaults` USE then `package.use`, before IUSE
        // defaults. An empty repo name applies to every package; a named
        // one only to that repo's candidates.
        let candidate_repo = candidate_str.rsplit_once("::").map_or("", |(_, r)| r);
        for (repo, tokens) in &config.repo_make_defaults_use {
            if repo.is_empty() || repo == candidate_repo {
                for token in tokens {
                    portage_profile::apply_use_incremental(token, &mut use_flags);
                }
            }
        }
        apply_matching(&mut use_flags, &config.package_use_repo);

        // `features`: only `test` is modelled; a masked `test` still
        // drops out in the force/mask step below.
        for token in &features_use {
            portage_profile::apply_use_incremental(token, &mut use_flags);
        }

        // `pkginternal`: only an explicit `+`/`-` marker contributes; a
        // markerless IUSE token is a deliberate no-op. `-test` from
        // `RESTRICT=test` sits in this tier, below `defaults`/`conf`/`pkg`.
        portage_profile::apply_use_incremental(&iuse_defaults, &mut use_flags);
        if drop_test {
            use_flags.remove("test");
        }

        // `defaults`: one profile level at a time (that level's
        // `make.defaults`, then its `package.use`); the flat tokens are the
        // hand-built-`Config` fallback.
        if config.profile_use_layers.is_empty() {
            for token in &config.use_tokens {
                portage_profile::apply_use_incremental(token, &mut use_flags);
            }
            apply_matching(&mut use_flags, &config.package_use);
        } else {
            for layer in &config.profile_use_layers {
                for token in &layer.make_defaults_use {
                    portage_profile::apply_use_incremental(token, &mut use_flags);
                }
                apply_matching(&mut use_flags, &layer.package_use);
            }
        }

        // `conf`: `make.conf` USE, then the USE_EXPAND-folded values.
        for token in &config.conf_use_tokens {
            portage_profile::apply_use_incremental(token, &mut use_flags);
        }

        // `pkg`: `package.env` USE first, then user `package.use` on top.
        apply_matching(&mut use_flags, &config.package_env_use);
        apply_matching(&mut use_flags, &config.package_use_user);

        // `env`: the process-environment `USE`, the strongest layer before
        // force/mask.
        for token in &config.env_use_tokens {
            portage_profile::apply_use_incremental(token, &mut use_flags);
        }

        // `autounmask_use`: the resolver's already-decided USE changes, as
        // the top tier (normally empty; see `Config::autounmask_use`).
        apply_matching(&mut use_flags, &config.autounmask_use);
        use_flags
    };
    let mut use_flags = walk(false);
    if !features_use.is_empty() && test_restricted(config, iuse, &use_flags, restrict, properties) {
        use_flags = walk(true);
    }

    // `_*` wildcards enable every `prefix_*` flag this candidate's
    // own IUSE declares; masked ones drop out below, and the `_*`
    // tokens themselves are stripped after expansion.
    let iuse_names: Vec<String> = iuse
        .split_whitespace()
        .map(|tok| tok.trim_start_matches(['+', '-']).to_string())
        .collect();
    let wildcard_prefixes: Vec<String> = use_flags
        .iter()
        .filter_map(|f| f.strip_suffix('*').map(|p| p.to_string()))
        .filter(|p| p.ends_with('_'))
        .collect();
    for pfx in &wildcard_prefixes {
        for name in &iuse_names {
            if name.starts_with(pfx) {
                use_flags.insert(name.clone());
            }
        }
    }

    let stable = is_stable(IsStableArgs {
        keywords: &effective_keywords(config, candidate_str, category, package, keywords),
        candidate_str,
        build_id,
        category,
        package,
        accept_keywords: &config.accept_keywords,
        package_accept_keywords: &config.package_accept_keywords,
    });

    // use.force/use.mask (+ `.stable.` variants when stable) as the
    // last step, each from its own per-level interleaved stack (see
    // `resolved_use_mask_or_force`). Uncached-build path only.
    for flag in resolved_use_mask_or_force(ResolvedUseMaskOrForceArgs {
        which: MaskOrForce::Force,
        config,
        candidate_str,
        build_id,
        category,
        package,
        stable,
    })
    .iter()
    {
        use_flags.insert(flag.clone());
    }
    for flag in resolved_use_mask_or_force(ResolvedUseMaskOrForceArgs {
        which: MaskOrForce::Mask,
        config,
        candidate_str,
        build_id,
        category,
        package,
        stable,
    })
    .iter()
    {
        use_flags.remove(flag);
    }
    // `MASKED_USE` applies after profile force/mask, against the configured
    // USE set; masked flags are disabled like profile-masked ones.
    // Portage: config.py, setcpv (`get_masked_use` / conditional_usemask)
    let masked_use = if md5_dict::eapi_has_masked_use(eapi) {
        masked_use
    } else {
        ""
    };
    if !masked_use.trim().is_empty() {
        let conditional_usemask =
            portage_use_reduce::get_masked_use(masked_use, &use_flags, None, false)
                .unwrap_or_else(|_| std::collections::BTreeSet::new());
        for flag in &conditional_usemask {
            use_flags.remove(flag);
        }
    }
    // The `_*` tokens themselves are stripped after expansion
    // (Portage drops them from `PORTAGE_USE`).
    use_flags.retain(|f| !f.ends_with("_*"));
    use_flags
}

/// Conditional `MASKED_USE` masks and reasons for one candidate under
/// `config`'s configured USE settings (Portage `config.setcpv()`'s
/// `conditional_usemask`/`masked_use_reasons`). An invalid expression is
/// ignored here, like Portage (`Package._validate_deps` masks the package).
pub(crate) struct MaskedUseDecision {
    pub conditional_usemask: HashSet<String>,
    pub reasons: portage_use_reduce::MaskedUseReasons,
}

pub(crate) struct MaskedUseDecisionArgs<'a> {
    pub config: &'a portage_profile::Config,
    pub iuse: &'a str,
    pub keywords: &'a [String],
    pub candidate_str: &'a str,
    pub build_id: Option<&'a str>,
    pub eapi: &'a str,
    pub masked_use: &'a str,
    pub category: &'a str,
    pub package: &'a str,
    pub restrict: &'a str,
    pub properties: &'a str,
}

/// The candidate's profile `use.mask` stack (profile/package/stable), used
/// to drop already-profile-masked flags from `MASKED_USE` reasons.
pub(crate) fn candidate_profile_mask(
    candidate: &Candidate,
    category: &str,
    package: &str,
    config: &portage_profile::Config,
) -> HashSet<String> {
    let candidate_str = candidate.match_str(category, package);
    let stable = is_stable(IsStableArgs {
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
    });
    resolved_use_mask_or_force(ResolvedUseMaskOrForceArgs {
        which: MaskOrForce::Mask,
        config,
        candidate_str: &candidate_str,
        build_id: candidate.build_id.as_deref(),
        category,
        package,
        stable,
    })
    .as_ref()
    .clone()
}

/// [`masked_use_decision`] for one candidate's own metadata and configured USE.
pub(crate) fn candidate_masked_use_decision(
    candidate: &Candidate,
    category: &str,
    package: &str,
    config: &portage_profile::Config,
) -> MaskedUseDecision {
    let candidate_str = candidate.match_str(category, package);
    masked_use_decision(MaskedUseDecisionArgs {
        config,
        iuse: &candidate.iuse,
        keywords: &candidate.keywords,
        candidate_str: &candidate_str,
        build_id: candidate.build_id.as_deref(),
        eapi: &candidate.eapi,
        masked_use: &candidate.masked_use,
        category,
        package,
        restrict: &candidate.restrict,
        properties: &candidate.properties,
    })
}

pub(crate) fn masked_use_decision(args: MaskedUseDecisionArgs<'_>) -> MaskedUseDecision {
    let MaskedUseDecisionArgs {
        config,
        iuse,
        keywords,
        candidate_str,
        build_id,
        eapi,
        masked_use,
        category,
        package,
        restrict,
        properties,
    } = args;
    if !md5_dict::eapi_has_masked_use(eapi) || masked_use.trim().is_empty() {
        return MaskedUseDecision {
            conditional_usemask: HashSet::new(),
            reasons: portage_use_reduce::MaskedUseReasons::default(),
        };
    }
    let pre_masked_use = effective_use_flags_uncached(EffectiveUseFlagsUncachedArgs {
        config,
        iuse,
        keywords,
        candidate_str,
        build_id,
        eapi: "",
        masked_use: "",
        category,
        package,
        restrict,
        properties,
    });
    let Ok(conditional_usemask) =
        portage_use_reduce::get_masked_use(masked_use, &pre_masked_use, None, false)
    else {
        return MaskedUseDecision {
            conditional_usemask: HashSet::new(),
            reasons: portage_use_reduce::MaskedUseReasons::default(),
        };
    };
    let conditional_usemask = conditional_usemask.into_iter().collect();
    let stable = is_stable(IsStableArgs {
        keywords: &effective_keywords(config, candidate_str, category, package, keywords),
        candidate_str,
        build_id,
        category,
        package,
        accept_keywords: &config.accept_keywords,
        package_accept_keywords: &config.package_accept_keywords,
    });
    let profile_mask = resolved_use_mask_or_force(ResolvedUseMaskOrForceArgs {
        which: MaskOrForce::Mask,
        config,
        candidate_str,
        build_id,
        category,
        package,
        stable,
    });
    let mut reasons = portage_use_reduce::get_masked_use_reasons(masked_use, &pre_masked_use);
    reasons.retain(|flag| !profile_mask.contains(flag));
    MaskedUseDecision {
        conditional_usemask,
        reasons,
    }
}

/// Folds matching `entries` onto `seed` with `package.use` incremental
/// semantics, least specific atom first so the more specific atom wins
/// whatever its line. Equal-specificity atoms keep file order, so a later
/// `-flag` cancels an earlier `flag`.
/// Portage: ordered_by_atom_specificity over _config/UseManager.py,
/// getUseMask/getUseForce/getPUSE.
#[allow(clippy::too_many_arguments)]
pub(crate) fn specificity_ordered_flags(
    entries: &[(String, Vec<String>)],
    candidate_str: &str,
    build_id: Option<&str>,
    category: &str,
    package: &str,
    mut seed: HashSet<String>,
) -> HashSet<String> {
    let mut matching =
        config_entries_matching_with_build_id(entries, candidate_str, build_id, category, package);
    matching.sort_by_cached_key(|(atom, _)| atom_specificity(atom));
    for (_, tokens) in matching {
        portage_profile::apply_incremental_iter(tokens, &mut seed);
    }
    seed
}

/// Whether `mask` (rather than `force`) sources are being resolved --
/// picks the file set inside `resolved_use_mask_or_force`.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum MaskOrForce {
    Mask,
    Force,
}

pub(crate) struct ResolvedUseMaskOrForceArgs<'a> {
    pub(crate) which: MaskOrForce,
    pub(crate) config: &'a portage_profile::Config,
    pub(crate) candidate_str: &'a str,
    /// The binary `BUILD_ID` (see [`EffectiveUseFlagsArgs::build_id`).
    pub(crate) build_id: Option<&'a str>,
    pub(crate) category: &'a str,
    pub(crate) package: &'a str,
    pub(crate) stable: bool,
}

/// The four (two when not stable) mask/force sources stacked
/// interleaved per profile level -- so a later level's global `-flag`
/// cancels an earlier level's `package.use.mask` entry. Per level:
/// global, global-stable (stable only), package, package-stable.
/// Portage: UseManager.getUseMask/getUseForce
pub(crate) fn resolved_use_mask_or_force(
    args: ResolvedUseMaskOrForceArgs<'_>,
) -> Rc<HashSet<String>> {
    let ResolvedUseMaskOrForceArgs {
        which,
        config,
        candidate_str,
        build_id,
        category,
        package,
        stable,
    } = args;
    // Memoised per (which, stable, USE context, candidate); the levels
    // are fixed at config resolution, so the walk result is stable.
    // Thread-local, lock-free. Same-string binary instances differ only
    // by build-id, so it joins the key.
    type RumfCache = HashMap<
        (
            MaskOrForce,
            bool,
            u64,
            Option<String>,
            String,
            String,
            String,
        ),
        Rc<HashSet<String>>,
    >;
    thread_local! {
        static RUMF_CACHE: RefCell<RumfCache> = RefCell::new(HashMap::new());
    }
    let key = (
        which,
        stable,
        use_context_fingerprint(config),
        build_id.map(str::to_string),
        candidate_str.to_string(),
        category.to_string(),
        package.to_string(),
    );
    if let Some(hit) = RUMF_CACHE.with(|c| c.borrow().get(&key).cloned()) {
        return hit;
    }
    let result = shared(resolved_use_mask_or_force_uncached(
        ResolvedUseMaskOrForceUncachedArgs {
            which,
            config,
            candidate_str,
            build_id,
            category,
            package,
            stable,
        },
    ));
    RUMF_CACHE.with(|c| {
        c.borrow_mut().insert(key, Rc::clone(&result));
    });
    result
}
pub(crate) struct ResolvedUseMaskOrForceUncachedArgs<'a> {
    pub(crate) which: MaskOrForce,
    pub(crate) config: &'a portage_profile::Config,
    pub(crate) candidate_str: &'a str,
    pub(crate) build_id: Option<&'a str>,
    pub(crate) category: &'a str,
    pub(crate) package: &'a str,
    pub(crate) stable: bool,
}

pub(crate) fn resolved_use_mask_or_force_uncached(
    args: ResolvedUseMaskOrForceUncachedArgs<'_>,
) -> HashSet<String> {
    let ResolvedUseMaskOrForceUncachedArgs {
        which,
        config,
        candidate_str,
        build_id,
        category,
        package,
        stable,
    } = args;
    let mut acc: HashSet<String> = HashSet::new();
    for level in &config.use_mask_force_levels {
        let (global, global_stable, pkg, pkg_stable) = match which {
            MaskOrForce::Mask => (
                &level.use_mask,
                &level.use_stable_mask,
                &level.package_use_mask,
                &level.package_use_stable_mask,
            ),
            MaskOrForce::Force => (
                &level.use_force,
                &level.use_stable_force,
                &level.package_use_force,
                &level.package_use_stable_force,
            ),
        };
        portage_profile::apply_incremental_iter(global, &mut acc);
        if stable {
            portage_profile::apply_incremental_iter(global_stable, &mut acc);
        }
        acc = specificity_ordered_flags(pkg, candidate_str, build_id, category, package, acc);
        if stable {
            acc = specificity_ordered_flags(
                pkg_stable,
                candidate_str,
                build_id,
                category,
                package,
                acc,
            );
        }
    }
    acc
}

pub struct ForcedOrMaskedFlagsArgs<'a> {
    pub iuse: &'a str,
    pub keywords: &'a [String],
    pub candidate_str: &'a str,
    /// The binary `BUILD_ID` (see [`EffectiveUseFlagsArgs::build_id`).
    pub build_id: Option<&'a str>,
    pub category: &'a str,
    pub package: &'a str,
    pub config: &'a portage_profile::Config,
}

/// This candidate's IUSE flags that are force-enabled or
/// mask-disabled (rendered wrapped in `( … )`, not user-controllable).
/// Portage: _display_use, forced_flags = pkg.use.force | pkg.use.mask
pub fn forced_or_masked_flags(args: ForcedOrMaskedFlagsArgs<'_>) -> HashSet<String> {
    let ForcedOrMaskedFlagsArgs {
        iuse,
        keywords,
        candidate_str,
        build_id,
        category,
        package,
        config,
    } = args;
    let iuse_names: HashSet<String> = iuse
        .split_whitespace()
        .map(|tok| tok.trim_start_matches(['+', '-']).to_string())
        .collect();
    let mut result = forced_or_masked_flags_unfiltered(
        keywords,
        candidate_str,
        build_id,
        category,
        package,
        config,
    );
    result.retain(|f| iuse_names.contains(f));
    result
}

/// The same force/mask stack without the IUSE intersection (for the
/// reinstall-for-flags path, which must also forgive a masked flag the
/// new ebuild dropped from IUSE).
/// Portage: lib/_emerge/depgraph.py, _reinstall_for_flags inputs
#[allow(clippy::too_many_arguments)]
pub(crate) fn forced_or_masked_flags_unfiltered(
    keywords: &[String],
    candidate_str: &str,
    build_id: Option<&str>,
    category: &str,
    package: &str,
    config: &portage_profile::Config,
) -> HashSet<String> {
    let stable = is_stable(IsStableArgs {
        keywords: &effective_keywords(config, candidate_str, category, package, keywords),
        candidate_str,
        build_id,
        category,
        package,
        accept_keywords: &config.accept_keywords,
        package_accept_keywords: &config.package_accept_keywords,
    });
    // Owned union of the two shared sets (both usually cache hits).
    let mut result = resolved_use_mask_or_force(ResolvedUseMaskOrForceArgs {
        which: MaskOrForce::Force,
        config,
        candidate_str,
        build_id,
        category,
        package,
        stable,
    })
    .as_ref()
    .clone();
    result.extend(
        resolved_use_mask_or_force(ResolvedUseMaskOrForceArgs {
            which: MaskOrForce::Mask,
            config,
            candidate_str,
            build_id,
            category,
            package,
            stable,
        })
        .iter()
        .cloned(),
    );
    result
}

/// The user `package.use` tokens matching one source-build candidate, in
/// Portage `getPUSE` order: ascending atom specificity (the most specific
/// atom's tokens last), file order within one specificity. The USE_EXPAND
/// shorthand is already expanded at parse time, `-` tokens stay verbatim,
/// and the `*/*` rows never reach the file (the resolver folds them into
/// global USE at parse time; a hand-built config that still carries one
/// is skipped the same way). No second matcher: this reuses
/// [`config_entries_matching_with_build_id`] like the effective-USE walk.
// Portage: _config/UseManager.py, getPUSE; package/ebuild/_config/helper.py, ordered_by_atom_specificity
pub fn user_package_use_tokens(
    config: &portage_profile::Config,
    candidate_str: &str,
    category: &str,
    package: &str,
) -> Vec<String> {
    let mut matching: Vec<&(String, Vec<String>)> = config_entries_matching_with_build_id(
        &config.package_use_user,
        candidate_str,
        None,
        category,
        package,
    );
    matching.retain(|(atom, _)| atom.as_str() != "*/*");
    matching.sort_by_cached_key(|(atom, _)| atom_specificity(atom));
    matching
        .into_iter()
        .flat_map(|(_, tokens)| tokens.iter().cloned())
        .collect()
}

pub use portage_dep::atom_specificity;
