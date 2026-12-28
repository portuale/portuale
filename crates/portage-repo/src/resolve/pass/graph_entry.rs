//! Add the chosen candidate to the graph, with its autounmask suggestions.

use crate::resolve::pass::*;
use portage_profile::Config;

/// What [`push_graph_entry`] hands back to its caller.
pub(crate) struct PushGraphEntryOut {
    pub(crate) entry_idx: usize,
    pub(crate) candidate_source: CandidateSource,
    pub(crate) candidate_remote: bool,
    pub(crate) already_installed_outcome: bool,
    pub(crate) candidate_str: String,
}

/// The values [`push_graph_entry`] reads from its caller.
pub(crate) struct PushGraphEntryArgs<'a> {
    pub(crate) state: &'a mut PassState,
    pub(crate) slot_key: &'a (String, String, String, bool),
    pub(crate) key: &'a (String, String),
    pub(crate) slot: &'a str,
    pub(crate) depth: u32,
    pub(crate) resolved: &'a Candidate,
    pub(crate) config: &'a Config,
    pub(crate) version: &'a str,
    pub(crate) sub_slot: &'a str,
    pub(crate) repo_name: &'a str,
    pub(crate) bp: &'a BacktrackParams,
    pub(crate) ctx: &'a ResolveCtx<'a>,
    pub(crate) outcome: PretendOutcome,
    pub(crate) item_targets_running_root: bool,
}

/// The values [`visibility_changes`] reads from its caller.
pub(crate) struct VisibilityChangesArgs<'a> {
    pub(crate) resolved: &'a Candidate,
    pub(crate) category: &'a str,
    pub(crate) package: &'a str,
    pub(crate) version: &'a str,
    /// `cat/pkg-ver:slot/sub::repo` spelling of `resolved`.
    pub(crate) cpv_str: &'a str,
    pub(crate) config: &'a Config,
    pub(crate) mask_entry: &'a VisibilityProvenance,
    pub(crate) suggest_keywords: bool,
    pub(crate) suggest_license: bool,
    pub(crate) suggest_masks: bool,
    /// Every candidate of the cp, loaded only when a licence change needs the
    /// `>=` / `:slot` / `=` atom form.
    pub(crate) all_candidates: &'a dyn Fn() -> std::sync::Arc<Vec<Candidate>>,
}

/// The keyword, licence and `package.mask` changes a candidate accepted
/// over its visibility needs; each is `None` when its gate is off or the
/// candidate needs nothing of that kind.
#[derive(Default)]
pub(crate) struct VisibilityChanges {
    pub(crate) keyword: Option<AutounmaskChange>,
    pub(crate) license: Option<AutounmaskChange>,
    pub(crate) mask: Option<AutounmaskChange>,
}

/// Shared by the default walk ([`push_graph_entry`]) and the solver bridge, so
/// both name the same changes for the same chosen candidate. The gate is
/// per-category, so a multi-masked candidate still records every part.
// Portage: depgraph.py, _display_autounmask (unstable_keyword_msg, license_msg, p_mask_change_msg)
pub(crate) fn visibility_changes(args: VisibilityChangesArgs<'_>) -> VisibilityChanges {
    let VisibilityChangesArgs {
        resolved,
        category,
        package,
        version,
        cpv_str,
        config,
        mask_entry,
        suggest_keywords,
        suggest_license,
        suggest_masks,
        all_candidates,
    } = args;
    let mut out = VisibilityChanges::default();
    if suggest_keywords
        && !keywords_accepted(KeywordsAcceptedArgs {
            keywords: &effective_keywords(config, cpv_str, category, package, &resolved.keywords),
            candidate_str: cpv_str,
            build_id: resolved.build_id.as_deref(),
            category,
            package,
            accept_keywords: &config.accept_keywords,
            package_accept_keywords: &config.package_accept_keywords,
        })
        && let Some(kw) = suggested_keyword(resolved, config)
    {
        out.keyword = Some(AutounmaskChange {
            atom: format!("={category}/{package}-{version}"),
            token: kw,
            dep_chain: Vec::new(),
            trigger: None,
            mask_entry: None,
        });
    }
    if suggest_license {
        let missing =
            missing_licenses(resolved, category, package, cpv_str, config).unwrap_or_default();
        if !missing.is_empty() {
            let all = all_candidates();
            out.license = Some(AutounmaskChange {
                atom: check_if_latest_atom_form(CheckIfLatestAtomFormArgs {
                    resolved,
                    all_candidates: &all,
                    category,
                    package,
                    config,
                    check_visibility: false,
                }),
                token: missing.join(" "),
                dep_chain: Vec::new(),
                trigger: None,
                mask_entry: None,
            });
        }
    }
    if suggest_masks && mask_entry.mask_entry.is_some() && mask_entry.unmask_entry.is_none() {
        out.mask = Some(AutounmaskChange {
            atom: format!("={category}/{package}-{version}"),
            token: String::new(),
            dep_chain: Vec::new(),
            trigger: None,
            mask_entry: mask_entry.mask_entry.clone(),
        });
    }
    out
}

