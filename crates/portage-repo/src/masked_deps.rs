//! Masked-dependency reports.

use crate::*;

// NOTE: the long `resolve_pretend` design notes that lived here (the single-atom
// decision, `update`/`selective`/`is_top_level`/`excluded` semantics) now live in
// the notes file; `resolve_pretend` itself lives in `resolve/`.
/// Whether every atom in `atoms` currently has a satisfying candidate -- one input to the
/// `AltPreference` rank for picking a `"||"` group's alternative (the `Available` half).
/// A blocker atom is always satisfiable here, vacuously.
/// Deliberately the *early* half of `resolve_pretend`'s logic only: the `--update`/`--newuse`/
/// `--exclude`/reinstall refinements only matter once an alternative is chosen.
// Portage: dep_check.py, dep_zapdeps all_available
pub(crate) fn atom_currently_satisfiable(
    gate: CategoryGate<'_>,
    atom_str: &str,
    config: &portage_profile::Config,
    // The `'backtrack` loop's accumulated per-`cat/pkg` constraints for this atom's
    // package (a `!`-prefixed entry is a negative, a bare entry positive).
    // Empty `&[]` at every non-disjunctive call site -- a strict no-op.
    // Portage: backtracking's runtime_pkg_mask seen by dep_zapdeps.
    extra_constraints: &[String],
) -> bool {
    let Some(atom) = portage_dep::parse_atom(atom_str) else {
        return false;
    };
    if atom.blocker != portage_dep::Blocker::None {
        return true;
    }
    let Ok(candidates) = gate.repo_candidates(&atom.category, &atom.package) else {
        return false;
    };
    let visible: Vec<&Candidate> = candidates
        .iter()
        .filter(|c| is_visible(c, &atom.category, &atom.package, config))
        .collect();
    if visible.is_empty() {
        return false;
    }

    let candidate_strs: Vec<String> = visible
        .iter()
        .map(|c| c.match_str(&atom.category, &atom.package))
        .collect();
    let candidate_str_refs: Vec<&str> = candidate_strs.iter().map(String::as_str).collect();
    let Some(matched) = portage_dep::match_from_list(atom_str, &candidate_str_refs) else {
        return false;
    };
    // Apply the accumulated `runtime_pkg_mask` negatives/positives the
    // same way `resolve_pretend` filters its own `matched` list
    // (lib.rs ~7437) -- an alternative whose every satisfying candidate is
    // masked out counts as unsatisfiable, so the next `||` alternative
    // wins on the retry.
    let matched: Vec<&str> = if extra_constraints.is_empty() {
        matched
    } else {
        matched
            .into_iter()
            .filter(|m| {
                extra_constraints
                    .iter()
                    .all(|c| extra_constraint_admits(c, m))
            })
            .collect()
    };

    let Some(use_deps) = atom.use_deps.as_ref().filter(|d| !d.is_empty()) else {
        return !matched.is_empty();
    };
    let mut by_str: HashMap<&str, &Candidate> = HashMap::new();
    for (s, c) in candidate_str_refs.iter().zip(visible.iter()) {
        by_str.insert(*s, *c);
    }
    matched.into_iter().any(|m| {
        let Some(candidate) = by_str.get(m) else {
            return false;
        };
        let Some((iuse, use_flags)) =
            candidate_iuse_and_use(candidate, &atom.category, &atom.package, config)
        else {
            return false;
        };
        portage_dep::use_deps_satisfied_union(
            use_deps,
            &iuse,
            &[&config.iuse_effective],
            &use_flags,
        )
    })
}

/// Whether an atom whose `[use]` deps no candidate satisfies could be satisfied
/// by unmasking/unforcing a flag: which flags would have to change, checked
/// against the best candidate's `use.mask`/`use.force`. Evaluated per single
/// use-dep so default-marker/missing-IUSE semantics match exactly.
// Portage: Atom.violated_conditionals; dep_zapdeps all_use_unmasked
pub(crate) fn atom_all_use_unmasked(
    atom_str: &str,
    config: &portage_profile::Config,
    extra_constraints: &[String],
    gate: CategoryGate<'_>,
) -> bool {
    let Some(atom) = portage_dep::parse_atom(atom_str) else {
        return true;
    };
    if atom.blocker != portage_dep::Blocker::None {
        return true;
    }
    let Some(use_deps) = atom.use_deps.as_deref().filter(|d| !d.is_empty()) else {
        return true;
    };
    let Some((candidate_str, keywords, iuse, enabled, _slot, conditional_usemask)) =
        highest_available_candidate_ignoring_use(HighestAvailableCandidateIgnoringUseArgs {
            atom_str,
            category: &atom.category,
            package: &atom.package,
            config,
            extra_constraints,
            gate,
        })
    else {
        // Nothing to evaluate once the whole choice is `Unsatisfiable`.
        return true;
    };
    let eff_keywords = effective_keywords(
        config,
        &candidate_str,
        &atom.category,
        &atom.package,
        &keywords,
    );
    let stable = is_stable(IsStableArgs {
        keywords: &eff_keywords,
        candidate_str: &candidate_str,
        build_id: None,
        category: &atom.category,
        package: &atom.package,
        accept_keywords: &config.accept_keywords,
        package_accept_keywords: &config.package_accept_keywords,
    });
    let mask = resolved_use_mask_or_force(ResolvedUseMaskOrForceArgs {
        which: MaskOrForce::Mask,
        config,
        candidate_str: &candidate_str,
        build_id: None,
        category: &atom.category,
        package: &atom.package,
        stable,
    });
    let force = resolved_use_mask_or_force(ResolvedUseMaskOrForceArgs {
        which: MaskOrForce::Force,
        config,
        candidate_str: &candidate_str,
        build_id: None,
        category: &atom.category,
        package: &atom.package,
        stable,
    });
    let mut mask = mask.as_ref().clone();
    mask.extend(conditional_usemask.iter().cloned());
    let mask = mask;
    let mut violated_enabled = Vec::new();
    let mut violated_disabled = Vec::new();
    for ud in use_deps {
        // "Would *this* flag have to change" per-dep classification.
        if !portage_dep::use_deps_satisfied_union(
            std::slice::from_ref(ud),
            &iuse,
            &[&config.iuse_effective],
            &enabled,
        ) {
            match ud.op {
                portage_dep::UseDepOp::Enabled => violated_enabled.push(ud.flag.clone()),
                portage_dep::UseDepOp::Disabled => violated_disabled.push(ud.flag.clone()),
                // Conditional forms impose no candidate constraint in matching,
                // so they can never be "violated" here either.
                _ => {}
            }
        }
    }
    if violated_enabled.iter().any(|f| mask.contains(f)) {
        return false;
    }
    if violated_disabled
        .iter()
        .any(|f| force.contains(f) && !mask.contains(f))
    {
        return false;
    }
    true
}

