//! Network fetch: the second half of fetching a package's sources (the
//! offline half -- SRC_URI flattening, Manifest parsing, digest
//! verification -- lives in `portage_fetch`). Shells out to `wget` using
//! `make.globals`' default `FETCHCOMMAND`, and honors `FEATURES=distlocks`
//! with a blocking `flock` on a sibling lockfile per distfile.
//!
//! Scope cuts a caller must know: resume means any non-empty partial (no
//! size threshold); unverified bytes stay in a `.__download__` sibling until
//! they verify, so a wrong final distfile is moved aside and a failed
//! download's partial survives for the next candidate or run;
//! `mirror://` resolution, `RESTRICT=mirror/fetch/primaryuri`,
//! `force-mirror`, on-filesystem mirrors and `pkg_nofetch` are modelled;
//! third-party mirrors are never shuffled (deterministic); no
//! `FEATURES=verify-sig` (a `gpkg`/sync concept, not distfile-fetch).
use mrg_director::{FetchRequest, Fetcher, WgetFetcher};
use portage_fetch::{
    SrcUriEntry, flatten_src_uri, parse_manifest, parse_thirdpartymirrors,
    resolve_mirror_candidates, verify_digests,
};
use std::path::{Path, PathBuf};

use crate::portage_lock::PortageLockfile;

/// Default `GENTOO_MIRRORS` when the env var is unset/empty. A `FetchOptions`
/// field rather than an ambient read, so tests control it directly (most set
/// it to `vec![]`, so a deliberately-failing fetch never reaches the genuine
/// mirror as an unintended fallback).
pub fn gentoo_mirrors_from_env() -> Vec<String> {
    match std::env::var("GENTOO_MIRRORS") {
        Ok(value) if !value.trim().is_empty() => {
            value.split_whitespace().map(String::from).collect()
        }
        _ => vec!["http://distfiles.gentoo.org".to_string()],
    }
}

/// `distdir`/`config_root` are set at the CLI boundary, never read from the
/// ambient env inside library code (a genuine Gentoo host's `/etc/portage`
/// would otherwise leak into tests). `Default` matches `make.globals`
/// (`DISTDIR`, the default mirrors) with an impossible `config_root`
/// sentinel (empty `custommirrors` unless opted in) and `distlocks: true`
/// (a default `FEATURES` token).
pub struct FetchOptions {
    pub distdir: PathBuf,
    pub gentoo_mirrors: Vec<String>,
    pub config_root: PathBuf,
    pub distlocks: bool,
    /// Portage's `RESTRICT=mirror`: skip the public `GENTOO_MIRRORS` fallback
    /// for this package (`mirror://` expansions and explicit URIs are still
    /// tried). A `mirror+` prefix re-permits it for that one file.
    /// Sourced from the ebuild's `RESTRICT` field by `ebuild_phases::fetch_sources`.
    pub restrict_mirror: bool,
    /// Portage's `RESTRICT=fetch`: bar plain `SRC_URI` URIs and the public
    /// mirrors, so the file resolves only from `DISTDIR`/`custommirrors`/
    /// `mirror://` mirrors. A `fetch+`/`mirror+` prefix re-permits the URI.
    /// Sourced from the ebuild's `RESTRICT` field by `ebuild_phases::fetch_sources`.
    pub restrict_fetch: bool,
    /// Portage's `RESTRICT=primaryuri`: the file's literal URIs (plus the
    /// `mirror://` expansions) move to the front of its candidate list.
    /// Sourced from the ebuild's `RESTRICT` field by `ebuild_phases::fetch_sources`.
    pub restrict_primaryuri: bool,
    /// Portage's `FEATURES=force-mirror`: plain `SRC_URI` URIs are never
    /// candidates; mirrors only. Read from the process env by the caller.
    pub force_mirror: bool,
    /// The resolved `USE` (`PORTAGE_USE`) that `SRC_URI` `flag?` groups reduce
    /// against; empty when none was threaded through.
    pub use_flags: std::collections::HashSet<String>,
    /// Fetch every file `SRC_URI` names whatever the USE set (`ebuild fetchall`).
    pub all_uri: bool,
    /// Check downloads against the `Manifest` (default). Off for
    /// `--skip-manifest`: a file is taken as it arrives and a file with no
    /// entry is no error.
    pub verify_digests: bool,
    /// Clock time for the `.mirror-cache.json` day-long freshness check;
    /// `None` reads the system clock. Tests pin it.
    pub mirror_cache_now: Option<f64>,
    /// Portage's `PORTAGE_FETCH_CHECKSUM_TRY_MIRRORS` (default 5): stop trying
    /// locations after this many digest failures.
    pub checksum_failure_max_tries: usize,
    /// Portage's `PORTAGE_CHECKSUM_FILTER`: restricts which Manifest hashes
    /// are verified and printed; `None` checks every hash. See
    /// [`checksum_filter_from_config`].
    pub checksum_filter: Option<String>,
    /// The resolved `FETCHCOMMAND`/`RESUMECOMMAND` family; `None` keeps the
    /// `make.globals` defaults. Built via [`fetch_commands_from_config`].
    pub fetch_commands: Option<portage_fetch::FetchCommands>,
    /// The user fetch commands run as; see [`userfetch_user`].
    pub userfetch: Option<portage_util::PortageUser>,
    /// The package this fetch runs for, `category/package-version`, when it is
    /// part of an emerge run. It keys the `fetch` events; `None` elsewhere.
    pub cpv: Option<String>,
    /// Portage's `PORTAGE_RO_DISTDIRS` (existing dirs only): a verified file is
    /// symlinked into a writable DISTDIR, never copied.
    pub ro_distdirs: Vec<std::path::PathBuf>,
    /// Portage's `PORTAGE_SSH_OPTS` for the `FETCHCOMMAND_SSH`/`_SFTP`
    /// templates; `None` (unset) expands to empty. See [`portage_ssh_opts_from_config`].
    pub portage_ssh_opts: Option<String>,
}

