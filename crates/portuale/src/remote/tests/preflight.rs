use super::*;

fn preflight_gates(values: &HashMap<String, String>) -> (Vec<String>, Vec<String>) {
    let outcome = grade_preflight(values);
    (outcome.failures, outcome.warnings)
}

#[test]
fn clock_gate_bounds_skew_and_disables_at_zero() {
    assert_eq!(clock_gate(Some("1000"), 1000, 900), None);
    assert_eq!(clock_gate(Some("100"), 1000, 900), None);
    assert_eq!(
        clock_gate(Some("99"), 1000, 900),
        Some("client/server clocks differ by 901s (limit 900s)".to_string())
    );
    // `0` disables the check entirely.
    assert_eq!(clock_gate(Some("1"), 1_000_000, 0), None);
    // Unparsable client time fails open here (the bash gate already
    // failed -- no CLIENT_TIME means the script never ran right).
    assert_eq!(clock_gate(None, 1000, 900), None);
    assert_eq!(clock_gate(Some("soon"), 1000, 900), None);
}

#[test]
fn the_clock_skew_line_differs_only_in_the_value_between_the_modes() {
    let off = clock_gate_with(false, Some("100"), 5000, 900).unwrap();
    let on = clock_gate_with(true, Some("100"), 5000, 900).unwrap();
    assert_eq!(off, "client/server clocks differ by 4900s (limit 900s)");
    // The mode reports the smallest skew the gate rejects, so the line still
    // reads as a failure and only the number moves.
    assert_eq!(on, "client/server clocks differ by 901s (limit 900s)");
    assert_eq!(on.replace("901", "<skew>"), off.replace("4900", "<skew>"));
    // Under the limit neither mode reports anything.
    assert_eq!(clock_gate_with(true, Some("1000"), 1000, 900), None);
}

#[test]
fn preflight_gates_catch_old_bash_missing_tools_and_roots() {
    let mut ok = HashMap::new();
    for (k, v) in [
        ("BASH_MAJOR", "5"),
        ("BASH_MINOR", "3"),
        ("TOOL_tar", "yes"),
        ("TOOL_mkdir", "yes"),
        ("TOOL_rm", "yes"),
        ("TOOL_cat", "yes"),
        ("TOOL_chmod", "yes"),
        ("TOOL_ln", "yes"),
        ("TOOL_find", "yes"),
        ("TOOL_grep", "yes"),
        ("TOOL_sed", "yes"),
        ("TOOL_cmp", "yes"),
        ("TOOL_stat", "yes"),
        ("TOOL_readlink", "yes"),
        ("TOOL_id", "yes"),
        ("TOOL_tail", "yes"),
        ("TOOL_sha256sum", "yes"),
        ("TOOL_mv", "yes"),
        ("TOOL_uname", "yes"),
        ("TOOL_mktemp", "yes"),
        ("ROOT_WRITABLE", "yes"),
        ("VDB_DIR", "yes"),
        ("WORKDIR", "writable"),
    ] {
        ok.insert(k.to_string(), v.to_string());
    }
    assert_eq!(preflight_gates(&ok), (Vec::new(), Vec::new()));

    let mut old = ok.clone();
    old.insert("BASH_MINOR".to_string(), "2".to_string());
    let (failures, _) = preflight_gates(&old);
    assert!(failures.iter().any(|f| f.contains("5.3")), "{failures:?}");

    let mut missing = ok.clone();
    missing.insert("TOOL_tar".to_string(), "no".to_string());
    missing.insert("TOOL_tail".to_string(), "no".to_string());
    missing.insert("TOOL_sha256sum".to_string(), "no".to_string());
    missing.insert("ROOT_WRITABLE".to_string(), "no".to_string());
    missing.insert("WORKDIR".to_string(), "uncreatable".to_string());
    let (failures, _) = preflight_gates(&missing);
    assert_eq!(failures.len(), 5, "{failures:?}");

    // A missing vdb warns, never fails.
    let mut novdb = ok.clone();
    novdb.insert("VDB_DIR".to_string(), "no".to_string());
    let (failures, warnings) = preflight_gates(&novdb);
    assert!(failures.is_empty());
    assert_eq!(warnings.len(), 1);
}