/// The highest visible candidate matching an atom's `[...]`-stripped form, plus
/// its candidate string, IUSE, effective USE and slot -- the seeds of the
/// `use.mask`/`use.force` probe and the vdb slot check.
// Portage: dep_check.py, mydbapi_match_pkgs(atom.without_use)[-1]
pub(crate) type CandidateUseProbe = (
    String,
    Vec<String>,
    HashSet<String>,
    Rc<HashSet<String>>,
    String,
    HashSet<String>,
);

/// Arguments of [`highest_available_candidate_ignoring_use`].
pub(crate) struct HighestAvailableCandidateIgnoringUseArgs<'a> {
    pub(crate) atom_str: &'a str,
    pub(crate) category: &'a str,
    pub(crate) package: &'a str,
    pub(crate) config: &'a portage_profile::Config,
    pub(crate) extra_constraints: &'a [String],
    pub(crate) gate: CategoryGate<'a>,
}

/// `extra_constraints` is the same backtrack-loop filter
/// [`atom_currently_satisfiable`] applies, so once backtracking masks the
/// highest version this probes the highest *unmasked* one instead.
pub(crate) fn highest_available_candidate_ignoring_use(
    args: HighestAvailableCandidateIgnoringUseArgs<'_>,
) -> Option<CandidateUseProbe> {
    let HighestAvailableCandidateIgnoringUseArgs {
        atom_str,
        category,
        package,
        config,
        extra_constraints,
        gate,
    } = args;
    let stripped = portage_dep::without_use(atom_str);
    let Ok(candidates) = gate.repo_candidates(category, package) else {
        return None;
    };
    let visible: Vec<&Candidate> = candidates
        .iter()
        .filter(|c| is_visible(c, category, package, config))
        .collect();
    if visible.is_empty() {
        return None;
    }
    let candidate_strs: Vec<String> = visible
        .iter()
        .map(|c| c.match_str(category, package))
        .collect();
    let candidate_str_refs: Vec<&str> = candidate_strs.iter().map(String::as_str).collect();
    let matched = portage_dep::match_from_list(stripped, &candidate_str_refs)?;
    // Same backtrack-loop filter as `atom_currently_satisfiable`.
    let matched: Vec<&str> = if extra_constraints.is_empty() {
        matched
    } else {
        matched
            .into_iter()
            .filter(|m| {
                extra_constraints
                    .iter()
                    .all(|c| extra_constraint_admits(c, m))
            })
            .collect()
    };
    let mut by_str: HashMap<&str, &Candidate> = HashMap::new();
    for (s, c) in candidate_str_refs.iter().zip(visible.iter()) {
        by_str.insert(*s, *c);
    }
    // Matches arrive in repo/readdir order, so pick the highest version explicitly.
    let best = matched
        .iter()
        .filter_map(|m| by_str.get(m))
        .max_by(|a, b| vercmp_ordering(&a.version, &b.version))?;
    let (iuse, use_flags) = candidate_iuse_and_use(best, category, package, config)?;
    let best_str = best.match_str(category, package);
    let conditional_usemask =
        candidate_masked_use_decision(best, category, package, config).conditional_usemask;
    Some((
        best_str,
        best.keywords.clone(),
        iuse,
        use_flags,
        best.slot.clone(),
        conditional_usemask,
    ))
}

