//! Tests of the portageq commands beyond `has_version` / `best_version`.
//! Each docstring names where the expected value comes from; Portage's
//! `bin/portageq` is only a hint for argument shapes and exit codes.

use super::tests::{Backend, Res, fixtures, portageq, res};
use std::path::{Path, PathBuf};

/// A scratch root: the given `(relative path, text)` files, parents created.
/// Shared fixtures stay untouched, so a registry or CONTENTS written here
/// cannot change any other test's output.
pub(super) fn scratch(files: &[(&str, &str)]) -> portage_util::TempDir {
    let dir = portage_util::TempDir::new("portageq_scratch");
    for (rel, text) in files {
        let p = dir.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, text).unwrap();
    }
    dir
}

/// Run `portageq <args>` on the files backend with `env`.
pub(super) fn run(args: &[&str], env: &[(&str, &str)]) -> Res {
    res(&portageq(Backend::Files, args, env))
}

/// The fixture root, canonical: `is_protected` compares path text, so a
/// `..` in it would not match its own normalised form.
fn fx() -> String {
    fixtures()
        .canonicalize()
        .unwrap()
        .to_str()
        .unwrap()
        .to_string()
}

/// The fixture `repos.conf` as `PORTAGE_REPOSITORIES` text, so the host's
/// global repos.conf (which adds `gentoo`) cannot leak in.
fn fixture_repositories() -> String {
    std::fs::read_to_string(fixtures().join("etc/portage/repos.conf/repos.conf")).unwrap()
}

fn lines(s: &str) -> Vec<&str> {
    s.lines().collect()
}

/// PMS `tree-layout.tex:80,115` (repo_name); the order, highest priority
/// first, is the rule `get_repos` prints.
#[test]
fn get_repos_lists_by_descending_priority() {
    let text = fixture_repositories();
    let (rc, out, _) = run(&["get_repos", &fx()], &[("PORTAGE_REPOSITORIES", &text)]);
    assert_eq!(rc, 0);
    assert_eq!(
        out,
        "thickmanifest p571overlay p571main repnamefromfile layoutrenamed independentoverlay overlay testrepo\n"
    );
    let (rc, out, _) = run(&["get_repos"], &[]);
    assert_eq!((rc, out.as_str()), (2, "ERROR: insufficient parameters!\n"));
}

/// PMS `names.tex:34-36`: repository names are `[A-Za-z0-9_-]`, no leading
/// hyphen; no dot.
#[test]
fn get_repo_path_prints_the_location_and_one_line_per_name() {
    let text = fixture_repositories();
    let env = [("PORTAGE_REPOSITORIES", text.as_str())];
    let root = fx();
    let (rc, out, _) = run(&["get_repo_path", &root, "testrepo", "overlay"], &env);
    assert_eq!(rc, 0);
    assert_eq!(
        lines(&out),
        [format!("{root}/repo"), format!("{root}/overlay")]
    );
    let (rc, out, _) = run(&["get_repo_path", &root, "nosuchrepo"], &env);
    assert_eq!((rc, out.as_str()), (1, "\n"));
    for bad in ["bad name!", "a.b", "-x"] {
        let (rc, out, err) = run(&["get_repo_path", &root, bad], &env);
        assert_eq!((rc, out.as_str()), (2, ""), "{bad}");
        assert_eq!(err, format!("ERROR: invalid repository: {bad}\n"));
    }
    // An alias is not a path-map key.
    let (rc, out, _) = run(&["get_repo_path", &root, "layoutmasteroverlay"], &env);
    assert_eq!((rc, out.as_str()), (1, "\n"));
    let (rc, _, err) = run(&["get_repo_path", &root], &env);
    assert_eq!((rc, err.as_str()), (3, "ERROR: insufficient parameters!\n"));
}

/// `masters` is owner-decided (not in the PMS); the names come back from
/// the master locations.
#[test]
fn master_repositories_map_paths_back_to_names() {
    let text = fixture_repositories();
    let env = [("PORTAGE_REPOSITORIES", text.as_str())];
    let root = fx();
    let ask = |cmd: &str, repo: &str| run(&[cmd, &root, repo], &env);
    assert_eq!(
        ask("master_repositories", "independentoverlay"),
        (0, "overlay\n".into(), "".into())
    );
    // `layoutmasteroverlay` is the alias of `layoutrenamed`.
    assert_eq!(
        ask("master_repositories", "layoutmasteroverlay").1,
        "overlay\n"
    );
    assert_eq!(
        ask("master_repositories", "testrepo"),
        (0, "\n".into(), "".into())
    );
    assert_eq!(
        ask("master_repos", "independentoverlay"),
        ask("master_repositories", "independentoverlay")
    );
    assert_eq!(ask("master_repositories", "nosuchrepo").0, 1);
}

#[test]
fn repositories_configuration_names_every_repo() {
    let text = fixture_repositories();
    let env = [("PORTAGE_REPOSITORIES", text.as_str())];
    let root = fx();
    let (rc, out, _) = run(&["repositories_configuration", &root], &env);
    assert_eq!(rc, 0);
    assert!(
        out.starts_with("[DEFAULT]\nmain-repo = testrepo\n\n"),
        "{out}"
    );
    for name in [
        "testrepo",
        "overlay",
        "independentoverlay",
        "layoutrenamed",
        "repnamefromfile",
        "p571main",
        "p571overlay",
    ] {
        assert!(
            out.contains(&format!("[{name}]\nlocation = {root}/")),
            "{name}: {out}"
        );
    }
    assert!(
        out.contains("[independentoverlay]\nlocation = ")
            && out.contains("masters = overlay\npriority = 20\n")
    );
    assert_eq!(run(&["repos_config", &root], &env).1, out);
}

/// Portage's `uses_configroot`: the repo commands read the repos.conf of
/// their `<eroot>`, not the one `PORTAGE_CONFIGROOT` names.
#[test]
fn repo_commands_read_the_config_of_their_eroot() {
    let s = scratch(&[
        (
            "etc/portage/repos.conf",
            "[DEFAULT]\nmain-repo = solo\n\n[solo]\nlocation = solo\n",
        ),
        ("solo/profiles/repo_name", "solo\n"),
    ]);
    let root = s.to_str().unwrap().to_string();
    // The host's global repos.conf may add `gentoo`; `testrepo` would mean
    // the PORTAGE_CONFIGROOT fixtures were read instead.
    let (rc, out, _) = run(&["get_repos", &root], &[]);
    assert_eq!(rc, 0);
    let names: Vec<&str> = out.split_whitespace().collect();
    assert!(
        names.contains(&"solo") && !names.contains(&"testrepo"),
        "{out}"
    );
}

/// A scratch tree with `repo` (main), `overlay` (masters `repo`) and
/// `child` (masters `overlay`), one eclass or license pair overridden.
fn tree_scratch() -> portage_util::TempDir {
    let mut files: Vec<(&str, &str)> = vec![
        (
            "etc/portage/repos.conf",
            "[DEFAULT]\nmain-repo = repo\n\n[repo]\nlocation = repo\n\n\
             [overlay]\nlocation = overlay\npriority = 10\n\n\
             [child]\nlocation = child\npriority = 20\nmasters = overlay\n",
        ),
        ("repo/profiles/repo_name", "repo\n"),
        ("overlay/profiles/repo_name", "overlay\n"),
        ("child/profiles/repo_name", "child\n"),
    ];
    files.extend([
        ("repo/eclass/base.eclass", "# base\n"),
        ("repo/eclass/shared.eclass", "# repo copy\n"),
        ("overlay/eclass/ovl.eclass", "# ovl\n"),
        ("overlay/eclass/shared.eclass", "# overlay copy\n"),
        ("repo/licenses/lic-a", "a\n"),
        ("overlay/licenses/lic-b", "b\n"),
        ("overlay/licenses/lic-a", "a2\n"),
    ]);
    scratch(&files)
}

fn tree_env(root: &Path) -> Vec<(&'static str, String)> {
    vec![("PORTAGE_CONFIGROOT", root.to_str().unwrap().to_string())]
}

fn ask_tree(args: &[&str]) -> (Res, PathBuf) {
    let s = tree_scratch();
    let e = tree_env(&s);
    let env: Vec<(&str, &str)> = e.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let root = s.to_str().unwrap().to_string();
    let mut full = vec![args[0], root.as_str()];
    full.extend(&args[1..]);
    (run(&full, &env), s.to_path_buf())
}

/// Owner-decided chain (PMS `tree-layout.tex:250-264` has no inheritance):
/// the repo's own and its direct masters' eclasses.
#[test]
fn available_eclasses_of_overlay_is_master_plus_own() {
    let ((rc, out, _), _) = ask_tree(&["available_eclasses", "overlay"]);
    assert_eq!((rc, out.as_str()), (0, "base ovl shared\n"));
}

/// Masters are not followed recursively: `child` masters `overlay` only.
#[test]
fn available_eclasses_of_child_is_overlay_only() {
    let ((rc, out, _), _) = ask_tree(&["available_eclasses", "child"]);
    assert_eq!((rc, out.as_str()), (0, "ovl shared\n"));
}

#[test]
fn eclass_path_prefers_the_repo_over_its_master() {
    let ((rc, out, _), root) = ask_tree(&["eclass_path", "overlay", "shared"]);
    assert_eq!(rc, 0);
    assert_eq!(
        out,
        format!("{}/overlay/eclass/shared.eclass\n", root.display())
    );
}

