//! The perl-5.44 stabilization shape, hermetically.
//!
//! Newly-visible `p563prov-5.44` (`0/5.44`), hard-required by merge-bound
//! `p563pull-2` (`=dev-libs/p563prov-5.44*`), conflicts with the installed
//! 5.42-era reverse dep (`p563con-1` pins `dev-libs/p563prov:0/5.42=` and
//! `=dev-libs/p563prov-5.42*`). Mirrors the L0 `dev-perl_XML-Parser` probe:
//! merge-bound virtuals pull `=dev-lang/perl-5.44*` while installed
//! virtuals/dev-perls pin `dev-lang/perl:0/5.42=`.
//!
//! Portage heals the bare-puller shape (old puller merged, installed provider
//! kept, skip-block + backtracking notice, rc 0); a pinned-newver request
//! aborts with the slot conflict (rc 1); a pinned-oldver request resolves
//! clean.
//!
//! Skip-block pin forms: the `p569*` family (installed
//! `p569virt-1` with a version-menu `||` lacking the new branch, plus a
//! built `:0/5.42=` dep) pins the exact C1 rendering divergence.

use super::*;

#[test]
fn p563_pull_heals_with_skip_block_and_backtrack_notice() {
    // Portage oracle: rc 0, backtrack 2/20, merges `p563pull-1` (N);
    // stderr carries the WARNING skip-block for `dev-libs/p563prov:0`
    // (5.44 skipped over the installed pinner) plus the `triggered by
    // backtracking` notice for `dev-libs/p563pull:0`.
    // The skip block prints the pinner's recorded atoms verbatim — the
    // built `dev-libs/p563prov:0/5.42=` first, then `=dev-libs/p563prov-5.42*`.
    // Portage: depgraph.py, _slot_confict_backtrack + _get_missed_updates.
    let result = graph_result_real("dev-libs/p563pull");
    assert!(
        matches!(result.outcome, ResolveOutcome::Complete),
        "the pull shape heals clean, got {:?}",
        result.outcome
    );
    assert!(
        result.slot_conflicts.is_empty(),
        "no residual slot conflict after the heal, got {:?}",
        result.slot_conflicts
    );
    let entry = |cat: &str, pkg: &str| {
        result
            .entries
            .iter()
            .find(|e| e.category == cat && e.package == pkg)
            .unwrap_or_else(|| panic!("no entry for {cat}/{pkg}"))
    };
    assert!(
        matches!(
            &entry("dev-libs", "p563pull").outcome,
            PretendOutcome::New { version } if version == "1"
        ),
        "the old puller merges: {:?}",
        entry("dev-libs", "p563pull").outcome
    );
    assert!(
        matches!(
            &entry("dev-libs", "p563prov").outcome,
            PretendOutcome::AlreadyInstalled { version } if version == "5.42"
        ),
        "the installed provider is kept: {:?}",
        entry("dev-libs", "p563prov").outcome
    );
    assert!(
        matches!(
            &entry("dev-libs", "p563con").outcome,
            PretendOutcome::AlreadyInstalled { .. }
        ),
        "the installed pinner is kept: {:?}",
        entry("dev-libs", "p563con").outcome
    );
    assert_eq!(
        result.backtrack_restarts, 2,
        "two retries like the oracle's backtrack 2/20"
    );
    assert_eq!(
        result.skipped_updates.len(),
        2,
        "the WARNING skip-block names the skipped provider update twice, once
        per recorded pin form: {:?}",
        result.skipped_updates
    );
    let row = &result.skipped_updates[0];
    assert_eq!(
        (
            row.category.as_str(),
            row.package.as_str(),
            row.slot.as_str(),
            row.skipped_version.as_str(),
        ),
        ("dev-libs", "p563prov", "0", "5.44"),
        "5.44 skipped over the installed pinner"
    );
    assert_eq!(
        row.atom, "dev-libs/p563prov:0/5.42=",
        "the built subslot pin renders first, verbatim: {:?}",
        row.atom
    );
    assert!(
        row.consumer_cpv.starts_with("dev-libs/p563con-1:") && row.consumer_installed,
        "the pinner is the installed consumer: {:?}",
        row.consumer_cpv
    );
    let bare = &result.skipped_updates[1];
    assert_eq!(
        bare.atom, "=dev-libs/p563prov-5.42*",
        "the bare pin renders second: {:?}",
        bare.atom
    );
    assert_eq!(
        (bare.consumer_cpv.as_str(), bare.consumer_installed,),
        (row.consumer_cpv.as_str(), true),
        "both rows name the same installed pinner"
    );
    let listed: Vec<_> = (result.skipped_missing_deps.iter())
        .map(|r| {
            (
                r.category.as_str(),
                r.package.as_str(),
                r.slot.as_str(),
                r.atom.as_str(),
            )
        })
        .collect();
    assert_eq!(
        listed,
        [("dev-libs", "p563pull", "0", "=dev-libs/p563prov-5.44*")],
        "the `triggered by backtracking` notice names the puller slot"
    );
    assert!(
        result.skipped_missing_dep_full.is_empty(),
        "abbreviated tail, not the full form: {:?}",
        result.skipped_missing_dep_full
    );
    assert!(
        result.missing_args.is_empty(),
        "explicit args never drop into missing_args: {:?}",
        result.missing_args
    );
}