/// Human reason strings for a candidate that is *not* [`is_visible`] -- the
/// `(masked by: …)` text after each `- <cpv>` line. `package.mask`, the
/// `KEYWORDS` string and the `LICENSE` string match Portage verbatim;
/// `PROPERTIES`/`RESTRICT` render as the bare key name.
// Portage: getmaskingstatus._getmaskingstatus, _get_masking_status
pub(crate) fn candidate_masking_reasons(
    candidate: &Candidate,
    category: &str,
    package: &str,
    config: &portage_profile::Config,
) -> Vec<String> {
    // Portage checks the EAPI gate before every other mask and reports it
    // alone (`EAPI <eapi>`); nothing else about the candidate is read.
    // Portage: getmaskingstatus.py
    if !md5_dict::eapi_is_supported(&candidate.eapi) {
        return vec![format!("EAPI {}", candidate.eapi)];
    }
    let candidate_str = candidate.match_str(category, package);
    let mut reasons = Vec::new();

    if any_config_entry_matches_with_build_id(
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
    ) {
        reasons.push("package.mask".to_string());
    }

    if !license_accepted(candidate, category, package, &candidate_str, config) {
        let missing = missing_licenses(candidate, category, package, &candidate_str, config);
        reasons.push(if missing.is_empty() {
            "LICENSE".to_string()
        } else {
            format!("{} license(s)", missing.join(" "))
        });
    }

    if !metadata_key_accepted(MetadataKeyAcceptedArgs {
        value_str: &candidate.properties,
        candidate,
        category,
        package,
        candidate_str: &candidate_str,
        config,
        which: MetadataKey::Properties,
        global_accept: &config.accept_properties,
        package_accept: &config.package_properties,
    }) {
        reasons.push("PROPERTIES".to_string());
    }

    if !metadata_key_accepted(MetadataKeyAcceptedArgs {
        value_str: &candidate.restrict,
        candidate,
        category,
        package,
        candidate_str: &candidate_str,
        config,
        which: MetadataKey::Restrict,
        global_accept: &config.accept_restrict,
        package_accept: &config.package_accept_restrict,
    }) {
        reasons.push("RESTRICT".to_string());
    }

    // The reason reads the effective KEYWORDS (profile `package.keywords`
    // applied): a `-~amd64` removal reports `missing keyword`, not the
    // raw `~amd64 keyword`. Portage: getmaskingstatus.py
    let eff_keywords = effective_keywords(
        config,
        &candidate_str,
        category,
        package,
        &candidate.keywords,
    );
    if !keywords_accepted(KeywordsAcceptedArgs {
        keywords: &eff_keywords,
        candidate_str: &candidate_str,
        build_id: candidate.build_id.as_deref(),
        category,
        package,
        accept_keywords: &config.accept_keywords,
        package_accept_keywords: &config.package_accept_keywords,
    }) {
        // Portage stacks KEYWORDS incrementally first, which drops every
        // `-arch` token, so a `-arch` alone reads as `missing keyword`.
        let kmask = eff_keywords
            .iter()
            .find_map(|k| {
                k.strip_prefix('~')
                    .filter(|a| config.accept_keywords.contains(*a))
                    .map(|a| format!("~{a}"))
            })
            .unwrap_or_else(|| "missing".to_string());
        reasons.push(format!("{kmask} keyword"));
    }

    if !chost_accepted(config, &candidate.chost) {
        reasons.push(format!("CHOST: {}", candidate.chost));
    }

    // `invalid` reasons go last, after the masking-status ones.
    reasons.extend(invalid_dep_reasons(candidate, category, package, config));

    if reasons.is_empty() {
        reasons.push("masked".to_string());
    }
    reasons
}

/// One dependency atom's masked-only disclosure: the "All ebuilds that could
/// satisfy … have been masked" block for a *dependency*. Rendered in place of
/// the bare `!!! no visible ebuild for dependency` line, with the
/// `(dependency required by …)` chain and the docs footer.
// Portage: _show_unsatisfied_dep, depgraph.py
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MaskedDepReport {
    pub category: String,
    pub package: String,
    /// The requesting atom text (unevaluated, as queued).
    pub atom: String,
    /// `(cpv::repo, reasons)` descending version, cpv-deduped: the
    /// `- <cpv> (masked by: …)` lines the renderer prints.
    pub masked: Vec<(String, Vec<String>)>,
    /// `(node, type)` pairs, innermost parent first, up to the top-level
    /// argument(s). An installed intermediate renders its vdb repo with type
    /// `"installed"`; a binary parent renders `"binary"`. One chain per direct
    /// parent (Portage shows only its first abandon; portuale discloses all).
    // Portage: _get_dep_chain
    pub chain: Vec<(String, String)>,
    /// What [`show_masked_packages`] prints under each `masked` row, in the
    /// same order; empty when not looked up (rows only).
    pub notes: Vec<MaskedRowNotes>,
}

/// What Portage's `show_masked_packages` prints under one masked row: the
/// `package.mask` file and the comment above the matching entry, and the
/// path of each license the row still needs accepting.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MaskedRowNotes {
    pub mask_comment: Option<(PathBuf, Vec<String>)>,
    pub licenses: Vec<(String, PathBuf)>,
}

/// The notes of each row in `rows`, looked up in `pool` (the candidates the
/// rows were built from) by version and repo.
// Portage: depgraph.py, show_masked_packages (getmaskingreason, _getMissingLicenses, findLicensePath)
pub(crate) fn masked_row_notes(
    pool: &[Candidate],
    repos: &[RepoConfig],
    rows: &[(String, Vec<String>)],
    config: &portage_profile::Config,
) -> Vec<MaskedRowNotes> {
    rows.iter()
        .map(|(cpv, reasons)| {
            if reasons.iter().any(|r| r.starts_with("EAPI ")) {
                return MaskedRowNotes::default();
            }
            let (bare, repo) = cpv
                .split_once("::")
                .map_or((cpv.as_str(), None), |(b, r)| (b, Some(r)));
            let Some((category, package, version)) = split_cpv(bare) else {
                return MaskedRowNotes::default();
            };
            let Some(c) = pool
                .iter()
                .find(|c| c.version == version && repo.is_none_or(|r| r == c.repo_name))
            else {
                return MaskedRowNotes::default();
            };
            let mask_comment = reasons
                .iter()
                .any(|r| r == "package.mask")
                .then(|| visibility_provenance(c, &category, &package, config).mask_entry)
                .flatten()
                .and_then(|entry| portage_profile::masking_file_comment(config, &entry))
                .filter(|(_, comment)| !comment.is_empty());
            let cpv_str = c.match_str(&category, &package);
            let licenses = missing_licenses(c, &category, &package, &cpv_str, config)
                .into_iter()
                .filter_map(|l| find_license_path(repos, &l).map(|p| (l, p)))
                .collect();
            MaskedRowNotes {
                mask_comment,
                licenses,
            }
        })
        .collect()
}