/// Like `tree_scratch`, but `child` carries `eclass-overrides = repo`
/// (plus the `childalias` alias): `repo` is not in `child`'s master chain,
/// so its eclasses are reachable only through the override.
fn override_scratch() -> portage_util::TempDir {
    scratch(&[
        (
            "etc/portage/repos.conf",
            "[DEFAULT]\nmain-repo = repo\n\n[repo]\nlocation = repo\n\n\
             [overlay]\nlocation = overlay\npriority = 10\n\n\
             [child]\nlocation = child\npriority = 20\nmasters = overlay\n\
             eclass-overrides = repo\naliases = childalias\n",
        ),
        ("repo/profiles/repo_name", "repo\n"),
        ("overlay/profiles/repo_name", "overlay\n"),
        ("child/profiles/repo_name", "child\n"),
        ("repo/eclass/base.eclass", "# base\n"),
        ("repo/eclass/shared.eclass", "# repo copy\n"),
        ("overlay/eclass/ovl.eclass", "# ovl\n"),
        ("overlay/eclass/shared.eclass", "# overlay copy\n"),
        ("repo/licenses/lic-a", "a\n"),
        ("overlay/licenses/lic-a", "a2\n"),
    ])
}

/// `eclass_path` honours `eclass-overrides`: with the override on `child`,
/// `shared` resolves to the override's copy, not the master's. An alias
/// resolves to the repo before its overrides apply; licenses never
/// consult overrides, so the master's own copy still wins there.
/// Grounding: the S0 capture of Portage 3.0.83
/// (`LLM/evidence/02.928/before.txt`, legs 2-3).
#[test]
fn eclass_path_prefers_the_override() {
    let s = override_scratch();
    let e = tree_env(&s);
    let env: Vec<(&str, &str)> = e.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let root = s.to_str().unwrap().to_string();
    let ask = |args: &[&str]| {
        let mut full = vec![args[0], root.as_str()];
        full.extend(&args[1..]);
        run(&full, &env)
    };
    let (rc, out, _) = ask(&["eclass_path", "child", "shared"]);
    assert_eq!(rc, 0);
    assert_eq!(out, format!("{root}/repo/eclass/shared.eclass\n"));
    let (rc, out, _) = ask(&["eclass_path", "childalias", "shared"]);
    assert_eq!(rc, 0);
    assert_eq!(out, format!("{root}/repo/eclass/shared.eclass\n"));
    let (rc, out, _) = ask(&["license_path", "child", "lic-a"]);
    assert_eq!(rc, 0);
    assert_eq!(out, format!("{root}/overlay/licenses/lic-a\n"));
}

/// `available_eclasses` is the union over the override chain: `base` lives
/// only in `repo`, outside `child`'s master chain, so it appears only
/// through the override. Grounding: S0 legs 1-2 (the set itself is
/// order-free).
#[test]
fn available_eclasses_includes_override() {
    let s = override_scratch();
    let e = tree_env(&s);
    let env: Vec<(&str, &str)> = e.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let root = s.to_str().unwrap().to_string();
    let mut full = vec!["available_eclasses", root.as_str(), "child"];
    let (rc, out, _) = run(&full, &env);
    assert_eq!((rc, out.as_str()), (0, "base ovl shared\n"));
    full[2] = "childalias";
    let (rc, out, _) = run(&full, &env);
    assert_eq!((rc, out.as_str()), (0, "base ovl shared\n"));
}

#[test]
fn eclass_path_missing_prints_empty_line_rc_1_and_keeps_going() {
    let ((rc, out, _), root) = ask_tree(&["eclass_path", "overlay", "nope", "base"]);
    assert_eq!(rc, 1);
    assert_eq!(
        out,
        format!("\n{}/repo/eclass/base.eclass\n", root.display())
    );
    let ((rc, out, _), _) = ask_tree(&["eclass_path", "nosuch", "base"]);
    assert_eq!((rc, out.as_str()), (1, "\n"));
    let ((rc, _, err), _) = ask_tree(&["eclass_path", "overlay"]);
    assert_eq!((rc, err.as_str()), (3, "ERROR: insufficient parameters!\n"));
}

#[test]
fn license_path_walks_the_master_chain() {
    let ((rc, out, _), root) = ask_tree(&["license_path", "overlay", "lic-a", "lic-b", "lic-z"]);
    let r = root.display();
    assert_eq!(rc, 1);
    assert_eq!(
        out,
        format!("{r}/overlay/licenses/lic-a\n{r}/overlay/licenses/lic-b\n\n")
    );
}

/// Portage prints a deprecation warning on stderr and the value on stdout.
#[test]
fn portdir_prints_main_repo_and_warns() {
    let text = fixture_repositories();
    let cfg = fx();
    let env = [
        ("PORTAGE_REPOSITORIES", text.as_str()),
        ("PORTAGE_CONFIGROOT", cfg.as_str()),
    ];
    let (rc, out, err) = run(&["portdir"], &env);
    assert_eq!(rc, 0);
    assert_eq!(out, format!("{cfg}/repo\n"));
    assert!(
        err.starts_with("WARNING: 'portageq portdir' is deprecated."),
        "{err}"
    );
}

#[test]
fn portdir_overlay_lists_the_other_repos_ascending() {
    let text = fixture_repositories();
    let cfg = fx();
    let env = [
        ("PORTAGE_REPOSITORIES", text.as_str()),
        ("PORTAGE_CONFIGROOT", cfg.as_str()),
    ];
    let (rc, out, err) = run(&["portdir_overlay"], &env);
    assert_eq!(rc, 0);
    let got: Vec<&str> = out.trim_end().split(' ').collect();
    assert_eq!(got.len(), 7);
    assert!(
        got[0].ends_with("/overlay")
            && got[5].ends_with("/overlay-p571")
            && got[6].ends_with("/thickmanifest"),
        "{out}"
    );
    assert!(err.contains("deprecated"), "{err}");
}

// ---- S5: protection, envvar, single-value commands ----

/// Source: the embedded `make.globals` (`CONFIG_PROTECT="/etc ..."`,
/// `CONFIG_PROTECT_MASK="/etc/env.d ..."`); `is_protected` is the merge
/// code's own longest-prefix test, so the answers equal what a merge does.
#[test]
fn is_protected_follows_longest_prefix() {
    let root = fx();
    let ask = |f: &str| run(&["is_protected", &root, f], &[]).0;
    assert_eq!(ask(&format!("{root}/etc/foo")), 0);
    // The fixture root has no `etc/env.d` directory, so the mask
    // entry matches its exact path only.
    assert_eq!(ask(&format!("{root}/etc/env.d")), 1);
    assert_eq!(ask(&format!("{root}/usr/foo")), 1);
    // A path outside the eroot is a usage error.
    assert_eq!(ask("/elsewhere/etc/foo"), 2);
    let (rc, _, err) = run(&["is_protected", &root], &[]);
    assert_eq!(
        (rc, err.as_str()),
        (2, "ERROR: expected 2 parameters, got 1!\n")
    );
}

fn run_stdin(args: &[&str], stdin: &str) -> Res {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let mut c = Command::new(super::tests::binary());
    c.arg("portageq")
        .args(args)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("PORTAGE_CONFIGROOT", fixtures())
        .env("ROOT", fixtures())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = c.spawn().unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(stdin.as_bytes())
        .unwrap();
    res(&child.wait_with_output().unwrap())
}

/// Each stdin line is a plain path; the protected ones are printed.
#[test]
fn filter_protected_passes_only_protected_lines() {
    let root = fx();
    let input = format!("{root}/etc/foo\n{root}/usr/bar\n");
    let (rc, out, _) = run_stdin(&["filter_protected", &root], &input);
    assert_eq!((rc, out), (0, format!("{root}/etc/foo\n")));
    let (rc, out, err) = run_stdin(
        &["filter_protected", &root],
        &format!("{root}/etc/a\n/other/x\n"),
    );
    assert_eq!(rc, 2);
    assert_eq!(out, format!("{root}/etc/a\n"));
    assert!(err.contains("must begin with <eroot>"), "{err}");
}

/// Owner decision: the process environment wins over the config files.
#[test]
fn envvar_environment_wins_over_config() {
    // The helper's PORTAGE_CONFIGROOT is the uncanonical fixture path.
    let root = fixtures().display().to_string();
    let (rc, out, _) = run(&["envvar", "PKGDIR"], &[]);
    assert_eq!((rc, out), (0, format!("{root}/pkgdir\n")));
    let (rc, out, _) = run(&["envvar", "PKGDIR"], &[("PKGDIR", "/x")]);
    assert_eq!((rc, out.as_str()), (0, "/x\n"));
    let (_, out, _) = run(&["envvar", "-v", "PKGDIR"], &[("PKGDIR", "/x y")]);
    assert_eq!(out, "PKGDIR='/x y'\n");
    let (_, out, _) = run(&["envvar", "-v", "PKGDIR"], &[("PKGDIR", "/x")]);
    assert_eq!(out, "PKGDIR=/x\n");
    let (rc, out, _) = run(&["envvar", "NO_SUCH_KEY_ANYWHERE"], &[]);
    assert_eq!((rc, out.as_str()), (1, "\n"));
    let (rc, out, _) = run(&["envvar", "PORTAGE_CO*"], &[]);
    assert_eq!(rc, 0);
    assert!(out.lines().count() >= 2, "{out}");
    let (_, _, err) = run(&["envvar", "PORTDIR"], &[]);
    assert!(
        err.contains("'portageq envvar PORTDIR' is deprecated"),
        "{err}"
    );
    let (rc, out, _) = run(&["envvar"], &[]);
    assert_eq!((rc, out.as_str()), (2, "ERROR: insufficient parameters!\n"));
}