impl Default for FetchOptions {
    fn default() -> Self {
        Self {
            distdir: PathBuf::from("/var/cache/distfiles"),
            gentoo_mirrors: vec!["http://distfiles.gentoo.org".to_string()],
            config_root: PathBuf::from("/dev/null/no-config-root-configured"),
            distlocks: true,
            restrict_mirror: false,
            restrict_fetch: false,
            restrict_primaryuri: false,
            force_mirror: false,
            use_flags: std::collections::HashSet::new(),
            all_uri: false,
            verify_digests: true,
            mirror_cache_now: None,
            checksum_failure_max_tries: 5,
            checksum_filter: None,
            fetch_commands: None,
            userfetch: None,
            cpv: None,
            ro_distdirs: Vec::new(),
            portage_ssh_opts: None,
        }
    }
}

/// The default-`FETCHCOMMAND` wget (the shared `portage_fetch` transport),
/// invoked as a genuine subprocess, not an in-process HTTP client. This names
/// the non-resume `FETCHCOMMAND` for index/`layout.conf` fetches, while
/// `fetch_src_uri` dispatches fresh-vs-resume through the `Fetcher` seam.
// Portage: cnf/make.globals, FETCHCOMMAND
pub(crate) fn wget_fetch(
    uri: &str,
    dest: &Path,
    run_as: Option<&portage_util::PortageUser>,
) -> Result<(), String> {
    let vars = portage_fetch::FetchCommandVars {
        run_as,
        ..Default::default()
    };
    portage_fetch::download_via_wget_vars(uri, dest, false, vars, None)
}

/// Output-captured sibling of [`wget_fetch`] for the binhost index refresh,
/// whose failure message and response headers are read from the transcript,
/// never inherited. `extra_args` are appended to the wget command line.
pub(crate) fn wget_fetch_quiet(
    uri: &str,
    dest: &Path,
    extra_args: &[String],
) -> Result<String, portage_fetch::QuietFetchError> {
    portage_fetch::download_via_wget_quiet(uri, dest, extra_args)
}

/// The resolved `PORTAGE_SSH_OPTS` scalar, else `None` (absent expands to
/// empty, like Portage's missing settings key).
pub fn portage_ssh_opts_from_config(config: &portage_profile::Config) -> Option<String> {
    config.other_vars.get("PORTAGE_SSH_OPTS").cloned()
}

/// `PORTAGE_CHECKSUM_FILTER`: the calling environment first, then the
/// resolved config's scalar; empty or absent disables filtering.
pub fn checksum_filter_from_config(config: Option<&portage_profile::Config>) -> Option<String> {
    std::env::var("PORTAGE_CHECKSUM_FILTER")
        .ok()
        .or_else(|| config.and_then(|c| c.other_vars.get("PORTAGE_CHECKSUM_FILTER").cloned()))
        .filter(|s| !s.trim().is_empty())
}

/// The `FETCHCOMMAND` family out of a resolved config: plain scalars plus
/// every `FETCHCOMMAND_<PROTO>`/`RESUMECOMMAND_<PROTO>` override. An absent
/// entry resolves to the shipped `make.globals` default template, never `None`.
pub fn fetch_commands_from_config(
    config: &portage_profile::Config,
) -> portage_fetch::FetchCommands {
    let mut commands = portage_fetch::FetchCommands::default();
    for (key, value) in &config.other_vars {
        match key.as_str() {
            "FETCHCOMMAND" => commands.fetchcommand = Some(value.clone()),
            "RESUMECOMMAND" => commands.resumecommand = Some(value.clone()),
            _ => {
                if let Some(proto) = key.strip_prefix("FETCHCOMMAND_") {
                    commands
                        .fetchcommand_proto
                        .insert(proto.to_string(), value.clone());
                } else if let Some(proto) = key.strip_prefix("RESUMECOMMAND_") {
                    commands
                        .resumecommand_proto
                        .insert(proto.to_string(), value.clone());
                }
            }
        }
    }
    commands
}

/// Per-file candidate order for one distfile's `group` of `SRC_URI` entries:
/// `custommirrors["local"]` roots, public `GENTOO_MIRRORS` roots (unless
/// mirror-restricted), inline `mirror://` expansions, then the primary-uri
/// group (literals in reverse `SRC_URI` order plus third-party expansions
/// again) -- appended last normally, prepended first under
/// `RESTRICT=primaryuri`. Steps 1-2 are mirror roots resolved lazily, so a
/// file fetched earlier never downloads a later mirror's `layout.conf`.
// Portage: lib/portage/package/ebuild/fetch.py, fetch
fn assemble_candidates(
    group: &[&SrcUriEntry],
    custommirrors: &std::collections::HashMap<String, Vec<String>>,
    thirdpartymirrors: &std::collections::HashMap<String, Vec<String>>,
    options: &FetchOptions,
) -> Vec<Candidate> {
    let Some(first) = group.first() else {
        return Vec::new();
    };
    // `local_mirrors` keep their spelling, `public_mirrors` are stripped; both
    // spellings are `.mirror-cache.json` keys, so it matters.
    let mut filedict: Vec<Candidate> = custommirrors
        .get("local")
        .into_iter()
        .flatten()
        .filter(|r| !r.starts_with('/'))
        .map(|r| Candidate::Mirror(r.clone()))
        .collect();
    // Mirror restriction is decided once, by the FIRST URI's `mirror+` prefix.
    let public_barred =
        (options.restrict_mirror || options.restrict_fetch) && !first.override_mirror;
    if !public_barred {
        filedict.extend(
            options
                .gentoo_mirrors
                .iter()
                // `/`-rooted entries are on-filesystem mirrors, never download candidates.
                .filter(|root| !root.starts_with('/'))
                .map(|root| Candidate::Mirror(root.trim_end_matches('/').to_string())),
        );
    }
    filedict.extend(expand_mirror_entries(
        group,
        custommirrors,
        thirdpartymirrors,
    ));
    let primary: Vec<Candidate> = primary_uris(group, thirdpartymirrors, options)
        .into_iter()
        .map(Candidate::Uri)
        .collect();
    if options.restrict_primaryuri {
        [primary, filedict].concat()
    } else {
        [filedict, primary].concat()
    }
}