/// Portage's `portdbapi.findLicensePath`: the first readable
/// `licenses/<name>` over the repos, highest priority first.
fn find_license_path(repos: &[RepoConfig], name: &str) -> Option<PathBuf> {
    let mut order: Vec<&RepoConfig> = repos.iter().collect();
    order.sort_by_key(|r| std::cmp::Reverse(r.priority));
    order
        .into_iter()
        .map(|r| r.location.join("licenses").join(name))
        .find(|p| p.is_file())
}

/// Portage's `show_masked_packages`: one `- <cpv> (masked by: …)` line per
/// row, each followed by its `package.mask` file and comment (once per
/// distinct comment) and the location of each missing license (once per
/// license). Every line ends in `\n`.
// Portage: depgraph.py, show_masked_packages
pub fn show_masked_packages(rows: &[(String, Vec<String>)], notes: &[MaskedRowNotes]) -> String {
    let mut out = String::new();
    let mut shown_comments: Vec<&Vec<String>> = Vec::new();
    let mut shown_licenses: Vec<&str> = Vec::new();
    let none = MaskedRowNotes::default();
    for (i, (cpv, reasons)) in rows.iter().enumerate() {
        out.push_str(&format!("- {cpv} (masked by: {})\n", reasons.join(", ")));
        let n = notes.get(i).unwrap_or(&none);
        if let Some((path, comment)) = &n.mask_comment
            && !shown_comments.contains(&comment)
        {
            out.push_str(&format!("{}:\n", path.display()));
            for line in comment {
                out.push_str(line);
                out.push('\n');
            }
            out.push('\n');
            shown_comments.push(comment);
        }
        for (name, path) in &n.licenses {
            if shown_licenses.contains(&name.as_str()) {
                continue;
            }
            out.push_str(&format!(
                "A copy of the '{name}' license is located at '{}'.\n\n",
                path.display()
            ));
            shown_licenses.push(name);
        }
    }
    out
}

/// The separate "no ebuilds built with USE flags to satisfy" disclosure for a
/// *dependency*'s `[use]`-unsatisfied atom: `Missing IUSE: …` rows (IUSE lacks
/// a required flag) or `Change USE: +… -…` rows (effective USE can't satisfy
/// the unconditional use-deps). Rendered instead of the bare no-visible line.
// Portage: _show_unsatisfied_dep
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UseUnsatDepReport {
    pub category: String,
    pub package: String,
    /// The requesting atom as queued, unevaluated, so a `[flag]` dep shows as written.
    pub atom: String,
    /// The `- <cpv>::<repo> (<reason>)` rows: the latest `Change USE:`-adjustable
    /// candidate only, else every `Missing IUSE:` candidate in descending order.
    /// Never empty (the report exists only when a row does).
    pub rows: Vec<(String, Vec<String>)>,
    /// Walked post-pass exactly like [`MaskedDepReport::chain`].
    pub chain: Vec<(String, String)>,
}

/// The plain-miss disclosure for a dependency `NoVisibleCandidate` that is
/// neither masked-only nor `[use]`-unsatisfied. Rendered instead of the bare
/// `!!! no visible ebuild for dependency "<cp>"` line.
// Portage: _show_unsatisfied_dep, "there are no ebuilds to satisfy"
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlainMissDepReport {
    pub category: String,
    pub package: String,
    /// The requesting atom as queued, unevaluated, so a `[flag=]` dep shows as written.
    pub atom: String,
    /// Walked post-pass exactly like [`MaskedDepReport::chain`].
    pub chain: Vec<(String, String)>,
    /// `--usepkgonly`: the miss reads `no binary packages to satisfy`.
    // Portage: _show_unsatisfied_dep, myopts --usepkgonly
    pub binary_only: bool,
}

/// The candidates an atom names by version, visibility and USE ignored. `None`
/// when the atom matches no ebuild at all by version, or when some matching
/// ebuild is actually visible (the `[use]`-mismatch path handles that instead).
// Portage: _show_unsatisfied_dep via db.match(atom.without_use)
pub(crate) fn masked_candidates_for_atom(
    gate: CategoryGate<'_>,
    atom_str: &str,
    config: &portage_profile::Config,
) -> Option<Vec<(String, Vec<String>)>> {
    let atom = portage_dep::parse_atom(atom_str)?;
    let candidates = gate.repo_candidates(&atom.category, &atom.package).ok()?;
    masked_rows_for_pool(&candidates, atom_str, &atom, config)
}

/// The version-matching-but-masked rows for an explicit candidate pool
/// (ebuilds above; the `--usepkgonly` binary pool below): `None` when the
/// pool has no match at all, or when some match is actually visible.
fn masked_rows_for_pool(
    candidates: &[Candidate],
    atom_str: &str,
    atom: &portage_dep::Atom,
    config: &portage_profile::Config,
) -> Option<Vec<(String, Vec<String>)>> {
    masked_rows_for_pool_inner(candidates, atom_str, atom, config, None)
}