/// S0 arm (c) (`LLM/evidence/02.931/c-fuse.txt`, S0.4's mountinfo line): a
/// rw `fuse.*` mount re-roots the answer at its mount point — a directory,
/// never a database file. With no such mount the directory is unchanged
/// (Portage `bin/portageq:722-726` is mount-agnostic; the S0 legs keep its
/// baseline, and the rw-FUSE mount point is the owner-decided divergence).
#[test]
fn vdb_path_prefers_the_fuse_mountpoint() {
    let s = scratch(&[("real/var/db/pkg/.keep", "")]);
    let real = s.join("real").canonicalize().unwrap();
    std::os::unix::fs::symlink(&real, s.join("alias")).unwrap();
    let mountinfo = format!(
        "1047 533 0:167 / {} rw,nosuid,nodev,noatime shared:898 - \
         fuse.fuse-overlayfs fuse-overlayfs rw,user_id=1000,group_id=100,default_permissions\n",
        real.display()
    );
    // Reached through a symlink: the mount point wins over that spelling.
    assert_eq!(
        super::config::vdb_path_for(&s.join("alias"), &mountinfo),
        real.join("var/db/pkg")
    );
    // S0 leg c1 (the mount point as ROOT): Portage's baseline, byte for byte.
    assert_eq!(
        super::config::vdb_path_for(&real, &mountinfo),
        real.join("var/db/pkg")
    );
    // S0 leg c2 (no FUSE mount): the plain directory, spelling kept.
    assert_eq!(
        super::config::vdb_path_for(&s.join("alias"), ""),
        s.join("alias/var/db/pkg")
    );
    // A read-only FUSE mount is not the rw backend.
    let read_only = mountinfo.replace(" rw,nosuid", " ro,nosuid");
    assert_eq!(
        super::config::vdb_path_for(&s.join("alias"), &read_only),
        s.join("alias/var/db/pkg")
    );
}

#[test]
fn single_value_commands_print_the_config_value() {
    let root = fx();
    let raw = fixtures().display().to_string();
    assert_eq!(run(&["pkgdir"], &[]).1, format!("{raw}/pkgdir\n"));
    assert_eq!(
        run(&["config_protect"], &[]).1.split_whitespace().next(),
        Some("/etc")
    );
    assert_eq!(
        run(&["config_protect_mask"], &[])
            .1
            .split_whitespace()
            .next(),
        Some("/etc/env.d")
    );
    assert_eq!(run(&["distdir"], &[("DISTDIR", "/d")]).1, "/d\n");
    assert_eq!(
        run(&["gentoo_mirrors"], &[("GENTOO_MIRRORS", "http://m")]).1,
        "http://m\n"
    );
    // Always the directory, never a database file.
    assert_eq!(run(&["vdb_path"], &[]).1, format!("{raw}/var/db/pkg\n"));
    let _ = root;
}

/// Same text the phase environment gets: ten `PORTAGE_COLOR_<K>=$'...'` lines.
#[test]
fn colormap_prints_the_phase_colormap_export() {
    let (rc, out, _) = run(&["colormap"], &[]);
    assert_eq!(rc, 0);
    let keys: Vec<&str> = out.lines().map(|l| l.split('=').next().unwrap()).collect();
    assert_eq!(
        keys,
        [
            "BAD", "BRACKET", "ERR", "GOOD", "HILITE", "INFO", "LOG", "NORMAL", "QAWARN", "WARN"
        ]
        .map(|k| format!("PORTAGE_COLOR_{k}"))
    );
    assert!(out.starts_with("PORTAGE_COLOR_BAD=$'"), "{out}");
}

// ---- S2/S3: a scratch root with its own repo and installed packages ----

use md5::{Digest as _, Md5};

/// One ebuild with a real md5-cache entry.
fn ebuild_files(cp: &str, ver: &str, slot: &str, files: &mut Vec<(String, String)>) {
    let (cat, pn) = cp.split_once('/').unwrap();
    let text = "EAPI=8\nDESCRIPTION=\"x\"\nKEYWORDS=\"amd64\"\nSLOT=\"0\"\n".to_string();
    let md5 = portage_util::hex_lower(&Md5::digest(text.as_bytes()));
    files.push((format!("repo/{cat}/{pn}/{pn}-{ver}.ebuild"), text));
    files.push((
        format!("repo/metadata/md5-cache/{cat}/{pn}-{ver}"),
        format!(
            "DEFINED_PHASES=-\nDESCRIPTION=x\nEAPI=8\nKEYWORDS=amd64\nSLOT={slot}\n_md5_={md5}\n"
        ),
    ));
}

/// An installed entry.
fn installed_files(cpv: &str, extra: &[(&str, &str)], files: &mut Vec<(String, String)>) {
    let dir = format!("var/db/pkg/{cpv}");
    for (f, v) in [
        ("SLOT", "0\n"),
        ("EAPI", "8\n"),
        ("repository", "r\n"),
        ("CATEGORY", "dev-libs\n"),
    ] {
        files.push((format!("{dir}/{f}"), v.to_string()));
    }
    for (f, v) in extra {
        files.push((format!("{dir}/{f}"), v.to_string()));
    }
}

/// A root whose config root is itself: repo `r` with `p862pkg` (1.0, and a
/// 2.0 that `package.mask` hides), `p862other`, and `p862hidden` (masked
/// entirely); installed `p862inst` (masked), `p862own` (with CONTENTS and a
/// preserved library) and a new-style virtual.
fn mini_tree() -> portage_util::TempDir {
    let mut files: Vec<(String, String)> = vec![
        (
            "etc/portage/repos.conf".into(),
            "[DEFAULT]\nmain-repo = r\n\n[r]\nlocation = repo\n".into(),
        ),
        (
            "etc/portage/make.conf".into(),
            "ACCEPT_KEYWORDS=\"amd64\"\n".into(),
        ),
        ("repo/profiles/repo_name".into(), "r\n".into()),
        (
            "repo/profiles/categories".into(),
            "dev-libs\nvirtual\n".into(),
        ),
        ("repo/profiles/eapi".into(), "5\n".into()),
        (
            "repo/profiles/default/make.defaults".into(),
            "ARCH=\"amd64\"\nACCEPT_KEYWORDS=\"amd64\"\n".into(),
        ),
        ("repo/profiles/default/eapi".into(), "5\n".into()),
        (
            "repo/profiles/package.mask".into(),
            ">=dev-libs/p862pkg-2.0\ndev-libs/p862hidden\ndev-libs/p862inst\n".into(),
        ),
    ];
    ebuild_files("dev-libs/p862pkg", "1.0", "0", &mut files);
    ebuild_files("dev-libs/p862pkg", "2.0", "0", &mut files);
    ebuild_files("dev-libs/p862other", "1.0", "0", &mut files);
    ebuild_files("dev-libs/p862hidden", "1.0", "0", &mut files);
    installed_files("dev-libs/p862inst-1.0", &[], &mut files);
    installed_files(
        "dev-libs/p862own-1.0",
        &[(
            "CONTENTS",
            "dir /usr\ndir /usr/lib\nobj /usr/lib/lib p862.so d41d8cd98f00b204e9800998ecf8427e 1700000000\nsym /usr/lib/libp862.so -> lib p862.so 1700000000\n",
        )],
        &mut files,
    );
    installed_files("dev-libs/p862dep-1.0", &[], &mut files);
    installed_files(
        "virtual/p862virt-1",
        &[(
            "RDEPEND",
            "|| ( dev-libs/p862missing dev-libs/p862dep ) !dev-libs/p862block\n",
        )],
        &mut files,
    );
    files.push((
        "var/lib/portage/preserved_libs_registry".into(),
        "{\"dev-libs/p862own:0\": [\"dev-libs/p862own-1.0\", \"7\", [\"/usr/lib/libold.so.1\"]]}"
            .into(),
    ));
    let refs: Vec<(&str, &str)> = files
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    let dir = scratch(&refs);
    #[cfg(unix)]
    std::os::unix::fs::symlink(
        "../../repo/profiles/default",
        dir.join("etc/portage/make.profile"),
    )
    .unwrap();
    dir
}

fn mini_env(root: &Path) -> Vec<(&'static str, String)> {
    let r = root.to_str().unwrap().to_string();
    // Only this repo: the host's global repos.conf would add `gentoo`.
    vec![
        ("PORTAGE_CONFIGROOT", r.clone()),
        ("ROOT", r),
        (
            "PORTAGE_REPOSITORIES",
            "[DEFAULT]\nmain-repo = r\n\n[r]\nlocation = repo\n".to_string(),
        ),
    ]
}

/// Run `args` (eroot inserted after the command) against `mini_tree()`.
fn mini(args: &[&str]) -> (Res, String) {
    let dir = mini_tree();
    let root = dir.to_str().unwrap().to_string();
    (mini_at(&dir, args, &[]), root)
}

/// Run `args` against an existing scratch root, `env` over its own.
fn mini_at(dir: &Path, args: &[&str], env: &[(&str, &str)]) -> Res {
    let root = dir.to_str().unwrap().to_string();
    let e = mini_env(dir);
    let mut full_env: Vec<(&str, &str)> = e.iter().map(|(k, v)| (*k, v.as_str())).collect();
    full_env.extend(env.iter().copied());
    let mut full = vec![args[0], root.as_str()];
    full.extend(&args[1..]);
    run(&full, &full_env)
}

/// One installed entry with its recorded `IUSE`/`USE`, for the use-dep
/// queries (Portage `dbapi._match_use` reads the built set).
fn installed_use_entry(dir: &Path, cpv: &str, iuse: &str, use_flags: &str) {
    let d = dir.join(format!("var/db/pkg/{cpv}"));
    std::fs::create_dir_all(&d).unwrap();
    for (f, v) in [
        ("SLOT", "0\n"),
        ("EAPI", "8\n"),
        ("repository", "r\n"),
        ("CATEGORY", "dev-libs\n"),
        ("IUSE", iuse),
        ("USE", use_flags),
    ] {
        std::fs::write(d.join(f), v).unwrap();
    }
}