#[test]
fn p563_pinned_newver_aborts_with_slot_conflict() {
    // Portage oracle (`captures/portage-pull-newver.*`): rc 1, the merge list
    // still prints but the slot-conflict block aborts — the explicit new
    // puller cannot be masked away, so nothing heals. Guards over-masking
    // (no silent downgrade to `p563pull-1`).
    // Portage: depgraph.py, _show_slot_collision.
    let result = graph_result_real("=dev-libs/p563pull-2");
    assert_eq!(
        result.slot_conflicts.len(),
        1,
        "the pinned newver keeps the provider slot conflict, got {:?}",
        result.slot_conflicts
    );
    let c = &result.slot_conflicts[0];
    assert_eq!(
        (
            c.category.as_str(),
            c.package.as_str(),
            c.slot.as_str(),
            c.resolved_version.as_str(),
        ),
        ("dev-libs", "p563prov", "0", "5.44"),
        "the conflict is the provider's slot, merge version first"
    );
    assert_eq!(
        c.instances
            .iter()
            .map(|i| (i.version.as_str(), i.installed))
            .collect::<Vec<_>>(),
        vec![("5.44", false), ("5.42", true)],
        "merge-bound new subslot beside the installed old one"
    );
    assert!(
        c.instances[0]
            .parents
            .iter()
            .any(|p| p.parent_cpv.starts_with("dev-libs/p563pull-2:")
                && p.atom == "=dev-libs/p563prov-5.44*"
                && !p.installed),
        "the new instance is pulled by the merge-bound puller: {:?}",
        c.instances[0].parents
    );
    assert!(
        c.instances[1]
            .parents
            .iter()
            .any(|p| p.parent_cpv.starts_with("dev-libs/p563con-1:") && p.installed),
        "the installed instance carries the installed pinner: {:?}",
        c.instances[1].parents
    );
    assert!(
        !result.entries.iter().any(|e| e.category == "dev-libs"
            && e.package == "p563pull"
            && matches!(&e.outcome, PretendOutcome::New { version } if version == "1")),
        "no silent downgrade to the old puller: {:?}",
        result
            .entries
            .iter()
            .map(|e| format!("{}/{} {:?}", e.category, e.package, e.outcome))
            .collect::<Vec<_>>()
    );
}

#[test]
fn p563_pinned_oldver_still_resolves_clean() {
    // Portage oracle (`captures/portage-pull-oldver.*`): rc 0, a clean merge
    // of `p563pull-1` on both sides. Guards over-masking: the heal's masks
    // must not touch a path that never conflicted.
    let result = graph_result_real("=dev-libs/p563pull-1");
    assert!(
        matches!(result.outcome, ResolveOutcome::Complete),
        "the pinned oldver resolves clean, got {:?}",
        result.outcome
    );
    assert!(
        result.slot_conflicts.is_empty()
            && result.skipped_updates.is_empty()
            && result.skipped_missing_deps.is_empty()
            && result.skipped_missing_dep_full.is_empty()
            && result.missing_args.is_empty(),
        "no conflict and no skip rows on the clean path: {:?} {:?} {:?}",
        result.slot_conflicts,
        result.skipped_updates,
        result.skipped_missing_deps
    );
    assert!(
        result.entries.iter().any(|e| e.category == "dev-libs"
            && e.package == "p563pull"
            && matches!(&e.outcome, PretendOutcome::New { version } if version == "1")),
        "the old puller merges: {:?}",
        result
            .entries
            .iter()
            .map(|e| format!("{}/{} {:?}", e.category, e.package, e.outcome))
            .collect::<Vec<_>>()
    );
    assert!(
        result.entries.iter().any(|e| e.category == "dev-libs"
            && e.package == "p563prov"
            && matches!(&e.outcome, PretendOutcome::AlreadyInstalled { version } if version == "5.42")),
        "the provider stays installed: {:?}",
        result.entries.iter().map(|e| format!(
            "{}/{} {:?}",
            e.category, e.package, e.outcome
        )).collect::<Vec<_>>()
    );
}

#[test]
fn skip_block_pins_keep_the_built_subslot_atom() {
    // Portage oracle: the skip block prints the consumer's recorded atom
    // verbatim, so a built `:S/SS=` pin renders alongside the bare pin
    // (`dev-libs/p569prov:0/5.42=` first, then `=dev-libs/p569prov-5.42*`;
    // 48 Portage-only `:0/5.42=` lines on the XML-Parser probe).
    // Portage: depgraph.py, _show_missed_update_slot_conflicts (both forms
    // are `_parent_atoms` of the kept instance; the `with_slot("=")` strip
    // at :2509-2517 is constraint-only).
    let result = graph_result_real("dev-libs/p563pull");
    assert!(
        matches!(result.outcome, ResolveOutcome::Complete),
        "the pull shape heals clean, got {:?}",
        result.outcome
    );
    let atoms: Vec<&str> = result
        .skipped_updates
        .iter()
        .map(|row| row.atom.as_str())
        .collect();
    assert_eq!(
        atoms,
        vec!["dev-libs/p563prov:0/5.42=", "=dev-libs/p563prov-5.42*"],
        "the skip block keeps the built subslot atom first: {:?}",
        result.skipped_updates
    );
}

