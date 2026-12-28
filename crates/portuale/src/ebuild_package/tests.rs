use super::*;
use portage_util::TempDir;

fn tempdir() -> TempDir {
    TempDir::new("portuale-ebuild-package-test")
}

#[test]
fn stage_contents_for_quickpkg_keeps_installed_metadata() {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    use std::time::UNIX_EPOCH;

    let mtime = |meta: &std::fs::Metadata| {
        meta.modified()
            .unwrap()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs()
    };
    let tmp = portage_util::TempDir::new("quickpkg-metadata");
    let root = tmp.join("root");
    let file = root.join("usr/share/a/data");
    let dir = root.join("var/lib/a");
    let sticky = root.join("var/spool/a");
    let link = root.join("usr/share/a/link");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::create_dir_all(&sticky).unwrap();
    std::fs::write(&file, b"payload").unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o640)).unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o750)).unwrap();
    std::fs::set_permissions(&sticky, std::fs::Permissions::from_mode(0o1777)).unwrap();
    std::os::unix::fs::symlink("data", &link).unwrap();
    crate::ebuild_merge::set_file_mtime(&file, 1_600_000_000).unwrap();
    crate::ebuild_merge::set_file_mtime(&dir, 1_600_000_001).unwrap();
    crate::ebuild_merge::set_file_mtime(&sticky, 1_600_000_003).unwrap();
    crate::ebuild_merge::set_symlink_file_times(&link, 1_600_000_002).unwrap();
    crate::helpers::xattr_set(file.as_os_str().as_bytes(), b"user.portuale_test", b"kept").unwrap();

    let image = tmp.join("image");
    let contents = "dir /usr/share/a\ndir /var/lib/a\ndir /var/spool/a\n\
                    obj /usr/share/a/data 0 0\nsym /usr/share/a/link -> data 0\n";
    stage_contents_for_quickpkg(contents, &root, &image, "", "").unwrap();

    for (rel, src) in [("var/lib/a", &dir), ("var/spool/a", &sticky)] {
        let got = std::fs::metadata(image.join(rel)).unwrap();
        let want = std::fs::metadata(src).unwrap();
        assert_eq!(got.mode() & 0o7777, want.mode() & 0o7777, "{rel} mode");
        assert_eq!(
            (got.uid(), got.gid()),
            (want.uid(), want.gid()),
            "{rel} owner"
        );
        assert_eq!(mtime(&got), mtime(&want), "{rel} mtime");
    }

    let staged_file = std::fs::metadata(image.join("usr/share/a/data")).unwrap();
    let want_file = std::fs::metadata(&file).unwrap();
    assert_eq!(staged_file.mode() & 0o7777, 0o640);
    assert_eq!(
        (staged_file.uid(), staged_file.gid()),
        (want_file.uid(), want_file.gid())
    );
    assert_eq!(mtime(&staged_file), 1_600_000_000);
    let staged_data = image.join("usr/share/a/data");
    assert_eq!(
        crate::helpers::xattr_get(staged_data.as_os_str().as_bytes(), b"user.portuale_test")
            .unwrap(),
        b"kept"
    );

    let staged_link = std::fs::symlink_metadata(image.join("usr/share/a/link")).unwrap();
    let want_link = std::fs::symlink_metadata(&link).unwrap();
    assert_eq!(
        (staged_link.uid(), staged_link.gid()),
        (want_link.uid(), want_link.gid())
    );
    assert_eq!(mtime(&staged_link), 1_600_000_002);
}

#[test]
fn stage_contents_for_quickpkg_keeps_hard_links_between_listed_files() {
    use std::os::unix::fs::MetadataExt;
    let tmp = portage_util::TempDir::new("quickpkg-hardlink");
    let root = tmp.join("root");
    std::fs::create_dir_all(root.join("usr/share")).unwrap();
    std::fs::write(root.join("usr/share/a"), b"x").unwrap();
    for other in ["usr/share/b", "usr/share/not-owned"] {
        std::fs::hard_link(root.join("usr/share/a"), root.join(other)).unwrap();
    }
    let image = tmp.join("image");
    let contents = "obj /usr/share/a 0 0\nobj /usr/share/b 0 0\n";
    stage_contents_for_quickpkg(contents, &root, &image, "", "").unwrap();
    let a = std::fs::metadata(image.join("usr/share/a")).unwrap();
    let b = std::fs::metadata(image.join("usr/share/b")).unwrap();
    assert_eq!((a.ino(), a.nlink()), (b.ino(), 2));
    assert!(!image.join("usr/share/not-owned").exists());
}

#[test]
fn stage_contents_for_quickpkg_skips_and_reports_missing_paths() {
    let tmp = portage_util::TempDir::new("quickpkg-missing");
    let root = tmp.join("root");
    std::fs::create_dir_all(root.join("usr/share/a")).unwrap();
    std::fs::write(root.join("usr/share/a/kept"), b"x").unwrap();
    std::os::unix::fs::symlink("kept", root.join("usr/share/a/live-link")).unwrap();
    let image = tmp.join("image");
    let contents = "dir /usr/share/a\ndir /gone/dir\n\
                    obj /usr/share/a/kept 0 0\nobj /usr/share/a/missing-obj 0 0\n\
                    sym /usr/share/a/live-link -> kept 0\nsym /usr/share/a/missing-link -> x 0\n";
    let missing = stage_contents_for_quickpkg(contents, &root, &image, "", "").unwrap();
    assert_eq!(
        missing,
        [
            root.join("gone/dir"),
            root.join("usr/share/a/missing-obj"),
            root.join("usr/share/a/missing-link"),
        ]
    );
    assert!(image.join("usr/share/a/kept").is_file());
    assert!(std::fs::symlink_metadata(image.join("usr/share/a/live-link")).is_ok());
    assert!(!image.join("usr/share/a/missing-obj").exists());
    assert!(!image.join("usr/share/a/missing-link").exists());
    assert!(!image.join("gone").exists());
}

/// Expected value from Portage (container bed): `make.conf MAKEOPTS=-j5`
/// must reach the gpkg compressor even outside a repo.
#[test]
fn package_makeopts_falls_back_to_the_global_chain_outside_a_repo() {
    let probe = tempdir();
    let repo = probe.join("repo");
    let prof = repo.join("profiles/default");
    let portage_dir = probe.join("etc/portage");
    std::fs::create_dir_all(&prof).unwrap();
    std::fs::create_dir_all(&portage_dir).unwrap();
    std::fs::write(prof.join("make.defaults"), "ARCH=\"amd64\"\n").unwrap();
    std::fs::write(portage_dir.join("make.conf"), "MAKEOPTS=\"-j5\"\n").unwrap();
    std::fs::write(
        portage_dir.join("repos.conf"),
        "[DEFAULT]\nmain-repo = testrepo\n\n[testrepo]\nlocation = repo\n",
    )
    .unwrap();
    std::os::unix::fs::symlink(&prof, portage_dir.join("make.profile")).unwrap();
    // The scratch layout `quickpkg_from_vdb` uses: no repo ancestor.
    let scratch = probe.join("scratch/qp/q");
    std::fs::create_dir_all(&scratch).unwrap();
    let ebuild = scratch.join("q-1.ebuild");
    std::fs::write(&ebuild, "EAPI=8\nSLOT=0\n").unwrap();

    assert_eq!(
        ebuild_phases::resolve_standalone_chain_scalar(&ebuild, &probe, &probe, "MAKEOPTS"),
        None,
        "the ebuild-path chain resolves nothing outside a repo"
    );
    assert_eq!(
        package_makeopts(&ebuild, &probe, &probe).as_deref(),
        Some("-j5")
    );
    let _ = std::fs::remove_dir_all(&probe);
}

/// Re-derivation from a resolved list is by plain presence, and the layout
/// bit stays run-wide.
#[test]
fn set_resolved_features_rederives_the_binpkg_affecting_tokens() {
    let mut options = PackageOptions {
        buildpkg_live: false,
        binpkg_multi_instance: false,
        binpkg_signing: false,
        ..PackageOptions::default()
    };
    options.set_resolved_features("binpkg-multi-instance buildpkg-live binpkg-signing splitdebug");
    assert!(options.buildpkg_live);
    assert!(options.binpkg_signing);
    // The layout bit is run-wide-only: a per-entry token doesn't flip it.
    assert!(!options.binpkg_multi_instance);

    // A folded list that no longer carries a token turns it back off
    // -- this is a full re-derivation, not an additive merge.
    options.set_resolved_features("splitdebug");
    assert!(!options.buildpkg_live);
    assert!(!options.binpkg_signing);

    // Config scalars are untouched.
    assert_eq!(
        options.binpkg_compress,
        PackageOptions::default().binpkg_compress
    );
    assert_eq!(
        options.binpkg_format,
        PackageOptions::default().binpkg_format
    );
}

#[test]
fn is_package_command_covers_exactly_package() {
    assert!(is_package_command("package"));
    assert!(!is_package_command("qmerge"));
    assert!(!is_package_command("merge"));
    assert!(!is_package_command("install"));
}

#[test]
fn compress_template_covers_exactly_the_real_six_compressors() {
    for name in ["bzip2", "gzip", "lz4", "lzip", "lzop", "xz", "zstd"] {
        assert!(
            compress_template(name).is_some(),
            "{name} should be a known real compressor"
        );
    }
    assert_eq!(compress_template("made-up-codec"), None);
}

#[test]
fn find_binary_finds_a_real_path_entry_and_rejects_a_bogus_name() {
    assert!(find_binary("sh"), "sh should be on a real test PATH");
    assert!(!find_binary(
        "this-binary-definitely-does-not-exist-anywhere-xyz"
    ));
}

#[test]
fn resolve_compression_command_substitutes_bzip2_var_and_flags() {
    // "bzip2" doubles as the ${PORTAGE_BZIP2_COMMAND} value so find_binary
    // succeeds without depending on another installed binary.
    let cmd = resolve_compression_command("bzip2", "-9", "bzip2")
        .expect("bzip2 should be found on a real test PATH");
    assert_eq!(cmd, "bzip2 -9");
}