/// Visibility is the resolver's: `package.mask` hides 2.0, so the best
/// visible version is 1.0.
#[test]
fn best_visible_skips_masked_versions() {
    let ((rc, out, err), _) = mini(&["best_visible", "dev-libs/p862pkg"]);
    assert_eq!((rc, out.as_str()), (0, "dev-libs/p862pkg-1.0\n"), "{err}");
    let ((rc, out, _), _) = mini(&["best_visible", "ebuild", "dev-libs/p862pkg"]);
    assert_eq!((rc, out.as_str()), (0, "dev-libs/p862pkg-1.0\n"));
}

#[test]
fn best_visible_nothing_visible_prints_an_empty_line_rc_1() {
    let ((rc, out, _), _) = mini(&["best_visible", "dev-libs/p862hidden"]);
    assert_eq!((rc, out.as_str()), (1, "\n"));
    let ((rc, _, err), _) = mini(&["best_visible", "bogus", "dev-libs/p862pkg"]);
    assert_eq!(
        (rc, err.as_str()),
        (2, "Unrecognized package type: 'bogus'\n")
    );
}

/// An installed package that `package.mask` hides is not visible.
#[test]
fn best_visible_installed_skips_a_package_mask() {
    let ((rc, out, _), _) = mini(&["best_visible", "installed", "dev-libs/p862inst"]);
    assert_eq!((rc, out.as_str()), (1, "\n"));
    let ((rc, out, _), _) = mini(&["best_visible", "installed", "dev-libs/p862own"]);
    assert_eq!((rc, out.as_str()), (0, "dev-libs/p862own-1.0\n"));
}

/// S0 arm (a) (`LLM/evidence/02.931/a-license.txt`, host Portage 3.0.83):
/// a license-masked installed candidate is held back like any other masked
/// one — an empty line and rc 1. Portage `Package._eval_visibility` keeps
/// the `LICENSE` mask for installed packages (it skips KEYWORDS/PROPERTIES/
/// RESTRICT only).
#[test]
fn best_visible_installed_skips_license_masked() {
    let dir = mini_tree();
    std::fs::write(
        dir.join("var/db/pkg/dev-libs/p862own-1.0/LICENSE"),
        "GPL-2\n",
    )
    .unwrap();
    let ask = |env: &[(&str, &str)]| {
        mini_at(
            &dir,
            &["best_visible", "installed", "dev-libs/p862own"],
            env,
        )
    };
    // The default ACCEPT_LICENSE (`* -@EULA`) accepts GPL-2.
    let (rc, out, err) = ask(&[]);
    assert_eq!((rc, out.as_str()), (0, "dev-libs/p862own-1.0\n"), "{err}");
    // Not accepted: the candidate is held back like any masked one.
    let (rc, out, err) = ask(&[("ACCEPT_LICENSE", "-*")]);
    assert_eq!((rc, out.as_str()), (1, "\n"), "{err}");
    // The per-package accept list restores it.
    std::fs::write(
        dir.join("etc/portage/package.license"),
        "dev-libs/p862own GPL-2\n",
    )
    .unwrap();
    let (rc, out, err) = ask(&[("ACCEPT_LICENSE", "-*")]);
    assert_eq!((rc, out.as_str()), (0, "dev-libs/p862own-1.0\n"), "{err}");
}

#[test]
fn mass_best_visible_prints_atom_colon_best_per_argument() {
    let ((rc, out, _), _) = mini(&[
        "mass_best_visible",
        "dev-libs/p862pkg",
        "dev-libs/p862hidden",
    ]);
    assert_eq!(
        (rc, out.as_str()),
        (
            0,
            "dev-libs/p862pkg:dev-libs/p862pkg-1.0\ndev-libs/p862hidden:\n"
        )
    );
}

/// Three known packages in the scratch repo, two with a visible version.
#[test]
fn all_best_visible_one_line_per_visible_package() {
    let ((rc, out, _), _) = mini(&["all_best_visible"]);
    assert_eq!(rc, 0);
    assert_eq!(out, "dev-libs/p862other-1.0\ndev-libs/p862pkg-1.0\n");
}

#[test]
fn match_lists_all_installed_matches_sorted() {
    let ((rc, out, _), _) = mini(&["match", "dev-libs/p862own"]);
    assert_eq!((rc, out.as_str()), (0, "dev-libs/p862own-1.0\n"));
    let ((rc, out, _), _) = mini(&["match", "dev-libs/nothing"]);
    assert_eq!((rc, out.as_str()), (0, ""));
    let ((_, all, _), _) = mini(&["match", ""]);
    assert_eq!(
        all,
        "dev-libs/p862dep-1.0\ndev-libs/p862inst-1.0\ndev-libs/p862own-1.0\nvirtual/p862virt-1\n"
    );
    assert_eq!(mini(&["match", "*/*"]).0.1, all);
    let ((_, some, _), _) = mini(&["match", "virtual/*"]);
    assert_eq!(some, "virtual/p862virt-1\n");
    let (rc, _, _) = mini(&["match"]).0;
    assert_eq!(rc, 2);
}

/// S0 arm (b) (`LLM/evidence/02.931/b-usedep.txt`, host Portage 3.0.83):
/// the atom's `[use]` dep is checked against the installed copy's recorded
/// `USE` (Portage `dbapi._match_use` for a built package), so a copy built
/// without the flag is no match and `[-flag]` then matches it.
#[test]
fn match_respects_use_deps() {
    let dir = mini_tree();
    installed_use_entry(&dir, "dev-libs/p862usedep-1.0", "wantblock other", "");
    let ask = |atom: &str| mini_at(&dir, &["match", atom], &[]);
    let (rc, out, err) = ask("dev-libs/p862usedep[wantblock]");
    assert_eq!((rc, out.as_str()), (0, ""), "{err}");
    let (rc, out, _) = ask("dev-libs/p862usedep[-wantblock]");
    assert_eq!((rc, out.as_str()), (0, "dev-libs/p862usedep-1.0\n"));
    // A flag outside the recorded IUSE never matches.
    let (_, out, _) = ask("dev-libs/p862usedep[nosuch]");
    assert_eq!(out, "");
    // The built `USE` is the source: rewriting it flips the answers.
    std::fs::write(
        dir.join("var/db/pkg/dev-libs/p862usedep-1.0/USE"),
        "wantblock\n",
    )
    .unwrap();
    let (rc, out, _) = ask("dev-libs/p862usedep[wantblock]");
    assert_eq!((rc, out.as_str()), (0, "dev-libs/p862usedep-1.0\n"));
    let (rc, out, _) = ask("dev-libs/p862usedep[-wantblock]");
    assert_eq!((rc, out.as_str()), (0, ""));
}

/// S0 arm (b): `best_visible` applies the same `[use]` check on every
/// package type — the installed copy's recorded `USE`, and the ebuild
/// candidate's resolved `USE` (Portage `_match_use` over a package's
/// resolved flags).
#[test]
fn best_visible_respects_use_deps() {
    let text = fixture_repositories();
    let env = [("PORTAGE_REPOSITORIES", text.as_str())];
    // The fixture copy was built without wantblock.
    let (rc, out, err) = run(
        &[
            "best_visible",
            &fx(),
            "installed",
            "dev-libs/blockusedeptarget[wantblock]",
        ],
        &env,
    );
    assert_eq!((rc, out.as_str()), (1, "\n"), "{err}");
    let (rc, out, err) = run(
        &[
            "best_visible",
            &fx(),
            "ebuild",
            "dev-libs/blockusedeptarget[wantblock]",
        ],
        &env,
    );
    assert_eq!((rc, out.as_str()), (1, "\n"), "{err}");
    // The profile flag on: the ebuild's resolved USE has it.
    let mut with_use = env.to_vec();
    with_use.push(("USE", "wantblock"));
    let (rc, out, err) = run(
        &[
            "best_visible",
            &fx(),
            "ebuild",
            "dev-libs/blockusedeptarget[wantblock]",
        ],
        &with_use,
    );
    assert_eq!(
        (rc, out.as_str()),
        (0, "dev-libs/blockusedeptarget-1.0\n"),
        "{err}"
    );
    // The installed side reads the copy's own built USE, not the profile's.
    let dir = mini_tree();
    installed_use_entry(&dir, "dev-libs/p862usedep-1.0", "wantblock", "");
    let (rc, out, _) = mini_at(
        &dir,
        &[
            "best_visible",
            "installed",
            "dev-libs/p862usedep[wantblock]",
        ],
        &[],
    );
    assert_eq!((rc, out.as_str()), (1, "\n"));
    std::fs::write(
        dir.join("var/db/pkg/dev-libs/p862usedep-1.0/USE"),
        "wantblock\n",
    )
    .unwrap();
    let (rc, out, _) = mini_at(
        &dir,
        &[
            "best_visible",
            "installed",
            "dev-libs/p862usedep[wantblock]",
        ],
        &[],
    );
    assert_eq!((rc, out.as_str()), (0, "dev-libs/p862usedep-1.0\n"));
}

#[test]
fn mass_best_version_prints_atom_colon_cpv() {
    let ((rc, out, _), _) = mini(&["mass_best_version", "dev-libs/p862own", "dev-libs/none"]);
    assert_eq!(
        (rc, out.as_str()),
        (0, "dev-libs/p862own:dev-libs/p862own-1.0\ndev-libs/none:\n")
    );
}

/// The satisfied `||` branch is followed and the blocker dropped (Portage
/// 3.0.83 crashes on a multi-atom expansion; not copied).
#[test]
fn expand_virtual_follows_the_satisfied_branch() {
    let ((rc, out, _), _) = mini(&["expand_virtual", "virtual/p862virt"]);
    assert_eq!((rc, out.as_str()), (0, "dev-libs/p862dep\n"));
    let ((rc, out, _), _) = mini(&["expand_virtual", "dev-libs/plain"]);
    assert_eq!((rc, out.as_str()), (0, "dev-libs/plain\n"));
}