/// The `--binpkg-respect-use`/`--newuse`/`--changed-use` gate for
/// [`all_binary_masked_report_with_respect_use`]: the same-version ebuild
/// pool selection compared against (`&[]` under `--usepkgonly`, where
/// selection saw no ebuilds — mirroring `resolve_pretend`'s empty pool),
/// plus the three flags gating selection's `retain`.
pub(crate) struct BinaryRespectUseGate<'a> {
    pub(crate) respect_use: bool,
    pub(crate) newuse: bool,
    pub(crate) changed_use: bool,
    /// `--binpkg-respect-user-patches` (default on): a visible binary whose
    /// recorded `USER_PATCHES` disagrees with the local patch set reports
    /// `user patches`, the `elif` after `changed deps`.
    pub(crate) user_patches: bool,
    pub(crate) ebuilds: &'a [Candidate],
    /// The `--binpkg-changed-deps` inputs selection's second `retain` read
    /// (`None` when `binpkg_changed_deps_active` is off, so a kept binary
    /// stays selectable here too).
    pub(crate) changed_deps: Option<BinaryChangedDepsGate<'a>>,
}

/// The `--binpkg-changed-deps` side of [`BinaryRespectUseGate`]: the same
/// `root`/`repos`/`with_bdeps` selection's `binary_deps_changed` check ran
/// with, so the report re-derives the identical rejection.
pub(crate) struct BinaryChangedDepsGate<'a> {
    pub(crate) root: &'a Path,
    pub(crate) with_bdeps: bool,
    pub(crate) gate: CategoryGate<'a>,
}

/// The `- <cpv>` text of a masked row: bare when EAPI-masked or the
/// repo is unknown, `::repo` otherwise (Portage's `show_masked_packages`
/// appends the repo only `if repo:`, and prints EAPI-masked rows bare).
// Portage: lib/_emerge/depgraph.py, show_masked_packages
fn output_cpv_for_masked_row(
    c: &Candidate,
    atom: &portage_dep::Atom,
    reasons: &[String],
) -> String {
    let repo_unknown = c.repo_name.is_empty() || c.repo_name == "__unknown__";
    let eapi_masked_binary =
        c.source == CandidateSource::Binary && reasons.iter().any(|r| r.starts_with("EAPI "));
    if eapi_masked_binary || repo_unknown {
        format!("{}/{}-{}", atom.category, atom.package, c.version)
    } else {
        format!(
            "{}/{}-{}::{}",
            atom.category, atom.package, c.version, c.repo_name
        )
    }
}

/// A version-matching binary that is [`is_visible`] but rejected by the
/// respect-use gate is Portage's `use flag configuration mismatch` mask —
/// a row, not a silent pool drop. Only when some other mask already fires
/// does that mask's own reason win (Portage checks the ignored-binaries
/// reasons only `elif ... not mreasons`). A visible binary the
/// `--binpkg-changed-deps` gate rejects reports `changed deps` next, the
/// `elif` after `respect_use` (depgraph.py:6655-6671).
// Portage: lib/_emerge/depgraph.py, _show_unsatisfied_dep
fn masked_rows_for_pool_inner(
    candidates: &[Candidate],
    atom_str: &str,
    atom: &portage_dep::Atom,
    config: &portage_profile::Config,
    use_gate: Option<&BinaryRespectUseGate<'_>>,
) -> Option<Vec<(String, Vec<String>)>> {
    // Version/slot filter, USE and visibility ignored. The match runs
    // per candidate (not per string): binpkg-multi-instance builds share
    // one string, and only the instance with the equal build-id may report
    // an `=`+build-id atom (dep:2994-3008, S9).
    let match_atom = portage_dep::parse_match_atom(atom_str)?;
    let mut masked: Vec<&Candidate> = candidates
        .iter()
        .filter(|c| {
            let s = c.match_str(&atom.category, &atom.package);
            portage_dep::match_atom_matches_candidate(&match_atom, &s, c.build_id.as_deref())
        })
        .collect();
    if masked.is_empty() {
        return None;
    }
    let respect_use_active = use_gate.is_some_and(|g| g.respect_use || g.newuse || g.changed_use);
    // Descending version.
    masked.sort_by(|a, b| vercmp_ordering(&b.version, &a.version));
    // Portage `masked_with_iuse`: when a masked match declares every
    // required flag, a visible match lacking one cannot silence the block.
    let required = required_use_flags(atom);
    let lacks_iuse = |c: &Candidate| {
        !declares_required_iuse(c, &atom.category, &atom.package, &required, config)
    };
    let masked_with_iuse = !required.is_empty()
        && masked
            .iter()
            .any(|c| !is_visible(c, &atom.category, &atom.package, config) && !lacks_iuse(c));

    let mut out: Vec<(String, Vec<String>)> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for c in masked {
        // A selectable match silences the report. Without a gate this is
        // exactly the old any-visible rule; with one, a gate-rejected
        // binary (USE mismatch, then stale baked deps) counts as masked
        // instead of selectable.
        if is_visible(c, &atom.category, &atom.package, config) {
            if masked_with_iuse && lacks_iuse(c) {
                continue;
            }
            let mismatched = respect_use_active
                && use_gate.is_some_and(|g| {
                    let ebuild_at_version = g
                        .ebuilds
                        .iter()
                        .find(|e| e.source == CandidateSource::Ebuild && e.version == c.version);
                    !binpkg_respect_use_ok(BinpkgRespectUseOkArgs {
                        candidate: c,
                        ebuild_at_version,
                        category: &atom.category,
                        package: &atom.package,
                        config,
                        newuse: g.newuse,
                        changed_use: g.changed_use,
                        respect_use: g.respect_use,
                        asked_use: &asked_use_tokens(atom),
                    })
                });
            if mismatched {
                let output_cpv = output_cpv_for_masked_row(
                    c,
                    atom,
                    &["use flag configuration mismatch".to_string()],
                );
                if seen.insert(output_cpv.clone()) {
                    out.push((
                        output_cpv,
                        vec!["use flag configuration mismatch".to_string()],
                    ));
                }
                continue;
            }
            // Portage's `elif ... changed_deps`: a visible binary selection
            // dropped for stale baked deps reports `changed deps`.
            let deps_changed = use_gate.is_some_and(|g| {
                g.changed_deps.as_ref().is_some_and(|d| {
                    binary_deps_changed(BinaryDepsChangedArgs {
                        root: d.root,
                        candidate: c,
                        category: &atom.category,
                        package: &atom.package,
                        with_bdeps: d.with_bdeps,
                        gate: d.gate,
                    })
                })
            });
            if deps_changed {
                let output_cpv = output_cpv_for_masked_row(c, atom, &["changed deps".to_string()]);
                if seen.insert(output_cpv.clone()) {
                    out.push((output_cpv, vec!["changed deps".to_string()]));
                }
                continue;
            }
            // Portage's `elif ... user_patches` (depgraph.py:6690-6695): a
            // visible binary the filter dropped for disagreeing with the
            // local patch set reports `user patches` next.
            let patches_mismatched = use_gate.is_some_and(|g| {
                g.user_patches
                    && c.source == CandidateSource::Binary
                    && !binary_user_patches_ok(c, &atom.category, &atom.package, config)
            });
            if patches_mismatched {
                let output_cpv = output_cpv_for_masked_row(c, atom, &["user patches".to_string()]);
                if seen.insert(output_cpv.clone()) {
                    out.push((output_cpv, vec!["user patches".to_string()]));
                }
                continue;
            }
            return None;
        }
        let reasons = candidate_masking_reasons(c, &atom.category, &atom.package, config);
        // Portage prints an EAPI-masked binary row bare (verified live on
        // 3.0.82.2: `- app-misc/t348-d-good-1 (masked by: EAPI 99)` even
        // with `REPO: t348` in the stanza, while a keyword-masked twin
        // prints `::t348`), and omits `::repo` whenever the row's repo is
        // unknown (`show_masked_packages` appends it only `if repo:`).
        let output_cpv = output_cpv_for_masked_row(c, atom, &reasons);
        if !seen.insert(output_cpv.clone()) {
            continue;
        }
        out.push((output_cpv, reasons));
    }
    Some(out)
}

