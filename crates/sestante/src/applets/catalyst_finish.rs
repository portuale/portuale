//! `catalyst --finish`: what catalyst 4.2.0 does after the build of a stage1 to
//! stage3: `clean`, `capture`, then the removal of the autoresume points and the chroot.
//! The code note of this file has the differences and the write sites.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use flate2::{Compression, write::GzEncoder};

use super::catalyst_plan::{chroot_paths, extension};
use super::catalyst_setup::{Opts, make_conf, mounted_below, read_makeconf, settings, under};

const PORT_CONF: &str = "/etc/portage";
const REPOS_CONF: &str = "/etc/portage/repos.conf";
const XATTRS: [&str; 3] = [
    "--xattrs",
    "--xattrs-include=security.capability",
    "--xattrs-include=user.pax.flags",
];
const PORTAGE_DIRS: [&str; 9] = [
    "package.accept_keywords",
    "package.keywords",
    "package.mask",
    "package.unmask",
    "package.use",
    "package.env",
    "env",
    "profile/package.use.force",
    "profile/package.use.mask",
];

/// The directories of one stage build.
struct Paths {
    chroot: PathBuf,
    stage: PathBuf,
    resume: PathBuf,
}

fn paths(o: &Opts) -> Result<Paths, String> {
    let target = o.spec.text("target").unwrap_or_default();
    if !matches!(target.as_str(), "stage1" | "stage2" | "stage3") {
        return Err(format!(
            "--finish knows stage1, stage2 and stage3, not {target:?}"
        ));
    }
    let (chroot, resume, _) = chroot_paths(o.spec, o.cfg)?;
    let chroot = under(o.root, &chroot);
    let stage = if target == "stage1" {
        under(&chroot, "/tmp/stage1root")
    } else {
        chroot.clone()
    };
    Ok(Paths {
        chroot,
        stage,
        resume: under(o.root, &resume),
    })
}

fn io(path: &Path, e: &std::io::Error) -> String {
    format!("{}: {e}", path.display())
}

/// Removes a directory with its content, or a file or link; a missing path is fine.
fn remove(p: &Path) -> Result<(), String> {
    match fs::symlink_metadata(p) {
        Ok(m) if m.is_dir() => fs::remove_dir_all(p).map_err(|e| io(p, &e)),
        Ok(_) => fs::remove_file(p).map_err(|e| io(p, &e)),
        Err(_) => Ok(()),
    }
}

/// The names in `dir` that match `pattern`, which holds at most one `*`; like
/// Python's glob, a name that starts with a dot is only matched by a dot.
fn matching(dir: &Path, pattern: &str) -> Vec<PathBuf> {
    let Some((head, tail)) = pattern.split_once('*') else {
        return vec![dir.join(pattern)];
    };
    let mut found: Vec<PathBuf> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            (!n.starts_with('.') || head.starts_with('.'))
                && n.len() >= head.len() + tail.len()
                && n.starts_with(head)
                && n.ends_with(tail)
        })
        .map(|e| e.path())
        .collect();
    found.sort();
    found
}

/// `clear_path`: removes the file, directory or `*` pattern.
fn clear_path(target: &Path, say: &mut dyn FnMut(&str, String)) -> Result<(), String> {
    let (Some(dir), Some(name)) = (target.parent(), target.file_name()) else {
        return Ok(());
    };
    for p in matching(dir, &name.to_string_lossy()) {
        if fs::symlink_metadata(&p).is_ok() {
            say("clean", format!("removing {}", p.display()));
            remove(&p)?;
        }
    }
    Ok(())
}

fn tokens(o: &Opts, key: &str) -> Vec<String> {
    o.spec
        .entry(key)
        .map(|e| e.tokens.clone())
        .unwrap_or_default()
}

fn point_set(o: &Opts, resume: &Path, point: &str) -> bool {
    o.cfg.has_option("autoresume") && resume.join(point).exists()
}

fn set_point(o: &Opts, resume: &Path, point: &str) -> Result<(), String> {
    if o.cfg.has_option("autoresume") {
        fs::create_dir_all(resume).map_err(|e| io(resume, &e))?;
        fs::write(resume.join(point), "").map_err(|e| io(&resume.join(point), &e))?;
    }
    Ok(())
}