#[test]
fn expand_virtual_multi_atom_sorted_without_blockers() {
    let (rc, out, _) = run(&["expand_virtual", &fx(), "virtual/p647enc"], &[]);
    assert_eq!(rc, 0);
    assert_eq!(out, "=dev-libs/p647prov-5.42*\ndev-libs/p647prov:=\n");
}

#[test]
fn metadata_reads_each_pkgtype() {
    let root = fx();
    let (rc, out, _) = run(
        &[
            "metadata",
            &root,
            "installed",
            "dev-libs/keeper-1.0",
            "SLOT",
        ],
        &[],
    );
    assert_eq!((rc, out.as_str()), (0, "0\n"));
    let (rc, out, _) = run(
        &[
            "metadata",
            &root,
            "ebuild",
            "dev-libs/keeper-1.0",
            "EAPI",
            "SLOT",
        ],
        &[],
    );
    assert_eq!((rc, out.as_str()), (0, "8\n0\n"));
    let (rc, out, _) = run(
        &[
            "metadata",
            &root,
            "binary",
            "dev-libs/binaryonlypkg-1.0",
            "SLOT",
        ],
        &[],
    );
    assert_eq!((rc, out.as_str()), (0, "0\n"));
    let (rc, _, err) = run(
        &["metadata", &root, "bogus", "dev-libs/keeper-1.0", "SLOT"],
        &[],
    );
    assert_eq!(
        (rc, err.as_str()),
        (1, "Unrecognized package type: 'bogus'\n")
    );
    let (rc, _, err) = run(
        &["metadata", &root, "installed", "dev-libs/nope-1.0", "SLOT"],
        &[],
    );
    assert_eq!(
        (rc, err.as_str()),
        (1, "Package not found: 'dev-libs/nope-1.0'\n")
    );
    let (rc, _, err) = run(&["metadata", &root, "installed"], &[]);
    assert_eq!((rc, err.as_str()), (2, "ERROR: insufficient parameters!\n"));
}

// ---- S3 ----

#[test]
fn contents_lists_installed_files_sorted_with_eroot_prefix() {
    let ((rc, out, _), root) = mini(&["contents", "dev-libs/p862own-1.0"]);
    assert_eq!(rc, 0);
    assert_eq!(
        out,
        format!(
            "{root}/usr\n{root}/usr/lib\n{root}/usr/lib/lib p862.so\n{root}/usr/lib/libp862.so\n"
        )
    );
}

#[test]
fn contents_unknown_package_rc_1() {
    let ((rc, _, err), _) = mini(&["contents", "dev-libs/p862own"]);
    assert_eq!(
        (rc, err.as_str()),
        (1, "Package not found: 'dev-libs/p862own'\n")
    );
    let ((rc, out, _), _) = mini(&["contents"]);
    assert_eq!(
        (rc, out.as_str()),
        (2, "ERROR: expected 2 parameters, got 1!\n")
    );
}

#[test]
fn owners_groups_files_under_the_package() {
    let dir = mini_tree();
    let root = dir.to_str().unwrap().to_string();
    let e = mini_env(&dir);
    let env: Vec<(&str, &str)> = e.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let path = format!("{root}/usr/lib/libp862.so");
    // Through a symlinked directory: `usr/lib64 -> lib` on disk.
    std::fs::create_dir_all(dir.join("usr/lib")).unwrap();
    std::os::unix::fs::symlink("lib", dir.join("usr/lib64")).unwrap();
    let alias = format!("{root}/usr/lib64/libp862.so");
    let (rc, out, err) = run(
        &["owners", &root, &path, "libp862.so", &alias, "orphan.txt"],
        &env,
    );
    assert_eq!(rc, 0, "{err}");
    assert_eq!(out, format!("dev-libs/p862own-1.0\n\t{path}\n"));
    assert!(
        err.contains("None of the installed packages claim these files:\n\torphan.txt"),
        "{err}"
    );
    let (rc, out, err) = run(&["owners", &root, &format!("{root}/nothing")], &env);
    assert_eq!((rc, out.as_str()), (1, ""));
    assert!(err.contains("claim these files"), "{err}");
}

#[test]
fn owners_rejects_a_path_outside_eroot_rc_2() {
    let ((rc, _, err), _) = mini(&["owners", "/elsewhere/x"]);
    assert_eq!(
        (rc, err.as_str()),
        (2, "ERROR: file paths must begin with <eroot>!\n")
    );
    let ((rc, _, err), _) = mini(&["owners"]);
    assert_eq!((rc, err.as_str()), (2, "ERROR: insufficient parameters!\n"));
}

#[test]
fn list_preserved_libs_prints_cpv_and_paths_rc_0_or_1() {
    let ((rc, out, _), _) = mini(&["list_preserved_libs"]);
    assert_eq!(
        (rc, out.as_str()),
        (0, "dev-libs/p862own-1.0 /usr/lib/libold.so.1\n")
    );
    let (rc, out, _) = run(&["list_preserved_libs", &fx()], &[]);
    assert_eq!((rc, out.as_str()), (1, ""));
    let (rc, out, _) = run(&["list_preserved_libs"], &[]);
    assert_eq!(
        (rc, out.as_str()),
        (2, "ERROR: wrong number of arguments\n")
    );
}

/// The two backends must answer alike: the installed commands over the
/// files tree and over its sqlite conversion.
#[cfg(feature = "vdb-sqlite")]
#[test]
fn installed_commands_agree_on_sqlite() {
    let dir = mini_tree();
    let root = dir.to_str().unwrap().to_string();
    let e = mini_env(&dir);
    let mut env: Vec<(&str, &str)> = e.iter().map(|(k, v)| (*k, v.as_str())).collect();
    env.push(("PORTUALE_VDB_ROOT", &root));
    let db = dir.join("vdb.sqlite");
    {
        let src = portage_vdb::FilesDb::new(&dir);
        let dst = portage_vdb::SqliteDb::open(&db).unwrap();
        portage_vdb::copy_all(&src, &dst, false).unwrap();
    }
    for args in [
        vec!["match", root.as_str(), "*/*"],
        vec!["contents", root.as_str(), "dev-libs/p862own-1.0"],
        vec!["list_preserved_libs", root.as_str()],
        vec!["mass_best_version", root.as_str(), "dev-libs/p862own"],
        vec!["expand_virtual", root.as_str(), "virtual/p862virt"],
        vec![
            "metadata",
            root.as_str(),
            "installed",
            "dev-libs/p862own-1.0",
            "SLOT",
        ],
    ] {
        let files = res(&portageq(Backend::Files, &args, &env));
        let mut sql_env = env.clone();
        sql_env.push(("PORTUALE_VDB_BACKEND", "sqlite"));
        sql_env.push(("PORTUALE_VDB_PATH", db.to_str().unwrap()));
        let sqlite = res(&portageq(Backend::Files, &args, &sql_env));
        assert_eq!(files, sqlite, "{args:?}");
        assert_eq!(files.0, 0, "{args:?}: {files:?}");
    }
}

/// A redb file held by `mrg` (no IPC variable) is exit 4 for every new
/// installed-database command.
#[cfg(feature = "vdb-redb")]
#[test]
fn new_installed_commands_exit_4_on_a_held_redb() {
    let dir = mini_tree();
    let root = dir.to_str().unwrap().to_string();
    let db = dir.join("vdb.redb");
    {
        let src = portage_vdb::FilesDb::new(&dir);
        let dst = portage_vdb::RedbDb::open(&db).unwrap();
        portage_vdb::copy_all(&src, &dst, false).unwrap();
    }
    let _held = portage_vdb::RedbDb::open(&db).unwrap();
    let e = mini_env(&dir);
    let mut env: Vec<(&str, &str)> = e.iter().map(|(k, v)| (*k, v.as_str())).collect();
    env.extend([
        ("PORTUALE_VDB_BACKEND", "redb"),
        ("PORTUALE_VDB_PATH", db.to_str().unwrap()),
        ("PORTUALE_VDB_ROOT", root.as_str()),
    ]);
    for args in [
        vec!["match", root.as_str(), "*/*"],
        vec!["mass_best_version", root.as_str(), "dev-libs/p862own"],
        vec!["contents", root.as_str(), "dev-libs/p862own-1.0"],
        vec!["owners", root.as_str(), "p862.so"],
        vec!["list_preserved_libs", root.as_str()],
        vec![
            "metadata",
            root.as_str(),
            "installed",
            "dev-libs/p862own-1.0",
            "SLOT",
        ],
        vec![
            "best_visible",
            root.as_str(),
            "installed",
            "dev-libs/p862own",
        ],
        vec!["expand_virtual", root.as_str(), "virtual/p862virt"],
    ] {
        let (rc, _, err) = res(&portageq(Backend::Files, &args, &env));
        assert_eq!(rc, 4, "{args:?}: {err}");
    }
}