/// The top-level "all masked" block. `set_member_of` names the set
/// argument this atom was expanded from, if any: Portage discloses set
/// members with a `(dependency required by …)` line, while a direct
/// top-level atom reports no chain.
pub(crate) fn all_masked_report(
    gate: CategoryGate<'_>,
    atom_str: &str,
    config: &portage_profile::Config,
    xinfo: &str,
    set_member_of: Option<&str>,
) -> Option<String> {
    // The header/footer live here; the masked list is shared with the
    // dependency disclosure.
    let masked = masked_candidates_for_atom(gate, atom_str, config)?;
    let atom = portage_dep::parse_atom(atom_str)?;
    let pool = gate.repo_candidates(&atom.category, &atom.package).ok()?;
    let notes = masked_row_notes(&pool, gate.repos, &masked, config);
    render_all_masked_block(xinfo, masked, &notes, set_member_of, false)
}

/// Binary-only twin of [`all_masked_report`] for `--usepkgonly`, where
/// ebuilds are ineligible rather than masked: when every version-matching
/// binary is masked, the block lists the binary rows (Portage's
/// `_show_unsatisfied_dep` over the binary pool). `None` when no binary
/// matches by version, or when some match is actually visible (then the
/// resolve proceeds, or the ebuild-side paths below report).
// Portage: S0 cell `F-binary-rewritten` (`emerge -pv --usepkgonly=y
// app-misc/t341-good` against the rewritten `RDEPEND`).
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn all_binary_masked_report(
    binaries: &[Candidate],
    atom_str: &str,
    config: &portage_profile::Config,
    xinfo: &str,
) -> Option<String> {
    all_binary_masked_report_with_respect_use(AllBinaryMaskedReportArgs {
        binaries,
        atom_str,
        config,
        xinfo,
        gate: BinaryRespectUseGate {
            respect_use: false,
            newuse: false,
            changed_use: false,
            user_patches: false,
            ebuilds: &[],
            changed_deps: None,
        },
        binary_header: true,
    })
}

/// [`all_binary_masked_report`] with the respect-use gate threaded through:
/// a binary selection rejected for its USE still reports
/// `use flag configuration mismatch` instead of vanishing into the plain
/// `no binary packages` miss, and one rejected for stale baked deps reports
/// `changed deps` next (Portage's `elif` order). The installable set is
/// unchanged — this only widens what the masked builder sees, mirroring
/// Portage's `ignored_binaries[respect_use]`/`[changed_deps]` reasons in
/// `_show_unsatisfied_dep`.
// Portage: lib/_emerge/depgraph.py
/// The values [`all_binary_masked_report_with_respect_use`] reads from its caller.
pub(crate) struct AllBinaryMaskedReportArgs<'a> {
    pub(crate) binaries: &'a [Candidate],
    pub(crate) atom_str: &'a str,
    pub(crate) config: &'a portage_profile::Config,
    pub(crate) xinfo: &'a str,
    pub(crate) gate: BinaryRespectUseGate<'a>,
    /// `--usepkgonly` mode: the binary pool aborts with the `binary
    /// packages` header; under `--getbinpkg` alone the
    /// ebuild header stands.
    pub(crate) binary_header: bool,
}