/// `clean`: the files of the build are taken out of the stage, `hosts` and the
/// interpreters go back, the repositories leave, `make.conf` is written again.
/// `repos` are the repository names; `lenient` turns the failure of `chown` into a note.
///
/// # Errors
/// An unreadable or unwritable path, a missing interpreter copy, an unknown subarch.
pub fn clean(
    o: &Opts,
    repos: &[String],
    lenient: bool,
    say: &mut dyn FnMut(&str, String),
) -> Result<(), String> {
    let p = paths(o)?;
    if point_set(o, &p.resume, "clean") {
        say("clean", "resume point detected, cleaning skipped".into());
    } else {
        let mut cleanables = vec![
            "/etc/machine-id".to_string(),
            "/etc/resolv.conf".into(),
            "/etc/sandbox.d/99catalyst".into(),
            "/var/tmp/*".into(),
            "/tmp/*".into(),
        ];
        if p.stage != p.chroot {
            cleanables.push(format!("{PORT_CONF}/package*"));
        }
        for c in cleanables {
            clear_path(&under(&p.stage, &c), say)?;
        }
    }
    let hosts = under(&p.chroot, "/etc/hosts");
    let kept = format!("{}.catalyst", hosts.display());
    if Path::new(&kept).exists() {
        fs::rename(&kept, &hosts).map_err(|e| io(&hosts, &e))?;
        say("clean", format!("{} put back", hosts.display()));
    }
    for i in tokens(o, "interpreter") {
        let at = under(&p.chroot, &i);
        let kept = format!("{}.catalyst", at.display());
        if Path::new(&kept).exists() {
            fs::rename(&kept, &at).map_err(|e| io(&at, &e))?;
        } else {
            fs::remove_file(&at).map_err(|e| io(&at, &e))?;
        }
        say("clean", format!("interpreter {i} taken out"));
    }
    if let Some(prefix) = o.spec.text("portage_prefix")
        && !o.cfg.has_option("sticky-config")
    {
        for d in PORTAGE_DIRS {
            let t = under(&p.stage, &format!("{PORT_CONF}/{d}/{prefix}"));
            say(
                "clean",
                format!("clearing portage_prefix target {}", t.display()),
            );
            remove(&t)?;
        }
    }
    let patches = under(&p.stage, &format!("{PORT_CONF}/patches"));
    if patches.exists() {
        say("clean", format!("clearing {}", patches.display()));
        remove(&patches)?;
    }
    let keep = tokens(o, "keep_repos");
    let basedir = o.cfg.get("repo_basedir").unwrap_or("/var/db/repos");
    for name in repos.iter().filter(|n| !keep.contains(n)) {
        remove(&under(&p.chroot, &format!("{REPOS_CONF}/{name}.conf")))?;
        let at = under(&p.chroot, &format!("{basedir}/{name}"));
        say(
            "clean",
            format!("repository {name} taken out of {}", at.display()),
        );
        remove(&at)?;
    }
    let owned = format!("{}{basedir}", p.stage.display());
    if Path::new(&owned).exists() {
        let ok = Command::new("chown")
            .args(["-R", "portage:portage", &owned])
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        if !ok {
            let msg = format!("chown -R portage:portage {owned} failed");
            if !lenient {
                return Err(msg);
            }
            say("clean", msg);
        }
    }
    if !o.cfg.has_option("sticky-config") {
        let file = under(&p.chroot, "/etc/portage/make.conf");
        let seed = fs::read_to_string(&file)
            .map(|t| read_makeconf(&t))
            .unwrap_or_default();
        let text = make_conf(o, &settings(o, &seed)?, false)?;
        fs::write(&file, text).map_err(|e| io(&file, &e))?;
        say("clean", format!("wrote {}", file.display()));
    }
    let etc = under(&p.stage, "/etc");
    for e in fs::read_dir(&etc).into_iter().flatten().flatten() {
        if e.file_name().to_string_lossy().ends_with('-') {
            // `find -delete` leaves a directory that is not empty
            let _ = remove_leaf(&e.path());
        }
    }
    set_point(o, &p.resume, "clean")
}

/// A file, a link or an empty directory.
fn remove_leaf(p: &Path) -> std::io::Result<()> {
    if fs::symlink_metadata(p)?.is_dir() {
        fs::remove_dir(p)
    } else {
        fs::remove_file(p)
    }
}