/// The `mirror://` expansions for one file's entries, warning for a name
/// neither mirror map knows.
// Portage: lib/portage/package/ebuild/fetch.py, fetch
fn expand_mirror_entries(
    group: &[&SrcUriEntry],
    custommirrors: &std::collections::HashMap<String, Vec<String>>,
    thirdpartymirrors: &std::collections::HashMap<String, Vec<String>>,
) -> Vec<Candidate> {
    let mut out = Vec::new();
    for entry in group {
        if !entry.uri.starts_with("mirror://") {
            continue;
        }
        if let Some(name) =
            portage_fetch::unknown_mirror_name(&entry.uri, custommirrors, thirdpartymirrors)
        {
            eprintln!("!!! No known mirror by the name: {name}");
        }
        out.extend(
            resolve_mirror_candidates(&entry.uri, custommirrors, thirdpartymirrors)
                .into_iter()
                .map(Candidate::Uri),
        );
    }
    out
}

/// The file's fetchable literals in reverse `SRC_URI` order (tried
/// last-listed first), then every third-party `mirror://` expansion.
// Portage: lib/portage/package/ebuild/fetch.py, fetch
fn primary_uris(
    group: &[&SrcUriEntry],
    thirdpartymirrors: &std::collections::HashMap<String, Vec<String>>,
    options: &FetchOptions,
) -> Vec<String> {
    let mut literals: Vec<String> = Vec::new();
    let mut thirdparty: Vec<String> = Vec::new();
    for entry in group {
        if entry.uri.starts_with("mirror://") {
            thirdparty.extend(resolve_mirror_candidates(
                &entry.uri,
                &std::collections::HashMap::new(),
                thirdpartymirrors,
            ));
        } else if !((options.restrict_fetch && !entry.override_fetch) || options.force_mirror) {
            literals.push(entry.uri.clone());
        }
    }
    literals.reverse();
    literals.extend(thirdparty);
    literals
}

/// Parse `PORTAGE_FETCH_CHECKSUM_TRY_MIRRORS` (default 5); a non-integer or
/// sub-1 value warns and uses the default.
pub fn checksum_failure_max_tries(value: Option<&str>) -> (usize, Vec<String>) {
    const DEFAULT: i64 = 5;
    let Some(value) = value else {
        return (DEFAULT as usize, Vec::new());
    };
    let fallback = format!("!!! Using PORTAGE_FETCH_CHECKSUM_TRY_MIRRORS default value: {DEFAULT}");
    match value.trim().parse::<i64>() {
        Err(_) => (
            DEFAULT as usize,
            vec![
                format!(
                    "!!! Variable PORTAGE_FETCH_CHECKSUM_TRY_MIRRORS contains non-integer value: '{value}'"
                ),
                fallback,
            ],
        ),
        Ok(v) if v < 1 => (
            DEFAULT as usize,
            vec![
                format!(
                    "!!! Variable PORTAGE_FETCH_CHECKSUM_TRY_MIRRORS contains value less than 1: '{v}'"
                ),
                fallback,
            ],
        ),
        Ok(v) => (v as usize, Vec::new()),
    }
}

/// `SRC_URI` entries grouped by distfile in first-seen order, identical URIs
/// listed once.
// Portage: lib/portage/package/ebuild/porttree.py, _parse_uri_map
fn group_by_filename(entries: &[SrcUriEntry]) -> Vec<(&str, Vec<&SrcUriEntry>)> {
    let mut groups: Vec<(&str, Vec<&SrcUriEntry>)> = Vec::new();
    for entry in entries {
        match groups.iter_mut().find(|(name, _)| *name == entry.filename) {
            Some((_, group)) => {
                if !group.iter().any(|e| e == &entry) {
                    group.push(entry);
                }
            }
            None => groups.push((&entry.filename, vec![entry])),
        }
    }
    groups
}

/// One entry of a file's candidate list: a ready URI, or a mirror root
/// whose URL depends on the mirror's `layout.conf` (`mirror_url`).
#[derive(Debug, Clone, PartialEq, Eq)]
enum Candidate {
    Uri(String),
    Mirror(String),
}

/// Arguments of [`mirror_url`].
struct MirrorUrlArgs<'a> {
    mirror: &'a str,
    filename: &'a str,
    digests: &'a std::collections::HashMap<String, String>,
    distdir: &'a Path,
    cache_path: Option<&'a Path>,
    now: f64,
    /// The user a `layout.conf` download runs as.
    run_as: Option<&'a portage_util::PortageUser>,
}

/// The URL (or local path, for a `/`-rooted mirror) of `filename` under
/// `mirror`, laid out per the mirror's own `layout.conf`. Layouts cache in
/// `.mirror-cache.json` for a day; only successful reads are cached, and a
/// failed/unparseable read silently means flat. `now` is injectable for tests.
// Portage: lib/portage/package/ebuild/fetch.py, async_mirror_url
fn mirror_url(args: MirrorUrlArgs<'_>) -> String {
    let MirrorUrlArgs {
        mirror,
        filename,
        digests,
        distdir,
        cache_path,
        now,
        run_as,
    } = args;
    use portage_fetch::layout::MirrorLayoutConfig;
    use portage_fetch::mirror_cache::{
        CacheEntry, MIRROR_CACHE_TTL_SECS, mirror_file_url, parse_mirror_cache,
        serialize_mirror_cache, upsert_mirror_cache, url_hostname,
    };

    let mut cache = cache_path
        .and_then(|p| std::fs::read_to_string(p).ok())
        .map(|text| parse_mirror_cache(&text))
        .unwrap_or_default();
    let fresh = cache
        .iter()
        .find(|e| e.mirror_url == mirror)
        .filter(|e| e.timestamp >= now - MIRROR_CACHE_TTL_SECS)
        .map(|e| MirrorLayoutConfig {
            structure: e.structure.clone(),
        });
    let config = fresh.unwrap_or_else(|| {
        let read = if mirror.starts_with('/') {
            let text = std::fs::read(Path::new(mirror).join("layout.conf")).unwrap_or_default();
            MirrorLayoutConfig::parse(&String::from_utf8_lossy(&text)).ok()
        } else {
            let tmpfile = distdir.join(format!(".layout.conf.{}", url_hostname(mirror)));
            let fetched = wget_fetch(&format!("{mirror}/distfiles/layout.conf"), &tmpfile, run_as);
            share_distfile(&tmpfile);
            fetched
                .ok()
                .and_then(|()| std::fs::read(&tmpfile).ok())
                .and_then(|text| MirrorLayoutConfig::parse(&String::from_utf8_lossy(&text)).ok())
        };
        let Some(config) = read else {
            return MirrorLayoutConfig::default();
        };
        if let Some(cache_path) = cache_path {
            upsert_mirror_cache(
                &mut cache,
                CacheEntry {
                    mirror_url: mirror.to_string(),
                    timestamp: now,
                    structure: config.structure.clone(),
                },
            );
            let text = serialize_mirror_cache(&cache);
            let _ = portage_util::perms::replace_keeping(cache_path, text.as_bytes(), None);
        }
        config
    });
    let layout = config.best_supported(Some(digests));
    let path = layout
        .get_path(filename, digests)
        .unwrap_or_else(|| filename.to_string());
    mirror_file_url(mirror, &path)
}