#[test]
fn resolve_compression_command_substitutes_gzip_flags_with_no_bzip2_var() {
    let cmd = resolve_compression_command("gzip", "-9", "bzip2")
        .expect("gzip should be found on a real test PATH");
    assert_eq!(cmd, "gzip -9");
}

#[test]
fn resolve_compression_command_substitutes_jobs_for_xz_and_zstd() {
    // {JOBS} is the host CPU count -- not pinned, just proven substituted
    // (no literal "{JOBS}" left, and a positive integer follows "-T").
    for name in ["xz", "zstd"] {
        let cmd = resolve_compression_command(name, "", "bzip2")
            .unwrap_or_else(|| panic!("{name} should be found on a real test PATH"));
        assert!(!cmd.contains("{JOBS}"), "{cmd}");
        let jobs_token = cmd
            .split_whitespace()
            .find_map(|tok| tok.strip_prefix("-T"))
            .unwrap_or_else(|| panic!("{cmd} should contain a -T<jobs> token"));
        assert!(
            jobs_token.parse::<u32>().is_ok(),
            "-T should be followed by a real positive integer, got {jobs_token:?}"
        );
    }
}

#[test]
fn makeopts_to_job_count_matches_the_portage_greedy_regex() {
    assert_eq!(makeopts_to_job_count("-j1"), "1");
    assert_eq!(makeopts_to_job_count("-j4 -l5"), "4");
    assert_eq!(makeopts_to_job_count("-j 3 -j12"), "12");
    assert_eq!(makeopts_to_job_count("--jobs= 6"), "6");
    let cpus = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .to_string();
    // `--jobs=6` has no whitespace after `=`: Portage falls back to CPU count.
    assert_eq!(makeopts_to_job_count("--jobs=6"), cpus);
    assert_eq!(makeopts_to_job_count(""), cpus);
}

#[test]
fn phase_compression_command_reads_the_resolved_config() {
    let cfg = |pairs: &'static [(&'static str, &'static str)]| {
        move |k: &str| {
            pairs
                .iter()
                .find(|(n, _)| *n == k)
                .map(|(_, v)| v.to_string())
        }
    };
    // Flag-less templates collapse to the bare binary.
    assert_eq!(
        phase_compression_command(cfg(&[("BINPKG_COMPRESS", "gzip"), ("MAKEOPTS", "-j1")])),
        Some("gzip".to_string())
    );
    assert_eq!(
        phase_compression_command(cfg(&[
            ("BINPKG_COMPRESS", "gzip"),
            ("BINPKG_COMPRESS_FLAGS", "-1"),
            ("BINPKG_COMPRESS_FLAGS_GZIP", "-9"),
        ])),
        Some("gzip -9".to_string())
    );
    assert_eq!(
        phase_compression_command(cfg(&[("BINPKG_COMPRESS", "")])),
        Some("cat".to_string())
    );
    assert_eq!(
        phase_compression_command(cfg(&[("BINPKG_COMPRESS", "made-up-codec")])),
        None
    );
}

#[test]
fn resolve_compression_command_is_none_for_an_unknown_compressor() {
    assert_eq!(
        resolve_compression_command("made-up-codec", "", "bzip2"),
        None
    );
}

#[test]
fn resolve_binpkg_format_defaults_to_gpkg_and_obeys_the_chain() {
    // Expected values from Portage's `make.globals` defaults.
    let cfg = |pairs: &'static [(&'static str, &'static str)]| {
        move |k: &str| {
            pairs
                .iter()
                .find(|(n, _)| *n == k)
                .map(|(_, v)| v.to_string())
        }
    };
    assert_eq!(PackageOptions::default().binpkg_format, "gpkg");
    assert_eq!(resolve_binpkg_format(cfg(&[])), "gpkg");
    assert_eq!(
        resolve_binpkg_format(cfg(&[("BINPKG_FORMAT", "xpak")])),
        "xpak"
    );
    assert_eq!(
        resolve_binpkg_format(cfg(&[("BINPKG_FORMAT", "gpkg")])),
        "gpkg"
    );
}

#[test]
fn resolve_pkgdir_compress_flags_and_bzip2_obey_the_chain() {
    // Expected values from Portage's `make.globals` defaults; the lookup
    // is driven directly here, chain precedence lives at the call sites.
    let cfg = |pairs: &'static [(&'static str, &'static str)]| {
        move |k: &str| {
            pairs
                .iter()
                .find(|(n, _)| *n == k)
                .map(|(_, v)| v.to_string())
        }
    };
    assert_eq!(
        PackageOptions::default().pkgdir,
        std::path::PathBuf::from("/var/cache/binpkgs")
    );
    assert_eq!(
        resolve_pkgdir(cfg(&[])),
        std::path::PathBuf::from("/var/cache/binpkgs")
    );
    assert_eq!(
        resolve_pkgdir(cfg(&[("PKGDIR", "/tmp/bins")])),
        std::path::PathBuf::from("/tmp/bins")
    );
    // Empty is unset (Portage has no `PKGDIR`-empty die).
    assert_eq!(
        resolve_pkgdir(cfg(&[("PKGDIR", "")])),
        std::path::PathBuf::from("/var/cache/binpkgs")
    );

    assert_eq!(PackageOptions::default().binpkg_compress, "zstd");
    assert_eq!(resolve_binpkg_compress(cfg(&[])), "zstd");
    assert_eq!(
        resolve_binpkg_compress(cfg(&[("BINPKG_COMPRESS", "gzip")])),
        "gzip"
    );
    assert_eq!(
        resolve_binpkg_compress(cfg(&[("BINPKG_COMPRESS", "bzip2")])),
        "bzip2"
    );
    // Empty disables compression downstream, so it round-trips verbatim.
    assert_eq!(resolve_binpkg_compress(cfg(&[("BINPKG_COMPRESS", "")])), "");

    assert_eq!(PackageOptions::default().binpkg_compress_flags, "");
    assert_eq!(resolve_binpkg_compress_flags(cfg(&[]), "gzip"), "");
    // The per-compressor override wins over the generic value.
    assert_eq!(
        resolve_binpkg_compress_flags(
            cfg(&[
                ("BINPKG_COMPRESS_FLAGS", "-1"),
                ("BINPKG_COMPRESS_FLAGS_GZIP", "-9"),
            ]),
            "gzip"
        ),
        "-9"
    );
    assert_eq!(
        resolve_binpkg_compress_flags(cfg(&[("BINPKG_COMPRESS_FLAGS", "-1")]), "gzip"),
        "-1"
    );
    // ...keyed to the resolved compressor, not a neighbor's.
    assert_eq!(
        resolve_binpkg_compress_flags(cfg(&[("BINPKG_COMPRESS_FLAGS_GZIP", "-9")]), "bzip2"),
        ""
    );

    assert_eq!(PackageOptions::default().portage_bzip2_command, "bzip2");
    assert_eq!(resolve_portage_bzip2_command(cfg(&[])), "bzip2");
    assert_eq!(
        resolve_portage_bzip2_command(cfg(&[("PORTAGE_BZIP2_COMMAND", "lbzip2")])),
        "lbzip2"
    );
}

#[test]
fn refresh_entry_compression_command_rederives_the_command_from_the_layered_env() {
    let command_of = |env: &[(String, String)]| {
        env.iter()
            .rev()
            .find(|(k, _)| k == "PORTAGE_COMPRESSION_COMMAND")
            .map(|(_, v)| v.clone())
    };
    // Matched per-entry BINPKG_COMPRESS=gzip over a run-wide bzip2 pair:
    // the pair is replaced.
    let mut matched = vec![
        (
            "PORTAGE_COMPRESSION_COMMAND".to_string(),
            "bzip2".to_string(),
        ),
        ("BINPKG_COMPRESS".to_string(), "gzip".to_string()),
        ("MAKEOPTS".to_string(), "-j1".to_string()),
    ];
    refresh_entry_compression_command(&mut matched, None);
    assert_eq!(command_of(&matched), Some("gzip".to_string()));
    // Unmatched entry: recomputes byte-identically to the run-wide value.
    let mut unmatched = vec![(
        "PORTAGE_COMPRESSION_COMMAND".to_string(),
        "bzip2".to_string(),
    )];
    refresh_entry_compression_command(&mut unmatched, None);
    assert_eq!(command_of(&unmatched), Some("bzip2".to_string()));
    // Unknown per-entry codec: the pair is removed, matching Portage leaving
    // the key unset.
    let mut unknown = vec![
        (
            "PORTAGE_COMPRESSION_COMMAND".to_string(),
            "bzip2".to_string(),
        ),
        ("BINPKG_COMPRESS".to_string(), "made-up-codec".to_string()),
    ];
    refresh_entry_compression_command(&mut unknown, None);
    assert_eq!(command_of(&unknown), None);
    // A `make.conf` BINPKG_COMPRESS with no calling-env value and no
    // `package.env` match still reaches the pipe through the config tail.
    // Skipped when the ambient process env sets the compression keys
    // (the ambient value would rightly win).
    if std::env::var_os("BINPKG_COMPRESS").is_none()
        && std::env::var_os("BINPKG_COMPRESS_FLAGS").is_none()
        && std::env::var_os("PORTAGE_BZIP2_COMMAND").is_none()
    {
        let config = portage_profile::Config {
            other_vars: [("BINPKG_COMPRESS".to_string(), "gzip".to_string())]
                .into_iter()
                .collect(),
            ..Default::default()
        };
        let mut filed = vec![
            (
                "PORTAGE_COMPRESSION_COMMAND".to_string(),
                "bzip2".to_string(),
            ),
            ("MAKEOPTS".to_string(), "-j1".to_string()),
        ];
        refresh_entry_compression_command(&mut filed, Some(&config));
        assert_eq!(
            command_of(&filed),
            Some("gzip".to_string()),
            "the make.conf value must survive the re-derivation"
        );
    }
}