/// Owner decision 2026-12-02: the nine commands answer over the parent
/// socket while `mrg` holds the redb file, through the same `IpcDb` for
/// both settings. The S0b capture (`LLM/evidence/02.926/before-child.txt`)
/// proves the exit-4 refusal this replaces; the S2a inventory
/// (`LLM/evidence/02.926/README.md`) lists the trait methods each command
/// reaches, including the USE-dep filter of `match` and the mask/license
/// filters of `best_visible installed`.
#[cfg(feature = "vdb-redb")]
#[test]
fn installed_commands_answer_on_a_held_redb() {
    let dir = mini_tree();
    installed_use_entry(&dir, "dev-libs/p862usedep-1.0", "wantblock other", "");
    std::fs::write(
        dir.join("var/db/pkg/dev-libs/p862own-1.0/LICENSE"),
        "GPL-2\n",
    )
    .unwrap();
    let root = dir.to_str().unwrap().to_string();
    let db_path = dir.join("vdb.redb");
    let redb = std::sync::Arc::new(portage_vdb::RedbDb::open(&db_path).unwrap());
    portage_vdb::copy_all(&portage_vdb::FilesDb::new(&dir), redb.as_ref(), false).unwrap();
    portage_vdb::register(Path::new(&root), redb.clone());
    // Held read-write by this process, as under `mrg`: a direct open fails.
    assert!(matches!(
        portage_vdb::RedbDb::open_readonly(&db_path),
        Err(portage_vdb::Error::Busy { .. })
    ));
    let sock_dir = portage_util::TempDir::new("portageq_ipc_held");
    let server = crate::vdb_ipc::Server::start_in_dir(&sock_dir, Path::new(&root)).unwrap();
    let socket = server.socket().to_str().unwrap().to_string();
    let db_str = db_path.to_str().unwrap().to_string();
    let base: Vec<(&str, &str)> = vec![
        ("PORTUALE_VDB_BACKEND", "redb"),
        ("PORTUALE_VDB_PATH", db_str.as_str()),
        ("PORTUALE_VDB_ROOT", root.as_str()),
        (crate::vdb_ipc::IPC_VAR, socket.as_str()),
    ];
    let tool = format!("{root}/usr/lib/libp862.so");
    let tails: Vec<Vec<&str>> = vec![
        vec!["match", "dev-libs/p862usedep[wantblock]"],
        vec!["match", "dev-libs/p862usedep[-wantblock]"],
        vec!["match", "*/*"],
        vec!["mass_best_version", "dev-libs/p862own", "dev-libs/p862none"],
        vec![
            "metadata",
            "installed",
            "dev-libs/p862own-1.0",
            "SLOT",
            "USE",
        ],
        vec!["contents", "dev-libs/p862own-1.0"],
        vec!["owners", tool.as_str(), "libp862.so"],
        vec!["list_preserved_libs"],
        vec!["best_visible", "installed", "dev-libs/p862own"],
        vec!["best_visible", "installed", "dev-libs/p862inst"],
        vec![
            "mass_best_visible",
            "installed",
            "dev-libs/p862own",
            "dev-libs/p862inst",
        ],
        vec!["expand_virtual", "virtual/p862virt"],
    ];
    for tail in &tails {
        let got = mini_at(&dir, tail, &base);
        let want = mini_at(&dir, tail, &[]);
        assert_eq!(
            (got.0, got.1.as_str()),
            (want.0, want.1.as_str()),
            "held redb vs files for {tail:?}: {got:?} vs {want:?}"
        );
    }
    // The unaccepted-LICENSE candidate is held back like any masked one.
    let mut licensed = base.clone();
    licensed.push(("ACCEPT_LICENSE", "-*"));
    let got = mini_at(
        &dir,
        &["best_visible", "installed", "dev-libs/p862own"],
        &licensed,
    );
    let want = mini_at(
        &dir,
        &["best_visible", "installed", "dev-libs/p862own"],
        &[("ACCEPT_LICENSE", "-*")],
    );
    assert_eq!(
        (got.0, got.1.as_str()),
        (want.0, want.1.as_str()),
        "held redb vs files for the LICENSE case: {got:?} vs {want:?}"
    );
    // The fixture exercises the filters, not just empty answers.
    let mut env = base.clone();
    let answered = mini_at(&dir, &["match", "dev-libs/p862usedep[-wantblock]"], &env);
    assert_eq!(
        answered.1.as_str(),
        "dev-libs/p862usedep-1.0\n",
        "{answered:?}"
    );
    env.push(("ACCEPT_LICENSE", "-*"));
    let masked = mini_at(
        &dir,
        &["best_visible", "installed", "dev-libs/p862own"],
        &env,
    );
    assert_eq!((masked.0, masked.1.as_str()), (1, "\n"), "{masked:?}");
    drop(server);
    portage_vdb::register(
        Path::new(&root),
        std::sync::Arc::new(portage_vdb::FilesDb::new(Path::new(&root))),
    );
}

/// Owner decision 2026-12-02: an old server (one that predates the `v2`
/// tag) keeps exit 4 with the old-server message. The stub answers every
/// request the way such a server answers a `v2` request.
#[cfg(feature = "vdb-redb")]
#[test]
fn installed_commands_exit_4_on_an_old_server() {
    use std::io::{Read, Write};
    let dir = mini_tree();
    let root = dir.to_str().unwrap().to_string();
    let sock_dir = portage_util::TempDir::new("portageq_ipc_old");
    let socket_path = sock_dir.join("s");
    let listener = std::os::unix::net::UnixListener::bind(&socket_path).unwrap();
    let tails: Vec<Vec<&str>> = vec![
        vec!["match", "*/*"],
        vec!["mass_best_version", "dev-libs/p862own"],
        vec!["metadata", "installed", "dev-libs/p862own-1.0", "SLOT"],
        vec!["contents", "dev-libs/p862own-1.0"],
        vec!["owners", "libp862.so"],
        vec!["list_preserved_libs"],
        vec!["best_visible", "installed", "dev-libs/p862own"],
        vec!["mass_best_visible", "installed", "dev-libs/p862own"],
        vec!["expand_virtual", "virtual/p862virt"],
    ];
    let n = tails.len();
    let stub = std::thread::spawn(move || {
        for _ in 0..n {
            let (mut s, _) = listener.accept().unwrap();
            let mut buf = [0u8; 1024];
            let _ = s.read(&mut buf);
            let _ = s.write_all(b"err\tunknown request \"v2\"\n");
        }
    });
    let socket = socket_path.to_str().unwrap().to_string();
    let env: Vec<(&str, &str)> = vec![
        ("PORTUALE_VDB_BACKEND", "redb"),
        ("PORTUALE_VDB_PATH", "/nonexistent/vdb.redb"),
        ("PORTUALE_VDB_ROOT", root.as_str()),
        (crate::vdb_ipc::IPC_VAR, socket.as_str()),
    ];
    for tail in &tails {
        let start = std::time::Instant::now();
        let (rc, _, err) = mini_at(&dir, tail, &env);
        assert!(
            start.elapsed() < std::time::Duration::from_secs(1),
            "{tail:?} took {:?}",
            start.elapsed()
        );
        assert_eq!(rc, 4, "{tail:?}: {err}");
        assert!(err.contains("unknown request \"v2\""), "{tail:?}: {err}");
    }
    stub.join().unwrap();
}

/// A `mini_tree` root with the USE-dep entry, copied into redb and held
/// read-write by this process (as under `mrg`): a direct open reports
/// `Busy`. Returns the root string and the redb path. The caller registers
/// the registry entry (done here) and restores it when done, like the S2b
/// test, so parallel tests keep their own roots.
#[cfg(feature = "vdb-redb")]
fn held_redb(dir: &Path) -> (String, PathBuf) {
    installed_use_entry(dir, "dev-libs/p862usedep-1.0", "wantblock other", "");
    std::fs::write(
        dir.join("var/db/pkg/dev-libs/p862own-1.0/LICENSE"),
        "GPL-2\n",
    )
    .unwrap();
    let root = dir.to_str().unwrap().to_string();
    let db_path = dir.join("vdb.redb");
    let redb = std::sync::Arc::new(portage_vdb::RedbDb::open(&db_path).unwrap());
    portage_vdb::copy_all(&portage_vdb::FilesDb::new(dir), redb.as_ref(), false).unwrap();
    portage_vdb::register(Path::new(&root), redb);
    assert!(matches!(
        portage_vdb::RedbDb::open_readonly(&db_path),
        Err(portage_vdb::Error::Busy { .. })
    ));
    (root, db_path)
}

/// Restore the files registry for `root` after a held-redb test.
#[cfg(feature = "vdb-redb")]
fn unhold_redb(root: &str) {
    portage_vdb::register(
        Path::new(root),
        std::sync::Arc::new(portage_vdb::FilesDb::new(Path::new(root))),
    );
}

/// The backend environment naming a redb file, with no `PORTUALE_VDB_IPC`:
/// the operator-shell shape (the file is held, the pipe unknown).
#[cfg(feature = "vdb-redb")]
fn redb_env<'a>(db: &'a str, root: &'a str) -> Vec<(&'a str, &'a str)> {
    vec![
        ("PORTUALE_VDB_BACKEND", "redb"),
        ("PORTUALE_VDB_PATH", db),
        ("PORTUALE_VDB_ROOT", root),
    ]
}

/// Write `<redb path>.ipc` by hand: the socket path, mode 0600, what `mrg`
/// writes on server start. The writer half is pinned in `vdb_ipc.rs`; these
/// tests pin the reader's trust rules.
#[cfg(feature = "vdb-redb")]
fn write_pointer(redb: &Path, socket: &Path) -> PathBuf {
    let mut s = redb.as_os_str().to_owned();
    s.push(".ipc");
    let pointer = PathBuf::from(s);
    std::fs::write(&pointer, format!("{}\n", socket.display())).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&pointer, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    pointer
}

/// Change the owner of `path` (the root-gated tests only).
#[cfg(all(feature = "vdb-redb", unix))]
fn chown_to(path: &Path, uid: u32) {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap();
    // SAFETY: `c` is a valid NUL-terminated path; `chown` only reads it.
    let r = unsafe { libc::chown(c.as_ptr(), uid, uid) };
    assert_eq!(r, 0, "chown {} to {uid}", path.display());
}