/// Arguments of [`replaced_installed`].
pub(crate) struct ReplacedInstalledArgs<'a> {
    /// The root the entry is merged into.
    pub(crate) root: &'a Path,
    pub(crate) key: &'a (String, String),
    pub(crate) outcome: &'a PretendOutcome,
    pub(crate) slot: &'a str,
    pub(crate) sub_slot: &'a str,
    pub(crate) repo_name: &'a str,
}

/// What an entry finds installed in its own root.
#[derive(Default)]
pub(crate) struct ReplacedInstalled {
    /// A `New` entry whose package is installed in some other slot.
    pub(crate) new_slot: bool,
    /// The installed versions shown beside the entry, by version: in its slot
    /// for an upgrade or downgrade, in every slot for a new slot, the same
    /// version when a reinstall moves its slot, sub-slot or repository.
    pub(crate) oldbest: Vec<InstalledRef>,
}

/// What the entry finds installed in the root it is merged into.
// Portage: resolver/output.py, _get_installed_best
pub(crate) fn replaced_installed(args: ReplacedInstalledArgs<'_>) -> ReplacedInstalled {
    let ReplacedInstalledArgs {
        root,
        key,
        outcome,
        slot,
        sub_slot,
        repo_name,
    } = args;
    let mut oldbest = installed_refs(root, &key.0, &key.1);
    match outcome {
        PretendOutcome::New { .. } => {}
        PretendOutcome::Upgrade { .. } | PretendOutcome::Downgrade { .. } => {
            oldbest.retain(|r| r.slot == slot);
        }
        PretendOutcome::Reinstall { version, .. } => oldbest.retain(|r| {
            &r.version == version
                && (r.slot != slot || r.sub_slot != sub_slot || r.repo != repo_name)
        }),
        _ => oldbest.clear(),
    }
    oldbest.sort_by(|a, b| vercmp_ordering(&a.version, &b.version));
    ReplacedInstalled {
        new_slot: matches!(outcome, PretendOutcome::New { .. }) && !oldbest.is_empty(),
        oldbest,
    }
}