#[test]
fn resolve_compression_command_is_none_when_the_bzip2_var_names_a_missing_binary() {
    // A genuine compressor name, but the bzip2 var names a missing binary:
    // the command is left unset, not fabricated.
    assert_eq!(
        resolve_compression_command(
            "bzip2",
            "",
            "this-binary-definitely-does-not-exist-anywhere-xyz"
        ),
        None
    );
}

// `repo_root_for` lives in, and is tested in, `ebuild_phases.rs`.

#[test]
fn write_packages_index_entry_creates_a_header_then_the_entry() {
    let tmp = tempdir();
    write_packages_index_entry(
        &tmp,
        "dev-libs/foo-1.0",
        &[("CPV", "dev-libs/foo-1.0"), ("SLOT", "0")],
        None,
    )
    .unwrap();
    let text = std::fs::read_to_string(tmp.join("Packages")).unwrap();
    let blocks: Vec<&str> = text.trim().split("\n\n").collect();
    assert_eq!(blocks.len(), 2, "header block + one entry: {text:?}");
    assert!(blocks[0].contains("TIMESTAMP:"));
    // Without VERSION Portage discards the index wholesale.
    assert!(
        blocks[0].contains("VERSION: 0"),
        "header must carry VERSION for real Portage: {text:?}"
    );
    assert!(blocks[1].contains("CPV: dev-libs/foo-1.0"));
    assert!(blocks[1].contains("SLOT: 0"));
}

#[test]
fn write_packages_index_entry_replaces_an_existing_entry_for_a_rebuild() {
    let tmp = tempdir();
    write_packages_index_entry(
        &tmp,
        "dev-libs/foo-1.0",
        &[
            ("CPV", "dev-libs/foo-1.0"),
            ("SLOT", "0"),
            ("BUILD_TIME", "100"),
        ],
        None,
    )
    .unwrap();
    write_packages_index_entry(
        &tmp,
        "dev-libs/foo-1.0",
        &[
            ("CPV", "dev-libs/foo-1.0"),
            ("SLOT", "0"),
            ("BUILD_TIME", "200"),
        ],
        None,
    )
    .unwrap();

    let text = std::fs::read_to_string(tmp.join("Packages")).unwrap();
    let blocks: Vec<&str> = text.trim().split("\n\n").collect();
    assert_eq!(blocks.len(), 2, "still header + a single entry: {text:?}");
    assert!(blocks[1].contains("BUILD_TIME: 200"));
    assert!(!text.contains("BUILD_TIME: 100"));
}

#[test]
fn write_packages_index_entry_preserves_other_entries() {
    let tmp = tempdir();
    write_packages_index_entry(
        &tmp,
        "dev-libs/foo-1.0",
        &[("CPV", "dev-libs/foo-1.0"), ("SLOT", "0")],
        None,
    )
    .unwrap();
    write_packages_index_entry(
        &tmp,
        "dev-libs/bar-2.0",
        &[("CPV", "dev-libs/bar-2.0"), ("SLOT", "0")],
        None,
    )
    .unwrap();

    let text = std::fs::read_to_string(tmp.join("Packages")).unwrap();
    assert!(text.contains("CPV: dev-libs/foo-1.0"));
    assert!(text.contains("CPV: dev-libs/bar-2.0"));
}

fn compress_index_snapshot(features: &str) -> portage_profile::HeaderSnapshot {
    vec![("FEATURES".to_string(), Some(features.to_string()))]
}

/// Portage's `_pkgindex_write` writes `Packages.gz` (same bytes as
/// `Packages`) when `compress-index` is in the resolved `FEATURES`,
/// with Python's `GzipFile(filename="", mtime=TIMESTAMP)` header: no
/// original-filename field, mtime = the index `TIMESTAMP`, level 9
/// (`XFL` 2), OS 255. The lock file is gone afterwards, like Portage's
/// `unlockfile` with the implied `unlinkfile=1`.
// Portage: bintree.py, _pkgindex_write; locks.py, unlockfile
#[test]
fn write_packages_index_entry_writes_packages_gz_under_compress_index() {
    use std::io::Read as _;
    let tmp = tempdir();
    write_packages_index_entry(
        &tmp,
        "dev-libs/foo-1.0",
        &[("CPV", "dev-libs/foo-1.0"), ("SLOT", "0")],
        Some(&compress_index_snapshot("sandbox compress-index")),
    )
    .unwrap();

    let text = std::fs::read_to_string(tmp.join("Packages")).unwrap();
    let timestamp: u64 = text
        .lines()
        .find(|l| l.starts_with("TIMESTAMP: "))
        .and_then(|l| l["TIMESTAMP: ".len()..].parse().ok())
        .expect("header carries TIMESTAMP");
    let gz = std::fs::read(tmp.join("Packages.gz")).expect("Packages.gz is written");
    assert!(gz.len() > 10, "a real gzip stream, not an empty file");
    assert_eq!(&gz[0..3], &[0x1f, 0x8b, 8], "gzip magic + deflate");
    assert_eq!(gz[3], 0, "no FNAME field (Portage passes filename=\"\")");
    assert_eq!(
        u32::from_le_bytes([gz[4], gz[5], gz[6], gz[7]]),
        timestamp as u32,
        "gzip header mtime is the index TIMESTAMP"
    );
    assert_eq!(gz[8], 2, "XFL for level 9, like Portage's default");
    assert_eq!(gz[9], 255, "unknown OS byte, like Python's gzip");
    let mut decoded = Vec::new();
    flate2::read::GzDecoder::new(&gz[..])
        .read_to_end(&mut decoded)
        .expect("Packages.gz decodes");
    assert_eq!(decoded, text.as_bytes(), "same content as Packages");
    assert!(
        !tmp.join(".Packages.portage_lockfile").exists(),
        "Portage unlinks the wantnewlockfile sibling on release"
    );
}

/// Without `compress-index` Portage unlinks a stale `Packages.gz`
/// (`ENOENT` ignored); the lock file goes just the same.
// Portage: bintree.py, _pkgindex_write; locks.py, unlockfile
#[test]
fn write_packages_index_entry_removes_a_stale_packages_gz_without_compress_index() {
    let tmp = tempdir();
    std::fs::write(tmp.join("Packages.gz"), b"stale").unwrap();
    write_packages_index_entry(
        &tmp,
        "dev-libs/foo-1.0",
        &[("CPV", "dev-libs/foo-1.0"), ("SLOT", "0")],
        Some(&compress_index_snapshot("sandbox -compress-index")),
    )
    .unwrap();
    assert!(
        !tmp.join("Packages.gz").exists(),
        "stale copy removed, like Portage's else branch"
    );
    assert!(
        !tmp.join(".Packages.portage_lockfile").exists(),
        "lock released as usual"
    );
}

/// A config-less (`None`) write has no resolved `FEATURES` to judge by,
/// so it neither creates nor removes `Packages.gz` — but the lock file
/// is still Portage's `wantnewlockfile` shape and goes.
// Portage: bintree.py, _pkgindex_write; locks.py, unlockfile
#[test]
fn write_packages_index_entry_leaves_packages_gz_alone_without_a_snapshot() {
    let tmp = tempdir();
    write_packages_index_entry(
        &tmp,
        "dev-libs/foo-1.0",
        &[("CPV", "dev-libs/foo-1.0"), ("SLOT", "0")],
        None,
    )
    .unwrap();
    assert!(!tmp.join("Packages.gz").exists(), "no snapshot, no copy");
    std::fs::write(tmp.join("Packages.gz"), b"stale").unwrap();
    write_packages_index_entry(
        &tmp,
        "dev-libs/bar-2.0",
        &[("CPV", "dev-libs/bar-2.0"), ("SLOT", "0")],
        None,
    )
    .unwrap();
    assert_eq!(
        std::fs::read(tmp.join("Packages.gz")).unwrap(),
        b"stale",
        "a stale copy survives a snapshot-less write"
    );
    assert!(
        !tmp.join(".Packages.portage_lockfile").exists(),
        "lock released as usual"
    );
}

#[test]
fn omit_stanza_default_omits_only_exact_slot_and_eapi_zero() {
    // Only the exact `"0"` is default; anything else passes through.
    assert_eq!(omit_stanza_default("SLOT", "0"), "");
    assert_eq!(omit_stanza_default("SLOT", ""), "");
    assert_eq!(omit_stanza_default("SLOT", "1"), "1");
    assert_eq!(omit_stanza_default("SLOT", "0/1"), "0/1");
    assert_eq!(omit_stanza_default("EAPI", "0"), "");
    assert_eq!(omit_stanza_default("EAPI", "8"), "8");
    assert_eq!(omit_stanza_default("USE", "0"), "0");
    assert_eq!(omit_stanza_default("SIZE", "0"), "0");
}

fn probe_shaped_stanza(slot: &str) -> BuiltBinpkgStanza<'_> {
    // Expected values from Portage (container bed): the probe's stanza
    // shape, with only `SLOT` varying.
    BuiltBinpkgStanza {
        bdepend: "",
        build_id: "1",
        build_time: "1790533433",
        cpv: "l32/dep-a-1.0",
        defined_phases: "install",
        depend: "",
        eapi: "8",
        idepend: "",
        iuse: "",
        keywords: "amd64",
        license: "GPL-2",
        masked_use: "",
        md5: "45ee79b46260208582e042d087ad6fff",
        blake2b: "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
        path: "l32/dep-a/dep-a-1.0-1.gpkg.tar",
        pdepend: "",
        properties: "",
        provides: "",
        rdepend: "",
        repo_revisions: "{}",
        requires: "",
        restrict: "",
        sha1: "dcb4b4b5cd72b7f1c8d839c82eb94ffb12374776",
        sha512: "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210",
        size: "10240",
        slot,
        use_flags: "abi_x86_64 amd64 elibc_glibc kernel_linux",
        user_patches: "",
        mtime: "1790533434",
        repository: "l32",
    }
}