/// Owner decision 2026-12-02 (plan `LLM/02.926-redb-ipc-installed.opus.md`,
/// S3): an operator shell outside `mrg` (no `PORTUALE_VDB_IPC`) finds the
/// socket through the `<redb path>.ipc` pointer and answers like the S2b
/// held-redb run: every command's rc and stdout equal the files backend.
#[cfg(feature = "vdb-redb")]
#[test]
fn operator_shell_follows_the_pointer() {
    let dir = mini_tree();
    let (root, db_path) = held_redb(&dir);
    let sock_dir = portage_util::TempDir::new("portageq_ipc_op");
    let mut server = crate::vdb_ipc::Server::start_in_dir(&sock_dir, Path::new(&root)).unwrap();
    // The pointer `mrg` publishes on server start: `<redb path>.ipc`.
    server.publish_pointer(&db_path).unwrap();
    let db_str = db_path.to_str().unwrap().to_string();
    let env = redb_env(&db_str, &root);
    let tool = format!("{root}/usr/lib/libp862.so");
    let tails: Vec<Vec<&str>> = vec![
        vec!["match", "dev-libs/p862usedep[wantblock]"],
        vec!["match", "dev-libs/p862usedep[-wantblock]"],
        vec!["match", "*/*"],
        vec!["mass_best_version", "dev-libs/p862own", "dev-libs/p862none"],
        vec![
            "metadata",
            "installed",
            "dev-libs/p862own-1.0",
            "SLOT",
            "USE",
        ],
        vec!["contents", "dev-libs/p862own-1.0"],
        vec!["owners", tool.as_str(), "libp862.so"],
        vec!["list_preserved_libs"],
        vec!["best_visible", "installed", "dev-libs/p862own"],
        vec!["best_visible", "installed", "dev-libs/p862inst"],
        vec![
            "mass_best_visible",
            "installed",
            "dev-libs/p862own",
            "dev-libs/p862inst",
        ],
        vec!["expand_virtual", "virtual/p862virt"],
    ];
    for tail in &tails {
        let got = mini_at(&dir, tail, &env);
        let want = mini_at(&dir, tail, &[]);
        assert_eq!(
            (got.0, got.1.as_str()),
            (want.0, want.1.as_str()),
            "operator shell vs files for {tail:?}: {got:?} vs {want:?}"
        );
    }
    // `has_version` / `best_version` take `run_query`'s `Lookup::Local`
    // arm over the same registered `IpcDb` (`best_installed_match` reads
    // it through `category_entries` / `aux_get`): they must answer like
    // the files backend too. Their own rows pin the distinct rc/line
    // contract over the pointer path.
    let pointer_lookups: Vec<Vec<&str>> = vec![
        vec!["has_version", "dev-libs/p862own"],
        vec!["has_version", "dev-libs/p862none"],
        vec!["best_version", "dev-libs/p862own"],
        vec!["best_version", "dev-libs/p862none"],
        vec!["best_version", "dev-libs/p862usedep[-wantblock]"],
    ];
    for tail in &pointer_lookups {
        let got = mini_at(&dir, tail, &env);
        let want = mini_at(&dir, tail, &[]);
        assert_eq!(
            (got.0, got.1.as_str()),
            (want.0, want.1.as_str()),
            "operator shell vs files for {tail:?}: {got:?} vs {want:?}"
        );
    }
    // Not vacuous: the files backend finds the installed package.
    assert_eq!(
        mini_at(&dir, &["best_version", "dev-libs/p862own"], &[]).1,
        "dev-libs/p862own-1.0\n"
    );
    // The fixture exercises the filters, not just empty answers.
    let answered = mini_at(&dir, &["match", "dev-libs/p862usedep[-wantblock]"], &env);
    assert_eq!(
        answered.1.as_str(),
        "dev-libs/p862usedep-1.0\n",
        "{answered:?}"
    );
    drop(server);
    unhold_redb(&root);
}

/// A pointer owned by another user is not followed: the `Busy` exit 4 stays
/// and says to run as the same user. Giving a file away needs root, so this
/// is skipped otherwise. Both the pointer file and the socket directory are
/// covered: a non-root operator reaches neither of a root `mrg`'s.
#[cfg(all(feature = "vdb-redb", unix))]
#[test]
fn pointer_owned_by_another_user_is_ignored() {
    // SAFETY: `geteuid` takes no arguments and returns a plain uid.
    if unsafe { libc::geteuid() } != 0 {
        eprintln!("skipped: pointer_owned_by_another_user_is_ignored needs root (chown)");
        return;
    }
    let dir = mini_tree();
    let (root, db_path) = held_redb(&dir);
    let sock_dir = portage_util::TempDir::new("portageq_ipc_owner");
    let server = crate::vdb_ipc::Server::start_in_dir(&sock_dir, Path::new(&root)).unwrap();
    let pointer = write_pointer(&db_path, server.socket());
    let sock_parent = server.socket().parent().unwrap().to_path_buf();
    let db_str = db_path.to_str().unwrap().to_string();
    let env = redb_env(&db_str, &root);
    let args = ["contents", "dev-libs/p862own-1.0"];
    // (a) The pointer file belongs to another user.
    chown_to(&pointer, 65534);
    let (rc, _, err) = mini_at(&dir, &args, &env);
    assert_eq!(rc, 4, "{err}");
    assert!(
        err.contains(pointer.to_str().unwrap()) && err.contains("same user"),
        "{err}"
    );
    // (b) The socket directory belongs to another user.
    chown_to(&pointer, 0);
    chown_to(&sock_parent, 65534);
    let (rc, _, err) = mini_at(&dir, &args, &env);
    assert_eq!(rc, 4, "{err}");
    assert!(
        err.contains(sock_parent.to_str().unwrap()) && err.contains("same user"),
        "{err}"
    );
    chown_to(&sock_parent, 0);
    drop(server);
    unhold_redb(&root);
}

/// A group- or world-writable pointer file or socket directory is not
/// trusted: the `Busy` exit 4 stays and says so. The owner can chmod, so no
/// root is needed.
#[cfg(feature = "vdb-redb")]
#[test]
fn pointer_with_group_write_is_ignored() {
    use std::os::unix::fs::PermissionsExt;
    let dir = mini_tree();
    let (root, db_path) = held_redb(&dir);
    let sock_dir = portage_util::TempDir::new("portageq_ipc_mode");
    let server = crate::vdb_ipc::Server::start_in_dir(&sock_dir, Path::new(&root)).unwrap();
    let pointer = write_pointer(&db_path, server.socket());
    let sock_parent = server.socket().parent().unwrap().to_path_buf();
    let db_str = db_path.to_str().unwrap().to_string();
    let env = redb_env(&db_str, &root);
    let args = ["contents", "dev-libs/p862own-1.0"];
    // (a) The pointer file is group-writable.
    std::fs::set_permissions(&pointer, std::fs::Permissions::from_mode(0o660)).unwrap();
    let (rc, _, err) = mini_at(&dir, &args, &env);
    assert_eq!(rc, 4, "{err}");
    assert!(
        err.contains(pointer.to_str().unwrap()) && err.contains("not trusted"),
        "{err}"
    );
    // (b) The socket directory is group-writable.
    std::fs::set_permissions(&pointer, std::fs::Permissions::from_mode(0o600)).unwrap();
    std::fs::set_permissions(&sock_parent, std::fs::Permissions::from_mode(0o770)).unwrap();
    let (rc, _, err) = mini_at(&dir, &args, &env);
    assert_eq!(rc, 4, "{err}");
    assert!(
        err.contains(sock_parent.to_str().unwrap()) && err.contains("not trusted"),
        "{err}"
    );
    std::fs::set_permissions(&sock_parent, std::fs::Permissions::from_mode(0o700)).unwrap();
    drop(server);
    unhold_redb(&root);
}

/// A pointer whose socket is gone (a killed `mrg`) but whose directory
/// survives is stale: the `Busy` exit 4 stays, with one line naming the
/// stale pointer file and the socket it cannot reach. The directory must
/// stay alive, or the trust check refuses it before the socket is probed.
#[cfg(feature = "vdb-redb")]
#[test]
fn stale_pointer_says_so() {
    let dir = mini_tree();
    let (root, db_path) = held_redb(&dir);
    // A socket path that was served and went away: start a server, drop
    // it (the socket file goes, like after a kill), keep the private
    // directory (as a killed `mrg` leaves it) and the pointer.
    let sock_dir = portage_util::TempDir::new("portageq_ipc_sockdir");
    let server = crate::vdb_ipc::Server::start_in_dir(&sock_dir, Path::new(&root)).unwrap();
    let socket = server.socket().to_path_buf();
    drop(server);
    assert!(!socket.exists());
    let pointer = write_pointer(&db_path, &socket);
    let db_str = db_path.to_str().unwrap().to_string();
    let env = redb_env(&db_str, &root);
    let (rc, _, err) = mini_at(&dir, &["contents", "dev-libs/p862own-1.0"], &env);
    assert_eq!(rc, 4, "{err}");
    assert!(
        err.contains(pointer.to_str().unwrap()) && err.contains("is stale: its socket"),
        "{err}"
    );
    assert!(err.contains(socket.to_str().unwrap()), "{err}");
    unhold_redb(&root);
}

