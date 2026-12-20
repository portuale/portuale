use super::*;

use portage_repo::find_repos;

use portage_util::TempDir;

use std::fs;

fn fixtures_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

fn tempdir() -> TempDir {
    let dir = TempDir::new("emerge_build_test");
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn live_test_entry() -> GraphEntry {
    GraphEntry {
        bootstrap: None,
        discovery: 0,
        dep_input: None,
        category: "dev-libs".into(),
        package: "propertiespkg".into(),
        outcome: PretendOutcome::New {
            version: "1.0".into(),
        },
        blockers: vec![],
        slot: None,
        sub_slot: None,
        repo_name: None,
        oldbest: vec![],
        use_flags_display: vec![],
        use_expand_display: vec![],
        use_expand_display_p: vec![],
        keyword_mask: None,
        new_slot: false,
        interactive: false,
        fetch_restrict: false,
        fetch_restrict_satisfied: false,
        download_files: Vec::new(),
        required_by: vec![],
        source: CandidateSource::Ebuild,
        provenance: Default::default(),
        keyword_suggestion: None,
        use_suggestion: None,
        parent_use_suggestion: None,
        targets_running_root: false,
        remote_binary: false,
        build_id: None,
        build_time: None,
        deps: Vec::new(),
        cycle_use_changes: None,
        cycle_targets: Vec::new(),
    }
}

fn source_entry(package: &str, outcome: PretendOutcome) -> GraphEntry {
    GraphEntry {
        bootstrap: None,
        discovery: 0,
        dep_input: None,
        category: "dev-libs".into(),
        package: package.into(),
        outcome,
        blockers: vec![],
        slot: Some("0".into()),
        sub_slot: Some("0".into()),
        repo_name: Some("testrepo".into()),
        oldbest: vec![],
        use_flags_display: vec![],
        use_expand_display: vec![],
        use_expand_display_p: vec![],
        keyword_mask: None,
        new_slot: false,
        interactive: false,
        fetch_restrict: false,
        fetch_restrict_satisfied: false,
        download_files: Vec::new(),
        required_by: vec![],
        source: CandidateSource::Ebuild,
        provenance: Default::default(),
        keyword_suggestion: None,
        use_suggestion: None,
        parent_use_suggestion: None,
        targets_running_root: false,
        remote_binary: false,
        build_id: None,
        build_time: None,
        deps: Vec::new(),
        cycle_use_changes: None,
        cycle_targets: Vec::new(),
    }
}

fn buildpkgonly_entry(category: &str, package: &str, version: &str) -> GraphEntry {
    GraphEntry {
        bootstrap: None,
        discovery: 0,
        dep_input: None,
        category: category.into(),
        package: package.into(),
        outcome: PretendOutcome::New {
            version: version.into(),
        },
        blockers: vec![],
        slot: Some("0".into()),
        sub_slot: Some("0".into()),
        repo_name: Some("testrepo".into()),
        oldbest: vec![],
        use_flags_display: vec![],
        use_expand_display: vec![],
        use_expand_display_p: vec![],
        keyword_mask: None,
        new_slot: false,
        interactive: false,
        fetch_restrict: false,
        fetch_restrict_satisfied: false,
        download_files: Vec::new(),
        required_by: vec![],
        source: CandidateSource::Ebuild,
        provenance: Default::default(),
        keyword_suggestion: None,
        use_suggestion: None,
        parent_use_suggestion: None,
        targets_running_root: false,
        remote_binary: false,
        build_id: None,
        build_time: None,
        deps: Vec::new(),
        cycle_use_changes: None,
        cycle_targets: Vec::new(),
    }
}

mod bootstrap_merge;
mod buildpkgonly;
mod entries;
mod entry_env;
mod installed_bridge;
mod logs;
mod merge_wait;
mod resume;
mod scheduler;
mod source_merge;
mod status;
mod uninstall;

/// A transient cycle-break merge stays pending until its final build lands;
/// the end-of-run warning lists it while pending.
#[test]
fn pending_rebuilds_track_transient_until_the_final_build() {
    let mut pending = PendingRebuilds::default();
    let mut transient = source_entry(
        "w753otherpkg",
        PretendOutcome::New {
            version: "1".into(),
        },
    );
    transient.cycle_use_changes = Some(vec![("useboh".to_string(), false)]);
    let mut final_entry = transient.clone();
    final_entry.cycle_use_changes = None;
    pending.note_completed(&transient);
    let lines = pending.warning_lines();
    assert!(
        lines.iter().any(|l| l.contains("still have to be rebuilt")),
        "{lines:?}"
    );
    assert!(
        lines.iter().any(|l| l.trim() == "dev-libs/w753otherpkg-1"),
        "{lines:?}"
    );
    pending.note_completed(&final_entry);
    assert!(pending.warning_lines().is_empty());
}

/// The end-of-run warning matches Portage's `textwrap.wrap(msg, 72)` lines
/// and blank ewarn rows.
#[test]
fn pending_rebuilds_warning_lines_match_portage_wrapping() {
    let mut pending = PendingRebuilds::default();
    let mut transient = source_entry(
        "freetype",
        PretendOutcome::New {
            version: "1".into(),
        },
    );
    transient.category = "media-libs".into();
    transient.cycle_use_changes = Some(vec![("harfbuzz".to_string(), false)]);
    pending.note_completed(&transient);
    assert_eq!(
        pending.warning_lines(),
        vec![
            "",
            "The following packages were installed with a reduced USE configuration,",
            "in order to break a circular dependency, and still have to be rebuilt:",
            "",
            " media-libs/freetype-1",
            "",
        ]
    );
    // A package in the other root does not clear this root's pending build.
    let mut other_root_final = transient.clone();
    other_root_final.cycle_use_changes = None;
    other_root_final.targets_running_root = true;
    pending.note_completed(&other_root_final);
    assert!(!pending.warning_lines().is_empty());
}

/// Resume marks keep only the first ebuild row of a duplicated package and
/// drop a record once fewer than two ebuild copies remain.
#[test]
fn cycle_break_resume_marks_mark_only_the_first_ebuild_row() {
    let root = tempdir();
    let root_str = root.path().display().to_string();
    let cpv = (
        crate::mtimedb::ResumeEntryKind::Ebuild,
        "media-libs".to_string(),
        "freetype".to_string(),
        "1".to_string(),
    );
    let binary = (
        crate::mtimedb::ResumeEntryKind::Binary,
        "media-libs".to_string(),
        "freetype".to_string(),
        "1".to_string(),
    );
    let record = crate::mtimedb::CycleBreakRecord {
        root: root_str.clone(),
        package: "media-libs/freetype-1".to_string(),
        use_changes: std::collections::BTreeMap::from([("harfbuzz".to_string(), false)]),
    };
    let marks = vec![record];
    let duplicates = vec![cpv.clone(), cpv.clone()];
    assert_eq!(
        cycle_break_marks_in(&marks, &duplicates, root.path()),
        marks
    );
    assert!(cycle_break_marks_in(&marks, &duplicates[1..], root.path()).is_empty());
    assert!(cycle_break_marks_in(&marks, &duplicates, std::path::Path::new("/other")).is_empty());
    assert!(cycle_break_marks_in(&marks, &[cpv.clone(), binary], root.path()).is_empty());

    let mut entries: Vec<GraphEntry> = duplicates
        .iter()
        .map(|(_kind, c, p, v)| {
            resume_entry(ResumeEntryArgs {
                category: c,
                package: p,
                version: v,
                source: CandidateSource::Ebuild,
                repos: &[],
                binary_repo: None,
            })
        })
        .collect();
    entries[0].use_flags_display = vec![("harfbuzz".to_string(), true)];
    apply_cycle_break_marks(&mut entries, &marks);
    assert_eq!(
        entries[0].cycle_use_changes,
        Some(vec![("harfbuzz".to_string(), false)])
    );
    assert_eq!(
        entries[0].use_flags_display,
        vec![("harfbuzz".to_string(), false)]
    );
    assert!(entries[1].cycle_use_changes.is_none());
}