/// The `tar` arguments that make the stage tarball in `mode` (`COMPRESS_DEFINITIONS`),
/// after the extended attribute options; `None` for a mode that is not a tar.
pub fn compress_args(mode: &str, file: &str, stage: &str) -> Option<Vec<String>> {
    let mut a: Vec<String> = XATTRS.iter().map(ToString::to_string).collect();
    let (flags, program): (&str, Option<&str>) = match mode {
        "lbzip2" => ("-cf", Some("lbzip2")),
        "bzip2" => ("-cpjf", None),
        "xz" => ("-cpJf", None),
        "pixz" => ("-cpf", Some("pixz -t")),
        "gzip" => ("-cpzf", None),
        "lzip" | "lzma" | "lzop" => ("-cf", Some(mode)),
        "tar" => ("-cpf", None),
        _ => return None,
    };
    if let Some(prog) = program {
        a.extend(["-I".to_string(), prog.to_string()]);
    }
    a.extend([
        flags.to_string(),
        file.to_string(),
        "-C".into(),
        stage.into(),
        ".".into(),
    ]);
    Some(a)
}

fn hash_tool(name: &str) -> Option<&'static str> {
    Some(match name {
        "md5" => "md5sum",
        "sha1" => "sha1sum",
        "sha224" => "sha224sum",
        "sha256" => "sha256sum",
        "sha384" => "sha384sum",
        "sha512" => "sha512sum",
        "blake2b" => "b2sum",
        _ => return None,
    })
}

/// One block of a `.DIGESTS` file (`generate_hash`).
fn hash_block(name: &str, file: &Path, bsd: bool) -> Result<String, String> {
    let tool = hash_tool(name).ok_or_else(|| format!("the digest {name} is not supported"))?;
    let out = Command::new(tool)
        .arg(file)
        .output()
        .map_err(|e| format!("cannot run {tool}: {e}"))?;
    let hex = String::from_utf8_lossy(&out.stdout)
        .split_whitespace()
        .next()
        .map(str::to_string)
        .filter(|_| out.status.success())
        .ok_or_else(|| format!("{tool} failed on {}", file.display()))?;
    let base = file
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let up = name.to_uppercase();
    Ok(if bsd {
        format!("# {up} HASH\n{up} ({base}) = {hex}\n")
    } else {
        format!("# {up} HASH\n{hex}  {base}\n")
    })
}

/// `capture`: the tarball, its `.CONTENTS.gz` and, with `digests`, `.DIGESTS` and `.sha256`.
/// Returns the tarball.
///
/// # Errors
/// An unknown or unsupported compression mode, a failed `tar`, an unwritable file.
pub fn capture(o: &Opts, say: &mut dyn FnMut(&str, String)) -> Result<PathBuf, String> {
    let p = paths(o)?;
    let mode = o
        .spec
        .text("compression_mode")
        .or_else(|| o.cfg.get("compression_mode").map(String::from))
        .unwrap_or_default();
    let ext = extension(&mode).ok_or_else(|| format!("compression_mode {mode:?} is unknown"))?;
    let store = o.cfg.get("storedir").unwrap_or_default();
    let (target, subarch, rel, stamp) = (
        o.spec.text("target").unwrap_or_default(),
        o.spec.text("subarch").unwrap_or_default(),
        o.spec.text("rel_type").unwrap_or_default(),
        o.spec.text("version_stamp").unwrap_or_default(),
    );
    let mut file = under(
        o.root,
        &format!("{store}/builds/{rel}/{target}-{subarch}-{stamp}.{ext}"),
    );
    if point_set(o, &p.resume, "capture") {
        say("capture", "resume point detected, capture skipped".into());
        return Ok(file);
    }
    let args = compress_args(&mode, &file.to_string_lossy(), &p.stage.to_string_lossy())
        .ok_or_else(|| format!("compression_mode {mode:?} is not done by --finish"))?;
    if let Some(d) = file.parent() {
        fs::create_dir_all(d).map_err(|e| io(d, &e))?;
    }
    say("capture", format!("tar {}", args.join(" ")));
    let st = Command::new("tar")
        .args(&args)
        .status()
        .map_err(|e| format!("cannot run tar: {e}"))?;
    if !st.success() {
        return Err(format!("tar could not create {}", file.display()));
    }
    if let Some(re) = o.spec.text("rename_regexp") {
        file = rename(&file, &re)?;
        say("capture", format!("renamed to {}", file.display()));
    }
    contents_file(&file)?;
    digest_file(o, &file)?;
    set_point(o, &p.resume, "capture")?;
    Ok(file)
}