/// The `/`-rooted `custommirrors["local"]` entries (as written), then the
/// `/`-rooted `GENTOO_MIRRORS` entries (stripped).
fn fsmirrors(
    custommirrors: &std::collections::HashMap<String, Vec<String>>,
    gentoo_mirrors: &[String],
) -> Vec<String> {
    let local = custommirrors
        .get("local")
        .into_iter()
        .flatten()
        .filter(|root| root.starts_with('/'))
        .cloned();
    let public = gentoo_mirrors
        .iter()
        .filter(|root| root.starts_with('/'))
        .map(|root| root.trim_end_matches('/').to_string());
    local.chain(public).collect()
}

/// Copy the first on-filesystem mirror that has the file to `dest`, printing
/// `Local mirror has file: <file>`. A missing file moves on; any other copy
/// error is fatal. Returns whether a copy was made.
// Portage: lib/portage/package/ebuild/fetch.py, fetch
fn copy_from_fsmirrors(
    fsmirrors: &[String],
    filename: &str,
    digests: &std::collections::HashMap<String, String>,
    options: &FetchOptions,
    dest: &Path,
) -> Result<bool, String> {
    for dir in fsmirrors {
        let source = mirror_url(MirrorUrlArgs {
            mirror: dir,
            filename,
            digests,
            distdir: &options.distdir,
            cache_path: None,
            now: 0.0,
            run_as: None,
        });
        match std::fs::copy(&source, dest) {
            Ok(_) => {
                // Portage copies as the user it fetches as.
                if options.userfetch.is_some() {
                    portage_util::perms::set_portage_owned(dest, 0o664);
                } else {
                    share_distfile(dest);
                }
                eprintln!("Local mirror has file: {filename}");
                return Ok(true);
            }
            Err(e)
                if e.kind() == std::io::ErrorKind::NotFound
                    || e.raw_os_error() == Some(libc::ESTALE) => {}
            Err(e) => return Err(format!("{source}: {e}")),
        }
    }
    Ok(false)
}

/// Whether `DISTDIR` is writable, which decides if `.mirror-cache.json` is
/// used at all.
fn distdir_writable(distdir: &Path) -> bool {
    crate::privileges::path_writable(distdir)
}

/// Whether the filesystem holding `distdir` fits `bytes`, via `statvfs`.
fn has_enough_space(distdir: &Path, bytes: u64) -> bool {
    let Ok(c) = std::ffi::CString::new(distdir.as_os_str().as_encoded_bytes()) else {
        return false;
    };
    let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: `c` is a NUL-terminated path; `stat` is a valid mutable buffer.
    if unsafe { libc::statvfs(c.as_ptr(), &mut stat) } != 0 {
        return false;
    }
    let available_bytes = (stat.f_bavail as u64).saturating_mul(stat.f_frsize as u64);
    available_bytes >= bytes
}

/// Portage's `_download_suffix`: unverified bytes land beside the final
/// distfile, never under its name.
// Portage: lib/portage/package/ebuild/fetch.py, fetch
const DOWNLOAD_SUFFIX: &str = ".__download__";

/// The in-progress download path for `dest`.
fn download_path(dest: &Path) -> PathBuf {
    let mut name = dest.as_os_str().to_os_string();
    name.push(DOWNLOAD_SUFFIX);
    PathBuf::from(name)
}

/// Gives a file in `DISTDIR` to the portage group. A symbolic link is left
/// alone: it points outside.
// Portage: lib/portage/package/ebuild/fetch.py, fetch
fn share_distfile(path: &Path) {
    portage_util::perms::grant_portage(path, 0o664);
}

/// The user distfiles are fetched as: the portage user, when `features` has
/// `userfetch` and the caller is root.
// Portage: lib/portage/package/ebuild/fetch.py, _want_userfetch
pub(crate) fn userfetch_user(features: &str) -> Option<portage_util::PortageUser> {
    // SAFETY: `geteuid` takes no arguments and cannot fail.
    let root = unsafe { libc::geteuid() } == 0;
    (root
        && features
            .split_whitespace()
            .any(|token| token == "userfetch"))
    .then(|| portage_util::portage_user(None))
    .flatten()
    .filter(|user| user.uid != 0 && user.gid != 0)
}

/// Creates the distfiles directory. One that `user` cannot write is opened to
/// the portage group, together with what it holds.
// Portage: lib/portage/package/ebuild/fetch.py, _ensure_distdir
fn ensure_distdir(dir: &Path, user: Option<&portage_util::PortageUser>) -> Result<(), String> {
    let existed = dir.is_dir();
    portage_util::perms::create_distdir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let Some(user) = user else {
        return Ok(());
    };
    if existed && !can_write(dir, user) {
        println!("Adjusting permissions recursively: '{}'", dir.display());
        share_tree(dir);
    }
    if !can_write(dir, user) {
        eprintln!("!!! No write access to '{}'", dir.display());
    }
    Ok(())
}