#[test]
fn stanza_bytes_for_default_slot_omit_slot_and_keep_all_digests() {
    let stanza = probe_shaped_stanza("0");
    let text = format_packages_entry(&built_binpkg_stanza_fields(&stanza));
    assert_eq!(
        text,
        "BLAKE2B: 0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef\n\
             BUILD_ID: 1\n\
             BUILD_TIME: 1790533433\n\
             CPV: l32/dep-a-1.0\n\
             DEFINED_PHASES: install\n\
             EAPI: 8\n\
             KEYWORDS: amd64\n\
             LICENSE: GPL-2\n\
             MD5: 45ee79b46260208582e042d087ad6fff\n\
             PATH: l32/dep-a/dep-a-1.0-1.gpkg.tar\n\
             REPO_REVISIONS: {}\n\
             SHA1: dcb4b4b5cd72b7f1c8d839c82eb94ffb12374776\n\
             SHA512: fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210\n\
             SIZE: 10240\n\
             USE: abi_x86_64 amd64 elibc_glibc kernel_linux\n\
             MTIME: 1790533434\n\
             REPO: l32\n"
    );
}

#[test]
fn stanza_bytes_for_nondefault_slot_write_it_between_size_and_use() {
    let stanza = probe_shaped_stanza("1");
    let text = format_packages_entry(&built_binpkg_stanza_fields(&stanza));
    assert!(text.contains("\nSIZE: 10240\nSLOT: 1\nUSE: "), "{text:?}");
    assert!(text.contains("MD5: 45ee79b46260208582e042d087ad6fff\n"));
    assert!(text.contains("SHA1: dcb4b4b5cd72b7f1c8d839c82eb94ffb12374776\n"));
    assert!(text.contains("BLAKE2B: 0123456789abcdef"));
    assert!(text.contains("SHA512: fedcba9876543210"));
}

#[test]
fn stanza_field_sort_matches_portage_keys_sort_with_mtime_repo_last() {
    // A shuffled key set must come out in exactly the probe's order.
    let mut fields: Vec<(&'static str, &str)> = vec![
        ("REPO", "l32"),
        ("SLOT", "1"),
        ("MTIME", "1"),
        ("EAPI", "8"),
        ("REPO_REVISIONS", "{}"),
        ("CPV", "l32/dep-a-1.0"),
        ("BDEPEND", "x"),
        ("USE", "u"),
        ("SIZE", "1"),
    ];
    sort_stanza_fields_for_write(&mut fields);
    let keys: Vec<&str> = fields.iter().map(|(k, _)| *k).collect();
    assert_eq!(
        keys,
        vec![
            "BDEPEND",
            "CPV",
            "EAPI",
            "REPO_REVISIONS",
            "SIZE",
            "SLOT",
            "USE",
            "MTIME",
            "REPO",
        ]
    );
}

#[test]
fn quickpkg_from_vdb_writes_portage_ordered_stanza_with_eapi_and_repo_revisions() {
    // Expected values from Portage (container probe): vdb `EAPI`/`REPO_REVISIONS`
    // carried verbatim, `repository` as last key `REPO`, sorted key order,
    // no `PF`/`CATEGORY`/`SLOT` lines.
    let tmp = tempdir();
    let root = tmp.join("root");
    let portage_tmpdir = tmp.join("tmp");
    let scratch = tmp.join("scratch");
    let options = PackageOptions {
        debug: false,
        pkgdir: tmp.join("pkgdir"),
        distdir: tmp.join("distdir"),
        shell: ebuild_phases::ShellBackend::default(),
        binpkg_compress: "bzip2".to_string(),
        binpkg_format: "xpak".to_string(),
        ..PackageOptions::default()
    };
    std::fs::create_dir_all(root.join("etc")).unwrap();
    std::fs::create_dir_all(&portage_tmpdir).unwrap();
    std::fs::write(root.join("etc/probe.conf"), "probe\n").unwrap();

    let vdb_dir = root.join("var/db/pkg/dev-libs/probe-1.0");
    std::fs::create_dir_all(&vdb_dir).unwrap();
    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/repo");
    std::fs::copy(
        repo_root.join("dev-libs/packagepkg/packagepkg-1.0.ebuild"),
        vdb_dir.join("probe-1.0.ebuild"),
    )
    .unwrap();
    for (name, content) in [
        ("EAPI", "8\n"),
        ("SLOT", "0\n"),
        ("CATEGORY", "dev-libs\n"),
        ("PF", "probe-1.0\n"),
        ("KEYWORDS", "amd64\n"),
        ("LICENSE", "GPL-2\n"),
        ("USE", "amd64\n"),
        ("BUILD_TIME", "1790541998\n"),
        ("REPO_REVISIONS", "{}\n"),
        ("repository", "testrepo\n"),
        ("CONTENTS", "obj /etc/probe.conf\n"),
    ] {
        std::fs::write(vdb_dir.join(name), content).unwrap();
    }

    let built = quickpkg_from_vdb(QuickpkgFromVdbArgs {
        root: &root,
        category: "dev-libs",
        package: "probe",
        pf: "probe-1.0",
        scratch_ebuild_dir: &scratch,
        portage_tmpdir: &portage_tmpdir,
        options: &options,
        config_protect: "",
        config_protect_mask: "",
    })
    .expect("quickpkg_from_vdb succeeds")
    .expect("archive built");
    assert_eq!(built, options.pkgdir.join("dev-libs/probe-1.0.tbz2"));

    let packages = std::fs::read_to_string(options.pkgdir.join("Packages")).unwrap();
    let stanza: Vec<&str> = packages
        .split("\n\n")
        .map(str::trim)
        .find(|block| block.lines().any(|l| l == "CPV: dev-libs/probe-1.0"))
        .expect("quickpkg stanza present")
        .lines()
        .collect();
    let keys: Vec<&str> = stanza
        .iter()
        .map(|l| l.split_once(": ").map(|(k, _)| k).unwrap_or(""))
        .collect();
    assert_eq!(
        keys,
        vec![
            "BLAKE2B",
            "BUILD_TIME",
            "CPV",
            "EAPI",
            "KEYWORDS",
            "LICENSE",
            "MD5",
            "PATH",
            "REPO_REVISIONS",
            "SHA1",
            "SHA512",
            "SIZE",
            "USE",
            "MTIME",
            "REPO",
        ],
        "quickpkg stanza keys must be real's sorted order: {stanza:?}"
    );
    assert!(
        stanza.contains(&"EAPI: 8"),
        "vdb EAPI must be carried like real's: {stanza:?}"
    );
    assert!(
        stanza.contains(&"REPO: testrepo"),
        "vdb repository must be carried as REPO last like real's: {stanza:?}"
    );
    assert!(
        stanza.contains(&"REPO_REVISIONS: {}"),
        "vdb REPO_REVISIONS must be carried verbatim: {stanza:?}"
    );
    assert!(
        stanza.contains(&"PATH: dev-libs/probe-1.0.tbz2"),
        "PATH must be relative to PKGDIR: {stanza:?}"
    );
    assert!(
        !stanza.iter().any(|l| l.starts_with("SLOT:")),
        "default SLOT must be omitted like real's: {stanza:?}"
    );
    assert!(
        !stanza
            .iter()
            .any(|l| l.starts_with("PF:") || l.starts_with("CATEGORY:")),
        "PF/CATEGORY are not stanza keys in real's: {stanza:?}"
    );
}

#[test]
fn quickpkg_into_an_empty_pkgdir_writes_the_child_header_without_build_id() {
    // A `FEATURES=unmerge-backup` quickpkg into an empty `PKGDIR` must
    // write Portage's full settings-derived header (not just
    // `TIMESTAMP`/`VERSION`) and an entry without `BUILD_ID`, even in
    // the multi-instance layout whose filename carries `-1`.
    // Portage: bintree.py, _update_pkgindex_header (`:2375`), inject
    // (`:1910`) via bin/quickpkg (`:243`); the entry is
    // `_pkgindex_entry` (`:2289`) from an archive with no `BUILD_ID`,
    // while the `-1` filename comes from `_allocate_filename_multi`
    // (`:2607`); the header arrives through the quickpkg child's
    // re-resolved settings (vartree.py, `_quickpkg_dblink`, `:6297`).
    let tmp = tempdir();
    let root = tmp.join("root");
    let portage_tmpdir = tmp.join("tmp");
    let scratch = tmp.join("scratch");
    let mut config = portage_profile::Config::default();
    for (k, v) in [("ARCH", "amd64"), ("CHOST", "x86_64-pc-linux-gnu")] {
        config.other_vars.insert(k.to_string(), v.to_string());
    }
    config.accept_keywords = ["amd64".to_string()].into_iter().collect();
    config.use_expand_implicit = ["ARCH".to_string()].into_iter().collect();
    config.use_expand_unprefixed = ["ARCH".to_string()].into_iter().collect();
    config.incremental_sources.insert(
        "FEATURES".to_string(),
        vec![
            vec!["sandbox".to_string()],
            vec!["unmerge-backup".to_string(), "-sandbox".to_string()],
        ],
    );
    config.pkgindex_env_raw.insert(
        "FEATURES".to_string(),
        "unmerge-backup -sandbox".to_string(),
    );
    config.accept_raw_layers.push((
        portage_profile::AcceptRawLayer::Defaults,
        "ACCEPT_LICENSE".to_string(),
        vec!["-*".to_string(), "@FREE".to_string()],
    ));
    config.pkgindex_profile = "default/linux/amd64/23.0/systemd".to_string();
    let snapshot = portage_profile::pkgindex_header(&config);

    let mut options = PackageOptions {
        debug: false,
        pkgdir: tmp.join("pkgdir"),
        distdir: tmp.join("distdir"),
        shell: ebuild_phases::ShellBackend::default(),
        binpkg_compress: "bzip2".to_string(),
        binpkg_format: "xpak".to_string(),
        binpkg_multi_instance: true,
        ..PackageOptions::default()
    };
    options.pkgindex_header = Some(snapshot.clone());
    std::fs::create_dir_all(root.join("etc")).unwrap();
    std::fs::create_dir_all(&portage_tmpdir).unwrap();
    std::fs::write(root.join("etc/probe.conf"), "probe\n").unwrap();

    let vdb_dir = root.join("var/db/pkg/dev-libs/probe-1.0");
    std::fs::create_dir_all(&vdb_dir).unwrap();
    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/repo");
    std::fs::copy(
        repo_root.join("dev-libs/packagepkg/packagepkg-1.0.ebuild"),
        vdb_dir.join("probe-1.0.ebuild"),
    )
    .unwrap();
    for (name, content) in [
        ("EAPI", "8\n"),
        ("SLOT", "0\n"),
        ("CATEGORY", "dev-libs\n"),
        ("PF", "probe-1.0\n"),
        ("KEYWORDS", "amd64\n"),
        ("USE", "amd64\n"),
        ("BUILD_TIME", "1790541998\n"),
        ("CONTENTS", "obj /etc/probe.conf\n"),
    ] {
        std::fs::write(vdb_dir.join(name), content).unwrap();
    }

    let built = quickpkg_from_vdb(QuickpkgFromVdbArgs {
        root: &root,
        category: "dev-libs",
        package: "probe",
        pf: "probe-1.0",
        scratch_ebuild_dir: &scratch,
        portage_tmpdir: &portage_tmpdir,
        options: &options,
        config_protect: "",
        config_protect_mask: "",
    })
    .expect("quickpkg_from_vdb succeeds")
    .expect("archive built");
    assert_eq!(
        built,
        options.pkgdir.join("dev-libs/probe/probe-1.0-1.xpak")
    );

    let packages = std::fs::read_to_string(options.pkgdir.join("Packages")).unwrap();
    let mut blocks = packages.trim().split("\n\n");
    let header_block = blocks.next().expect("header block present");
    let entry_block = blocks.next().expect("entry block present");
    assert!(blocks.next().is_none(), "one entry only: {packages:?}");

    let header_keys: Vec<&str> = header_block
        .lines()
        .map(|l| l.split_once(": ").map(|(k, _)| k).unwrap_or(""))
        .collect();
    let mut expected: Vec<&str> = snapshot
        .child
        .iter()
        .filter(|(_, v)| v.is_some())
        .map(|(k, _)| k.as_str())
        .chain(["TIMESTAMP", "PACKAGES"])
        .collect();
    expected.sort_unstable();
    assert_eq!(header_keys, expected, "child header keys: {header_block:?}");
    assert!(
        header_block.contains("PACKAGES: 1"),
        "entry count is rewritten on every inject: {header_block:?}"
    );
    assert!(
        !entry_block.lines().any(|l| l.starts_with("BUILD_ID:")),
        "a quickpkg entry carries no BUILD_ID like Portage's: {entry_block:?}"
    );
    assert!(
        entry_block.contains("PATH: dev-libs/probe/probe-1.0-1.xpak"),
        "the multi-instance filename still lands in PATH: {entry_block:?}"
    );
}