pub(crate) fn all_binary_masked_report_with_respect_use(
    args: AllBinaryMaskedReportArgs<'_>,
) -> Option<String> {
    let AllBinaryMaskedReportArgs {
        binaries,
        atom_str,
        config,
        xinfo,
        gate,
        binary_header,
    } = args;
    let atom = portage_dep::parse_atom(atom_str)?;
    let masked = masked_rows_for_pool_inner(binaries, atom_str, &atom, config, Some(&gate))?;
    let repos = gate.changed_deps.as_ref().map_or(&[][..], |g| g.gate.repos);
    let notes = masked_row_notes(binaries, repos, &masked, config);
    render_all_masked_block(xinfo, masked, &notes, None, binary_header)
}

/// The values [`binary_masked_rows_for_atom`] reads from its caller.
pub(crate) struct BinaryMaskedRowsArgs<'a> {
    pub(crate) binaries: &'a [Candidate],
    pub(crate) atom_str: &'a str,
    pub(crate) config: &'a portage_profile::Config,
    pub(crate) gate: BinaryRespectUseGate<'a>,
}

/// The version-matching-but-masked rows for one binary pool: `None` when the
/// pool has no match at all, or when some match is fully selectable (then
/// selection took it — the miss came from elsewhere). The dependency
/// disclosure merges these into the ebuild rows.
pub(crate) fn binary_masked_rows_for_atom(
    args: BinaryMaskedRowsArgs<'_>,
) -> Option<Vec<(String, Vec<String>)>> {
    let BinaryMaskedRowsArgs {
        binaries,
        atom_str,
        config,
        gate,
    } = args;
    let atom = portage_dep::parse_atom(atom_str)?;
    masked_rows_for_pool_inner(binaries, atom_str, &atom, config, Some(&gate))
}

/// Merge binary masked rows into ebuild ones, cpv-deduped like Portage's
/// `show_masked_packages` (`shown_cpvs`): ebuild rows first, a binary twin
/// of a listed row dropped, any other-repo binary row appended.
// Portage: lib/_emerge/depgraph.py, show_masked_packages
pub(crate) fn merge_masked_rows(
    mut masked: Vec<(String, Vec<String>)>,
    binaries: Vec<(String, Vec<String>)>,
) -> Vec<(String, Vec<String>)> {
    for (cpv, reasons) in binaries {
        if !masked.iter().any(|(listed, _)| *listed == cpv) {
            masked.push((cpv, reasons));
        }
    }
    masked
}

/// The values [`masked_rows_for_dep`] reads from its caller.
pub(crate) struct MaskedRowsForDepArgs<'a> {
    pub(crate) root: &'a Path,
    pub(crate) local_binpkg: &'a BinaryIndex,
    pub(crate) binrepos: &'a [portage_profile::BinRepo],
    pub(crate) usepkg: bool,
    pub(crate) usepkgonly: bool,
    pub(crate) getbinpkg: bool,
    pub(crate) binpkg_respect_use: bool,
    pub(crate) binpkg_respect_user_patches: bool,
    pub(crate) newuse: bool,
    pub(crate) changed_use: bool,
    pub(crate) with_bdeps: bool,
    pub(crate) category: &'a str,
    pub(crate) package: &'a str,
    pub(crate) atom_str: &'a str,
    pub(crate) config: &'a portage_profile::Config,
    pub(crate) gate: CategoryGate<'a>,
}

/// The version-matching masked rows for a dependency atom across the ebuild
/// pool and every binary pool selection consulted (local under
/// `--usepkg`/`--usepkgonly`, remote under `--getbinpkg`), merged
/// ebuild-first. Empty when no pool version-matches, or a binary is fully
/// selectable. Both gates mirror selection's `retain`s exactly
/// (`binpkg_respect_use_ok` with the same-version ebuild pool selection saw
/// — `&[]` under `--usepkgonly`/a dropped ebuild db — and
/// `binary_deps_changed` under `binpkg_changed_deps_active`).
// Portage: lib/_emerge/depgraph.py, _show_unsatisfied_dep
pub(crate) fn masked_rows_for_dep(args: MaskedRowsForDepArgs<'_>) -> Vec<(String, Vec<String>)> {
    let MaskedRowsForDepArgs {
        root,
        local_binpkg,
        binrepos,
        usepkg,
        usepkgonly,
        getbinpkg,
        binpkg_respect_use,
        binpkg_respect_user_patches,
        newuse,
        changed_use,
        with_bdeps,
        category,
        package,
        atom_str,
        config,
        gate,
    } = args;
    let mut merged = masked_candidates_for_atom(gate, atom_str, config).unwrap_or_default();
    if !(usepkg || usepkgonly) && !getbinpkg {
        return merged;
    }
    let ebuilds: Vec<Candidate> = if usepkgonly {
        Vec::new()
    } else {
        gate.repo_candidates(category, package)
            .map(|c| c.to_vec())
            .unwrap_or_default()
    };
    let changed_deps = binpkg_changed_deps_active(usepkgonly).then_some(BinaryChangedDepsGate {
        root,
        with_bdeps,
        gate,
    });
    let mut binaries = if usepkg || usepkgonly {
        list_binary_candidates(local_binpkg, category, package)
    } else {
        Vec::new()
    };
    if getbinpkg {
        binaries.extend(list_remote_binary_candidates(
            binrepos,
            root,
            local_binpkg,
            category,
            package,
        ));
    }
    if let Some(rows) = binary_masked_rows_for_atom(BinaryMaskedRowsArgs {
        binaries: &binaries,
        atom_str,
        config,
        gate: BinaryRespectUseGate {
            respect_use: binpkg_respect_use,
            newuse,
            changed_use,
            user_patches: binpkg_respect_user_patches,
            ebuilds: &ebuilds,
            changed_deps,
        },
    }) {
        merged = merge_masked_rows(merged, rows);
    }
    merged
}