/// Whether `user` can create a file in `dir`, tried by a process of that user.
// Portage: lib/portage/package/ebuild/fetch.py, _userpriv_test_write_file
fn can_write(dir: &Path, user: &portage_util::PortageUser) -> bool {
    let mut command = std::process::Command::new("/bin/sh");
    command
        .arg("-c")
        .arg(": 2>/dev/null >>\"$0\"; rval=$?; rm -f \"$0\"; exit $rval")
        .arg(dir.join(".__portage_test_write__"));
    user.run_command_as(&mut command);
    command.status().is_ok_and(|status| status.success())
}

/// Opens `dir` and everything below it to the portage group. Links are not
/// followed.
fn share_tree(dir: &Path) {
    portage_util::perms::grant_portage(dir, 0o070);
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        match entry.file_type() {
            Ok(kind) if kind.is_dir() => share_tree(&entry.path()),
            Ok(kind) if kind.is_file() => portage_util::perms::grant_portage(&entry.path(), 0o060),
            _ => {}
        }
    }
}

/// Rename target for a bad distfile or partial: the final name with the
/// partial suffix dropped, then `._checksum_failure_<n>`.
// Portage: lib/portage/package/ebuild/fetch.py, _checksum_failure_temp_file
fn checksum_failure_path(path: &Path, failure_index: usize) -> PathBuf {
    let display = path.to_string_lossy();
    let base = display.strip_suffix(DOWNLOAD_SUFFIX).unwrap_or(&display);
    PathBuf::from(format!("{base}._checksum_failure_{failure_index}"))
}

/// Moves a file that failed its check aside under the first unused
/// `._checksum_failure_<n>` name: the user may still want an earlier one.
fn set_aside_bad_file(path: &Path) -> std::io::Result<PathBuf> {
    let mut index = 1;
    let mut bad = checksum_failure_path(path, index);
    while bad.symlink_metadata().is_ok() {
        index += 1;
        bad = checksum_failure_path(path, index);
    }
    std::fs::rename(path, &bad)?;
    share_distfile(&bad);
    Ok(bad)
}

/// [`set_aside_bad_file`] with the notice about it.
fn set_aside_for_refetch(path: &Path) {
    match set_aside_bad_file(path) {
        Ok(bad) => eprintln!("Refetching... File renamed to '{}'", bad.display()),
        Err(e) => eprintln!("!!! {}: cannot move it aside: {e}", path.display()),
    }
}

/// Move an existing bad final distfile or a useless leftover partial aside:
/// a wrong final file and a full or longer partial become
/// `._checksum_failure_<n>`, while a shorter partial is kept to resume.
// Portage: lib/portage/package/ebuild/fetch.py, _check_distfile
fn discard_bad_distfile_state(dest: &Path, partial: &Path, expected_size: u64) {
    if dest.exists() && !dest.is_dir() {
        set_aside_for_refetch(dest);
    }
    if let Ok(meta) = std::fs::metadata(partial)
        && meta.is_file()
    {
        if meta.len() == 0 {
            let _ = std::fs::remove_file(partial);
        } else if meta.len() >= expected_size {
            set_aside_for_refetch(partial);
        }
    }
}

/// Place an on-filesystem mirror copy at `dest` when it verifies; a short
/// copy stays as the resume partial, a full corrupt one moves aside.
fn accept_fsmirror_copy(
    partial: &Path,
    dest: &Path,
    checked: &portage_fetch::DistfileDigests,
    expected_size: u64,
) -> bool {
    match verify_digests(partial, checked) {
        Ok(()) => std::fs::rename(partial, dest).is_ok(),
        Err(_) if std::fs::metadata(partial).is_ok_and(|m| m.len() < expected_size) => false,
        Err(_) => {
            set_aside_for_refetch(partial);
            false
        }
    }
}