#[test]
fn real_package_builds_a_real_xpak_tbz2_and_a_real_packages_entry() {
    let tmp = tempdir();
    let root = tmp.join("root");
    let portage_tmpdir = tmp.join("tmp");
    let options = PackageOptions {
        debug: false,
        pkgdir: tmp.join("pkgdir"),
        distdir: tmp.join("distdir"),
        shell: ebuild_phases::ShellBackend::default(),
        // Pinned to "bzip2" (not the default "zstd") so this test doesn't
        // depend on the host having `zstd` installed.
        binpkg_compress: "bzip2".to_string(),
        // Pinned explicitly: the point of this test is the xpak path,
        // not the (now gpkg) default.
        binpkg_format: "xpak".to_string(),
        ..PackageOptions::default()
    };
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&portage_tmpdir).unwrap();

    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/repo");
    let ebuild = repo_root.join("dev-libs/packagepkg/packagepkg-1.0.ebuild");

    let status = run_package(RunPackageArgs {
        ebuild_path: &ebuild,
        root: &root,
        portage_tmpdir: &portage_tmpdir,
        options: &options,
        build_env: &[],
        use_flags: "",
        skip_noop_src_phases: false,
        skip_pretend: false,
    })
    .expect("run_package succeeds");
    assert_eq!(status, 0);

    // A genuine bzip2+tar+XPAK file: Portage's `xpak.py` writes an
    // `XPAKPACK` magic marker right before the appended metadata blob.
    let binpkg_path = options.pkgdir.join("dev-libs/packagepkg-1.0.tbz2");
    let binpkg_bytes =
        std::fs::read(&binpkg_path).unwrap_or_else(|e| panic!("{}: {e}", binpkg_path.display()));
    assert!(!binpkg_bytes.is_empty());
    assert!(
        binpkg_bytes.windows(8).any(|w| w == b"XPAKPACK"),
        "real XPAKPACK magic not found in {}",
        binpkg_path.display()
    );

    // The binpkg reader sees it immediately -- the point of writing a
    // Packages entry in the exact format that reader parses.
    let index = portage_repo::BinaryIndex::from_pkgdir(&options.pkgdir);
    let candidates = portage_repo::list_binary_candidates(&index, "dev-libs", "packagepkg");
    assert_eq!(candidates.len(), 1);
    let candidate = &candidates[0];
    assert_eq!(candidate.version, "1.0");
    assert_eq!(candidate.slot, "0");
    assert_eq!(candidate.keywords, vec!["amd64".to_string()]);

    // The fixture's md5-cache RDEPEND came through into the index too.
    let metadata = portage_repo::read_binary_metadata(&index, "dev-libs", "packagepkg", "1.0")
        .expect("binary metadata entry exists");
    assert_eq!(
        metadata.get("RDEPEND").map(String::as_str),
        Some("dev-libs/samepkg")
    );

    // Both fixed digests are written; without them integrity checks would
    // be silently skipped for anyone fetching this file as a remote binhost.
    // (`md5::Digest` is the shared trait both hashers implement.)
    use md5::Digest as _;
    let expected_md5: String = md5::Md5::digest(&binpkg_bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let expected_sha1: String = sha1::Sha1::digest(&binpkg_bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    assert_eq!(
        metadata.get("MD5").map(String::as_str),
        Some(expected_md5.as_str())
    );
    assert_eq!(
        metadata.get("SHA1").map(String::as_str),
        Some(expected_sha1.as_str())
    );
    for algo in ["BLAKE2B", "SHA512"] {
        let expected = crate::binpkg::bytes_hex_digest(&binpkg_bytes, algo).unwrap();
        assert_eq!(
            metadata.get(algo).map(String::as_str),
            Some(expected.as_str()),
            "{algo}"
        );
    }
}

#[test]
fn package_after_install_writes_the_resolved_use_flags_into_the_packages_index() {
    // Resolved `USE` flags pass straight through to the index `USE` field.
    let tmp = tempdir();
    let root = tmp.join("root");
    let portage_tmpdir = tmp.join("tmp");
    let options = PackageOptions {
        debug: false,
        pkgdir: tmp.join("pkgdir"),
        distdir: tmp.join("distdir"),
        shell: ebuild_phases::ShellBackend::default(),
        binpkg_compress: "bzip2".to_string(),
        ..PackageOptions::default()
    };
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&portage_tmpdir).unwrap();

    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/repo");
    let ebuild = repo_root.join("dev-libs/packagepkg/packagepkg-1.0.ebuild");

    let status = ebuild_phases::run_commands(ebuild_phases::RunCommandsArgs {
        ebuild_path: &ebuild,
        commands: &["install"],
        root: &root,
        portage_tmpdir: &portage_tmpdir,
        distdir: &options.distdir,
        debug: options.debug,
        config_root: &options.config_root,
        shell: options.shell,
        log_file: ebuild_phases::PhaseLog::Inherit,
        skip_noop_src_phases: false,
        skip_pretend: false,
        build_env: &[],
    })
    .expect("install succeeds");
    assert_eq!(status, 0);

    let status = package_after_install(PackageAfterInstallArgs {
        ebuild_path: &ebuild,
        root: &root,
        portage_tmpdir: &portage_tmpdir,
        options: &options,
        use_flags: "foo bar",
        per_entry_binpkg_multi_instance: options.binpkg_multi_instance,
        captured_log: Some(&tmp.join("captured.log")),
    })
    .expect("package_after_install succeeds");
    assert_eq!(status, 0);
    let log = std::fs::read_to_string(tmp.join("captured.log")).unwrap();
    assert!(log.contains("Done."), "packaging output: {log}");

    let index = portage_repo::BinaryIndex::from_pkgdir(&options.pkgdir);
    let metadata = portage_repo::read_binary_metadata(&index, "dev-libs", "packagepkg", "1.0")
        .expect("binary metadata entry exists");
    assert_eq!(metadata.get("USE").map(String::as_str), Some("foo bar"));
}

