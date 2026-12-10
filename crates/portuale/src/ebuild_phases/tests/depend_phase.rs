use super::*;

#[test]
fn two_depend_runs_in_one_process_never_share_a_metadata_file() {
    let t = Path::new("/var/tmp/portage/dev-libs/p-1/temp");
    let paths: std::collections::HashSet<PathBuf> = std::thread::scope(|s| {
        let handles: Vec<_> = (0..8)
            .map(|_| s.spawn(|| depend_metadata_path(t)))
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    assert_eq!(paths.len(), 8, "threads shared a metadata file: {paths:?}");
}