/// Runs one download, reporting its progress when the run has an event sink.
///
/// `run` receives the size callback the transport polls while its child runs;
/// after it returns, `dest`'s final size is emitted as the last line for the
/// file, whether the download succeeded or not.
fn with_fetch_events<T>(
    cpv: Option<&str>,
    file: &str,
    total: Option<u64>,
    dest: &Path,
    run: impl FnOnce(Option<portage_fetch::FetchProgress<'_>>) -> T,
) -> T {
    let Some(cpv) = cpv.filter(|_| crate::progress::has_sink()) else {
        return run(None);
    };
    let report = |bytes: u64| crate::events::fetch(cpv, file, bytes, total, false);
    let result = run(Some(&report));
    let final_size = std::fs::metadata(dest).map_or(0, |metadata| metadata.len());
    crate::events::fetch(cpv, file, final_size, total, true);
    result
}

/// Fetch every file `src_uri` names for the current USE set into
/// `options.distdir`, unless a Manifest-verified copy is already there.
/// `flag?` groups reduce against `options.use_flags`. Returns the filename
/// list the caller exports as `A`. A file with no `Manifest` entry is refused
/// outright: unverifiable content is worse than a loud failure.
pub fn fetch_src_uri(
    pkg_dir: &Path,
    src_uri: &str,
    options: &FetchOptions,
) -> Result<Vec<String>, String> {
    let manifest = parse_manifest(&pkg_dir.join("Manifest"))?;
    let entries = flatten_src_uri(src_uri, |negated, flag| {
        options.all_uri || options.use_flags.contains(flag) != negated
    })
    .map_err(|e| format!("{}: {e}", pkg_dir.display()))?;

    if entries.is_empty() {
        return Ok(Vec::new());
    }

    ensure_distdir(&options.distdir, options.userfetch.as_ref())?;

    if !options.verify_digests {
        let wanted = entries
            .iter()
            .map(|e| e.filename.clone())
            .filter(|name| !is_nonempty_file(&options.distdir.join(name)))
            .collect();
        return fetch_unverified(pkg_dir, src_uri, &wanted, options);
    }

    // `mirror://` resolution: the ebuild repo's `thirdpartymirrors` (empty
    // outside any repo checkout), `${config_root}/etc/portage/mirrors` as
    // `custommirrors` (same file format), plus the `GENTOO_MIRRORS` fallback.
    let thirdpartymirrors = crate::ebuild_phases::repo_root_for(pkg_dir)
        .map(|repo_root| parse_thirdpartymirrors(&repo_root.join("profiles/thirdpartymirrors")))
        .transpose()?
        .unwrap_or_default();
    // The default `config_root` is an impossible sentinel path, so ANY failure
    // here (not just `NotFound`) degrades to an empty `custommirrors` map.
    let custommirrors = parse_thirdpartymirrors(&options.config_root.join("etc/portage/mirrors"))
        .unwrap_or_default();

    let mut filenames = Vec::new();
    for (_, group) in group_by_filename(&entries) {
        // The first entry names the file (and any error message).
        let entry = group[0];
        let dest = options.distdir.join(&entry.filename);
        // `FEATURES=distlocks`: held for the whole per-file sequence, released
        // when `_lock` drops. Acquired after the no-Manifest-entry refusal below,
        // which needs no lock (nothing to fetch or protect when refusing outright).
        let digests = manifest.get(&entry.filename);
        let Some(digests) = digests else {
            return Err(format!(
                "{}: no Manifest entry, cannot verify -- refusing to fetch \
                 unverifiable content",
                entry.filename
            ));
        };
        // A Manifest line with only unknown algorithms is refused here, once,
        // before any lock, copy or download, so no good file is renamed aside.
        portage_fetch::digests_usable(&entry.filename, digests).map_err(|e| e.to_string())?;
        let checked =
            portage_fetch::filter_distfile_digests(digests, options.checksum_filter.as_deref());
        let _lock = if options.distlocks {
            Some(PortageLockfile::acquire_new_lockfile(&dest)?)
        } else {
            None
        };

        let mut already_verified = dest.is_file() && verify_digests(&dest, &checked).is_ok();
        let partial = download_path(&dest);

        // A run that stopped after the last byte left a complete partial.
        if !already_verified
            && distdir_writable(&options.distdir)
            && verify_digests(&partial, &checked).is_ok()
        {
            already_verified = std::fs::rename(&partial, &dest).is_ok();
        }

        // A final distfile that does not verify is wrong, not a partial;
        // a leftover partial resumes only while shorter than the distfile.
        if !already_verified && distdir_writable(&options.distdir) {
            discard_bad_distfile_state(&dest, &partial, digests.size);
        }

        // `PORTAGE_RO_DISTDIRS`: a verified read-only copy is symlinked into a
        // writable DISTDIR -- before the fsmirrors copy and every download.
        if !already_verified
            && distdir_writable(&options.distdir)
            && !options.ro_distdirs.is_empty()
        {
            for dir in &options.ro_distdirs {
                if !dir.is_dir() {
                    continue;
                }
                let source = mirror_url(MirrorUrlArgs {
                    mirror: &dir.to_string_lossy(),
                    filename: &entry.filename,
                    digests: &digests.hashes,
                    distdir: &options.distdir,
                    cache_path: None,
                    now: 0.0,
                    run_as: None,
                });
                let source = std::path::PathBuf::from(source);
                if verify_digests(&source, &checked).is_ok() {
                    let _ = std::fs::remove_file(&dest);
                    if std::os::unix::fs::symlink(&source, &dest).is_ok() {
                        already_verified = true;
                        break;
                    }
                }
            }
        }

        // Before any download, a missing file is copied from the first
        // on-filesystem mirror that has it, given enough free space.
        if !already_verified && !dest.exists() && has_enough_space(&options.distdir, digests.size) {
            let fsmirrors = fsmirrors(&custommirrors, &options.gentoo_mirrors);
            if copy_from_fsmirrors(
                &fsmirrors,
                &entry.filename,
                &digests.hashes,
                options,
                &partial,
            )? {
                already_verified = accept_fsmirror_copy(&partial, &dest, &checked, digests.size);
            }
        }

        let candidates = assemble_candidates(&group, &custommirrors, &thirdpartymirrors, options);
        if !already_verified {
            // A plain URI barred by `RESTRICT=fetch`/`force-mirror` never enters
            // the list; a `fetch+`/`mirror+` prefix re-permits it (except under
            // `force-mirror`). `mirror://` candidates come only from expansions.
            let plain_uri_barred_by_restrict_fetch =
                (options.restrict_fetch && !entry.override_fetch || options.force_mirror)
                    && !entry.uri.starts_with("mirror://");
            // The public mirror list is appended unless mirroring is restricted;
            // `mirror+` re-permits it for this file. `RESTRICT=fetch` implies it too.
            let public_mirrors_barred =
                (options.restrict_mirror || options.restrict_fetch) && !entry.override_mirror;
            if candidates.is_empty() {
                // A `RESTRICT=fetch` file missing from DISTDIR fails here; the
                // caller then runs the ebuild's own `pkg_nofetch` phase.
                let why = if plain_uri_barred_by_restrict_fetch {
                    format!(
                        "RESTRICT=fetch bars downloading it -- place a verified copy in {} \
                         by hand (see the pkg_nofetch output above)",
                        options.distdir.display()
                    )
                } else if public_mirrors_barred {
                    "unknown mirror name, and RESTRICT=mirror bars the GENTOO_MIRRORS fallback"
                        .to_string()
                } else {
                    "unknown mirror name, and GENTOO_MIRRORS is empty".to_string()
                };
                return Err(format!(
                    "{}: no working candidate mirror for {:?} ({why})",
                    entry.filename, entry.uri
                ));
            }

            let mut errors = Vec::new();
            let mut fetched = false;
            // The assembled list may repeat a location, but each is attempted
            // once per file.
            let mut tried = std::collections::HashSet::new();
            let cache_path = distdir_writable(&options.distdir)
                .then(|| options.distdir.join(".mirror-cache.json"));
            let now = options.mirror_cache_now.unwrap_or_else(|| {
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0.0, |d| d.as_secs_f64())
            });
            // A stack popped from the end, so the primary-uri switch below jumps
            // ahead of what is left.
            let mut uri_list: Vec<Candidate> = candidates.iter().rev().cloned().collect();
            let mut checksum_failures = 0;
            // One resolved candidate URI -> `partial`, fresh or resumed, with
            // no Manifest context; digest verification stays here, which holds
            // it. Only a verified `partial` is renamed to `dest`.
            let digests_var = portage_fetch::digests_variable(digests);
            let fetcher: &dyn Fetcher = &WgetFetcher;
            while let Some(candidate) = uri_list.pop() {
                let candidate = match &candidate {
                    Candidate::Uri(uri) => uri.clone(),
                    Candidate::Mirror(root) => mirror_url(MirrorUrlArgs {
                        mirror: root,
                        filename: &entry.filename,
                        digests: &digests.hashes,
                        distdir: &options.distdir,
                        cache_path: cache_path.as_deref(),
                        now,
                        run_as: options.userfetch.as_ref(),
                    }),
                };
                if !tried.insert(candidate.clone()) {
                    continue;
                }
                let candidate = candidate.as_str();
                // Portage: fetch.py, `>>> Downloading '<uri>'` before each attempt.
                println!(">>> Downloading '{candidate}'");
                // A non-empty partial on disk switches from `FETCHCOMMAND` to
                // `RESUMECOMMAND` (`wget -c` continues it).
                share_distfile(&partial);
                let has_partial = std::fs::metadata(&partial)
                    .map(|m| m.len() > 0)
                    .unwrap_or(false);
                let attempt = with_fetch_events(
                    options.cpv.as_deref(),
                    &entry.filename,
                    Some(digests.size),
                    &partial,
                    |progress| {
                        fetcher.fetch_with_progress(
                            &FetchRequest {
                                filename: entry.filename.as_str(),
                                uri: candidate,
                                dest: &partial,
                                resume: has_partial,
                                commands: options.fetch_commands.as_ref(),
                                vars: portage_fetch::FetchCommandVars {
                                    digests: Some(&digests_var),
                                    portage_ssh_opts: options.portage_ssh_opts.as_deref(),
                                    run_as: options.userfetch.as_ref(),
                                },
                            },
                            progress,
                        )
                    },
                );
                share_distfile(&partial);
                match attempt {
                    Ok(()) => match verify_digests(&partial, &checked) {
                        Ok(()) => {
                            std::fs::rename(&partial, &dest)
                                .map_err(|e| format!("{}: {e}", dest.display()))?;
                            fetched = true;
                            break;
                        }
                        Err(e) => {
                            errors.push(format!("{candidate}: digest verification failed: {e}"));
                            checksum_failures += 1;
                            // Kept as evidence.
                            set_aside_for_refetch(&partial);
                            // The second failure jumps to the primary URIs; the cap
                            // stops trying further locations at all.
                            if checksum_failures == 2 {
                                uri_list.extend(
                                    primary_uris(&group, &thirdpartymirrors, options)
                                        .into_iter()
                                        .rev()
                                        .map(Candidate::Uri),
                                );
                            }
                            if checksum_failures >= options.checksum_failure_max_tries {
                                break;
                            }
                        }
                    },
                    // A transport failure leaves a resumable partial for the
                    // next candidate.
                    Err(e) => errors.push(e),
                }
            }
            if !fetched {
                return Err(format!(
                    "{}: every candidate failed:\n{}",
                    entry.filename,
                    errors.join("\n")
                ));
            }
        }
        share_distfile(&dest);
        print_verified_line(&entry.filename, &checked);
        filenames.push(entry.filename.clone());
    }
    Ok(filenames)
}

