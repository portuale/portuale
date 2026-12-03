//! The portuale library seam: the quickpkg entry point and the option types
//! `qpkg`/`quickpkg` build are reachable from sestante. Construction only:
//! nothing runs a phase or touches a real root.

mod support;

use std::path::PathBuf;

use support::scratch;

/// Every field of `QuickpkgFromVdbArgs` and of `PackageOptions` is public and
/// its types are nameable, so this compiles from another crate; the function
/// item itself shows the entry point's public signature. A private field or
/// type breaks the build before anything runs.
#[test]
fn sestante_can_build_quickpkg_args() {
    let root = scratch("seam-quickpkg");
    let scratch_ebuild_dir = root.join("var/tmp/portage/.quickpkg");
    std::fs::create_dir_all(&scratch_ebuild_dir).unwrap();
    let options = portuale::PackageOptions {
        debug: false,
        pkgdir: root.join("var/cache/binpkgs"),
        distdir: root.join("var/cache/distfiles"),
        shell: portuale::ShellBackend::Bash,
        binpkg_compress: "zstd".to_string(),
        binpkg_compress_flags: String::new(),
        portage_bzip2_command: "bzip2".to_string(),
        binpkg_format: "gpkg".to_string(),
        config_root: root.clone(),
        buildpkg_live: true,
        binpkg_multi_instance: false,
        binpkg_signing: false,
        binpkg_gpg_signing_base_command: String::new(),
        binpkg_gpg_signing_digest: String::new(),
        binpkg_gpg_signing_gpg_home: String::new(),
        binpkg_gpg_signing_key: String::new(),
        pkgindex_header: None,
    };
    let portage_tmpdir = root.join("var/tmp");
    let args = portuale::QuickpkgFromVdbArgs {
        root: &root,
        category: "app-misc",
        package: "seam",
        pf: "seam-1",
        scratch_ebuild_dir: &scratch_ebuild_dir,
        portage_tmpdir: &portage_tmpdir,
        options: &options,
        config_protect: "",
        config_protect_mask: "",
    };
    let entry: fn(portuale::QuickpkgFromVdbArgs<'_>) -> Result<Option<PathBuf>, String> =
        portuale::quickpkg_from_vdb;
    // Consume the values without running the entry point.
    assert_eq!(args.category, "app-misc");
    assert_eq!(args.pf, "seam-1");
    assert_eq!(options.binpkg_format, "gpkg");
    let _ = entry;
}

/// The builder that resolves `PackageOptions` from the config chain is public
/// too, so the front ends do not copy the resolution rules.
#[test]
fn sestante_can_build_package_options_from_the_env() {
    let options =
        portuale::package_options_from_env(portuale::ShellBackend::Bash, false, None, None);
    assert!(options.pkgdir.is_absolute());
}
