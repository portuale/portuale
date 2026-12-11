use super::*;

/// Writes one installed package: `cpv` is `cat/pf`, `deps` its `DEPEND`,
/// `built` its `BUILD_TIME`, `newest_file` the mtime of its only file.
fn put(root: &Path, cpv: &str, deps: &str, built: i64, newest_file: i64) {
    let (cat, pf) = cpv.split_once('/').unwrap();
    let dir = root.join("var/db/pkg").join(cat).join(pf);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("SLOT"), "0\n").unwrap();
    std::fs::write(dir.join("DEPEND"), format!("{deps}\n")).unwrap();
    std::fs::write(dir.join("RDEPEND"), format!("{deps}\n")).unwrap();
    std::fs::write(dir.join("BUILD_TIME"), format!("{built}\n")).unwrap();
    std::fs::write(
        dir.join("CONTENTS"),
        format!("obj /usr/bin/{pf} d41d8cd98f00b204e9800998ecf8427e {newest_file}\n"),
    )
    .unwrap();
}

fn names(found: Vec<InstalledPackage>) -> Vec<String> {
    found.iter().map(InstalledPackage::cpv).collect()
}

/// The 2026-12-11 shape: `clang` pins `~llvm-23.1.7`, its files are older
/// than `llvm`'s build, and `lldb` (the package that failed) pins `clang`.
/// Evidence: `/Portuale/2026-12-11T02:00:04-00:00` (`ClangConfig.cmake` asked
/// for LLVM 23.1.6 while 23.1.7 was installed).
#[test]
fn a_pinned_package_built_before_its_pinned_dependency_is_stale() {
    let root = TempDir::new("portuale-stale-pins");
    put(&root, "llvm-core/llvm-23.1.7", "", 2275, 2275);
    put(
        &root,
        "llvm-core/clang-23.1.7",
        "~llvm-core/llvm-23.1.7",
        2573,
        22,
    );
    let found = stale_pinned_closure(
        &root,
        &[
            "~llvm-core/clang-23.1.7".into(),
            "~llvm-core/llvm-23.1.7".into(),
        ],
    );
    assert_eq!(names(found), vec!["llvm-core/clang-23.1.7"]);
}

/// Files made after the pinned dependency was built are healthy.
#[test]
fn a_pinned_package_built_after_its_dependency_is_not_stale() {
    let root = TempDir::new("portuale-stale-pins");
    put(&root, "llvm-core/llvm-23.1.7", "", 2275, 2275);
    put(
        &root,
        "llvm-core/clang-23.1.7",
        "~llvm-core/llvm-23.1.7",
        2573,
        2400,
    );
    let found = stale_pinned_closure(&root, &["~llvm-core/clang-23.1.7".into()]);
    assert!(found.is_empty());
}

/// Only the pins lead anywhere: a plain `cat/pkg` or `>=` dependency is not
/// followed, so an old unpinned dependency is never reported.
#[test]
fn an_unpinned_dependency_is_not_followed() {
    let root = TempDir::new("portuale-stale-pins");
    put(&root, "llvm-core/llvm-23.1.7", "", 2275, 2275);
    put(&root, "llvm-core/clang-23.1.7", "llvm-core/llvm", 2573, 22);
    let found = stale_pinned_closure(&root, &["llvm-core/clang".into()]);
    assert!(found.is_empty());
}

/// A stale package comes after the stale dependency it leads to, so a
/// rebuild in the returned order never builds against a stale one.
#[test]
fn stale_packages_come_dependencies_first() {
    let root = TempDir::new("portuale-stale-pins");
    put(&root, "dev-libs/base-1", "", 5000, 5000);
    put(&root, "dev-libs/mid-1", "=dev-libs/base-1", 5100, 10);
    put(&root, "dev-libs/top-1", "=dev-libs/mid-1", 5200, 20);
    let found = stale_pinned_closure(&root, &["=dev-libs/top-1".into()]);
    assert_eq!(names(found), vec!["dev-libs/mid-1", "dev-libs/top-1"]);
}

/// Two builds that finish together are not a stale pair.
#[test]
fn a_build_within_the_margin_is_not_stale() {
    let root = TempDir::new("portuale-stale-pins");
    put(&root, "llvm-core/llvm-23.1.7", "", 2030, 2030);
    put(
        &root,
        "llvm-core/clang-23.1.7",
        "~llvm-core/llvm-23.1.7",
        2060,
        2000,
    );
    let found = stale_pinned_closure(&root, &["~llvm-core/clang-23.1.7".into()]);
    assert!(found.is_empty());
}