#[test]
fn package_after_install_stanza_omits_default_slot_and_writes_all_digests() {
    // Expected values from Portage (container probe): no `SLOT` line for the
    // default slot, both fixed digests, translated `MTIME` key.
    let tmp = tempdir();
    let root = tmp.join("root");
    let portage_tmpdir = tmp.join("tmp");
    let options = PackageOptions {
        debug: false,
        pkgdir: tmp.join("pkgdir"),
        distdir: tmp.join("distdir"),
        shell: ebuild_phases::ShellBackend::default(),
        binpkg_compress: "bzip2".to_string(),
        ..PackageOptions::default()
    };
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&portage_tmpdir).unwrap();

    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/repo");
    let ebuild = repo_root.join("dev-libs/packagepkg/packagepkg-1.0.ebuild");

    let status = ebuild_phases::run_commands(ebuild_phases::RunCommandsArgs {
        ebuild_path: &ebuild,
        commands: &["install"],
        root: &root,
        portage_tmpdir: &portage_tmpdir,
        distdir: &options.distdir,
        debug: options.debug,
        config_root: &options.config_root,
        shell: options.shell,
        log_file: ebuild_phases::PhaseLog::Inherit,
        skip_noop_src_phases: false,
        skip_pretend: false,
        build_env: &[],
    })
    .expect("install succeeds");
    assert_eq!(status, 0);

    let status = package_after_install(PackageAfterInstallArgs {
        ebuild_path: &ebuild,
        root: &root,
        portage_tmpdir: &portage_tmpdir,
        options: &options,
        use_flags: "",
        per_entry_binpkg_multi_instance: options.binpkg_multi_instance,
        captured_log: None,
    })
    .expect("package_after_install succeeds");
    assert_eq!(status, 0);

    let packages = std::fs::read_to_string(options.pkgdir.join("Packages")).unwrap();
    assert!(
        !packages.lines().any(|l| l.starts_with("SLOT:")),
        "default SLOT must be omitted like real's: {packages:?}"
    );
    assert!(
        packages.lines().any(|l| l.starts_with("MD5: ")),
        "fixed MD5 digest missing: {packages:?}"
    );
    assert!(
        packages.lines().any(|l| l.starts_with("SHA1: ")),
        "fixed SHA1 digest missing: {packages:?}"
    );
    assert!(
        packages.lines().any(|l| l.starts_with("BLAKE2B: ")),
        "BLAKE2B digest missing: {packages:?}"
    );
    assert!(
        packages.lines().any(|l| l.starts_with("SHA512: ")),
        "SHA512 digest missing: {packages:?}"
    );
    assert!(
        packages.lines().any(|l| l.starts_with("MTIME: ")),
        "translated MTIME key missing: {packages:?}"
    );
    assert!(
        !packages.lines().any(|l| l.starts_with("_mtime_:")),
        "internal _mtime_ key must never be written: {packages:?}"
    );
}

/// `FEATURES=unmerge-backup` / `quickpkg` with `BINPKG_FORMAT=gpkg`: the
/// installed files and the vdb entry become a gpkg through the natively
/// routed `gpkg-helper.py compress`.
#[test]
fn quickpkg_from_vdb_with_gpkg_format_builds_a_readable_gpkg() {
    let tmp = tempdir();
    let root = tmp.join("root");
    let portage_tmpdir = tmp.join("tmp");
    let scratch = tmp.join("scratch");
    let options = PackageOptions {
        debug: false,
        pkgdir: tmp.join("pkgdir"),
        distdir: tmp.join("distdir"),
        shell: ebuild_phases::ShellBackend::default(),
        // Not the default zstd: the test must not need zstd installed.
        binpkg_compress: "bzip2".to_string(),
        binpkg_format: "gpkg".to_string(),
        ..PackageOptions::default()
    };
    std::fs::create_dir_all(root.join("etc")).unwrap();
    std::fs::create_dir_all(&portage_tmpdir).unwrap();
    std::fs::write(root.join("etc/probe.conf"), "probe\n").unwrap();

    let vdb_dir = root.join("var/db/pkg/dev-libs/probe-1.0");
    std::fs::create_dir_all(&vdb_dir).unwrap();
    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/repo");
    std::fs::copy(
        repo_root.join("dev-libs/packagepkg/packagepkg-1.0.ebuild"),
        vdb_dir.join("probe-1.0.ebuild"),
    )
    .unwrap();
    for (name, content) in [
        ("EAPI", "8\n"),
        ("SLOT", "0\n"),
        ("CATEGORY", "dev-libs\n"),
        ("PF", "probe-1.0\n"),
        ("KEYWORDS", "amd64\n"),
        ("LICENSE", "GPL-2\n"),
        ("USE", "amd64\n"),
        ("BUILD_TIME", "1790541998\n"),
        ("REPO_REVISIONS", "{}\n"),
        ("repository", "testrepo\n"),
        ("CONTENTS", "obj /etc/probe.conf\n"),
    ] {
        std::fs::write(vdb_dir.join(name), content).unwrap();
    }

    let built = quickpkg_from_vdb(QuickpkgFromVdbArgs {
        root: &root,
        category: "dev-libs",
        package: "probe",
        pf: "probe-1.0",
        scratch_ebuild_dir: &scratch,
        portage_tmpdir: &portage_tmpdir,
        options: &options,
        config_protect: "",
        config_protect_mask: "",
    })
    .expect("quickpkg_from_vdb succeeds")
    .expect("archive built");
    assert_eq!(built, options.pkgdir.join("dev-libs/probe-1.0.gpkg.tar"));
    let meta = crate::binpkg::read_gpkg_metadata(&built)
        .expect("portuale's gpkg reader parses the native writer's output");
    assert_eq!(meta.get("PF").map(String::as_str), Some("probe-1.0"));
    assert_eq!(meta.get("CATEGORY").map(String::as_str), Some("dev-libs"));
}

#[test]
fn real_package_with_gpkg_format_builds_a_real_gpkg_tar_this_pilots_reader_round_trips() {
    let tmp = tempdir();
    let root = tmp.join("root");
    let portage_tmpdir = tmp.join("tmp");
    let options = PackageOptions {
        debug: false,
        pkgdir: tmp.join("pkgdir"),
        distdir: tmp.join("distdir"),
        shell: ebuild_phases::ShellBackend::default(),
        binpkg_format: "gpkg".to_string(),
        // Pinned to "bzip2" (not the default "zstd") so this test doesn't
        // depend on `zstd` being installed.
        binpkg_compress: "bzip2".to_string(),
        ..PackageOptions::default()
    };
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&portage_tmpdir).unwrap();

    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/repo");
    let ebuild = repo_root.join("dev-libs/packagepkg/packagepkg-1.0.ebuild");

    let status = run_package(RunPackageArgs {
        ebuild_path: &ebuild,
        root: &root,
        portage_tmpdir: &portage_tmpdir,
        options: &options,
        build_env: &[],
        use_flags: "",
        skip_noop_src_phases: false,
        skip_pretend: false,
    })
    .expect("run_package succeeds");
    assert_eq!(status, 0);

    // A genuine `.gpkg.tar`: an outer tar of the `gpkg-1` marker, the
    // compressed `metadata.tar`/`image.tar`, and a `Manifest`.
    let binpkg_path = options.pkgdir.join("dev-libs/packagepkg-1.0.gpkg.tar");
    assert!(
        binpkg_path.is_file(),
        "{} should exist",
        binpkg_path.display()
    );

    // The round trip: portuale's own gpkg reader reads back what the helper wrote.
    let scalar = crate::binpkg::read_gpkg_metadata(&binpkg_path)
        .expect("portuale's gpkg reader parses the real writer's output");
    assert_eq!(scalar.get("SLOT").map(String::as_str), Some("0"));
    assert_eq!(scalar.get("CATEGORY").map(String::as_str), Some("dev-libs"));
    assert_eq!(scalar.get("PF").map(String::as_str), Some("packagepkg-1.0"));
    // The dep strings went from `build-info` into `metadata.tar`.
    assert_eq!(
        scalar.get("RDEPEND").map(|s| s.trim()),
        Some("dev-libs/samepkg")
    );

    // A `Packages` entry was written with the gpkg `PATH` field, so
    // `--pretend --usepkg` resolves it the same as an xpak binpkg.
    let packages = std::fs::read_to_string(options.pkgdir.join("Packages")).unwrap();
    assert!(
        packages.contains("PATH: dev-libs/packagepkg-1.0.gpkg.tar"),
        "gpkg entry needs a PATH field: {packages:?}"
    );
    let index = portage_repo::BinaryIndex::from_pkgdir(&options.pkgdir);
    let candidates = portage_repo::list_binary_candidates(&index, "dev-libs", "packagepkg");
    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0].version, "1.0");

    // The directory scan reads the file directly: the just-written entry's
    // `_mtime_`/`SIZE` still agree with the file, so this hits the
    // mtime-staleness fast path rather than re-parsing the archive.
    let scanned =
        crate::binpkg::populate_local_pkgdir(&options.pkgdir, true, false).expect("scan succeeds");
    assert_eq!(scanned.len(), 1);
    assert_eq!(
        scanned[0].get("CPV").map(String::as_str),
        Some("dev-libs/packagepkg-1.0")
    );
}

#[test]
fn real_package_with_binpkg_multi_instance_writes_the_cat_pn_subdir_layout() {
    let tmp = tempdir();
    let root = tmp.join("root");
    let portage_tmpdir = tmp.join("tmp");
    let options = PackageOptions {
        debug: false,
        pkgdir: tmp.join("pkgdir"),
        distdir: tmp.join("distdir"),
        shell: ebuild_phases::ShellBackend::default(),
        binpkg_format: "gpkg".to_string(),
        binpkg_compress: "bzip2".to_string(),
        binpkg_multi_instance: true,
        ..PackageOptions::default()
    };
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&portage_tmpdir).unwrap();

    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/repo");
    let ebuild = repo_root.join("dev-libs/packagepkg/packagepkg-1.0.ebuild");

    // Build it twice -- multi-instance keeps both builds under distinct
    // `BUILD_ID`s instead of overwriting the same bare filename.
    let status = run_package(RunPackageArgs {
        ebuild_path: &ebuild,
        root: &root,
        portage_tmpdir: &portage_tmpdir,
        options: &options,
        build_env: &[],
        use_flags: "",
        skip_noop_src_phases: false,
        skip_pretend: false,
    })
    .expect("run_package succeeds");
    assert_eq!(status, 0);
    let status = run_package(RunPackageArgs {
        ebuild_path: &ebuild,
        root: &root,
        portage_tmpdir: &portage_tmpdir,
        options: &options,
        build_env: &[],
        use_flags: "",
        skip_noop_src_phases: false,
        skip_pretend: false,
    })
    .expect("run_package succeeds");
    assert_eq!(status, 0);

    // `<pkgdir>/<cat>/<pn>/<pf>-<build_id>.gpkg.tar`, not a bare name.
    let first = options
        .pkgdir
        .join("dev-libs/packagepkg/packagepkg-1.0-1.gpkg.tar");
    let second = options
        .pkgdir
        .join("dev-libs/packagepkg/packagepkg-1.0-2.gpkg.tar");
    assert!(first.is_file(), "{} should exist", first.display());
    assert!(second.is_file(), "{} should exist", second.display());
    // Neither the bare single-instance name nor the old (wrong)
    // one-level multi-instance name was written.
    assert!(
        !options
            .pkgdir
            .join("dev-libs/packagepkg-1.0.gpkg.tar")
            .exists()
    );
    assert!(
        !options
            .pkgdir
            .join("dev-libs/packagepkg-1.0-1.gpkg.tar")
            .exists()
    );

    // Each archive's embedded `build-info/BUILD_ID` must match its own
    // filename suffix.
    let first_meta = crate::binpkg::read_gpkg_metadata(&first).expect("reads metadata");
    assert_eq!(first_meta.get("BUILD_ID").map(String::as_str), Some("1"));
    let second_meta = crate::binpkg::read_gpkg_metadata(&second).expect("reads metadata");
    assert_eq!(second_meta.get("BUILD_ID").map(String::as_str), Some("2"));

    // Both builds' entries survive: PATH-keyed dedup, not CPV-keyed.
    let packages = std::fs::read_to_string(options.pkgdir.join("Packages")).unwrap();
    assert!(packages.contains("PATH: dev-libs/packagepkg/packagepkg-1.0-1.gpkg.tar"));
    assert!(packages.contains("PATH: dev-libs/packagepkg/packagepkg-1.0-2.gpkg.tar"));
    assert!(packages.contains("BUILD_ID: 1"));
    assert!(packages.contains("BUILD_ID: 2"));

    // The scan walks the subdir, keeps each build's BUILD_ID, and CPV stays
    // the bare `cat/pf` (downstream splits `PF` from `CPV`, like Portage).
    let scanned =
        crate::binpkg::populate_local_pkgdir(&options.pkgdir, true, false).expect("scan succeeds");
    assert_eq!(scanned.len(), 2);
    let build_ids: std::collections::HashSet<&str> = scanned
        .iter()
        .map(|e| e.get("BUILD_ID").map(String::as_str).unwrap_or(""))
        .collect();
    assert_eq!(build_ids, std::collections::HashSet::from(["1", "2"]));
    for entry in &scanned {
        assert_eq!(
            entry.get("CPV").map(String::as_str),
            Some("dev-libs/packagepkg-1.0")
        );
    }
}