/// The `--usepkg-exclude`/`--usepkg-include` drop of the only binaries that match the
/// atom: the block lists each dropped binary with the option that dropped it as its
/// mask reason. `None` when no version-matching binary was dropped.
// Portage: lib/_emerge/depgraph.py, _show_unsatisfied_dep (usepkg-exclude/include `break`)
pub(crate) fn usepkg_dropped_binary_report(
    binaries: &[Candidate],
    atom_str: &str,
    xinfo: &str,
    filters: (&[String], &[String]),
    usepkgonly: bool,
) -> Option<String> {
    let atom = portage_dep::parse_atom(atom_str)?;
    let match_atom = portage_dep::parse_match_atom(atom_str)?;
    let kept = filter_usepkg_exclude_include(
        binaries.to_vec(),
        &atom.category,
        &atom.package,
        filters.0,
        filters.1,
    );
    let mut dropped: Vec<&Candidate> = binaries
        .iter()
        .filter(|c| {
            !kept
                .iter()
                .any(|k| k.version == c.version && k.build_id == c.build_id)
        })
        .filter(|c| {
            let s = c.match_str(&atom.category, &atom.package);
            portage_dep::match_atom_matches_candidate(&match_atom, &s, c.build_id.as_deref())
        })
        .collect();
    if dropped.is_empty() {
        return None;
    }
    dropped.sort_by(|a, b| vercmp_ordering(&b.version, &a.version));
    let rows = dropped
        .into_iter()
        .map(|c| {
            let candidate_str = c.match_str(&atom.category, &atom.package);
            let excluded = filters
                .0
                .iter()
                .any(|ex| matches_cli_option_atom(ex, &candidate_str));
            let reason = if excluded {
                "--usepkg-exclude"
            } else {
                "--usepkg-include"
            };
            let reasons = vec![reason.to_string()];
            (output_cpv_for_masked_row(c, &atom, &reasons), reasons)
        })
        .collect();
    render_all_masked_block(xinfo, rows, &[], None, usepkgonly)
}

fn render_all_masked_block(
    xinfo: &str,
    masked: Vec<(String, Vec<String>)>,
    notes: &[MaskedRowNotes],
    set_member_of: Option<&str>,
    binary: bool,
) -> Option<String> {
    // Portage prints the upgrade paragraph whenever any listed row is
    // EAPI-masked (`show_masked_packages` returns `have_eapi_mask`, and
    // the caller wraps `portage.const.EAPI` — `9` here — at 75 columns;
    // the two lines below are that wrap, byte for byte).
    // Portage: _emerge/depgraph.py, show_masked_packages
    let have_eapi_mask = masked
        .iter()
        .any(|(_, reasons)| reasons.iter().any(|r| r.starts_with("EAPI ")));
    // Under `--usepkgonly` the binary pool aborts with its own header
    // (`All binary packages that could satisfy`). Portage: depgraph.py, _show_unsatisfied_dep
    let what = if binary { "binary packages" } else { "ebuilds" };
    let mut out = format!(
        "\n!!! All {what} that could satisfy {xinfo}{} have been masked.\n\
         !!! One of the following masked packages is required to complete your request:\n",
        crate::display_root_suffix()
    );
    out.push_str(&show_masked_packages(&masked, notes));
    if have_eapi_mask {
        out.push_str(eapi_mask_upgrade_notice());
    }
    // A set member discloses the set that pulled it in; a direct
    // top-level atom reports no chain. Portage: depgraph.py,
    // _show_unsatisfied_dep (the `atom_arg` dep-chain walk ends at the
    // set for `SetArg` members).
    // A set path (`@world @selected`) adds the nested set as a `[set]` row.
    if let Some(path) = set_member_of {
        out.push('\n');
        let sets: Vec<&str> = path.split(' ').collect();
        for (i, set) in sets.iter().enumerate().rev() {
            let ty = if i == 0 { "argument" } else { "set" };
            out.push_str(&format!("(dependency required by \"{set}\" [{ty}])\n"));
        }
    } else {
        out.push('\n');
    }
    out.push_str(
        "For more information, see the MASKED PACKAGES section in the emerge\n\
         man page or refer to the Gentoo Handbook.\n",
    );
    Some(out)
}

/// Whether `msg` is the top-level "all masked" abort block built by
/// [`all_masked_report`]/[`all_binary_masked_report`]: the only resolver
/// `Err` raised after resolution started, so the only one whose exit path
/// prints the resolution notice (351-ABORT). The dependency-path masked
/// disclosures share the sentence but never travel as `Err`.
pub fn is_all_masked_abort_report(msg: &str) -> bool {
    // The `--usepkgonly` user-patches abort prepends the ignored-binaries
    // block ahead of the header, so the header is matched
    // at a line start rather than at the message start.
    msg.lines().any(|line| {
        line.starts_with("!!! All ebuilds that could satisfy")
            || line.starts_with("!!! All binary packages that could satisfy")
    })
}

/// Portage's EAPI-masked upgrade paragraph (the leading blank line
/// included): printed after the masked rows whenever any of them is
/// EAPI-masked, before the `MASKED PACKAGES` footer. Shared by the
/// top-level block above and the dependency-path masked disclosures.
/// Portage: _emerge/depgraph.py, _show_unsatisfied_dep (`have_eapi_mask`)
pub fn eapi_mask_upgrade_notice() -> &'static str {
    "\nThe current version of portage supports EAPI '9'. You must upgrade to a\n\
     newer version of portage before EAPI masked packages can be installed.\n"
}
