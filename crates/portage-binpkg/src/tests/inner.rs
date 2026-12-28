use super::*;

#[test]
fn read_inner_metadata_decompresses_through_the_pipe() {
    use std::io::Write;
    let tar = build_inner_tar(&[
        inner_entry("metadata/SLOT", b"0\n"),
        inner_entry("metadata/RDEPEND", b"dev-libs/newpkg\n"),
    ]);
    let scratch = ScratchDir::new("inner-zstd-test").unwrap();
    let path = scratch.path().join("metadata.tar.zst");
    let mut child = Command::new("zstd")
        .args(["-q", "-c"])
        .stdin(Stdio::piped())
        .stdout(fs::File::create(&path).unwrap())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(&tar).unwrap();
    assert!(child.wait().unwrap().success());

    let compressed = fs::read(&path).unwrap();
    let metadata = read_inner_metadata(
        Path::new("/test/pkg.gpkg.tar"),
        "metadata.tar.zst",
        &compressed,
        Some(&["zstd", "-dc", "--long=31"]),
    )
    .expect("the zstd pipe reads");
    let by_key = inner_values(&metadata);
    assert_eq!(by_key["SLOT"], b"0\n");
    assert_eq!(by_key["RDEPEND"], b"dev-libs/newpkg\n");

    // A failing decompressor is still an error.
    let broken = scratch.path().join("broken.tar.zst");
    fs::write(&broken, b"this is not a zstd stream").unwrap();
    let err = read_inner_metadata(
        Path::new("/test/pkg.gpkg.tar"),
        "metadata.tar.zst",
        &fs::read(&broken).unwrap(),
        Some(&["zstd", "-dc", "--long=31"]),
    )
    .unwrap_err();
    assert!(matches!(err, crate::BinpkgError::Invalid(_)), "{err:?}");
    assert!(err.message().contains("zstd"), "{err}");
}

#[test]
fn read_inner_metadata_round_trips_regular_members() {
    let metadata = read_inner(&[
        inner_entry("metadata/SLOT", b"0\n"),
        inner_entry("metadata/EAPI", b"8\n"),
    ])
    .expect("reads");
    assert_eq!(
        inner_pairs(&metadata),
        vec![
            ("SLOT".to_string(), b"0\n".to_vec()),
            ("EAPI".to_string(), b"8\n".to_vec()),
        ]
    );
    assert!(metadata.duplicate_keys.is_empty());
}