#[test]
fn g0_benign_disclosure_blocks_the_dropped_pin_heal() {
    // Portage: disclosures precede any backtrack heal (rc 1, backtrack
    // 1/20; the count here is still 0/20, which is R6's). Only the masked
    // disclosure prints: the walk stopped there, so the installed provider
    // never entered the graph and no residual conflict block follows (R3).
    // Portage: depgraph.py, _slot_confict_backtrack (masked abort first).
    let result = graph_result_real_atoms(
        &[
            "dev-libs/p569pull".to_string(),
            "dev-libs/abort-masked-mid".to_string(),
        ],
        10,
    );
    assert!(
        matches!(
            &result.outcome,
            ResolveOutcome::Aborted {
                reason: AbortReason::MaskedDep { atom, parent_cpv },
                ..
            } if atom == "dev-libs/maskeddep"
                && parent_cpv == "dev-libs/abort-masked-mid-1.0"
        ),
        "the benign disclosure aborts loudly, got {:?}",
        result.outcome
    );
    assert_eq!(
        result.slot_conflicts.len(),
        0,
        "no residual block: the walk stopped at the masked dep, so the installed \
         instances never entered Portage's graph (R3); the count below is \
         R6's, got {:?}",
        result.slot_conflicts
    );
    assert_eq!(
        result.backtrack_restarts, 1,
        "R6 #600: the failed last walk ends a counted pass, like Portage's \
         1/20 here; got {:?}",
        result.outcome
    );
    assert!(
        result.skipped_updates.is_empty(),
        "no skip block without a heal: {:?}",
        result.skipped_updates
    );
    assert!(
        result
            .masked_deps
            .iter()
            .any(|r| r.category == "dev-libs" && r.package == "maskeddep"),
        "the benign disclosure is on the same pass G0 gated on: {:?}",
        result.masked_deps
    );
}

#[test]
fn skip_block_pins_skip_non_selected_or_branches() {
    // Same oracle, the `||` half: the installed virtual's version menu
    // contributes only its vdb-selected branch (`=5.42*`, the arm matching
    // installed 5.42) — Portage `dep_zapdeps` demotes the rest, so the 15
    // portuale-only `=5.38*`/`=5.40*` lines on the XML-Parser probe are gone.
    // Portage: dep_check.py, dep_zapdeps (installed-preferred arm wins).
    let result = graph_result_real("dev-libs/p569pull");
    assert!(
        matches!(result.outcome, ResolveOutcome::Complete),
        "the pull shape heals clean, got {:?}",
        result.outcome
    );
    let atoms: Vec<&str> = result
        .skipped_updates
        .iter()
        .map(|row| row.atom.as_str())
        .collect();
    assert_eq!(
        atoms,
        vec!["dev-libs/p569prov:0/5.42=", "=dev-libs/p569prov-5.42*"],
        "only the built atom and the selected || branch render: {:?}",
        result.skipped_updates
    );
}

#[test]
fn plain_pull_mirrors_the_scan_filing_into_the_replace_display_set() {
    // (`-pvD dev-libs/p569pull`, oracle
    // `D-p569pull-portage.txt`): one backtrack, and the slot-operator
    // replace set names both the installed consumer and the provider whose
    // installed child's slot atom matches the upgrade row (`r U`, not plain
    // `U`). The rebuild scan (`fold_rebuild_scan`) files the logic set while
    // the conflict-ABI probe vetoes without `--update`, so the display mirror
    // (`probe_replaced`) must track the scan's filing too.
    // Portage: depgraph.py, _slot_operator_trigger_reinstalls /
    // _gen_reinstall_sets (`__auto_slot_operator_replace_installed__`).
    // `-D` matches the oracle invocation; without it the shallow walk costs
    // an extra restart while the display set is the same.
    let result = graph_result_with("dev-libs/p569pull", |r| r.deep = Deep::Unlimited);
    assert!(
        matches!(result.outcome, ResolveOutcome::Complete),
        "the pull shape heals clean, got {:?}",
        result.outcome
    );
    assert_eq!(
        result.backtrack_restarts, 1,
        "the mask backtrack rides the scan filing, like Portage's 1/20: {:?}",
        result.outcome
    );
    for (cat, pkg) in [("dev-libs", "p569prov"), ("dev-libs", "p569virt")] {
        assert!(
            result
                .slot_operator_replaced
                .iter()
                .any(|(c, p)| c == cat && p == pkg),
            "the display set names {cat}/{pkg}: {:?}",
            result.slot_operator_replaced
        );
    }
}