/// A pointer whose socket directory is also gone (the scratch directory was
/// swept after the kill) stops at the trust check, before any socket probe:
/// the `Busy` exit 4 stays, naming the unreachable directory, not a stale
/// socket.
#[cfg(feature = "vdb-redb")]
#[test]
fn pointer_to_a_removed_socket_dir_says_so() {
    let dir = mini_tree();
    let (root, db_path) = held_redb(&dir);
    // The whole scratch directory went away, as after a kill and a sweep.
    let socket = {
        let sock_dir = portage_util::TempDir::new("portageq_ipc_sockdir_gone");
        let server = crate::vdb_ipc::Server::start_in_dir(&sock_dir, Path::new(&root)).unwrap();
        let socket = server.socket().to_path_buf();
        drop(server);
        assert!(!socket.exists());
        socket
    };
    assert!(!socket.parent().unwrap().exists());
    let pointer = write_pointer(&db_path, &socket);
    let db_str = db_path.to_str().unwrap().to_string();
    let env = redb_env(&db_str, &root);
    let (rc, _, err) = mini_at(&dir, &["contents", "dev-libs/p862own-1.0"], &env);
    assert_eq!(rc, 4, "{err}");
    assert!(
        err.contains(pointer.to_str().unwrap())
            && err.contains("cannot reach the socket directory"),
        "{err}"
    );
    // Not the stale-socket line: the socket was never probed.
    assert!(!err.contains("is stale"), "{err}");
    unhold_redb(&root);
}

// ---- S7: jobs ----

fn snapshot_json(pid: u32, cpv: &str) -> String {
    format!(
        "{{\"type\": \"snapshot\", \"schema\": 1, \"emerge_pid\": {pid}, \"timestamp\": 1.5, \
         \"jobs\": {{\"running\": 1, \"max\": 2, \"completed\": 3, \"total\": 5, \"failed\": 0}}, \
         \"tasks\": [{{\"cpv\": \"{cpv}\", \"kind\": \"build\", \"phase\": \"compile\", \"elapsed\": 12.7}}]}}"
    )
}

fn status_scratch(files: &[(String, String)]) -> portage_util::TempDir {
    let refs: Vec<(&str, &str)> = files
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    scratch(&refs)
}

/// A pid that no longer exists.
fn dead_pid() -> u32 {
    let mut c = std::process::Command::new("true").spawn().unwrap();
    let pid = c.id();
    c.wait().unwrap();
    pid
}

fn jobs_in(dir: &Path, extra: &[&str], env: &[(&str, &str)]) -> Res {
    let mut e: Vec<(&str, &str)> = vec![("EPREFIX", dir.to_str().unwrap())];
    e.extend(env);
    let mut args = vec!["jobs"];
    args.extend(extra);
    run(&args, &e)
}

/// Source: Portage `_observability.py` `read_snapshots` / `format_snapshots`
/// (the format scripts parse).
#[test]
fn jobs_reads_a_live_snapshot_and_formats_the_table() {
    let pid = std::process::id();
    let d = status_scratch(&[(
        format!("run/portage/emerge-{pid}.json"),
        snapshot_json(pid, "dev-libs/foo-1.0"),
    )]);
    let (rc, out, err) = jobs_in(&d, &[], &[]);
    assert_eq!((rc, err.as_str()), (0, ""));
    assert_eq!(
        out,
        format!(
            "emerge[{pid}]: 1 running, 3/5 done, 0 failed\n  {:<45} {:<10} {:>7}\n",
            "dev-libs/foo-1.0", "compile", "12s"
        )
    );
    let (_, json, _) = jobs_in(&d, &["--json"], &[]);
    assert!(json.starts_with("[\n  {\n    \"emerge_pid\": "), "{json}");
    assert!(json.contains("\"cpv\": \"dev-libs/foo-1.0\""), "{json}");
}

/// A task's optional cgroup object renders as Portage's `  [pairs]` suffix:
/// `_RESOURCE_FIELDS` order and labels, `_format_cpu`'s `(Nx.xx)` mean
/// parallelism from `build_elapsed`, `bytes_to_human`'s binary units.
/// Expected bytes: the 3.0.83 `format_resources` oracle capture in
/// `LLM/evidence/02.925/S2-format-oracle.md`.
#[test]
fn jobs_formats_resources_suffix() {
    let pid = std::process::id();
    let snapshot = format!(
        "{{\"type\": \"snapshot\", \"schema\": 1, \"emerge_pid\": {pid}, \"timestamp\": 1.5, \
         \"jobs\": {{\"running\": 1, \"max\": 2, \"completed\": 3, \"total\": 5, \"failed\": 0}}, \
         \"tasks\": [{{\"cpv\": \"dev-libs/foo-1.0\", \"kind\": \"build\", \"phase\": \"compile\", \
         \"elapsed\": 12.7, \"build_elapsed\": 5.876190476190476, \
         \"resources\": {{\"cpu_usec\": 12340000, \"mem_peak\": 1288490188}}}}]}}"
    );
    let d = status_scratch(&[(format!("run/portage/emerge-{pid}.json"), snapshot)]);
    let (rc, out, err) = jobs_in(&d, &[], &[]);
    assert_eq!((rc, err.as_str()), (0, ""));
    assert_eq!(
        out,
        format!(
            "emerge[{pid}]: 1 running, 3/5 done, 0 failed\n  {:<45} {:<10} {:>7}  \
             [CPU: 12.34s (2.10x), MaxMem: 1.20 GiB]\n",
            "dev-libs/foo-1.0", "compile", "12s"
        )
    );
}

/// No `resources` object (unprivileged, `cgroup` off, or frozen empty) leaves
/// the task line exactly as before: no brackets, exit 0, no stderr.
/// Portage `_observability.py` `format_resources` returns `""` for a falsy
/// object, and `format_snapshots` then appends nothing.
#[test]
fn jobs_omits_resources_when_absent() {
    let pid = std::process::id();
    let snapshot = format!(
        "{{\"type\": \"snapshot\", \"schema\": 1, \"emerge_pid\": {pid}, \"timestamp\": 1.5, \
         \"jobs\": {{\"running\": 1, \"max\": 2, \"completed\": 3, \"total\": 5, \"failed\": 0}}, \
         \"tasks\": [{{\"cpv\": \"dev-libs/foo-1.0\", \"kind\": \"build\", \"phase\": \"compile\", \
         \"elapsed\": 12.7, \"resources\": {{}}}}, \
         {{\"cpv\": \"dev-libs/bar-1.0\", \"kind\": \"build\", \"phase\": \"merge\", \
         \"elapsed\": 2.0}}]}}"
    );
    let d = status_scratch(&[(format!("run/portage/emerge-{pid}.json"), snapshot)]);
    let (rc, out, err) = jobs_in(&d, &[], &[]);
    assert_eq!((rc, err.as_str()), (0, ""));
    assert_eq!(
        out,
        format!(
            "emerge[{pid}]: 1 running, 3/5 done, 0 failed\n  {:<45} {:<10} {:>7}\n  \
             {:<45} {:<10} {:>7}\n",
            "dev-libs/foo-1.0", "compile", "12s", "dev-libs/bar-1.0", "merge", "2s"
        )
    );
}

#[test]
fn jobs_ignores_a_snapshot_whose_pid_disagrees_with_its_name() {
    let pid = std::process::id();
    let d = status_scratch(&[(
        format!("run/portage/emerge-{}.json", pid + 1),
        snapshot_json(pid, "a/b-1"),
    )]);
    let (rc, out, _) = jobs_in(&d, &["--json"], &[]);
    assert_eq!((rc, out.as_str()), (0, "[]\n"));
}

#[test]
fn jobs_ignores_a_dead_pid() {
    let dead = dead_pid();
    let d = status_scratch(&[(
        format!("run/portage/emerge-{dead}.json"),
        snapshot_json(dead, "a/b-1"),
    )]);
    let (rc, out, _) = jobs_in(&d, &["--json"], &[]);
    assert_eq!((rc, out.as_str()), (0, "[]\n"));
}

/// The socket is fresher than the file: when it answers, the file is not read.
#[test]
fn jobs_prefers_the_socket_and_falls_back_to_the_file() {
    use std::io::Write;
    let pid = std::process::id();
    let d = status_scratch(&[(
        format!("run/portage/emerge-{pid}.json"),
        snapshot_json(pid, "from/file-1"),
    )]);
    let sock = d.join(format!("run/portage/emerge-{pid}.sock"));
    let listener = std::os::unix::net::UnixListener::bind(&sock).unwrap();
    let line = snapshot_json(pid, "from/socket-1").replace('\n', " ") + "\n";
    let server = std::thread::spawn(move || {
        let (mut s, _) = listener.accept().unwrap();
        s.write_all(line.as_bytes()).unwrap();
    });
    let (_, out, _) = jobs_in(&d, &[], &[]);
    server.join().unwrap();
    assert!(
        out.contains("from/socket-1") && !out.contains("from/file-1"),
        "{out}"
    );
    // The server is gone: the connection is refused and the file answers.
    let (_, out, _) = jobs_in(&d, &[], &[]);
    assert!(out.contains("from/file-1"), "{out}");
}

#[test]
fn jobs_json_empty_is_an_empty_list() {
    let d = status_scratch(&[("run/portage/.keep".into(), String::new())]);
    assert_eq!(jobs_in(&d, &["--json"], &[]).1, "[]\n");
}

/// The hint is for an observer whose own FEATURES lacks `observability`;
/// with it on, the plain "none running" line is printed instead.
#[test]
fn jobs_hint_only_when_feature_is_off() {
    let d = status_scratch(&[("run/portage/.keep".into(), String::new())]);
    let (rc, out, err) = jobs_in(&d, &[], &[]);
    assert_eq!((rc, out.as_str()), (0, ""));
    assert!(
        err.starts_with("Nothing to report. Note that emerge only publishes status"),
        "{err}"
    );
    let (rc, out, err) = jobs_in(&d, &[], &[("FEATURES", "observability")]);
    assert_eq!((rc, err.as_str()), (0, ""));
    assert_eq!(out, "No emerge processes are currently running.\n");
}

#[test]
fn jobs_exit_code_is_always_0() {
    let (rc, _, _) = jobs_in(Path::new("/nonexistent-eprefix"), &[], &[]);
    assert_eq!(rc, 0);
}