/// Add the chosen candidate to the graph, with its autounmask suggestions.
pub(crate) fn push_graph_entry(args: PushGraphEntryArgs<'_>) -> PushGraphEntryOut {
    let PushGraphEntryArgs {
        state,
        slot_key,
        key,
        slot,
        depth,
        resolved,
        config,
        version,
        sub_slot,
        repo_name,
        bp,
        ctx,
        outcome,
        item_targets_running_root,
    } = args;
    let entry_idx = state.entries.len();
    state.resolved_slots.insert(slot_key.clone(), entry_idx);
    // Remember the first-resolving depth for a later in-pass autounmask
    // delta re-expansion (see `resolved_depths`).
    state
        .resolved_depths
        .insert((key.0.clone(), key.1.clone(), slot.to_string()), depth);
    let candidate_source = resolved.source;
    // Portage: output.py (remote_binary = pkg.remote)
    let candidate_remote = resolved.remote;
    // Only a binary package's version gets the `-{build_id}` suffix.
    // Portage: output.py, _append_build_id
    let candidate_build_id = if candidate_source == CandidateSource::Binary {
        resolved.build_id.clone()
    } else {
        None
    };
    let provenance = visibility_provenance(resolved, &key.0, &key.1, config);
    let keyword_mask =
        keyword_mask_marker(resolved, &key.0, &key.1, config, &provenance.mask_entry);
    let resolved_cpv_str = format!(
        // match-str-ok: loose &str slot/sub-slot/repo arguments of the entry builder, not a Candidate
        "{}/{}-{version}:{slot}/{sub_slot}::{repo_name}",
        key.0, key.1
    );
    let VisibilityChanges {
        keyword,
        license,
        mask,
    } = visibility_changes(VisibilityChangesArgs {
        resolved,
        category: &key.0,
        package: &key.1,
        version,
        cpv_str: &resolved_cpv_str,
        config,
        mask_entry: &provenance,
        suggest_keywords: bp.autounmask_suggest_keywords,
        suggest_license: bp.autounmask_suggest_license,
        suggest_masks: bp.autounmask_suggest_masks,
        all_candidates: &|| ctx.repo_candidates(&key.0, &key.1).unwrap_or_default(),
    });
    state.autounmask_keyword_changes.extend(keyword);
    state.autounmask_license_changes.extend(license);
    state.autounmask_mask_changes.extend(mask);
    let ReplacedInstalled { new_slot, oldbest } = replaced_installed(ReplacedInstalledArgs {
        root: ctx.node_root(item_targets_running_root),
        key,
        outcome: &outcome,
        slot,
        sub_slot,
        repo_name,
    });
    // Kept before `outcome` moves: the REQUIRED_USE gate is `not pkg.built`
    // and `AlreadyInstalled` is exactly the installed case.
    // Portage: depgraph.py, _add_pkg
    let already_installed_outcome = matches!(outcome, PretendOutcome::AlreadyInstalled { .. });
    let candidate_str = format!(
        // match-str-ok: loose &str slot/sub-slot/repo arguments of the entry builder, not a Candidate
        "{}/{}-{version}:{slot}/{sub_slot}::{repo_name}",
        key.0, key.1
    );
    // `interactive` in USE-evaluated `PROPERTIES`. Every entry here is a merge,
    // so no separate operation check is needed.
    // Portage: output.py
    let interactive = evaluated_metadata_tokens(EvaluatedMetadataTokensArgs {
        value_str: &resolved.properties,
        candidate: resolved,
        category: &key.0,
        package: &key.1,
        candidate_str: &candidate_str,
        config,
    })
    .contains("interactive");
    if let Some(progress) = &ctx.progress {
        progress.bump_nodes();
    }
    state.entries.push(GraphEntry {
        bootstrap: None,
        discovery: 0,
        dep_input: None,
        category: key.0.clone(),
        package: key.1.clone(),
        outcome,
        blockers: Vec::new(),
        slot: Some(slot.to_string()),
        sub_slot: Some(sub_slot.to_string()),
        repo_name: Some(repo_name.to_string()),
        oldbest,
        use_flags_display: Vec::new(),
        use_expand_display: Vec::new(),
        use_expand_display_p: Vec::new(),
        keyword_mask,
        new_slot,
        interactive,
        // Filled in below once metadata/USE are read; a binary (`pkg.built`)
        // is never fetch-restricted.
        // Portage: output.py
        fetch_restrict: false,
        fetch_restrict_satisfied: false,
        download_files: Vec::new(),
        required_by: Vec::new(),
        source: candidate_source,
        provenance,
        keyword_suggestion: None,
        use_suggestion: None,
        parent_use_suggestion: None,
        // The node carries its resolving root (Portage's `Package.root_config`).
        targets_running_root: item_targets_running_root,
        remote_binary: candidate_remote,
        build_id: candidate_build_id,
        build_time: resolved.build_time,
        deps: Vec::new(),
        cycle_use_changes: None,
        cycle_targets: Vec::new(),
    });
    PushGraphEntryOut {
        entry_idx,
        candidate_source,
        candidate_remote,
        already_installed_outcome,
        candidate_str,
    }
}