/// Portage refuses every metadata member that is not a regular file,
/// whatever a link points at (`gpkg._check_metadata_files`); the class is
/// `Invalid` (`InvalidBinaryPackageFormat`), the skip class.
#[test]
fn read_inner_metadata_refuses_every_non_regular_member() {
    let cases: [(&str, InnerTestEntry<'_>); 8] = [
        ("symlink", inner_symlink("metadata/DESCRIPTION", "SLOT")),
        (
            "escaping symlink",
            inner_symlink("metadata/DESCRIPTION", "/etc/hostname"),
        ),
        (
            "symlink loop",
            inner_symlink("metadata/DESCRIPTION", "DESCRIPTION"),
        ),
        (
            "hardlink",
            inner_hardlink("metadata/DESCRIPTION", "metadata/SLOT"),
        ),
        (
            "missing hardlink",
            inner_hardlink("metadata/DESCRIPTION", "etc/hostname"),
        ),
        (
            "fifo",
            inner_special("metadata/DESCRIPTION", tar::EntryType::Fifo),
        ),
        (
            "character device",
            inner_special("metadata/DESCRIPTION", tar::EntryType::Char),
        ),
        (
            "block device",
            inner_special("metadata/DESCRIPTION", tar::EntryType::Block),
        ),
    ];
    for (what, bad) in cases {
        // A regular `SLOT` first: the link target exists, and is still refused.
        let err = read_inner(&[inner_entry("metadata/SLOT", b"0\n"), bad]).unwrap_err();
        assert!(
            matches!(err, crate::BinpkgError::Invalid(_)),
            "{what}: {err:?}"
        );
        assert!(
            err.message()
                .ends_with("Metadata member is not a regular file: metadata/DESCRIPTION"),
            "{what}: {err}"
        );
    }
}

#[test]
fn read_inner_metadata_refuses_directory_members() {
    // The `metadata/` directory member and a nested one: both are
    // directories, not regular files (`tarfile` strips the trailing `/`).
    for (dir, shown) in [("metadata/", "metadata"), ("metadata/sub/", "metadata/sub")] {
        let err = read_inner(&[
            inner_special(dir, tar::EntryType::Directory),
            inner_entry("metadata/SLOT", b"0\n"),
        ])
        .unwrap_err();
        assert!(
            matches!(err, crate::BinpkgError::Invalid(_)),
            "{dir}: {err:?}"
        );
        assert!(
            err.message()
                .ends_with(&format!("Metadata member is not a regular file: {shown}")),
            "{dir}: {err}"
        );
    }
    // A name outside `metadata/`.
    let err = read_inner(&[inner_entry("other/KEY", b"outside\n")]).unwrap_err();
    assert!(matches!(err, crate::BinpkgError::Invalid(_)), "{err:?}");
    assert!(err.message().contains("outside metadata/"), "{err}");
}

#[test]
fn read_inner_metadata_reads_nested_keys_without_a_directory() {
    // The key is the remainder after `metadata/`.
    let metadata = read_inner(&[inner_entry("metadata/sub/KEY", b"nested\n")]).expect("reads");
    assert_eq!(
        inner_pairs(&metadata),
        vec![("sub/KEY".to_string(), b"nested\n".to_vec())]
    );
}

#[test]
fn read_inner_metadata_last_wins_and_flags_duplicate_keys() {
    // Last member with a name wins; the duplicate is flagged.
    let metadata = read_inner(&[
        inner_entry("metadata/SLOT", b"0\n"),
        inner_entry("metadata/SLOT", b"1\n"),
    ])
    .expect("reads");
    assert_eq!(
        inner_pairs(&metadata),
        vec![("SLOT".to_string(), b"1\n".to_vec())]
    );
    assert_eq!(metadata.duplicate_keys, vec!["SLOT".to_string()]);
}

#[test]
fn read_inner_metadata_rejects_traversal_and_absolute_names() {
    // Both traversal and absolute names are refused everywhere.
    for name in ["metadata/../KEY", "/metadata/KEY"] {
        let err = read_inner(&[inner_entry(name, b"x\n")]).unwrap_err();
        assert!(
            matches!(err, crate::BinpkgError::Invalid(_)),
            "{name}: {err:?}"
        );
        assert!(err.message().contains("unsafe name"), "{name}: {err}");
    }
}

#[test]
fn read_inner_metadata_refuses_unknown_entry_types() {
    // `TarInfo.isreg` is false for a type byte `tarfile` does not know.
    // Portage: gpkg.py, `_check_metadata_files`
    let err = read_inner(&[inner_special("metadata/ODD", tar::EntryType::new(b'X'))]).unwrap_err();
    assert!(matches!(err, crate::BinpkgError::Invalid(_)), "{err:?}");
    assert!(
        err.message().contains("not a regular file: metadata/ODD"),
        "{err}"
    );
}

#[test]
fn classify_inner_member_matches_portage_extract_filename_compression() {
    assert!(matches!(
        classify_inner_member("metadata", "metadata.tar"),
        Some(None)
    ));
    assert!(matches!(
        classify_inner_member("metadata", "metadata.tar.zst"),
        Some(Some(_))
    ));
    assert!(matches!(
        classify_inner_member("metadata", "metadata.tar.xz"),
        Some(Some(_))
    ));
    assert!(classify_inner_member("metadata", "metadata.tar.zst.sig").is_none());
    assert!(classify_inner_member("metadata", "image.tar.zst").is_none());
    assert!(classify_inner_member("metadata", "Manifest").is_none());
}

/// The `zstd` binary's output for `bytes`.
fn zstd_compress(bytes: &[u8], extra: &[&str]) -> Vec<u8> {
    use std::io::Write;
    let mut child = Command::new("zstd")
        .args(["-q", "-c"])
        .args(extra)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let data = bytes.to_vec();
    let pump = std::thread::spawn(move || stdin.write_all(&data));
    let out = child.wait_with_output().unwrap();
    pump.join().unwrap().unwrap();
    assert!(out.status.success());
    out.stdout
}

/// The in-process zstd read gives the members the `zstd` binary's output
/// gives, for the default level, a long window and a stream with a content
/// checksum, and declines (so the binary runs) for everything it cannot
/// vouch for: a corrupt stream, a truncated one, two frames in a row.
#[test]
fn zstd_in_process_agrees_with_the_binary_and_declines_what_it_cannot_vouch_for() {
    let tar = build_inner_tar(&[
        inner_entry("metadata/SLOT", b"0\n"),
        inner_entry("metadata/RDEPEND", &b"dev-libs/newpkg\n".repeat(2000)),
    ]);
    let gpkg = Path::new("/test/pkg.gpkg.tar");
    let want = collect_inner_members(gpkg, tar.as_slice()).unwrap();
    for extra in [&[][..], &["--long=27"][..], &["--check"][..], &["-19"][..]] {
        let compressed = zstd_compress(&tar, extra);
        let got = collect_zstd_in_process(gpkg, &compressed)
            .unwrap_or_else(|| panic!("declined a good stream ({extra:?})"));
        assert_eq!(got.len(), want.len(), "{extra:?}");
        for (g, w) in got.iter().zip(&want) {
            assert_eq!(
                (&g.key, g.mode, &g.data),
                (&w.key, w.mode, &w.data),
                "{extra:?}"
            );
        }
    }
    let good = zstd_compress(&tar, &["--check"]);
    assert!(collect_zstd_in_process(gpkg, b"this is not a zstd stream").is_none());
    assert!(collect_zstd_in_process(gpkg, &good[..good.len() / 2]).is_none());
    // A flipped byte in the body: the checksum or the blocks refuse it.
    let mut flipped = good.clone();
    let mid = flipped.len() / 2;
    flipped[mid] ^= 0xff;
    assert!(collect_zstd_in_process(gpkg, &flipped).is_none());
    // Two frames in a row: the binary reads both, this reads one, so it declines.
    let twice = [good.clone(), good.clone()].concat();
    assert!(collect_zstd_in_process(gpkg, &twice).is_none());
    // The binary decodes both frames, so a second tar follows the first one's
    // end: non-zero data after the end, which is invalid.
    let metadata = read_inner_metadata(
        gpkg,
        "metadata.tar.zst",
        &twice,
        Some(&["zstd", "-dc", "--long=31"]),
    );
    assert!(
        matches!(metadata, Err(BinpkgError::Invalid(_))),
        "{metadata:?}"
    );
}

/// Zero padding after the tar end is fine; any other byte there is invalid.
#[test]
fn collect_inner_members_refuses_non_zero_data_after_the_tar_end() {
    let gpkg = Path::new("/test/pkg.gpkg.tar");
    let mut tar = build_inner_tar(&[inner_entry("metadata/SLOT", b"0\n")]);
    tar.extend_from_slice(&[0u8; 4096]);
    assert!(collect_inner_members(gpkg, tar.as_slice()).is_ok());
    tar.extend_from_slice(b"junk");
    tar.extend_from_slice(&[0u8; 4096]);
    let err = collect_inner_members(gpkg, tar.as_slice())
        .err()
        .expect("trailing junk is refused");
    assert!(matches!(err, BinpkgError::Invalid(_)), "{err:?}");
}