/// Expected values from Portage: after a package step `build-info` holds
/// `BINPKGMD5` and, when the archive carries one, `BUILD_ID`.
#[test]
fn package_records_binpkgmd5_and_build_id_in_build_info_like_portage() {
    let tmp = tempdir();
    let root = tmp.join("root");
    let portage_tmpdir = tmp.join("tmp");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&portage_tmpdir).unwrap();
    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/repo");
    let ebuild = repo_root.join("dev-libs/packagepkg/packagepkg-1.0.ebuild");
    let build_info = ebuild_phases::compute_environment(&ebuild, &portage_tmpdir)
        .unwrap()
        .build_info();

    for (multi, archive, build_id) in [
        (false, "dev-libs/packagepkg-1.0.gpkg.tar", None),
        (
            true,
            "dev-libs/packagepkg/packagepkg-1.0-1.gpkg.tar",
            Some("1\n"),
        ),
    ] {
        let options = PackageOptions {
            debug: false,
            pkgdir: tmp.join(format!("pkgdir-{multi}")),
            distdir: tmp.join("distdir"),
            shell: ebuild_phases::ShellBackend::default(),
            binpkg_format: "gpkg".to_string(),
            binpkg_compress: "bzip2".to_string(),
            binpkg_multi_instance: multi,
            ..PackageOptions::default()
        };
        let status = run_package(RunPackageArgs {
            ebuild_path: &ebuild,
            root: &root,
            portage_tmpdir: &portage_tmpdir,
            options: &options,
            build_env: &[],
            use_flags: "",
            skip_noop_src_phases: false,
            skip_pretend: false,
        })
        .expect("run_package succeeds");
        assert_eq!(status, 0);
        let archive = options.pkgdir.join(archive);
        let md5 = crate::ebuild_merge::md5_hex(&archive).unwrap();
        assert_eq!(
            std::fs::read_to_string(build_info.join("BINPKGMD5")).unwrap(),
            format!("{md5}\n"),
            "multi={multi}"
        );
        let packages = std::fs::read_to_string(options.pkgdir.join("Packages")).unwrap();
        assert!(packages.contains(&format!("MD5: {md5}")), "{packages}");
        assert_eq!(
            std::fs::read_to_string(build_info.join("BUILD_ID"))
                .ok()
                .as_deref(),
            build_id,
            "multi={multi}"
        );
    }
}

#[test]
fn real_multi_instance_xpak_uses_the_dot_xpak_extension_and_scans_back() {
    // An xpak multi-instance binpkg is `<pkgdir>/<cat>/<pn>/<pf>-<id>.xpak`:
    // the `.xpak` extension, byte-identical to a `.tbz2`. The index-less
    // scan must walk the subdir and carry `BUILD_ID` back.
    let tmp = tempdir();
    let root = tmp.join("root");
    let portage_tmpdir = tmp.join("tmp");
    let options = PackageOptions {
        debug: false,
        pkgdir: tmp.join("pkgdir"),
        distdir: tmp.join("distdir"),
        shell: ebuild_phases::ShellBackend::default(),
        binpkg_format: "xpak".to_string(),
        binpkg_multi_instance: true,
        ..PackageOptions::default()
    };
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&portage_tmpdir).unwrap();

    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/repo");
    let ebuild = repo_root.join("dev-libs/packagepkg/packagepkg-1.0.ebuild");

    let status = run_package(RunPackageArgs {
        ebuild_path: &ebuild,
        root: &root,
        portage_tmpdir: &portage_tmpdir,
        options: &options,
        build_env: &[],
        use_flags: "",
        skip_noop_src_phases: false,
        skip_pretend: false,
    })
    .expect("run_package succeeds");
    assert_eq!(status, 0);

    let xpak = options
        .pkgdir
        .join("dev-libs/packagepkg/packagepkg-1.0-1.xpak");
    assert!(xpak.is_file(), "{} should exist", xpak.display());
    // Not a `.tbz2`, and not the wrong one-level name.
    assert!(!options.pkgdir.join("dev-libs/packagepkg-1.0.tbz2").exists());
    assert!(
        !options
            .pkgdir
            .join("dev-libs/packagepkg/packagepkg-1.0-1.tbz2")
            .exists()
    );

    // The `.xpak` file reads with the same reader as a `.tbz2`, and its
    // embedded `build-info/BUILD_ID` matches the filename suffix.
    let meta = crate::binpkg::read_xpak_metadata(&xpak).expect("reads xpak metadata");
    assert_eq!(meta.get("PF").map(String::as_str), Some("packagepkg-1.0"));
    assert_eq!(meta.get("BUILD_ID").map(String::as_str), Some("1"));

    // Drop the just-written index so the scan must parse the archive.
    let _ = std::fs::remove_file(options.pkgdir.join("Packages"));
    let scanned =
        crate::binpkg::populate_local_pkgdir(&options.pkgdir, true, false).expect("scan succeeds");
    assert_eq!(scanned.len(), 1);
    assert_eq!(
        scanned[0].get("CPV").map(String::as_str),
        Some("dev-libs/packagepkg-1.0")
    );
    assert_eq!(scanned[0].get("BUILD_ID").map(String::as_str), Some("1"));
    assert_eq!(
        scanned[0].get("PATH").map(String::as_str),
        Some("dev-libs/packagepkg/packagepkg-1.0-1.xpak")
    );
}

#[test]
fn a_failed_packaging_phase_never_touches_the_final_binpkg_path() {
    // `__dyn_package` only ever writes a same-directory temp file, so a
    // mid-write failure can never leave a corrupt archive at the
    // discoverable index path.
    let tmp = tempdir();
    let root = tmp.join("root");
    let portage_tmpdir = tmp.join("tmp");
    let options = PackageOptions {
        debug: false,
        pkgdir: tmp.join("pkgdir"),
        distdir: tmp.join("distdir"),
        shell: ebuild_phases::ShellBackend::default(),
        // An unresolvable compressor leaves PORTAGE_COMPRESSION_COMMAND
        // unset, so `__dyn_package` dies before ever opening the tar pipe:
        // a clean, deterministic failure that never touches the tmpfile.
        binpkg_compress: "made-up-codec".to_string(),
        // Pinned explicitly: the deterministic die this test needs is the
        // xpak tar pipe's guard, not the gpkg path.
        binpkg_format: "xpak".to_string(),
        ..PackageOptions::default()
    };
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&portage_tmpdir).unwrap();

    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/repo");
    let ebuild = repo_root.join("dev-libs/packagepkg/packagepkg-1.0.ebuild");

    // Sentinel content at the final path, standing in for a prior
    // successful build -- a failed re-package must never clobber it.
    let binpkg_path = options.pkgdir.join("dev-libs/packagepkg-1.0.tbz2");
    std::fs::create_dir_all(binpkg_path.parent().unwrap()).unwrap();
    std::fs::write(&binpkg_path, b"OLD-CONTENT").unwrap();

    let status = run_package(RunPackageArgs {
        ebuild_path: &ebuild,
        root: &root,
        portage_tmpdir: &portage_tmpdir,
        options: &options,
        build_env: &[],
        use_flags: "",
        skip_noop_src_phases: false,
        skip_pretend: false,
    })
    .expect("run_package returns Ok(status)");
    assert_ne!(
        status, 0,
        "packaging should fail with an unresolvable compressor"
    );

    assert_eq!(
        std::fs::read(&binpkg_path).unwrap(),
        b"OLD-CONTENT",
        "a failed packaging phase must not touch the final binpkg path"
    );
    // No stray temp file left behind either.
    let leftovers: Vec<_> = portage_util::read_dir_entries(binpkg_path.parent().unwrap())
        .unwrap()
        .into_iter()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.contains(".tmp"))
        .collect();
    assert!(leftovers.is_empty(), "leftover temp files: {leftovers:?}");
}

