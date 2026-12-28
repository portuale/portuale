use super::*;

#[test]
fn parse_license_tree_flattens_a_plain_group_at_top_level() {
    // Expected value from Portage's use_reduce (opconvert=True).
    let tree = parse_license_tree(&license_tokens("GPL-2 ( MIT )"), &HashSet::new()).unwrap();
    assert_eq!(
        tree,
        vec![
            LicenseNode::License("GPL-2".to_string()),
            LicenseNode::License("MIT".to_string()),
        ]
    );
}

#[test]
fn parse_license_tree_keeps_any_of_members_flat() {
    // Expected value from Portage's use_reduce.
    let tree =
        parse_license_tree(&license_tokens("GPL-2 || ( MIT BSD )"), &HashSet::new()).unwrap();
    assert_eq!(
        tree,
        vec![
            LicenseNode::License("GPL-2".to_string()),
            LicenseNode::AnyOf(vec![
                LicenseNode::License("MIT".to_string()),
                LicenseNode::License("BSD".to_string()),
            ]),
        ]
    );
}

#[test]
fn parse_license_tree_nests_a_plain_group_directly_inside_any_of() {
    // Expected value from Portage's use_reduce.
    let tree =
        parse_license_tree(&license_tokens("|| ( ( GPL-2 MIT ) BSD )"), &HashSet::new()).unwrap();
    assert_eq!(
        tree,
        vec![LicenseNode::AnyOf(vec![
            LicenseNode::AllOf(vec![
                LicenseNode::License("GPL-2".to_string()),
                LicenseNode::License("MIT".to_string()),
            ]),
            LicenseNode::License("BSD".to_string()),
        ])]
    );
}

#[test]
fn parse_license_tree_resolves_a_use_conditional() {
    // Expected value from Portage's use_reduce.
    let enabled = HashSet::from(["foo".to_string()]);
    let tree =
        parse_license_tree(&license_tokens("|| ( foo? ( GPL-2 MIT ) BSD )"), &enabled).unwrap();
    assert_eq!(
        tree,
        vec![LicenseNode::AnyOf(vec![
            LicenseNode::AllOf(vec![
                LicenseNode::License("GPL-2".to_string()),
                LicenseNode::License("MIT".to_string()),
            ]),
            LicenseNode::License("BSD".to_string()),
        ])]
    );

    let disabled = HashSet::new();
    let tree_disabled =
        parse_license_tree(&license_tokens("|| ( foo? ( GPL-2 MIT ) BSD )"), &disabled).unwrap();
    // Portage's use_reduce also collapses a single-alternative `||`; kept here
    // since the accept/reject decision is identical either way.
    assert_eq!(
        tree_disabled,
        vec![LicenseNode::AnyOf(vec![LicenseNode::License(
            "BSD".to_string()
        )])]
    );
}

#[test]
fn parse_license_tree_rejects_unbalanced_parens() {
    assert!(parse_license_tree(&license_tokens("( GPL-2"), &HashSet::new()).is_err());
    assert!(parse_license_tree(&license_tokens("GPL-2 )"), &HashSet::new()).is_err());
}

#[test]
fn parse_license_tree_rejects_a_dangling_double_pipe() {
    assert!(parse_license_tree(&license_tokens("|| GPL-2"), &HashSet::new()).is_err());
}

fn is_masked(license: &str, accepted: &HashSet<String>) -> bool {
    let accepted: Vec<String> = accepted.iter().cloned().collect();
    let missing = unaccepted_licenses(license, &HashSet::new(), &accepted).unwrap();
    !missing.is_empty()
}

#[test]
fn license_masking_empty_string_is_never_masked() {
    assert!(!is_masked("", &HashSet::new()));
}

#[test]
fn license_masking_plain_and_semantics_needs_every_license_accepted() {
    let acceptable = HashSet::from(["GPL-2".to_string()]);
    assert!(is_masked("GPL-2 MIT", &acceptable));
    let acceptable_both = HashSet::from(["GPL-2".to_string(), "MIT".to_string()]);
    assert!(!is_masked("GPL-2 MIT", &acceptable_both));
}

#[test]
fn license_masking_any_of_needs_only_one_alternative_accepted() {
    let acceptable = HashSet::from(["BSD".to_string()]);
    assert!(!is_masked("|| ( GPL-2 BSD )", &acceptable));
    let acceptable_neither = HashSet::from(["MIT".to_string()]);
    assert!(is_masked("|| ( GPL-2 BSD )", &acceptable_neither));
}

#[test]
fn license_masking_any_of_alternative_bundle_needs_the_whole_bundle_accepted() {
    // Only BSD alone, or GPL-2 and MIT together, satisfies the bundle.
    let only_mit = HashSet::from(["MIT".to_string()]);
    assert!(is_masked("|| ( ( GPL-2 MIT ) BSD )", &only_mit));
    let both = HashSet::from(["GPL-2".to_string(), "MIT".to_string()]);
    assert!(!is_masked("|| ( ( GPL-2 MIT ) BSD )", &both));
    let bsd_only = HashSet::from(["BSD".to_string()]);
    assert!(!is_masked("|| ( ( GPL-2 MIT ) BSD )", &bsd_only));
}