/// `sed -E` over the file name; the result is the new path.
fn rename(file: &Path, re: &str) -> Result<PathBuf, String> {
    let mut sed = Command::new("sed")
        .args(["-E", "-e", re])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("cannot run sed: {e}"))?;
    sed.stdin
        .take()
        .ok_or("no pipe")?
        .write_all(file.to_string_lossy().as_bytes())
        .map_err(|e| e.to_string())?;
    let out = sed.wait_with_output().map_err(|e| e.to_string())?;
    if !out.stderr.is_empty() {
        return Err(format!(
            "sed error output {}",
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    let to = PathBuf::from(String::from_utf8_lossy(&out.stdout).into_owned());
    if to.as_os_str().is_empty() {
        return Ok(file.to_path_buf());
    }
    fs::rename(file, &to).map_err(|e| io(&to, &e))?;
    Ok(to)
}

/// `FILE.CONTENTS.gz`: the listing `tar --xattrs -tvf FILE`, then a newline and what
/// tar wrote on stderr, as DeComp's `_common` joins them.
fn contents_file(file: &Path) -> Result<(), String> {
    let out = Command::new("tar")
        .arg("--xattrs")
        .arg("-tvf")
        .arg(file)
        .output()
        .map_err(|e| format!("cannot run tar: {e}"))?;
    let mut gz = GzEncoder::new(Vec::new(), Compression::best());
    gz.write_all(&out.stdout).map_err(|e| e.to_string())?;
    gz.write_all(b"\n").map_err(|e| e.to_string())?;
    gz.write_all(&out.stderr).map_err(|e| e.to_string())?;
    let bytes = gz.finish().map_err(|e| e.to_string())?;
    let at = PathBuf::from(format!("{}.CONTENTS.gz", file.display()));
    fs::write(&at, bytes).map_err(|e| io(&at, &e))
}

/// `FILE.DIGESTS` (the tarball and its contents file, every digest of `digests`)
/// and `FILE.sha256`; nothing when `digests` is not set.
fn digest_file(o: &Opts, file: &Path) -> Result<(), String> {
    let Some(names) = o.cfg.get("digests") else {
        return Ok(());
    };
    let mut names: Vec<&str> = names.split_whitespace().collect();
    names.sort_unstable();
    names.dedup();
    let bsd = o.cfg.get("digest_format") == Some("bsd");
    let contents = PathBuf::from(format!("{}.CONTENTS.gz", file.display()));
    let mut text = String::new();
    for f in [file, contents.as_path()] {
        for n in &names {
            text.push_str(&hash_block(n, f, bsd)?);
        }
    }
    let at = PathBuf::from(format!("{}.DIGESTS", file.display()));
    fs::write(&at, text).map_err(|e| io(&at, &e))?;
    let at = PathBuf::from(format!("{}.sha256", file.display()));
    fs::write(&at, hash_block("sha256", file, bsd)?).map_err(|e| io(&at, &e))
}

/// Empties a directory but keeps it.
fn empty(dir: &Path) -> Result<(), String> {
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        remove(&e.path())?;
    }
    Ok(())
}

/// `clean_stage1`: the `stage1root` becomes the chroot, the seed chroot goes.
fn clean_stage1(o: &Opts, p: &Paths, say: &mut dyn FnMut(&str, String)) -> Result<(), String> {
    let store = o.cfg.get("storedir").unwrap_or_default();
    let tmp = under(o.root, &format!("{store}/tmp/stage1root"));
    remove(&tmp)?;
    fs::rename(&p.stage, &tmp).map_err(|e| io(&p.stage, &e))?;
    remove(&p.chroot)?;
    fs::rename(&tmp, &p.chroot).map_err(|e| io(&p.chroot, &e))?;
    say("finish", "the stage1root is the chroot now".into());
    Ok(())
}

/// The finish steps of a stage1 to stage3: `clean`, `capture` (not with the `fetch`
/// option), then the autoresume points and the chroot as the options say.
///
/// # Errors
/// A mount below the chroot, or the failure of one of the steps.
pub fn finish(
    o: &Opts,
    repos: &[String],
    lenient: bool,
    say: &mut dyn FnMut(&str, String),
) -> Result<(), String> {
    let p = paths(o)?;
    if !p.chroot.is_dir() {
        return Err(format!("{} does not exist", p.chroot.display()));
    }
    if let Some((at, ..)) = mounted_below(&p.chroot).first() {
        return Err(format!(
            "{at} is still mounted below the chroot; not touching it"
        ));
    }
    clean(o, repos, lenient, say)?;
    if !o.cfg.has_option("fetch") {
        let tarball = capture(o, say)?;
        say("capture", tarball.display().to_string());
    }
    let autoresume = o.cfg.has_option("autoresume");
    let stage1 = o.spec.text("target").as_deref() == Some("stage1");
    if o.cfg.has_option("keepwork") {
        if autoresume {
            say("finish", "removing the autoresume points".into());
            empty(&p.resume)?;
        }
        return Ok(());
    }
    if autoresume {
        say("finish", format!("removing {}", p.resume.display()));
        remove(&p.resume)?;
    }
    if o.cfg.has_option("seedcache") {
        if stage1 {
            clean_stage1(o, &p, say)?;
        }
        return Ok(());
    }
    say("finish", format!("removing {}", p.chroot.display()));
    remove(&p.chroot)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::applets::{catalyst_conf as conf, catalyst_spec as specs};

    const DATA: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/catalyst_finish");

    fn case_root(name: &str) -> portage_util::TempDir {
        let r = portage_util::TempDir::new(&format!("sestante-finish-unit-{name}"));
        fs::create_dir_all(r.join("usr/share/catalyst/arch")).unwrap();
        r
    }

    /// Every file and directory below `root`, as `catalyst/compare_finish.py` lists them.
    fn listing(root: &Path) -> Vec<String> {
        let mut out = Vec::new();
        let mut todo = vec![root.to_path_buf()];
        while let Some(d) = todo.pop() {
            for e in fs::read_dir(&d).unwrap().flatten() {
                let rel = e.path().strip_prefix(root).unwrap().display().to_string();
                if e.file_type().unwrap().is_dir() {
                    out.push(format!("{rel}/"));
                    todo.push(e.path());
                } else {
                    let text = fs::read_to_string(e.path()).unwrap();
                    let text = if text.starts_with("# These settings were set by the catalyst") {
                        "<expected.make.conf>".to_string()
                    } else {
                        text
                    };
                    out.push(format!("{rel}={text}"));
                }
            }
        }
        out.sort();
        out
    }

    #[test]
    fn real_catalyst_clean_cases() {
        let mut seen = 0;
        for dir in fs::read_dir(DATA).unwrap().flatten() {
            if !dir.path().is_dir() {
                continue;
            }
            let name = dir.file_name().to_string_lossy().into_owned();
            let get = |f: &str| fs::read_to_string(dir.path().join(f)).unwrap();
            let r = case_root(&name);
            fs::write(
                r.join("usr/share/catalyst/arch/amd64.toml"),
                get("arch.toml"),
            )
            .unwrap();
            let cfg = conf::build(&[conf::read(&get("conf")).unwrap()]);
            let spec = specs::parse(&get("spec")).0;
            let o = Opts {
                cfg: &cfg,
                spec: &spec,
                root: &r,
                versioned_cachedir: false,
            };
            let chroot = paths(&o).unwrap().chroot;
            for line in get("before").lines() {
                let (path, data) = line.split_once('=').unwrap();
                let f = chroot.join(path);
                fs::create_dir_all(f.parent().unwrap()).unwrap();
                fs::write(f, data).unwrap();
            }
            clean(&o, &["gentoo".into(), "mine".into()], true, &mut |_, _| {}).unwrap();
            let want: Vec<String> = get("expected.tree").lines().map(String::from).collect();
            assert_eq!(listing(&chroot), want, "{name}: tree");
            let mk = chroot.join("etc/portage/make.conf");
            if dir.path().join("expected.make.conf").exists() {
                assert_eq!(
                    fs::read_to_string(mk).unwrap(),
                    get("expected.make.conf"),
                    "{name}"
                );
            }
            seen += 1;
        }
        assert!(seen >= 6, "{seen} cases");
    }

    #[test]
    fn compress_commands_are_the_ones_of_catalyst() {
        let text = fs::read_to_string(format!("{DATA}/capture-commands")).unwrap();
        let mut n = 0;
        for line in text.lines() {
            let (mode, cmd) = line.split_once('\t').unwrap();
            let ext = extension(mode).unwrap();
            let args = compress_args(mode, &format!("/T/name.{ext}"), "/B").unwrap();
            let shown: Vec<String> = args
                .iter()
                .map(|a| {
                    if a.contains(' ') {
                        format!("'{a}'")
                    } else {
                        a.clone()
                    }
                })
                .collect();
            assert_eq!(format!("tar {}", shown.join(" ")), cmd, "{mode}");
            n += 1;
        }
        assert_eq!(n, 9);
    }

    fn stage_fixture(
        name: &str,
        conf_text: &str,
        target: &str,
    ) -> (portage_util::TempDir, Conf, Spec) {
        let r = case_root(name);
        fs::write(
            r.join("usr/share/catalyst/arch/amd64.toml"),
            "[amd64.amd64]\nCOMMON_FLAGS = \"-O2\"\nCHOST = \"x\"\n",
        )
        .unwrap();
        // gzip: a plain tar is on every host, lbzip2 is not
        let text = if conf_text.contains("compression_mode") {
            conf_text.to_string()
        } else {
            format!("compression_mode = \"gzip\"\n{conf_text}")
        };
        let cfg = conf::build(&[conf::read(&text).unwrap()]);
        let spec = specs::parse(&format!(
            "target: {target}\nsubarch: amd64\nversion_stamp: 1\nrel_type: default\n"
        ))
        .0;
        (r, cfg, spec)
    }

    use super::super::catalyst_conf::Conf;
    use super::super::catalyst_spec::Spec;

    fn opts<'a>(r: &'a Path, cfg: &'a Conf, spec: &'a Spec) -> Opts<'a> {
        Opts {
            cfg,
            spec,
            root: r,
            versioned_cachedir: false,
        }
    }

    fn built_chroot(o: &Opts) -> Paths {
        let p = paths(o).unwrap();
        fs::create_dir_all(p.stage.join("etc/portage")).unwrap();
        if p.stage != p.chroot {
            fs::create_dir_all(p.chroot.join("etc/portage")).unwrap();
        }
        fs::write(p.stage.join("usr-file"), "payload").unwrap();
        fs::create_dir_all(&p.resume).unwrap();
        fs::write(p.resume.join("unpack"), "").unwrap();
        p
    }

    #[test]
    fn capture_writes_the_tarball_the_listing_and_the_digests() {
        let (r, cfg, spec) = stage_fixture(
            "capture",
            "digests = [\"sha512\", \"sha256\"]\ncompression_mode = \"gzip\"\n",
            "stage3",
        );
        let o = opts(&r, &cfg, &spec);
        built_chroot(&o);
        let file = capture(&o, &mut |_, _| {}).unwrap();
        assert!(
            file.ends_with("builds/default/stage3-amd64-1.tar.gz"),
            "{file:?}"
        );
        let list = Command::new("tar").arg("-tzf").arg(&file).output().unwrap();
        assert!(String::from_utf8_lossy(&list.stdout).contains("usr-file"));
        let gz = fs::read(format!("{}.CONTENTS.gz", file.display())).unwrap();
        let mut text = String::new();
        std::io::Read::read_to_string(&mut flate2::read::GzDecoder::new(&gz[..]), &mut text)
            .unwrap();
        assert!(text.contains("usr-file"), "{text}");
        let digests = fs::read_to_string(format!("{}.DIGESTS", file.display())).unwrap();
        let name = file.file_name().unwrap().to_string_lossy().into_owned();
        let sha = Command::new("sha256sum").arg(&file).output().unwrap();
        let hex = String::from_utf8_lossy(&sha.stdout)
            .split_whitespace()
            .next()
            .unwrap()
            .to_string();
        assert_eq!(
            fs::read_to_string(format!("{}.sha256", file.display())).unwrap(),
            format!("# SHA256 HASH\n{hex}  {name}\n")
        );
        assert!(
            digests.starts_with("# SHA256 HASH\n") && digests.contains("# SHA512 HASH\n"),
            "{digests}"
        );
        assert_eq!(digests.matches(".CONTENTS.gz").count(), 2, "{digests}");
    }

    #[test]
    fn the_bsd_digest_format_names_the_file_in_parentheses() {
        let (r, cfg, spec) = stage_fixture(
            "bsd",
            "digests = [\"sha256\"]\ndigest_format = \"bsd\"\ncompression_mode = \"tar\"\n",
            "stage3",
        );
        let o = opts(&r, &cfg, &spec);
        built_chroot(&o);
        let file = capture(&o, &mut |_, _| {}).unwrap();
        let digests = fs::read_to_string(format!("{}.DIGESTS", file.display())).unwrap();
        assert!(
            digests.contains("SHA256 (stage3-amd64-1.tar) = "),
            "{digests}"
        );
    }

    #[test]
    fn an_unsupported_digest_or_mode_is_an_error_before_anything_is_removed() {
        let (r, cfg, spec) = stage_fixture(
            "bad",
            "digests = [\"sha3_256\"]\ncompression_mode = \"tar\"\n",
            "stage3",
        );
        let o = opts(&r, &cfg, &spec);
        let p = built_chroot(&o);
        let e = finish(&o, &[], true, &mut |_, _| {}).unwrap_err();
        assert!(e.contains("sha3_256"), "{e}");
        assert!(p.chroot.is_dir(), "the chroot stays when the capture fails");
        let (r, cfg, spec) =
            stage_fixture("squash", "compression_mode = \"squashfs_xz\"\n", "stage3");
        let o = opts(&r, &cfg, &spec);
        built_chroot(&o);
        assert!(
            capture(&o, &mut |_, _| {})
                .unwrap_err()
                .contains("squashfs_xz")
        );
    }

    #[test]
    fn finish_removes_the_chroot_and_the_points_unless_the_options_keep_them() {
        let all = [
            ("options = [\"autoresume\"]\n", (false, false)),
            ("options = [\"autoresume\", \"keepwork\"]\n", (true, true)),
            ("options = [\"autoresume\", \"seedcache\"]\n", (true, false)),
        ];
        for (i, (conf_text, (chroot_kept, points_kept))) in all.iter().enumerate() {
            let (r, cfg, spec) = stage_fixture(&format!("finish{i}"), conf_text, "stage3");
            let o = opts(&r, &cfg, &spec);
            let p = built_chroot(&o);
            finish(&o, &[], true, &mut |_, _| {}).unwrap();
            assert_eq!(p.chroot.is_dir(), *chroot_kept, "{conf_text}: chroot");
            if *points_kept {
                assert!(p.resume.is_dir() && fs::read_dir(&p.resume).unwrap().next().is_none());
            } else {
                assert!(!p.resume.exists(), "{conf_text}: points");
            }
            assert!(
                r.join("var/tmp/catalyst/builds/default/stage3-amd64-1.tar.gz")
                    .exists(),
                "{conf_text}: tarball"
            );
        }
    }

    #[test]
    fn the_fetch_option_makes_no_tarball_and_stage1_seedcache_keeps_the_stage1root() {
        let (r, cfg, spec) = stage_fixture("fetch", "options = [\"fetch\"]\n", "stage3");
        let o = opts(&r, &cfg, &spec);
        built_chroot(&o);
        finish(&o, &[], true, &mut |_, _| {}).unwrap();
        assert!(!r.join("var/tmp/catalyst/builds").exists());
        let (r, cfg, spec) = stage_fixture("seedcache", "options = [\"seedcache\"]\n", "stage1");
        let o = opts(&r, &cfg, &spec);
        let p = built_chroot(&o);
        fs::write(p.chroot.join("seed-file"), "s").unwrap();
        finish(&o, &[], true, &mut |_, _| {}).unwrap();
        assert!(
            p.chroot.join("usr-file").exists(),
            "the stage1root is the chroot"
        );
        assert!(!p.chroot.join("seed-file").exists(), "the seed went");
    }

    #[test]
    fn globs_skip_hidden_names_like_python() {
        let r = case_root("glob");
        fs::create_dir_all(r.join("t")).unwrap();
        for f in ["a", ".h", "package.use"] {
            fs::write(r.join("t").join(f), "").unwrap();
        }
        assert_eq!(matching(&r.join("t"), "*").len(), 2);
        assert_eq!(matching(&r.join("t"), "package*").len(), 1);
    }

    #[test]
    fn only_stage1_to_stage3_are_finished() {
        let (r, cfg, spec) = stage_fixture("stage4", "", "stage4");
        let o = opts(&r, &cfg, &spec);
        assert!(
            finish(&o, &[], true, &mut |_, _| {})
                .unwrap_err()
                .contains("stage4")
        );
    }
}
