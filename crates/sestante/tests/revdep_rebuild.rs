//! `revdep-rebuild -p` on hand-assembled ELF64 files.

mod support;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

/// A little-endian ELF64 shared object with one PT_LOAD (the whole file at
/// address 0) and a dynamic section naming `needed` and an optional run path.
fn elf(needed: &[&str], runpath: Option<&str>) -> Vec<u8> {
    let mut strtab = vec![0u8];
    let mut offs = Vec::new();
    for n in needed.iter().copied().chain(runpath) {
        offs.push(strtab.len() as u64);
        strtab.extend(n.as_bytes());
        strtab.push(0);
    }
    let mut dynv: Vec<(u64, u64)> = needed
        .iter()
        .enumerate()
        .map(|(i, _)| (1, offs[i]))
        .collect();
    if runpath.is_some() {
        dynv.push((29, *offs.last().unwrap()));
    }
    let dyn_off = 64 + 2 * 56;
    let str_off = dyn_off + (dynv.len() + 2) * 16;
    dynv.push((5, str_off as u64));
    dynv.push((0, 0));
    let total = str_off + strtab.len();
    let mut b = vec![0u8; 64];
    b[..6].copy_from_slice(b"\x7fELF\x02\x01");
    b[0x20..0x28].copy_from_slice(&64u64.to_le_bytes());
    b[0x36..0x38].copy_from_slice(&56u16.to_le_bytes());
    b[0x38..0x3a].copy_from_slice(&2u16.to_le_bytes());
    let ph = |kind: u32, off: u64, size: u64| {
        let mut p = vec![0u8; 56];
        p[0..4].copy_from_slice(&kind.to_le_bytes());
        p[8..16].copy_from_slice(&off.to_le_bytes());
        p[16..24].copy_from_slice(&off.to_le_bytes());
        p[32..40].copy_from_slice(&size.to_le_bytes());
        p
    };
    b.extend(ph(1, 0, total as u64));
    b.extend(ph(2, dyn_off as u64, (dynv.len() * 16) as u64));
    for (t, v) in dynv {
        b.extend(t.to_le_bytes());
        b.extend(v.to_le_bytes());
    }
    b.extend(strtab);
    b
}

fn put(root: &Path, rel: &str, bytes: &[u8]) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(&p, bytes).unwrap();
    fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
}

fn obj(path: &str) -> String {
    format!("obj {path} d41d8cd98f00b204e9800998ecf8427e 1\n")
}

#[test]
fn reports_only_the_unresolved_library() {
    let root = support::scratch("revdep-basic");
    put(&root, "usr/lib64/libok.so.1", &elf(&[], None));
    put(&root, "opt/priv/libpriv.so", &elf(&[], None));
    put(&root, "usr/lib64/libconf.so", &elf(&[], None));
    put(
        &root,
        "usr/bin/good",
        &elf(&["libok.so.1", "libpriv.so"], Some("/opt/priv")),
    );
    put(
        &root,
        "usr/bin/bad",
        &elf(&["libok.so.1", "libgone.so.3"], None),
    );
    put(&root, "usr/bin/conf", &elf(&["libconf.so"], None));
    put(&root, "usr/bin/script", b"#!/bin/sh\n");
    put(&root, "etc/ld.so.conf", b"include ld.so.conf.d/*.conf\n");
    put(&root, "etc/ld.so.conf.d/a.conf", b"/opt/extra\n");
    put(&root, "opt/extra/libextra.so", &elf(&[], None));
    put(&root, "usr/bin/viaconf", &elf(&["libextra.so"], None));
    let c = [
        obj("/usr/bin/good"),
        obj("/usr/bin/bad"),
        obj("/usr/bin/script"),
        obj("/usr/bin/viaconf"),
        obj("/usr/bin/conf"),
    ]
    .concat();
    support::entry(&root, "app-misc", "prog-1.0", "2/2.1", &c, &[]);
    let (rc, out, _) = support::on(&root, &["revdep-rebuild", "-p"]);
    assert_eq!(rc, 1, "{out}");
    assert_eq!(
        out,
        "broken: /usr/bin/bad (app-misc/prog-1.0) needs libgone.so.3\npackages to rebuild:\n  app-misc/prog:2\n"
    );
    let (_, out, _) = support::on(&root, &["revdep-rebuild", "-p", "--json"]);
    assert!(
        out.contains("\"missing\":[\"libgone.so.3\"]")
            && out.contains("\"rebuild\":[\"app-misc/prog:2\"]"),
        "{out}"
    );
}