fn is_nonempty_file(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() > 0)
}

/// Downloads the files named in `wanted` (all `SRC_URI` files whatever USE)
/// without any digest check, trying the candidates in order. For `digest`,
/// which creates the Manifest entry from the download, and `--skip-manifest`.
/// Returns every filename of `src_uri`.
// Portage: fetch.py, EBUILD_SKIP_MANIFEST (1037-1049)
pub fn fetch_unverified(
    pkg_dir: &Path,
    src_uri: &str,
    wanted: &std::collections::HashSet<String>,
    options: &FetchOptions,
) -> Result<Vec<String>, String> {
    let entries =
        flatten_src_uri(src_uri, |_, _| true).map_err(|e| format!("{}: {e}", pkg_dir.display()))?;
    ensure_distdir(&options.distdir, options.userfetch.as_ref())?;
    let repo_root = crate::ebuild_phases::repo_root_for(pkg_dir);
    let thirdpartymirrors = repo_root
        .map(|root| parse_thirdpartymirrors(&root.join("profiles/thirdpartymirrors")))
        .transpose()?
        .unwrap_or_default();
    let custommirrors = parse_thirdpartymirrors(&options.config_root.join("etc/portage/mirrors"))
        .unwrap_or_default();
    let no_digests = std::collections::HashMap::new();
    // Sizes still come from an existing Manifest (a `--skip-manifest` run has
    // one; `digest` does not yet) without verifying anything against it.
    let manifest = parse_manifest(&pkg_dir.join("Manifest")).unwrap_or_default();
    let cache_path =
        distdir_writable(&options.distdir).then(|| options.distdir.join(".mirror-cache.json"));
    let now = options.mirror_cache_now.unwrap_or_else(|| {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0.0, |d| d.as_secs_f64())
    });
    let mut filenames = Vec::new();
    for (_, group) in group_by_filename(&entries) {
        let name = group[0].filename.clone();
        filenames.push(name.clone());
        if !wanted.contains(&name) {
            share_distfile(&options.distdir.join(&name));
            continue;
        }
        let dest = options.distdir.join(&name);
        let mut errors = Vec::new();
        let had_file = is_nonempty_file(&dest);
        let fsmirrors = fsmirrors(&custommirrors, &options.gentoo_mirrors);
        let mut fetched = copy_from_fsmirrors(&fsmirrors, &name, &no_digests, options, &dest)?
            && is_nonempty_file(&dest);
        let candidates = if fetched {
            Vec::new()
        } else {
            assemble_candidates(&group, &custommirrors, &thirdpartymirrors, options)
        };
        for candidate in candidates {
            let uri = match candidate {
                Candidate::Uri(uri) => uri,
                Candidate::Mirror(root) => mirror_url(MirrorUrlArgs {
                    mirror: &root,
                    filename: &name,
                    digests: &no_digests,
                    distdir: &options.distdir,
                    cache_path: cache_path.as_deref(),
                    now,
                    run_as: options.userfetch.as_ref(),
                }),
            };
            println!(">>> Downloading '{uri}'");
            share_distfile(&dest);
            let resume = std::fs::metadata(&dest).is_ok_and(|m| m.len() > 0);
            let attempt = with_fetch_events(
                options.cpv.as_deref(),
                &name,
                manifest.get(&name).map(|digests| digests.size),
                &dest,
                |progress| {
                    (WgetFetcher).fetch_with_progress(
                        &FetchRequest {
                            filename: &name,
                            uri: &uri,
                            dest: &dest,
                            resume,
                            commands: options.fetch_commands.as_ref(),
                            vars: portage_fetch::FetchCommandVars {
                                digests: None,
                                portage_ssh_opts: options.portage_ssh_opts.as_deref(),
                                run_as: options.userfetch.as_ref(),
                            },
                        },
                        progress,
                    )
                },
            );
            share_distfile(&dest);
            match attempt {
                Ok(()) if is_nonempty_file(&dest) => {
                    fetched = true;
                    break;
                }
                Ok(()) => errors.push(format!("{uri}: empty download")),
                Err(e) => errors.push(e),
            }
        }
        if !fetched {
            // A file that was already there is the user's: leave it.
            if !had_file {
                let _ = std::fs::remove_file(&dest);
            }
            return Err(format!(
                "{name}: every candidate failed:\n{}",
                errors.join("\n")
            ));
        }
    }
    Ok(filenames)
}