#[test]
fn run_package_with_src_phase_skip_runs_setup_then_install_only() {
    // The scheduler-driven `--buildpkgonly` path sets
    // `skip_noop_src_phases`, so a sourceless ebuild (`DEFINED_PHASES`
    // misses every skippable phase) runs `pkg_pretend`/`pkg_setup`
    // then straight to `src_install` -- the same gate the merge path
    // pins in. Skipped phases never spawn, so they leave no
    // stamps; the packaging tail still runs.
    // Portage: _emerge/EbuildBuild.py, _emerge/EbuildExecuter.py
    let tmp = tempdir();
    let root = tmp.join("root");
    let portage_tmpdir = tmp.join("tmp");
    let options = PackageOptions {
        debug: false,
        pkgdir: tmp.join("pkgdir"),
        distdir: tmp.join("distdir"),
        shell: ebuild_phases::ShellBackend::default(),
        binpkg_compress: "bzip2".to_string(),
        ..PackageOptions::default()
    };
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&portage_tmpdir).unwrap();

    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/repo");
    let ebuild = repo_root.join("dev-libs/schedleaf-a/schedleaf-a-1.0.ebuild");

    let status = run_package(RunPackageArgs {
        ebuild_path: &ebuild,
        root: &root,
        portage_tmpdir: &portage_tmpdir,
        options: &options,
        build_env: &[],
        use_flags: "",
        skip_noop_src_phases: true,
        skip_pretend: false,
    })
    .expect("run_package succeeds");
    assert_eq!(status, 0);

    let builddir = portage_tmpdir.join("portage/dev-libs/schedleaf-a-1.0");
    for stamp in [".pretended", ".setuped", ".installed"] {
        assert!(
            builddir.join(stamp).is_file(),
            "{stamp} must exist: the phase ran"
        );
    }
    for stamp in [
        ".unpacked",
        ".prepared",
        ".configured",
        ".compiled",
        ".tested",
    ] {
        assert!(
            !builddir.join(stamp).exists(),
            "{stamp} must not exist: the phase was skipped"
        );
    }
    assert!(
        options
            .pkgdir
            .join("dev-libs/schedleaf-a-1.0.gpkg.tar")
            .is_file(),
        "the packaging tail still runs"
    );
}

#[test]
fn run_package_writes_the_packaging_output_into_the_build_log() {
    // One build, one log: `__dyn_package` must not open a second file
    // that ignores the build's `FEATURES`.
    let tmp = tempdir();
    let root = tmp.join("root");
    let portage_tmpdir = tmp.join("tmp");
    let options = PackageOptions {
        debug: false,
        pkgdir: tmp.join("pkgdir"),
        distdir: tmp.join("distdir"),
        shell: ebuild_phases::ShellBackend::default(),
        binpkg_compress: "bzip2".to_string(),
        ..PackageOptions::default()
    };
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&portage_tmpdir).unwrap();

    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/repo");
    let ebuild = repo_root.join("dev-libs/schedleaf-a/schedleaf-a-1.0.ebuild");
    let features = [("FEATURES".to_string(), "compress-build-logs".to_string())];

    let status = run_package(RunPackageArgs {
        ebuild_path: &ebuild,
        root: &root,
        portage_tmpdir: &portage_tmpdir,
        options: &options,
        build_env: &features,
        use_flags: "",
        skip_noop_src_phases: true,
        skip_pretend: false,
    })
    .expect("run_package succeeds");
    assert_eq!(status, 0);

    let t = portage_tmpdir.join("portage/dev-libs/schedleaf-a-1.0/temp");
    assert!(t.join("build.log.gz").exists(), "the build log");
    assert!(!t.join("build.log").exists(), "no second log");
}

#[test]
fn run_package_with_src_phase_skip_still_runs_a_defined_src_phase() {
    // Guard: the flag threads the same gate, so a package
    // defining a skippable phase (`dev-libs/unsetcflagspkg` defines
    // `src_compile`) still runs the full chain.
    let tmp = tempdir();
    let root = tmp.join("root");
    let portage_tmpdir = tmp.join("tmp");
    let options = PackageOptions {
        debug: false,
        pkgdir: tmp.join("pkgdir"),
        distdir: tmp.join("distdir"),
        shell: ebuild_phases::ShellBackend::default(),
        binpkg_compress: "bzip2".to_string(),
        ..PackageOptions::default()
    };
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&portage_tmpdir).unwrap();

    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/repo");
    let ebuild = repo_root.join("dev-libs/unsetcflagspkg/unsetcflagspkg-1.0.ebuild");

    let status = run_package(RunPackageArgs {
        ebuild_path: &ebuild,
        root: &root,
        portage_tmpdir: &portage_tmpdir,
        options: &options,
        build_env: &[],
        use_flags: "",
        skip_noop_src_phases: true,
        skip_pretend: false,
    })
    .expect("run_package succeeds");
    assert_eq!(status, 0);

    let builddir = portage_tmpdir.join("portage/dev-libs/unsetcflagspkg-1.0");
    assert!(
        builddir.join(".compiled").is_file(),
        "the defined src_compile must still run"
    );
}

#[test]
fn stanza_build_id_uses_multi_instance_file_id_else_embedded() {
    for (rel, embedded, want) in [
        ("dev-libs/a/a-1-2.gpkg.tar", "1", "2"),
        ("dev-libs/a/a-1-12.xpak", "3", "12"),
        ("dev-libs/a/a-1-2.gpkg.tar", "", "2"),
        ("dev-libs/a/a-1.gpkg.tar", "4", "4"),
        ("dev-libs/a.gpkg.tar", "5", "5"),
        ("dev-libs/a/a-1-x.gpkg.tar", "6", "6"),
    ] {
        assert_eq!(
            stanza_build_id(StanzaBuildIdArgs {
                rel_path: rel,
                pf: "a-1",
                embedded,
            }),
            want,
            "{rel}"
        );
    }
}

#[test]
fn downloaded_index_roundtrip_keeps_other_paths_and_computes_real_digests() {
    let tmp = tempdir();
    let pkgdir = tmp.join("pkgdir");
    std::fs::create_dir_all(pkgdir.join("dev-libs")).unwrap();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/pkgdir/dev-libs/gpkgreadpkg-1.0.gpkg.tar");
    let bytes = std::fs::read(&fixture).unwrap();
    let local_rel = "dev-libs/a/a-1-1.gpkg.tar";
    std::fs::create_dir_all(pkgdir.join("dev-libs/a")).unwrap();
    std::fs::write(pkgdir.join(local_rel), b"local build").unwrap();
    let config = portage_profile::Config {
        pkgdir: pkgdir.to_string_lossy().to_string(),
        ..portage_profile::Config::default()
    };
    let header = portage_profile::pkgindex_header(&config);
    write_packages_index_entry(
        &pkgdir,
        "dev-libs/a-1",
        &[
            ("CPV", "dev-libs/a-1"),
            ("PATH", local_rel),
            ("USE", "bar"),
            ("SIZE", "11"),
        ],
        Some(&header.parent),
    )
    .unwrap();

    let dl_rel = "dev-libs/a/a-1-2.gpkg.tar";
    let dl_path = pkgdir.join(dl_rel);
    std::fs::write(&dl_path, &bytes).unwrap();
    record_downloaded_binpkg_index(RecordDownloadedBinpkgIndexArgs {
        pkgdir: &pkgdir,
        binpkg_path: &dl_path,
        cpv: "dev-libs/gpkgreadpkg-1.0",
        config: &config,
    })
    .unwrap();

    let stanzas = portage_repo::read_packages_index(&pkgdir);
    assert_eq!(stanzas.len(), 2, "{stanzas:?}");
    let local = stanzas
        .iter()
        .find(|s| s.get("PATH").map(String::as_str) == Some(local_rel))
        .unwrap();
    assert_eq!(local.get("USE").map(String::as_str), Some("bar"));
    let dl = stanzas
        .iter()
        .find(|s| s.get("PATH").map(String::as_str) == Some(dl_rel))
        .unwrap();
    assert_eq!(
        dl.get("SIZE").map(String::as_str),
        Some(bytes.len().to_string()).as_deref()
    );
    for (name, hex) in crate::binpkg::pkgindex_digests(&bytes) {
        assert_eq!(dl.get(name), Some(&hex), "{name}");
    }

    remove_packages_index_path(RemovePackagesIndexPathArgs {
        pkgdir: &pkgdir,
        rel_path: dl_rel,
        header: Some(&header.parent),
    })
    .unwrap();
    let after = portage_repo::read_packages_index(&pkgdir);
    assert_eq!(after.len(), 1, "{after:?}");
    assert_eq!(after[0].get("PATH").map(String::as_str), Some(local_rel));

    let text_before = std::fs::read_to_string(pkgdir.join("Packages")).unwrap();
    remove_packages_index_path(RemovePackagesIndexPathArgs {
        pkgdir: &pkgdir,
        rel_path: dl_rel,
        header: Some(&header.parent),
    })
    .unwrap();
    assert_eq!(
        std::fs::read_to_string(pkgdir.join("Packages")).unwrap(),
        text_before,
        "a no-op removal does not rewrite Packages"
    );
}

#[test]
fn an_index_with_bad_bytes_or_no_access_loses_no_entry() {
    let pkgdir = tempdir();
    let index = pkgdir.join("Packages");
    std::fs::write(
        &index,
        b"PACKAGES: 1\n\nCPV: dev-libs/old-1\nDESC: caf\xe9\nPATH: dev-libs/old-1.xpak\n\n",
    )
    .unwrap();
    let add = || {
        write_packages_index_entry(
            &pkgdir,
            "dev-libs/new-1",
            &[("CPV", "dev-libs/new-1"), ("PATH", "dev-libs/new-1.xpak")],
            None,
        )
    };
    add().unwrap();
    let text = std::fs::read_to_string(&index).unwrap();
    assert!(text.contains("CPV: dev-libs/old-1"), "{text}");
    assert!(text.contains("CPV: dev-libs/new-1"), "{text}");

    // A directory in its place cannot be read, by root either.
    std::fs::remove_file(&index).unwrap();
    std::fs::create_dir(&index).unwrap();
    assert!(add().is_err());
}
