//! What a resolve tells the user about masks that did not stop it: installed
//! packages the configuration masks, and updates held back by their license.

use crate::*;

/// One installed package the plan keeps: category, package, version.
pub(crate) type KeptPackage = (String, String, String);

/// Rows of `- <cpv> (masked by: …)`, with the notes printed under each.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MaskedRows {
    pub rows: Vec<(String, Vec<String>)>,
    pub notes: Vec<MaskedRowNotes>,
}

impl MaskedRows {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// The rows with their notes, ready to print.
    #[must_use]
    pub fn render(&self) -> String {
        show_masked_packages(&self.rows, &self.notes)
    }

    fn push(
        &mut self,
        candidate: &Candidate,
        cp: (&str, &str),
        reasons: Vec<String>,
        (repos, config): (&[RepoConfig], &portage_profile::Config),
    ) {
        let (category, package) = cp;
        let mut row = format!("{category}/{package}-{}", candidate.version);
        if !candidate.repo_name.is_empty() {
            row.push_str(&format!("::{}", candidate.repo_name));
        }
        if self.rows.iter().any(|(shown, _)| *shown == row) {
            return;
        }
        let rows = [(row, reasons)];
        let pool = std::slice::from_ref(candidate);
        self.notes
            .extend(masked_row_notes(pool, repos, &rows, None, config));
        self.rows.extend(rows);
    }
}

/// The masks a finished plan reports.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MaskNotices {
    /// Newer versions of the plan's packages that only their license masks.
    pub license_updates: MaskedRows,
    /// Kept installed packages the configuration masks.
    pub installed: MaskedRows,
}

impl MaskNotices {
    /// The notices for the packages of `entries` and the installed ones of
    /// `reached`, which the plan keeps without a row of their own.
    // Portage: depgraph.py, display_problems
    pub(crate) fn of_plan(
        entries: &[GraphEntry],
        reached: Vec<KeptPackage>,
        root: &Path,
        gate: CategoryGate<'_>,
        config: &portage_profile::Config,
    ) -> Self {
        let mut notices = Self::default();
        let cpv = |e: &GraphEntry, v: &String| (e.category.clone(), e.package.clone(), v.clone());
        let kept = entries.iter().filter_map(|e| match &e.outcome {
            PretendOutcome::AlreadyInstalled { version } => Some(cpv(e, version)),
            _ => None,
        });
        for package in kept.chain(reached) {
            notices.note_installed(&package, root, gate.repos, config);
            notices.note_license_update(&package, root, gate, config);
        }
        for entry in entries {
            if let Some(version) = merge_bound_version(&entry.outcome) {
                notices.note_license_update(&cpv(entry, version), root, gate, config);
            }
        }
        notices
    }

    /// Notes an installed package that `package.mask` or its recorded license
    /// masks. Its `KEYWORDS`, `PROPERTIES` and `RESTRICT` no longer matter.
    // Portage: Package.py, _eval_visibility
    fn note_installed(
        &mut self,
        (category, package, version): &KeptPackage,
        root: &Path,
        repos: &[RepoConfig],
        config: &portage_profile::Config,
    ) {
        let Some(installed) = installed_masking_candidate(root, category, package, version) else {
            return;
        };
        let mut reasons = candidate_masking_reasons(&installed, category, package, config);
        reasons.retain(|r| r == "package.mask" || r.ends_with(" license(s)"));
        if !reasons.is_empty() {
            self.installed
                .push(&installed, (category, package), reasons, (repos, config));
        }
    }

    /// Notes the newest version of the same slot that is newer and that only
    /// its license keeps from being installed.
    // Portage: depgraph.py, _check_masks
    fn note_license_update(
        &mut self,
        (category, package, version): &KeptPackage,
        root: &Path,
        gate: CategoryGate<'_>,
        config: &portage_profile::Config,
    ) {
        let Ok(candidates) = gate.repo_candidates(category, package) else {
            return;
        };
        let slot = match candidates.iter().find(|c| c.version == *version) {
            Some(c) => c.slot.clone(),
            None => match installed_masking_candidate(root, category, package, version) {
                Some(installed) => installed.slot,
                None => return,
            },
        };
        let newest = candidates
            .iter()
            .filter(|c| {
                c.slot == slot
                    && vercmp_ordering(&c.version, version).is_gt()
                    && license_masked_only(c, category, package, config)
            })
            .max_by(|a, b| {
                vercmp_ordering(&a.version, &b.version).then(a.repo_priority.cmp(&b.repo_priority))
            });
        if let Some(newest) = newest {
            let reasons = candidate_masking_reasons(newest, category, package, config);
            self.license_updates
                .push(newest, (category, package), reasons, (gate.repos, config));
        }
    }
}

/// A candidate for an installed version, carrying what its installed record
/// says about masks: slot, repository, license and the USE it was built with.
pub(crate) fn installed_masking_candidate(
    root: &Path,
    category: &str,
    package: &str,
    version: &str,
) -> Option<Candidate> {
    let (_, slot, sub_slot) = crate::installed::installed_candidates(root, category, package)
        .into_iter()
        .find(|(v, _, _)| v == version)?;
    Some(Candidate {
        version: version.to_string(),
        keywords: Vec::new(),
        slot,
        sub_slot,
        repo_location: PathBuf::new(),
        repo_priority: 0,
        repo_name: installed_pkg_repo(root, category, package, version),
        license: read_vdb_string(root, category, package, version, "LICENSE"),
        iuse: String::new(),
        properties: String::new(),
        restrict: String::new(),
        masked_use: String::new(),
        source: CandidateSource::Ebuild,
        binary_use: Some(read_vdb_flag_set(root, category, package, version, "USE")),
        remote: false,
        build_id: None,
        build_time: None,
        eapi: "8".to_string(),
        binary_deps: HashMap::new(),
        user_patches: String::new(),
        chost: String::new(),
    })
}