/// ` * <file> <HASHES> size ;-) ...  [ ok ]`: the `EOutput.ebegin`/`eend` pair Portage prints
/// once a distfile is verified (present or fetched). The status is right-aligned to `COLUMNS`.
// Portage: lib/portage/package/ebuild/fetch.py, fetch; output.py, EOutput
fn print_verified_line(filename: &str, digests: &portage_fetch::DistfileDigests) {
    let mut names: Vec<&str> = digests.hashes.keys().map(String::as_str).collect();
    names.push("size");
    names.sort_unstable();
    print_verified_names(filename, &names);
}

/// [`print_verified_line`] for an already-sorted list of checked digest names.
pub(crate) fn print_verified_names(filename: &str, names: &[&str]) {
    print!("{}", verified_names_line(filename, names));
}

/// [`print_verified_names`] as a string, for the pretend pass's staged log.
pub(crate) fn verified_names_line(filename: &str, names: &[&str]) -> String {
    let color = crate::color::Colorizer::new(crate::color::resolve_havecolor(None));
    let msg = format!("{filename} {} ;-) ...", names.join(" "));
    let columns = std::env::var("COLUMNS")
        .ok()
        .and_then(|c| c.parse::<usize>().ok())
        .filter(|c| *c > 0)
        .unwrap_or(80);
    let pad = columns.saturating_sub(msg.len() + 3 + 7);
    format!(
        "{}{msg}{}{}{}{}\n",
        color.c("INFORM", " * "),
        " ".repeat(pad),
        color.c("BRACKET", "[ "),
        color.c("GOOD", "ok"),
        color.c("BRACKET", " ]"),
    )
}

/// What `fetch(..., listonly=1)` prints for `src_uri`: per file, in `SRC_URI` order, the candidate URIs (mirrors
/// laid out per their `layout.conf`, which is the one thing fetched), without downloading
/// or verifying anything. `all_uri` lists every file whatever the USE set
/// (`--fetch-all-uri`). A file already in `DISTDIR` is listed too.
// Portage: lib/portage/package/ebuild/fetch.py, fetch (listonly)
pub fn list_src_uri(
    pkg_dir: &Path,
    src_uri: &str,
    all_uri: bool,
    options: &FetchOptions,
) -> Result<Vec<Vec<String>>, String> {
    let manifest = parse_manifest(&pkg_dir.join("Manifest")).unwrap_or_default();
    let entries = flatten_src_uri(src_uri, |negated, flag| {
        all_uri || options.use_flags.contains(flag) != negated
    })
    .map_err(|e| format!("{}: {e}", pkg_dir.display()))?;
    let thirdpartymirrors = crate::ebuild_phases::repo_root_for(pkg_dir)
        .map(|repo_root| parse_thirdpartymirrors(&repo_root.join("profiles/thirdpartymirrors")))
        .transpose()?
        .unwrap_or_default();
    let custommirrors = parse_thirdpartymirrors(&options.config_root.join("etc/portage/mirrors"))
        .unwrap_or_default();
    let no_digests = std::collections::HashMap::new();
    let cache_path =
        distdir_writable(&options.distdir).then(|| options.distdir.join(".mirror-cache.json"));
    let now = options.mirror_cache_now.unwrap_or_else(|| {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0.0, |d| d.as_secs_f64())
    });
    let mut listed = Vec::new();
    for (_, group) in group_by_filename(&entries) {
        let entry = group[0];
        let hashes = manifest
            .get(&entry.filename)
            .map_or(&no_digests, |digests| &digests.hashes);
        let mut seen = std::collections::HashSet::new();
        let mut uris = Vec::new();
        for candidate in assemble_candidates(&group, &custommirrors, &thirdpartymirrors, options) {
            let uri = match candidate {
                Candidate::Uri(uri) => uri,
                Candidate::Mirror(root) => mirror_url(MirrorUrlArgs {
                    mirror: &root,
                    filename: &entry.filename,
                    digests: hashes,
                    distdir: &options.distdir,
                    cache_path: cache_path.as_deref(),
                    now,
                    run_as: options.userfetch.as_ref(),
                }),
            };
            if seen.insert(uri.clone()) {
                uris.push(uri);
            }
        }
        listed.push(uris);
    }
    Ok(listed)
}

#[cfg(test)]
mod tests;