#[test]
fn a_library_owned_by_a_package_and_origin_run_path_count_as_provided() {
    let root = support::scratch("revdep-owned");
    put(
        &root,
        "usr/bin/app",
        &elf(&["libowned.so", "libhere.so"], Some("$ORIGIN/../private")),
    );
    put(&root, "usr/private/libhere.so", &elf(&[], None));
    let c = obj("/usr/bin/app");
    support::entry(&root, "app-misc", "app-1", "0", &c, &[]);
    support::entry(
        &root,
        "dev-libs",
        "own-1",
        "0",
        &obj("/srv/libowned.so"),
        &[],
    );
    let (rc, out, _) = support::on(&root, &["revdep-rebuild", "--pretend"]);
    assert_eq!((rc, out.as_str()), (0, ""));
}

#[test]
fn needs_pretend_and_rejects_other_options() {
    let root = support::scratch("revdep-usage");
    let (rc, _, err) = support::on(&root, &["revdep-rebuild"]);
    assert_eq!(rc, 2);
    assert!(err.contains("never runs the package manager"));
    assert_eq!(support::on(&root, &["revdep-rebuild", "-p", "-i"]).0, 2);
}

#[test]
fn only_libraries_and_executables_are_checked() {
    let root = support::scratch("revdep-kinds");
    let files = [
        "lib/firmware/blob.mbn",
        "usr/lib64/plug.so.2",
        "usr/bin/run",
    ];
    for f in files {
        put(&root, f, &elf(&["libgone.so"], None));
    }
    for f in &files[..2] {
        fs::set_permissions(root.join(f), fs::Permissions::from_mode(0o644)).unwrap();
    }
    let c = files.map(|f| obj(&format!("/{f}"))).concat();
    support::entry(&root, "app-misc", "fw-1", "0", &c, &[]);
    let (rc, out, _) = support::on(&root, &["revdep-rebuild", "-p"]);
    assert_eq!(rc, 1, "{out}");
    assert!(!out.contains("blob.mbn"), "{out}");
    assert!(
        out.contains("/usr/lib64/plug.so.2") && out.contains("/usr/bin/run"),
        "{out}"
    );
}

#[test]
fn honours_the_masks_of_revdep_rebuild_conf() {
    let root = support::scratch("revdep-masks");
    put(&root, "opt/cuda-12/bin/tool", &elf(&["libgone.so"], None));
    put(&root, "lib/modules/6/helper", &elf(&["libgone.so"], None));
    put(&root, "usr/bin/java-user", &elf(&["libjvm.so"], None));
    put(&root, "usr/bin/libskipped.so", &elf(&["libgone.so"], None));
    put(&root, "usr/bin/bad", &elf(&["libgone.so"], None));
    put(
        &root,
        "etc/revdep-rebuild/50-test",
        b"# SEARCH_DIRS_MASK=\"/usr\"\nSEARCH_DIRS_MASK=\"/opt/cuda* /nowhere\"\nLD_LIBRARY_MASK=\"libjvm.so libskipped.so\"\n",
    );
    let c = [
        obj("/opt/cuda-12/bin/tool"),
        obj("/lib/modules/6/helper"),
        obj("/usr/bin/java-user"),
        obj("/usr/bin/libskipped.so"),
        obj("/usr/bin/bad"),
    ]
    .concat();
    support::entry(&root, "app-misc", "m-1", "0", &c, &[]);
    let (rc, out, _) = support::on(&root, &["revdep-rebuild", "-p"]);
    assert_eq!(rc, 1, "{out}");
    assert_eq!(
        out,
        "broken: /usr/bin/bad (app-misc/m-1) needs libgone.so\npackages to rebuild:\n  app-misc/m:0\n"
    );
}
