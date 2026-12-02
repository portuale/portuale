//! `/etc/portage/virtuals` notice gate. Portage's
//! `validate_ebuild_environment` runs for build, pretend, search, depclean
//! and the other config-using actions, and returns early for `--info`,
//! `--sync`, `--metadata` and `--check-news`.

use super::*;

fn prints(args: &[&str]) -> bool {
    let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
    let opts = parse_emerge_args(&args).expect("parses");
    prints_user_virtuals_notice(&opts)
}

#[test]
fn the_notice_follows_the_validating_actions() {
    assert!(prints(&["-p", "dev-libs/dccyca"]));
    assert!(prints(&["-1", "--nodeps", "dev-libs/dccyca"]));
    assert!(prints(&["-s", "dccyca"]));
    assert!(prints(&["--depclean", "-p", "dev-libs/dccyca"]));
    assert!(prints(&["--clean", "-p"]));
    assert!(prints(&["-C", "-p", "dev-libs/dccyca"]));
    assert!(prints(&["--prune", "-p", "dev-libs/dccyca"]));
    assert!(prints(&["--rage-clean", "-p"]));
    // The early-dispatch actions validate too.
    assert!(prints(&["--regen"]));
    assert!(prints(&["--config", "dev-libs/dccyca"]));
    assert!(prints(&["--deselect"]));
    assert!(prints(&["--resume"]));
}

#[test]
fn info_sync_metadata_and_news_stay_silent() {
    assert!(!prints(&["--info"]));
    assert!(!prints(&["--sync"]));
    assert!(!prints(&["--metadata"]));
    assert!(!prints(&["--check-news"]));
    assert!(!prints(&["--list-sets"]));
    assert!(!prints(&["--status"]));
}

/// `emerge --version` prints the `Portage ...` line and exits 0. It is a
/// validating-action exemption like `--info`: no `/etc/portage/virtuals`
/// block (Portage's `profile_check` returns early for `version` without
/// running `validate_ebuild_environment`).
#[test]
fn version_parses_and_stays_silent_like_info() {
    let args: Vec<String> = ["--version".to_string()].into();
    let opts = parse_emerge_args(&args).expect("parses");
    assert!(opts.version_action);
    assert!(!prints_user_virtuals_notice(&opts));
}