#[test]
fn preflight_script_reports_candidates_dirs_and_uname() {
    // Render level with temp dirs: the script's candidate digests,
    // writability and mode facts must match `sha256sum` / `stat` run
    // directly.
    let tmp = TempDir::new("portuale-remote-binscript");
    let dir = tmp.join("bin");
    std::fs::create_dir_all(&dir).unwrap();
    let present = dir.join("portuale");
    std::fs::write(&present, b"client binary bytes").unwrap();
    let missing = dir.join("portuale-0123456789abcdef");
    assert!(!missing.exists());
    let dirs = vec![dir.to_string_lossy().into_owned()];
    let candidates = vec![
        present.to_string_lossy().into_owned(),
        missing.to_string_lossy().into_owned(),
    ];
    let script = preflight_script(
        tmp.join("root").to_str().unwrap(),
        tmp.join("work").to_str().unwrap(),
        Some((&dirs, &candidates)),
    );
    assert!(script.contains("sha256sum"), "tool floor:\n{script}");
    assert!(script.contains("UNAME_M"), "uname fact:\n{script}");
    let output = std::process::Command::new("bash")
        .args(["-s"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .and_then(|mut child| {
            use std::io::Write as _;
            child.stdin.take().unwrap().write_all(script.as_bytes())?;
            child.wait_with_output()
        })
        .expect("local bash runs the preflight script");
    assert!(output.status.success());
    let values = parse_kv(&String::from_utf8_lossy(&output.stdout));
    use sha2::Digest as _;
    let expected = portage_util::hex_lower(&sha2::Sha256::digest(b"client binary bytes"));
    assert_eq!(
        values.get("CAND_0_SHA").map(String::as_str),
        Some(expected.as_str())
    );
    assert_eq!(
        values.get("CAND_1_SHA").map(String::as_str),
        Some("missing")
    );
    assert!(
        values.get("UNAME_M").is_some_and(|m| !m.is_empty()),
        "{values:?}"
    );
    assert_eq!(values.get("DIR_0_EXISTS").map(String::as_str), Some("yes"));
    assert_eq!(
        values.get("DIR_0_WRITABLE").map(String::as_str),
        Some("yes")
    );
    let mode = values.get("DIR_0_MODE").map(String::as_str).unwrap_or("?");
    assert!(
        u32::from_str_radix(mode.trim(), 8).is_ok(),
        "DIR_0_MODE must be octal: {values:?}"
    );
    let _ = std::fs::remove_dir_all(&tmp);
}

/// The unpack driver rejects a truncated stream before touching
/// anything: byte-count gate first, tar never runs on short input.
#[test]
fn unpack_script_rejects_a_truncated_bundle() {
    let tmp = TempDir::new("portuale-remote-trunc");
    let staging = tmp.join("staging");
    std::fs::create_dir_all(&staging).unwrap();
    let staged = crate::remote_bundle::build_bundle(crate::remote_bundle::BuildBundleArgs {
        binpkg_path: &fixture("pkgdir/dev-libs/packagepkg-1.0.tbz2"),
        staging_tmp: &staging,
        repo_override: None,
        gpg: &crate::binpkg::GpgVerify::default(),
        install_mask: "",
        install_mask_prunes_usr_share: false,
        hooks: None,
    })
    .expect("fixture tbz2 stages");
    // Simulate the streamed file, truncated to half its bytes.
    let unit = tmp.join("work/packagepkg-1.0");
    std::fs::create_dir_all(&unit).unwrap();
    let bytes = std::fs::read(&staged.tarball).unwrap();
    std::fs::write(unit.join("bundle.tar"), &bytes[..bytes.len() / 2]).unwrap();

    let script = unpack_script(
        tmp.join("work").to_str().unwrap(),
        "packagepkg-1.0",
        staged.byte_count,
    );
    let output = std::process::Command::new("bash")
        .args(["-s"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .and_then(|mut child| {
            use std::io::Write as _;
            child.stdin.take().unwrap().write_all(script.as_bytes())?;
            child.wait_with_output()
        })
        .expect("local bash runs the driver");
    assert!(!output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    assert!(
        stdout.contains("UNPACK=byte-count-mismatch"),
        "unexpected driver output:\n{stdout}"
    );
    // Nothing unpacked: the gate runs before tar.
    assert!(!unit.join("image").exists());
    let _ = std::fs::remove_dir_all(&tmp);
}

/// End to end through the merge driver (expected value from Portage): a
/// bundle built with a non-empty mask merges without the masked files
/// (not on the root, not in CONTENTS), while the merge-time aux files
/// land in the vdb entry.
#[test]
fn remote_merge_masks_image_and_lands_aux_files_in_vdb() {
    use md5::Digest as _;

    let tmp = TempDir::new("portuale-remote-mask");
    let binpkg = fixture("pkgdir/dev-libs/packagepkg-1.0.tbz2");
    let staging = tmp.join("staging");
    std::fs::create_dir_all(&staging).unwrap();
    let staged = crate::remote_bundle::build_bundle(crate::remote_bundle::BuildBundleArgs {
        binpkg_path: &binpkg,
        staging_tmp: &staging,
        repo_override: None,
        gpg: &crate::binpkg::GpgVerify::default(),
        install_mask: "/usr/share/packagepkg",
        install_mask_prunes_usr_share: false,
        hooks: None,
    })
    .expect("fixture tbz2 stages");
    // Deliver the bundle the way the stream would, then run the unpack
    // driver.
    let work = tmp.join("work");
    let unit = work.join("packagepkg-1.0");
    std::fs::create_dir_all(&unit).unwrap();
    std::fs::copy(&staged.tarball, unit.join("bundle.tar")).unwrap();
    let script = unpack_script(work.to_str().unwrap(), "packagepkg-1.0", staged.byte_count);
    let output = std::process::Command::new("bash")
        .args(["-s"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .and_then(|mut child| {
            use std::io::Write as _;
            child.stdin.take().unwrap().write_all(script.as_bytes())?;
            child.wait_with_output()
        })
        .expect("local bash runs the driver");
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    assert!(
        output.status.success() && stdout.contains("UNPACK=ok"),
        "unpack driver failed:\n{stdout}"
    );
    // Run the merge driver against a scratch root.
    let root = tmp.join("root");
    std::fs::create_dir_all(root.join("var/db/pkg")).unwrap();
    let ctx = local_ctx(root.to_str().unwrap(), work.to_str().unwrap());
    let markers =
        run_merge_stage(&ctx, None, unit.to_str().unwrap(), &staged, None).expect("merge succeeds");
    assert!(markers.iter().any(|m| m == "MERGE_COPY=ok"), "{markers:?}");
    assert!(markers.iter().any(|m| m == "MERGE_VDB=ok"), "{markers:?}");
    // The masked file merged nowhere: not on the root, not in CONTENTS.
    assert!(
        !root.join("usr/share/packagepkg/hello.txt").exists(),
        "masked file must not reach the merged root"
    );
    let vdb = root.join("var/db/pkg/dev-libs/packagepkg-1.0");
    let contents = std::fs::read_to_string(vdb.join("CONTENTS")).unwrap();
    assert!(
        !contents.contains("hello.txt"),
        "masked file must not reach CONTENTS:\n{contents}"
    );
    // The merge-time aux files land in the vdb entry verbatim.
    let bytes = std::fs::read(&binpkg).unwrap();
    assert_eq!(
        std::fs::read_to_string(vdb.join("BINPKGMD5")).unwrap(),
        format!("{}\n", portage_util::hex_lower(&md5::Md5::digest(&bytes))),
    );
    assert_eq!(
        std::fs::read_to_string(vdb.join("INSTALL_MASK")).unwrap(),
        "/usr/share/packagepkg\n",
    );
    let _ = std::fs::remove_dir_all(&tmp);
}

/// End to end through both shell fragments: a staged unit with modes
/// 4711/2755/1750 plus a 2750 directory must keep those modes on the
/// merged root after unpack + merge.
#[test]
fn unpack_then_merge_preserves_special_mode_bits() {
    use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};

    let tmp = TempDir::new("portuale-remote-setuid");
    let pf = "probe-1.0";
    // Stage the unit the way `build_bundle` lays it out (`<pf>/` with
    // image/, build-info/, remote-manifest, filemeta).
    let staging = tmp.join("staging").join(pf);
    let image = staging.join("image");
    for (rel, mode) in [
        ("usr/bin/pt-setuid", 0o4711u32),
        ("usr/bin/pt-setgid", 0o2755u32),
        ("usr/bin/pt-sticky", 0o1750u32),
    ] {
        let path = image.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, b"probe payload\n").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
    }
    let sgiddir = image.join("usr/lib/pt-sgiddir");
    std::fs::create_dir_all(&sgiddir).unwrap();
    std::fs::set_permissions(&sgiddir, std::fs::Permissions::from_mode(0o2750)).unwrap();
    let build_info = staging.join("build-info");
    std::fs::create_dir_all(&build_info).unwrap();
    for (name, content) in [
        ("PF", "probe-1.0"),
        ("CATEGORY", "dev-libs"),
        ("SLOT", "0"),
        ("DEFINED_PHASES", "-"),
    ] {
        std::fs::write(build_info.join(name), content).unwrap();
    }
    // The unpack driver only gates `FORMAT=` in the manifest.
    std::fs::write(staging.join("remote-manifest"), "FORMAT=1\n").unwrap();
    let entries = crate::remote_bundle::collect_filemeta(&image).unwrap();
    let filemeta = crate::remote_bundle::render_filemeta(&entries).unwrap();
    std::fs::write(staging.join("filemeta"), &filemeta).unwrap();
    // Tar `<pf>/` like `build_bundle` (`tar -cf`, `-C` the staging dir),
    // then deliver it as the streamed bundle.
    let tarball = tmp.join("bundle.tar");
    let status = std::process::Command::new("tar")
        .args(["-cf"])
        .arg(&tarball)
        .args(["-C"])
        .arg(tmp.join("staging"))
        .arg(pf)
        .status()
        .expect("tar -cf stages the bundle");
    assert!(status.success());
    let byte_count = std::fs::metadata(&tarball).unwrap().len();
    let work = tmp.join("work");
    let unit = work.join(pf);
    std::fs::create_dir_all(&unit).unwrap();
    std::fs::copy(&tarball, unit.join("bundle.tar")).unwrap();

    let script = unpack_script(work.to_str().unwrap(), pf, byte_count);
    let output = std::process::Command::new("bash")
        .args(["-s"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .and_then(|mut child| {
            use std::io::Write as _;
            child.stdin.take().unwrap().write_all(script.as_bytes())?;
            child.wait_with_output()
        })
        .expect("local bash runs the driver");
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    assert!(
        output.status.success() && stdout.contains("UNPACK=ok"),
        "unpack driver failed:\n{stdout}"
    );

    // The unpacked package is not readable by other users of the client.
    assert_eq!(
        std::fs::metadata(&unit).unwrap().mode() & 0o7777,
        0o700,
        "unit directory"
    );

    let root = tmp.join("root");
    std::fs::create_dir_all(root.join("var/db/pkg")).unwrap();
    let staged = crate::remote_bundle::StagedBundle {
        tarball: tmp.join("bundle.tar"),
        byte_count: 0,
        manifest: crate::remote_bundle::BundleManifest {
            format: 1,
            cpv: "dev-libs/probe-1.0".to_string(),
            slot: "0".to_string(),
            repo: "test".to_string(),
            has_environment: false,
        },
        eapi: "8".to_string(),
        category: "dev-libs".to_string(),
        pn: "probe".to_string(),
        pv: "1.0".to_string(),
        pr: "r0".to_string(),
        pvr: "1.0".to_string(),
        p: "probe-1.0".to_string(),
        pf: "probe-1.0".to_string(),
        phases: Vec::new(),
        postinst_defined: false,
    };
    let ctx = local_ctx(root.to_str().unwrap(), work.to_str().unwrap());
    let markers =
        run_merge_stage(&ctx, None, unit.to_str().unwrap(), &staged, None).expect("merge succeeds");
    assert!(markers.iter().any(|m| m == "MERGE_COPY=ok"), "{markers:?}");

    for (rel, mode) in [
        ("usr/bin/pt-setuid", 0o4711u32),
        ("usr/bin/pt-setgid", 0o2755u32),
        ("usr/bin/pt-sticky", 0o1750u32),
        ("usr/lib/pt-sgiddir", 0o2750u32),
    ] {
        let got = std::fs::metadata(root.join(rel)).unwrap().mode() & 0o7777;
        assert_eq!(
            got, mode,
            "{rel}: special mode bits must survive unpack + merge"
        );
    }
    let _ = std::fs::remove_dir_all(&tmp);
}

/// Spawn `portuale mrg` preflight-only over the local transport: no binpkg
/// and no atoms, so `run_remote` reports without shipping anything.
fn preflight_only_run(
    root: &std::path::Path,
    work: &std::path::Path,
    extra: &[&str],
) -> std::process::Output {
    let bin = s8_portuale_bin();
    assert!(bin.is_file(), "run cargo build --release -p portuale first");
    let mut args = vec![
        "mrg",
        "--remote-hostname",
        "localtest",
        "--remote-transport",
        "local",
        "--remote-root",
        root.to_str().unwrap(),
        "--remote-workdir",
        work.to_str().unwrap(),
    ];
    args.extend(extra.iter().copied());
    std::process::Command::new(&bin)
        .args(&args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .output()
        .expect("portuale mrg spawns")
}

/// Spawn `portuale mrg` against a closed loopback port over ssh: the
/// connection is refused, so the run is unreachable, never a gate failure.
fn unreachable_run(extra: &[&str]) -> std::process::Output {
    let tmp = TempDir::new("portuale-remote-unreachable");
    let root = tmp.join("root");
    let work = tmp.join("work");
    std::fs::create_dir_all(root.join("var/db/pkg")).unwrap();
    std::fs::create_dir_all(&work).unwrap();
    let bin = s8_portuale_bin();
    assert!(bin.is_file(), "run cargo build --release -p portuale first");
    let mut args = vec![
        "mrg",
        "--remote-hostname",
        "127.0.0.1",
        "--remote-transport",
        "ssh",
        "--remote-port",
        "1",
        "--remote-timeout",
        "2",
        "--remote-root",
        root.to_str().unwrap(),
        "--remote-workdir",
        work.to_str().unwrap(),
    ];
    args.extend(extra.iter().copied());
    let output = std::process::Command::new(&bin)
        .args(&args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        // A fresh HOME keeps the developer's ssh config and known_hosts
        // out of the run; refused-port fails before host keys anyway.
        .env("HOME", tmp.as_os_str())
        .output()
        .expect("portuale mrg spawns");
    let _ = std::fs::remove_dir_all(&tmp);
    output
}

/// Passing preflight prints one per-check ok line before the final ok line.
/// Portage has no remote mode; the oracle is the preflight section of
/// docs/remote-merge.md.
#[test]
fn preflight_ok_prints_one_line_per_check_before_the_ok_line() {
    let tree = S8Tree::fresh("preflight-ok-lines");
    let output = preflight_only_run(&tree.root, &tree.work, &[]);
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert_eq!(
        output.status.code(),
        Some(0),
        "passing preflight exits 0:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    let ok_line = ">>> Remote preflight localtest: ok";
    assert!(stdout.contains(ok_line), "final ok line missing:\n{stdout}");
    let ok_pos = stdout.find(ok_line).unwrap();
    let checks: Vec<&str> = stdout
        .lines()
        .filter(|line| line.starts_with("mrg:   ") && line.contains(": ok "))
        .collect();
    assert!(
        checks.len() >= 6,
        "one ok line per check before the ok line, got {checks:?}:\n{stdout}"
    );
    for line in &checks {
        let pos = stdout.find(line).unwrap();
        assert!(
            pos < ok_pos,
            "per-check line must precede the ok line:\n{line}\n{stdout}"
        );
    }
}

/// A failing gate prints one per-check fail line with its detail and exits 1.
/// Portage has no remote mode; the oracle is the preflight section of
/// docs/remote-merge.md.
#[test]
fn preflight_failing_check_prints_fail_and_exits_1() {
    let tree = S8Tree::fresh("preflight-fail-line");
    // A missing ROOT is unwritable on any uid, so the gate fails without
    // touching permissions.
    let missing = tree.tmp.join("no-such-root");
    assert!(!missing.exists());
    let output = preflight_only_run(&missing, &tree.work, &[]);
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert_eq!(
        output.status.code(),
        Some(1),
        "a failed gate exits 1:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    let fails: Vec<&str> = stdout
        .lines()
        .filter(|line| line.starts_with("mrg:   ") && line.contains(": fail "))
        .collect();
    assert!(
        !fails.is_empty(),
        "a fail line per failing check, got none:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(
        fails.iter().any(|line| line.contains("not writable")),
        "the fail line keeps the gate detail, got {fails:?}:\n{stderr}"
    );
}

/// `--json` prints one object on stdout and nothing else on stdout.
/// Portage has no remote mode; the oracle is the preflight section of
/// docs/remote-merge.md.
#[test]
fn preflight_json_prints_one_object_and_nothing_else() {
    let tree = S8Tree::fresh("preflight-json");
    // Bare `--json` reaches the run only through the preflight-only
    // admission: no `--status`, no check-world/plan-world.
    let output = preflight_only_run(&tree.root, &tree.work, &["--json"]);
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert_eq!(
        output.status.code(),
        Some(0),
        "passing JSON preflight exits 0:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    let value: serde_json::Value =
        serde_json::from_str(stdout.trim()).expect("stdout is one JSON object");
    assert_eq!(
        value.get("host").and_then(|host| host.as_str()),
        Some("localtest"),
        "host: {value}"
    );
    assert_eq!(
        value.get("ok").and_then(|ok| ok.as_bool()),
        Some(true),
        "ok: {value}"
    );
    assert_eq!(
        value.get("unreachable").and_then(|flag| flag.as_bool()),
        Some(false),
        "unreachable: {value}"
    );
    let checks = value
        .get("checks")
        .and_then(|checks| checks.as_array())
        .expect("checks is an array");
    assert!(!checks.is_empty(), "checks: {value}");
    for check in checks {
        assert!(
            check.get("name").and_then(|name| name.as_str()).is_some(),
            "name: {check}"
        );
        assert!(
            check.get("ok").and_then(|ok| ok.as_bool()).is_some(),
            "ok: {check}"
        );
        assert!(
            check
                .get("detail")
                .and_then(|detail| detail.as_str())
                .is_some(),
            "detail: {check}"
        );
    }
    assert_eq!(
        stdout.lines().count(),
        1,
        "nothing else on stdout:\n{stdout}"
    );
    // Stable key order on the raw bytes (`serde_json::Value` keeps none).
    let ok_pos = stdout.find(",\"ok\":").expect("top-level ok key");
    let checks_pos = stdout.find(",\"checks\":").expect("checks key");
    let unreachable_pos = stdout.find(",\"unreachable\":").expect("unreachable key");
    assert!(
        stdout.starts_with("{\"host\":") && ok_pos < checks_pos && checks_pos < unreachable_pos,
        "stable key order host < ok < checks < unreachable:\n{stdout}"
    );
}

/// `preflight_json` escapes `"` and `\` in hostnames and details: the raw
/// object carries the escapes and parses back to the inputs, with the same
/// stable key order. Portage has no remote mode; the oracle is the
/// preflight section of docs/remote-merge.md.
#[test]
fn preflight_json_escapes_quotes_and_backslashes() {
    let checks = vec![PreflightCheck {
        name: "bash-version",
        ok: true,
        detail: "client bash is \"5.2\" \\ ready".to_string(),
    }];
    let object = preflight_json(PreflightJsonArgs {
        hostname: "ho\"st\\x",
        checks: &checks,
        ok: true,
        unreachable: false,
    });
    assert!(
        object.contains("ho\\\"st\\\\x"),
        "hostname escapes:\n{object}"
    );
    assert!(
        object.contains("client bash is \\\"5.2\\\" \\\\ ready"),
        "detail escapes:\n{object}"
    );
    let value: serde_json::Value =
        serde_json::from_str(&object).expect("the escaped object parses");
    assert_eq!(
        value.get("host").and_then(|host| host.as_str()),
        Some("ho\"st\\x"),
        "hostname round-trips: {value}"
    );
    assert_eq!(
        value
            .get("checks")
            .and_then(|checks| checks.as_array())
            .and_then(|checks| checks.first())
            .and_then(|check| check.get("detail"))
            .and_then(|detail| detail.as_str()),
        Some("client bash is \"5.2\" \\ ready"),
        "detail round-trips: {value}"
    );
}

/// An unreachable client exits 255, and with `--json` reports it.
/// Portage has no remote mode; the oracle is the preflight section of
/// docs/remote-merge.md.
#[test]
fn preflight_unreachable_client_exits_255_with_json_flag() {
    let output = unreachable_run(&[]);
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert_eq!(
        output.status.code(),
        Some(255),
        "an unreachable client exits 255:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(
        stderr.contains("unreachable"),
        "the report names the cause:\n{stderr}"
    );
    let json_output = unreachable_run(&["--json"]);
    let json_stdout = String::from_utf8_lossy(&json_output.stdout).into_owned();
    let json_stderr = String::from_utf8_lossy(&json_output.stderr).into_owned();
    assert_eq!(
        json_output.status.code(),
        Some(255),
        "an unreachable client exits 255 with --json:\nstdout:\n{json_stdout}\nstderr:\n{json_stderr}"
    );
    let value: serde_json::Value =
        serde_json::from_str(json_stdout.trim()).expect("stdout is one JSON object");
    assert_eq!(
        value.get("unreachable").and_then(|flag| flag.as_bool()),
        Some(true),
        "unreachable: {value}"
    );
}

/// A real run against an unreachable client keeps exit 1: only the
/// preflight-only run reports 255.
/// Portage has no remote mode; the oracle is the preflight section of
/// docs/remote-merge.md.
#[test]
fn real_run_against_unreachable_client_keeps_exit_1() {
    let tree = S8Tree::fresh("real-unreachable-keeps-1");
    let binpkg = s8_fixtures().join("pkgdir/dev-libs/binpkgrmpkg-1.0.tbz2");
    assert!(
        binpkg.is_file(),
        "fixture binpkg missing: {}",
        binpkg.display()
    );
    let shipped = s8_portuale_bin();
    assert!(
        shipped.is_file(),
        "run cargo build --release -p portuale first"
    );
    let etc = format!("server:{}", tree.clientetc.display());
    let output = std::process::Command::new(&shipped)
        .args([
            "mrg",
            "--getbinpkgonly",
            "--remote-hostname",
            "127.0.0.1",
            "--remote-transport",
            "ssh",
            "--remote-port",
            "1",
            "--remote-timeout",
            "2",
            "--remote-root",
            tree.root.to_str().unwrap(),
            "--remote-workdir",
            tree.work.to_str().unwrap(),
            "--remote-etc-portage",
            etc.as_str(),
            "--remote-portuale-dir",
            tree.bindir.to_str().unwrap(),
            "--remote-portuale-binary",
            shipped.to_str().unwrap(),
            "--remote-binpkg",
            binpkg.to_str().unwrap(),
        ])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .env("PORTAGE_CONFIGROOT", &tree.clientetc)
        .env("ROOT", &tree.root)
        // A fresh HOME keeps the developer's ssh config and known_hosts
        // out of the run; refused-port fails before host keys anyway.
        .env("HOME", tree.tmp.as_os_str())
        .env("DISTDIR", s8_fixtures().join("distfiles"))
        .env("PORTAGE_TMPDIR", tree.tmp.join("pt"))
        .env("FEATURES", "sandbox")
        .output()
        .expect("portuale mrg spawns");
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert_eq!(
        output.status.code(),
        Some(1),
        "a real run against an unreachable client exits 1:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(
        stderr.contains("unreachable"),
        "the report names the cause:\n{stderr}"
    );
}
