//! Binary-package building: `ebuild <file> package` runs the `install` chain,
//! then `bin/misc-functions.sh __dyn_package` to produce a genuine
//! `${PKGDIR}/${CATEGORY}/${PF}.tbz2` (xpak) or `.gpkg.tar` (gpkg), plus a
//! `<PKGDIR>/Packages` index entry so the package is immediately visible
//! to `emerge --pretend --usepkg`.
//!
//! Scope cuts a caller must know: `BINPKG_FORMAT` accepts only `gpkg` (the
//! default) and `xpak`; `USE` in the index entry is empty for standalone
//! builds (no resolved graph reaches this deep); `SLOT`/`KEYWORDS`/deps in
//! the index entry come from the repo's `metadata/md5-cache` when the ebuild
//! is inside a repo checkout, else empty; no `packdebug`/`splitdebug` or RPM
//! handling. Details in notes.
// Portage: doebuild.py, __dyn_package; bintree.py, EbuildBinpkg

use crate::binpkg;
use crate::ebuild_merge;
use crate::ebuild_phases;
use std::collections::{BTreeSet, HashMap};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Whether `command` is the package-building command this module implements
/// (`ebuild.rs` checks this alongside the phase/merge/unmerge routers).
pub fn is_package_command(command: &str) -> bool {
    command == "package"
}

/// Options for `run_package`, bundled into a struct rather than more
/// positional parameters. `pkgdir` is chain-resolved at the construction
/// sites (calling env over `make.conf`/profile/`make.globals`); `Default`
/// matches `make.globals`' `PKGDIR="/var/cache/binpkgs"`.
#[derive(Clone)]
pub struct PackageOptions {
    pub debug: bool,
    pub pkgdir: PathBuf,
    pub distdir: PathBuf,
    pub shell: ebuild_phases::ShellBackend,
    /// `BINPKG_COMPRESS` (default `"zstd"`); see `resolve_compression_command`.
    pub binpkg_compress: String,
    /// `BINPKG_COMPRESS_FLAGS_<NAME>` (per-compressor override) if set, else
    /// `BINPKG_COMPRESS_FLAGS` -- already resolved to the single value to use
    /// at the CLI boundary. Default is empty.
    pub binpkg_compress_flags: String,
    /// `PORTAGE_BZIP2_COMMAND` (default `"bzip2"`); only substituted when
    /// `binpkg_compress == "bzip2"`.
    pub portage_bzip2_command: String,
    /// `BINPKG_FORMAT` (default `"gpkg"`; `"xpak"` is the only other accepted
    /// value -- anything else is `Err("Unknown BINPKG_FORMAT ...")`).
    pub binpkg_format: String,
    /// `PORTAGE_CONFIGROOT` (mirrors `ebuild_merge::MergeOptions::config_root`).
    pub config_root: PathBuf,
    /// `FEATURES=buildpkg-live`: whether a `PROPERTIES=live` build also gets
    /// packaged when `buildpkg` is on. Default `true`; consulted by
    /// `emerge_build::entry_buildpkg_wanted`, not by this module itself.
    pub buildpkg_live: bool,
    /// `FEATURES=binpkg-multi-instance`: the multi-instance binpkg layout
    /// (`<pkgdir>/<cat>/<pn>/<pf>-<build_id>.<suffix>`, suffix `xpak` for
    /// xpak, `gpkg.tar` for gpkg). Follows the resolved `FEATURES` on
    /// every path (on wherever `make.globals` is read); the flat layout
    /// stays only where no config resolves. Both formats build
    /// identical archive bytes; only the path convention differs.
    pub binpkg_multi_instance: bool,
    /// `FEATURES=binpkg-signing`: the `__dyn_package` helper signs the gpkg
    /// members (detached `.sig` sidecars) and clear-signs the `Manifest`.
    /// Inert unless `binpkg_format == "gpkg"` (xpak has no signature mechanism).
    pub binpkg_signing: bool,
    /// `BINPKG_GPG_SIGNING_BASE_COMMAND`. Only exported to the helper when
    /// non-empty; empty means "not set", falling back to the helper's own
    /// default exactly as an unset `make.conf` would.
    pub binpkg_gpg_signing_base_command: String,
    /// `BINPKG_GPG_SIGNING_DIGEST` (default `"SHA512"`).
    pub binpkg_gpg_signing_digest: String,
    /// `BINPKG_GPG_SIGNING_GPG_HOME` (unset by default; `run_package` refuses
    /// to build with `binpkg-signing` when this or the key below is unset:
    /// `!!! {var} is not set`).
    pub binpkg_gpg_signing_gpg_home: String,
    /// `BINPKG_GPG_SIGNING_KEY` (likewise unset by default, same pre-check).
    pub binpkg_gpg_signing_key: String,
    /// The `<pkgdir>/Packages` header key set, resolved from the run's own
    /// config (`None` on the config-less standalone path, which keeps the
    /// minimal `TIMESTAMP`/`VERSION` header). `parent` serves the
    /// `--buildpkg` inject, `child` the `quickpkg` re-fold.
    // Portage: dbapi/bintree.py, _update_pkgindex_header
    pub pkgindex_header: Option<portage_profile::PkgIndexHeader>,
}

impl Default for PackageOptions {
    fn default() -> Self {
        Self {
            debug: false,
            pkgdir: PathBuf::from("/var/cache/binpkgs"),
            distdir: PathBuf::from("/var/cache/distfiles"),
            shell: ebuild_phases::ShellBackend::default(),
            binpkg_compress: "zstd".to_string(),
            binpkg_compress_flags: String::new(),
            portage_bzip2_command: "bzip2".to_string(),
            binpkg_format: "gpkg".to_string(),
            config_root: PathBuf::from("/dev/null/no-config-root-configured"),
            buildpkg_live: true,
            binpkg_multi_instance: false,
            binpkg_signing: false,
            binpkg_gpg_signing_base_command: String::new(),
            binpkg_gpg_signing_digest: String::new(),
            binpkg_gpg_signing_gpg_home: String::new(),
            binpkg_gpg_signing_key: String::new(),
            pkgindex_header: None,
        }
    }
}

impl PackageOptions {
    /// Re-derives the binpkg-affecting `FEATURES` tokens from a resolved,
    /// already-folded `FEATURES` list by plain presence (a negated token has
    /// already been folded away, so presence alone is correct). The layout
    /// bit `binpkg_multi_instance` is deliberately not re-derived: the binpkg
    /// layout is run-wide-only, so it keeps its construction value.
    /// Config scalars are untouched.
    pub fn set_resolved_features(&mut self, features: &str) {
        let has = |token: &str| features.split_whitespace().any(|t| t == token);
        self.buildpkg_live = has("buildpkg-live");
        self.binpkg_signing = has("binpkg-signing");
    }
}

/// The `"compress"` half of Portage's `_compressors` table (this module only
/// ever builds a binpkg, never installs from one). `{JOBS}` is substituted
/// before `${...}` placeholders by `resolve_compression_command`.
// Portage: lib/portage/util/compression_probe.py
pub(crate) fn compress_template(name: &str) -> Option<&'static str> {
    Some(match name {
        "bzip2" => "${PORTAGE_BZIP2_COMMAND} ${BINPKG_COMPRESS_FLAGS}",
        "gzip" => "gzip ${BINPKG_COMPRESS_FLAGS}",
        "lz4" => "lz4 ${BINPKG_COMPRESS_FLAGS}",
        "lzip" => "lzip ${BINPKG_COMPRESS_FLAGS}",
        "lzop" => "lzop ${BINPKG_COMPRESS_FLAGS}",
        "xz" => "xz -T{JOBS} --memlimit-compress=50% -q ${BINPKG_COMPRESS_FLAGS}",
        "zstd" => "zstd -T{JOBS} ${BINPKG_COMPRESS_FLAGS}",
        _ => return None,
    })
}

/// The first `PATH` entry containing an executable file named `name`.
// Portage: lib/portage/process.py, find_binary
pub(crate) fn find_binary(name: &str) -> bool {
    let Some(path) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path).any(|dir| {
        std::fs::metadata(dir.join(name))
            .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
    })
}

/// Resolves `PORTAGE_COMPRESSION_COMMAND`: looks up `binpkg_compress` in the
/// compressor table, substitutes `{JOBS}` (host CPU count) and
/// `${PORTAGE_BZIP2_COMMAND}`/`${BINPKG_COMPRESS_FLAGS}` (plain `${VAR}`
/// substitution, not full shell expansion), whitespace-splits, and confirms
/// the binary is on `PATH`.
///
/// Returns `None` -- omitting the variable from the exported environment --
/// for an unknown compressor or a missing binary, matching Portage exactly.
/// Portage: doebuild.py
fn resolve_compression_command(
    binpkg_compress: &str,
    binpkg_compress_flags: &str,
    portage_bzip2_command: &str,
) -> Option<String> {
    resolve_compression_command_jobs(
        binpkg_compress,
        binpkg_compress_flags,
        portage_bzip2_command,
        &makeopts_to_job_count(""),
    )
}

/// The digits after the *last* `j` (or `--jobs=<whitespace>`) followed by
/// optional whitespace and a number, else the CPU count. Returned as text.
// Portage: util/cpuinfo.py, makeopts_to_job_count
pub(crate) fn makeopts_to_job_count(makeopts: &str) -> String {
    let cpu_count = || {
        std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1)
            .to_string()
    };
    let bytes = makeopts.as_bytes();
    let digits_after = |mut i: usize| -> Option<String> {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        (i > start).then(|| makeopts[start..i].to_string())
    };
    for i in (0..bytes.len()).rev() {
        let hit = if bytes[i] == b'j' {
            digits_after(i + 1)
        } else if makeopts[i..].starts_with("--jobs=")
            && bytes.get(i + 7).is_some_and(|b| b.is_ascii_whitespace())
        {
            digits_after(i + 8)
        } else {
            None
        };
        if let Some(jobs) = hit {
            return jobs;
        }
    }
    cpu_count()
}

/// `PORTAGE_COMPRESSION_COMMAND` from the resolved config (`lookup`: calling
/// env over `make.conf`/profile/`make.globals`): `BINPKG_COMPRESS` (default
/// `bzip2`; empty = `cat`), the `BINPKG_COMPRESS_FLAGS_<NAME>` override over
/// `BINPKG_COMPRESS_FLAGS`, `{JOBS}` from `MAKEOPTS`. `None` for an unknown
/// compressor or a missing binary, like Portage (left unset).
// Portage: doebuild.py, doebuild_environment
pub fn phase_compression_command(lookup: impl Fn(&str) -> Option<String>) -> Option<String> {
    let name = lookup("BINPKG_COMPRESS").unwrap_or_else(|| "bzip2".to_string());
    if name.is_empty() {
        return Some("cat".to_string());
    }
    let flags = lookup(&format!("BINPKG_COMPRESS_FLAGS_{}", name.to_uppercase()))
        .or_else(|| lookup("BINPKG_COMPRESS_FLAGS"))
        .unwrap_or_default();
    let bzip2 = lookup("PORTAGE_BZIP2_COMMAND").unwrap_or_else(|| "bzip2".to_string());
    let makeopts = lookup("MAKEOPTS").unwrap_or_else(|| "1".to_string());
    resolve_compression_command_jobs(&name, &flags, &bzip2, &makeopts_to_job_count(&makeopts))
}

/// `BINPKG_FORMAT` from the resolved config (`lookup`: calling env over
/// `make.conf`/profile/`make.globals`): the chain value when set anywhere,
/// else the default `"gpkg"`. An empty value stays an `Unknown BINPKG_FORMAT`
/// error downstream, never a fallback.
pub fn resolve_binpkg_format(lookup: impl Fn(&str) -> Option<String>) -> String {
    // An empty value stays an `Unknown BINPKG_FORMAT` error downstream:
    // a `make.conf` assignment overrides `make.globals` with `""` and
    // `__dyn_package` then dies the same way.
    lookup("BINPKG_FORMAT").unwrap_or_else(|| PackageOptions::default().binpkg_format.clone())
}

/// `PKGDIR` from the resolved config: the chain value when set anywhere, else
/// the default `/var/cache/binpkgs`. An empty value falls back (Portage has
/// no `PKGDIR`-empty die; an empty pkgdir only ever yields broken paths).
pub fn resolve_pkgdir(lookup: impl Fn(&str) -> Option<String>) -> std::path::PathBuf {
    lookup("PKGDIR")
        .filter(|v| !v.is_empty())
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| PackageOptions::default().pkgdir.clone())
}

/// `BINPKG_COMPRESS` from the resolved config: the chain value when set
/// anywhere, else the default `"zstd"`. The caller picks the lookup per
/// format: the full chain for `xpak`, the files-only chain (no calling env)
/// for `gpkg`. An empty value is honored verbatim (disables compression);
/// only an *unset* chain falls back.
pub fn resolve_binpkg_compress(lookup: impl Fn(&str) -> Option<String>) -> String {
    lookup("BINPKG_COMPRESS").unwrap_or_else(|| PackageOptions::default().binpkg_compress.clone())
}

/// `BINPKG_COMPRESS_FLAGS_<NAME>` (per-compressor override) if set, else
/// `BINPKG_COMPRESS_FLAGS`, over the caller's `lookup` (full chain for
/// `xpak`, files-only for `gpkg`, as above). Default is empty.
pub fn resolve_binpkg_compress_flags(
    lookup: impl Fn(&str) -> Option<String>,
    binpkg_compress: &str,
) -> String {
    lookup(&format!(
        "BINPKG_COMPRESS_FLAGS_{}",
        binpkg_compress.to_uppercase()
    ))
    .or_else(|| lookup("BINPKG_COMPRESS_FLAGS"))
    .unwrap_or_default()
}

/// `PORTAGE_BZIP2_COMMAND` from the resolved config: the chain value when set
/// anywhere, else the default `"bzip2"`. Unlike the compression pair, the
/// calling env wins for both formats. Only substituted when
/// `binpkg_compress == "bzip2"`.
pub fn resolve_portage_bzip2_command(lookup: impl Fn(&str) -> Option<String>) -> String {
    lookup("PORTAGE_BZIP2_COMMAND")
        .unwrap_or_else(|| PackageOptions::default().portage_bzip2_command.clone())
}

/// Arguments of [`compression_command_argv`].
pub(crate) struct CompressionArgvArgs<'a> {
    pub compression: &'a str,
    pub flags: &'a str,
    pub bzip2_command: &'a str,
    pub jobs: &'a str,
}

/// The compressor `argv` for one `BINPKG_COMPRESS` name: the shared
/// template with `{JOBS}` and the `${...}` halves substituted, split
/// and filtered, refusing an unknown compressor or a missing binary.
/// Both the build path and the global-updates rewrite resolve through
/// here, so a rewritten gpkg compresses exactly like a fresh build.
///
/// Returns `Err` with Portage's `InvalidCompressionMethod` /
/// `CompressorNotFound` text, like `_get_binary_cmd`.
// Portage: lib/portage/gpkg.py, _get_binary_cmd
pub(crate) fn compression_command_argv(
    args: CompressionArgvArgs<'_>,
) -> Result<Vec<String>, String> {
    let CompressionArgvArgs {
        compression,
        flags,
        bzip2_command,
        jobs,
    } = args;
    let Some(template) = compress_template(compression) else {
        return Err(format!(
            "portage.exception.InvalidCompressionMethod: {compression}"
        ));
    };
    let expanded = template
        .replace("{JOBS}", jobs)
        .replace("${PORTAGE_BZIP2_COMMAND}", bzip2_command)
        .replace("${BINPKG_COMPRESS_FLAGS}", flags);
    let argv: Vec<String> = expanded.split_whitespace().map(str::to_string).collect();
    let Some(binary) = argv.first() else {
        return Err(format!(
            "portage.exception.CompressorNotFound: {compression}"
        ));
    };
    if !find_binary(binary) {
        return Err(format!("portage.exception.CompressorNotFound: {binary}"));
    }
    Ok(argv)
}

fn resolve_compression_command_jobs(
    binpkg_compress: &str,
    binpkg_compress_flags: &str,
    portage_bzip2_command: &str,
    jobs: &str,
) -> Option<String> {
    compression_command_argv(CompressionArgvArgs {
        compression: binpkg_compress,
        flags: binpkg_compress_flags,
        bzip2_command: portage_bzip2_command,
        jobs,
    })
    .ok()
    .map(|argv| argv.join(" "))
}

/// Re-derives `PORTAGE_COMPRESSION_COMMAND` from an entry's already-layered
/// build env, replacing the run-wide pair in place. Portage computes the
/// command from the package's own settings, so a per-package
/// `BINPKG_COMPRESS=gzip` reaches the xpak tar pipe even when the run-wide
/// value differs -- but the gpkg helper reads the global settings, so a
/// per-entry value must never reach it.
///
/// The lookup is last-wins over the layered pairs, then the calling env, then
/// the resolved config's own file chain. An unmatched entry re-derives the
/// run-wide command byte-identically. A recompute of `None` (unknown
/// per-entry codec) removes the pair, matching Portage leaving the key unset.
/// `config` is `None` on the config-less paths.
pub(crate) fn refresh_entry_compression_command(
    build_env: &mut Vec<(String, String)>,
    config: Option<&portage_profile::Config>,
) {
    let lookup = |key: &str| {
        build_env
            .iter()
            .rev()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.clone())
            .or_else(|| portage_profile::config_env_var(key))
            .or_else(|| config.and_then(|c| c.other_vars.get(key).cloned()))
    };
    let recomputed = phase_compression_command(lookup);
    if let Some(pos) = build_env
        .iter()
        .rposition(|(k, _)| k == "PORTAGE_COMPRESSION_COMMAND")
    {
        match recomputed {
            Some(cmd) => build_env[pos].1 = cmd,
            None => {
                build_env.remove(pos);
            }
        }
    } else if let Some(cmd) = recomputed {
        build_env.push(("PORTAGE_COMPRESSION_COMMAND".to_string(), cmd));
    }
}

fn now_unix_time() -> Result<u64, String> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .map_err(|e| format!("system clock before epoch: {e}"))
}

/// The `<pkgdir>/Packages` header block. Portage discards a header-less index
/// wholesale (`_pkgindex_version_supported`), so the `VERSION` stamp is what
/// makes portuale-built archives visible to it; `PACKAGES`/fingerprint fields
/// stay omitted (Portage only consumes them when it rewrites the index itself).
/// A resolved header snapshot replaces this with the full settings-derived
/// key set (see `write_packages_index_entry`).
// Portage: bintree.py, _load_pkgindex
fn packages_index_header(now: u64) -> String {
    format!("TIMESTAMP: {now}\nVERSION: 0\n")
}

pub(crate) fn format_packages_entry(fields: &[(&str, &str)]) -> String {
    let mut block = String::new();
    for (key, value) in fields {
        if !value.is_empty() {
            block.push_str(&format!("{key}: {value}\n"));
        }
    }
    block
}

/// Portage's `PackageIndex.write` drops a stanza value equal to its default
/// for that key; only `SLOT: "0"` and `EAPI: "0"` can reach a stanza non-empty
/// (every other default is `""`, already skipped), so those two are the whole
/// rule. Only the exact `"0"` is default.
// Portage: getbinpkg.py, PackageIndex.write; bintree.py, _pkgindex_default_pkg_data
pub(crate) fn omit_stanza_default<'a>(key: &'a str, value: &'a str) -> &'a str {
    match (key, value) {
        ("SLOT", "0") | ("EAPI", "0") => "",
        _ => value,
    }
}

/// Portage's `PackageIndex.write` key order: the internal names sorted, with
/// the translated pair landing last as `MTIME` before `REPO`. Sorting by this
/// internal-name mapping is byte-identical to Portage's order for every key
/// either stanza writer emits. Both writers route through here.
// Portage: getbinpkg.py, PackageIndex.write
pub(crate) fn sort_stanza_fields_for_write(fields: &mut [(&str, &str)]) {
    fn internal(key: &str) -> &str {
        match key {
            "MTIME" => "_mtime_",
            "REPO" => "repository",
            _ => key,
        }
    }
    fields.sort_by(|a, b| internal(a.0).cmp(internal(b.0)));
}

/// One freshly built binary package's `<pkgdir>/Packages` stanza fields, in
/// Portage's `keys.sort()` order (the translated `MTIME`/`REPO` land last).
/// Default-valued and empty values are omitted, like Portage's write path.
/// `REPO_REVISIONS` has no default entry, so only the falsy guard applies.
// Portage: bintree.py, _pkgindex_entry
struct BuiltBinpkgStanza<'a> {
    bdepend: &'a str,
    build_id: &'a str,
    build_time: &'a str,
    cpv: &'a str,
    defined_phases: &'a str,
    depend: &'a str,
    eapi: &'a str,
    idepend: &'a str,
    iuse: &'a str,
    keywords: &'a str,
    license: &'a str,
    masked_use: &'a str,
    md5: &'a str,
    blake2b: &'a str,
    path: &'a str,
    pdepend: &'a str,
    properties: &'a str,
    provides: &'a str,
    rdepend: &'a str,
    repo_revisions: &'a str,
    requires: &'a str,
    restrict: &'a str,
    sha1: &'a str,
    sha512: &'a str,
    size: &'a str,
    slot: &'a str,
    use_flags: &'a str,
    user_patches: &'a str,
    mtime: &'a str,
    repository: &'a str,
}

fn built_binpkg_stanza_fields<'a>(
    stanza: &'a BuiltBinpkgStanza<'a>,
) -> Vec<(&'static str, &'a str)> {
    // Hand-sorted into Portage's `keys.sort()` order; the sort call below is a
    // no-op guard so a future field lands ordered too.
    let mut fields = vec![
        ("BDEPEND", stanza.bdepend),
        ("BLAKE2B", stanza.blake2b),
        ("BUILD_ID", stanza.build_id),
        ("BUILD_TIME", stanza.build_time),
        ("CPV", stanza.cpv),
        ("DEFINED_PHASES", stanza.defined_phases),
        ("DEPEND", stanza.depend),
        ("EAPI", omit_stanza_default("EAPI", stanza.eapi)),
        ("IDEPEND", stanza.idepend),
        ("IUSE", stanza.iuse),
        ("KEYWORDS", stanza.keywords),
        ("LICENSE", stanza.license),
        ("MASKED_USE", stanza.masked_use),
        ("MD5", stanza.md5),
        ("PATH", stanza.path),
        ("PDEPEND", stanza.pdepend),
        ("PROPERTIES", stanza.properties),
        ("PROVIDES", stanza.provides),
        ("RDEPEND", stanza.rdepend),
        ("REPO_REVISIONS", stanza.repo_revisions),
        ("REQUIRES", stanza.requires),
        ("RESTRICT", stanza.restrict),
        ("SHA1", stanza.sha1),
        ("SHA512", stanza.sha512),
        ("SIZE", stanza.size),
        ("SLOT", omit_stanza_default("SLOT", stanza.slot)),
        ("USE", stanza.use_flags),
        ("USER_PATCHES", stanza.user_patches),
        ("MTIME", stanza.mtime),
        ("REPO", stanza.repository),
    ];
    sort_stanza_fields_for_write(&mut fields);
    fields
}

/// Writes (creating the file and its header if necessary) or replaces `cpv`'s
/// entry in `<pkgdir>/Packages`. A pre-existing entry for the same `cpv` (a
/// rebuild) is replaced in place, not duplicated; every other entry is
/// preserved verbatim.
///
/// `header` is the resolved snapshot for this write's mode (`parent` for a
/// `--buildpkg` inject, `child` for a `quickpkg`): the stored header's keys
/// are refreshed from it, `TIMESTAMP`/`PACKAGES`/`VERSION` rewritten, and
/// the block emitted sorted, like Portage's `PackageIndex.write`. `None`
/// (the config-less standalone path) keeps the legacy minimal header and
/// preserves a stored one verbatim.
///
/// Like Portage's `bintree.inject`, the `Packages` lock is the
/// `wantnewlockfile` shape, so the `.Packages.portage_lockfile` sibling is
/// removed on release. A `Packages.gz` copy (same bytes, gzip level 9, no
/// original-filename field, header mtime = the index `TIMESTAMP`) is written
/// when `compress-index` is in the snapshot's resolved `FEATURES`, and any
/// stale copy is removed when it is not; `None` leaves it alone (no resolved
/// features to judge by).
///
/// The whole read-modify-write runs under that lock, so a concurrent write
/// to the same `Packages` file cannot interleave.
// Portage: bintree.py, bintree.inject/_pkgindex_write;
//   locks.py, lockfile/unlockfile; getbinpkg.py, PackageIndex.write
pub(crate) fn write_packages_index_entry(
    pkgdir: &Path,
    cpv: &str,
    fields: &[(&str, &str)],
    header: Option<&portage_profile::HeaderSnapshot>,
) -> Result<(), String> {
    let path = pkgdir.join("Packages");
    let now = now_unix_time()?;

    // Makedirs first, then the lock: the lock file is a sibling of `Packages`,
    // so its parent dir must exist first (Portage's order).
    std::fs::create_dir_all(pkgdir).map_err(|e| format!("{}: {e}", pkgdir.display()))?;
    let _lock = crate::portage_lock::PortageLockfile::acquire_new_lockfile(&path)?;

    let (stored_header, mut blocks) = read_packages_blocks(&path)?;
    // Header is always blocks[0]; dedup like Portage's `_inject_file`: by
    // `PATH` when this entry carries one (a different `PATH` is a genuinely
    // different file and survives), else by `CPV` alone.
    let path_value = fields
        .iter()
        .find(|(k, _)| *k == "PATH")
        .map(|(_, v)| *v)
        .unwrap_or("");
    if path_value.is_empty() {
        blocks.retain(|b| !b.lines().any(|l| l == format!("CPV: {cpv}")));
    } else {
        blocks.retain(|b| !b.lines().any(|l| l == format!("PATH: {path_value}")));
    }
    blocks.push(format_packages_entry(fields).trim().to_string());

    write_packages_blocks(WritePackagesBlocksArgs {
        pkgdir,
        blocks,
        stored_header: &stored_header,
        header,
        now,
    })
    // `_lock` drops here, releasing the flock and unlinking the lock file.
}

/// Split a `Packages` file's text into its stored header block (empty when
/// absent) and its entry blocks, each trimmed of outer blank lines. Bytes
/// that are not UTF-8 are replaced: they must not cost the other entries.
///
/// # Errors
/// The file exists and cannot be read. The caller writes back what it gets,
/// so an empty answer would drop every entry.
fn read_packages_blocks(path: &Path) -> Result<(String, Vec<String>), String> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    let mut blocks: Vec<String> = String::from_utf8_lossy(&bytes)
        .split("\n\n")
        .map(str::trim)
        .filter(|block| !block.is_empty())
        .map(str::to_string)
        .collect();
    let stored_header = if blocks.is_empty() {
        String::new()
    } else {
        blocks.remove(0)
    };
    Ok((stored_header, blocks))
}

/// Arguments of [`write_packages_blocks`]. Callers hold the `Packages` lock.
struct WritePackagesBlocksArgs<'a> {
    pkgdir: &'a Path,
    blocks: Vec<String>,
    stored_header: &'a str,
    header: Option<&'a portage_profile::HeaderSnapshot>,
    now: u64,
}

/// Arguments of [`packages_header_text`].
struct PackagesHeaderArgs<'a> {
    stored_header: &'a str,
    header: Option<&'a portage_profile::HeaderSnapshot>,
    count: usize,
    now: u64,
}

/// The header block of `Packages`: stored keys refreshed from `header`
/// (or preserved verbatim when `header` is `None` and a header exists), with
/// `TIMESTAMP`, `PACKAGES` and `VERSION` set.
// Portage: bintree.py, _update_pkgindex_header
fn packages_header_text(args: PackagesHeaderArgs<'_>) -> String {
    let PackagesHeaderArgs {
        stored_header,
        header,
        count,
        now,
    } = args;
    match header {
        Some(snapshot) => {
            let mut kept: std::collections::BTreeMap<String, String> = stored_header
                .lines()
                .filter_map(|l| l.split_once(": "))
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect();
            for (key, value) in snapshot {
                match value {
                    Some(v) => {
                        kept.insert(key.clone(), v.clone());
                    }
                    None => {
                        kept.remove(key);
                    }
                }
            }
            kept.insert("TIMESTAMP".to_string(), now.to_string());
            kept.insert("PACKAGES".to_string(), count.to_string());
            kept.insert("VERSION".to_string(), "0".to_string());
            kept.into_iter()
                .filter(|(_, v)| !v.is_empty())
                .map(|(k, v)| format!("{k}: {v}"))
                .collect::<Vec<_>>()
                .join("\n")
        }
        None => {
            if stored_header.is_empty() {
                packages_index_header(now).trim().to_string()
            } else {
                stored_header.to_string()
            }
        }
    }
}

/// Write entry `blocks` under `header` to `<pkgdir>/Packages` and maintain
/// `Packages.gz` according to `header` (`None` leaves any `Packages.gz` alone).
// Portage: getbinpkg.py, PackageIndex.write; bintree.py, _pkgindex_write
fn write_packages_blocks(args: WritePackagesBlocksArgs<'_>) -> Result<(), String> {
    let WritePackagesBlocksArgs {
        pkgdir,
        blocks,
        stored_header,
        header,
        now,
    } = args;
    let mut text = packages_header_text(PackagesHeaderArgs {
        stored_header,
        header,
        count: blocks.len(),
        now,
    });
    for block in blocks {
        text.push_str("\n\n");
        text.push_str(&block);
    }
    // Every block (header and entries alike) ends with its own blank line,
    // like Portage's `_writepkgindex`, so the file ends with one too.
    // Portage: getbinpkg.py, PackageIndex._writepkgindex
    text.push_str("\n\n");

    let path = pkgdir.join("Packages");
    std::fs::write(&path, &text).map_err(|e| format!("{}: {e}", path.display()))?;
    portage_util::perms::inherit(&path, pkgdir);
    sync_packages_gz(SyncPackagesGzArgs {
        pkgdir,
        contents: text.as_bytes(),
        header,
        now,
    })
}

/// Arguments of [`sync_packages_gz`].
struct SyncPackagesGzArgs<'a> {
    pkgdir: &'a Path,
    contents: &'a [u8],
    header: Option<&'a portage_profile::HeaderSnapshot>,
    now: u64,
}

/// Portage's `_pkgindex_write` gzip half. The snapshot's `FEATURES` is
/// the resolved fold (`make.globals` carries `compress-index` by
/// default), so a config-less (`None`) write has nothing to judge by
/// and leaves any existing copy alone.
// Portage: bintree.py, _pkgindex_write
fn sync_packages_gz(args: SyncPackagesGzArgs<'_>) -> Result<(), String> {
    let SyncPackagesGzArgs {
        pkgdir,
        contents,
        header,
        now,
    } = args;
    let compress_index = header
        .and_then(|snapshot| {
            snapshot
                .iter()
                .find(|(key, _)| key == "FEATURES")
                .and_then(|(_, value)| value.as_ref())
        })
        .is_some_and(|features| features.split_whitespace().any(|t| t == "compress-index"));
    if compress_index {
        // The header just written carries `TIMESTAMP: {now}` (inserted
        // above), which is the mtime Portage stamps into the gzip header.
        write_packages_gz(pkgdir, contents, now)?;
    } else if header.is_some() {
        let gz_path = pkgdir.join("Packages.gz");
        match std::fs::remove_file(&gz_path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("{}: {e}", gz_path.display())),
        }
    }
    Ok(())
}

/// Arguments of [`remove_packages_index_path`].
pub(crate) struct RemovePackagesIndexPathArgs<'a> {
    pub(crate) pkgdir: &'a Path,
    pub(crate) rel_path: &'a str,
    pub(crate) header: Option<&'a portage_profile::HeaderSnapshot>,
}

/// Remove every `<pkgdir>/Packages` stanza whose `PATH` is `rel_path`, under
/// the `Packages` lock. When no stanza matches, `Packages` and `Packages.gz`
/// are left untouched.
pub(crate) fn remove_packages_index_path(
    args: RemovePackagesIndexPathArgs<'_>,
) -> Result<(), String> {
    let RemovePackagesIndexPathArgs {
        pkgdir,
        rel_path,
        header,
    } = args;
    let path = pkgdir.join("Packages");
    if !path.is_file() {
        return Ok(());
    }
    let _lock = crate::portage_lock::PortageLockfile::acquire_new_lockfile(&path)?;
    let (stored_header, mut blocks) = read_packages_blocks(&path)?;
    let before = blocks.len();
    let want = format!("PATH: {rel_path}");
    blocks.retain(|b| !b.lines().any(|l| l == want));
    if blocks.len() == before {
        return Ok(());
    }
    write_packages_blocks(WritePackagesBlocksArgs {
        pkgdir,
        blocks,
        stored_header: &stored_header,
        header,
        now: now_unix_time()?,
    })
}

/// Arguments of [`record_downloaded_binpkg_index`].
pub(crate) struct RecordDownloadedBinpkgIndexArgs<'a> {
    pub(crate) pkgdir: &'a Path,
    pub(crate) binpkg_path: &'a Path,
    pub(crate) cpv: &'a str,
    pub(crate) config: &'a portage_profile::Config,
}

/// Record a binpkg file downloaded into `$PKGDIR` in `<pkgdir>/Packages`:
/// replace any stanza with the same `PATH` and keep every other stanza. Size,
/// mtime and digests come from the file on disk; the rest of the metadata
/// comes from the archive itself.
// Portage: bintree.py, bintree.inject/_pkgindex_entry
pub(crate) fn record_downloaded_binpkg_index(
    args: RecordDownloadedBinpkgIndexArgs<'_>,
) -> Result<(), String> {
    let RecordDownloadedBinpkgIndexArgs {
        pkgdir,
        binpkg_path,
        cpv,
        config,
    } = args;
    let rel_path = binpkg_path
        .strip_prefix(pkgdir)
        .map_err(|e| format!("{}: {e}", binpkg_path.display()))?
        .to_string_lossy()
        .replace('\\', "/");
    let name = binpkg_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("");
    let meta = if name.ends_with(".gpkg.tar") {
        crate::binpkg::read_gpkg_metadata(binpkg_path)
    } else {
        crate::binpkg::read_xpak_metadata(binpkg_path)
    }
    .map_err(|e| e.to_string())?;
    let bytes =
        std::fs::read(binpkg_path).map_err(|e| format!("{}: {e}", binpkg_path.display()))?;
    let st =
        std::fs::metadata(binpkg_path).map_err(|e| format!("{}: {e}", binpkg_path.display()))?;
    let mtime = crate::binpkg::file_mtime(&st).to_string();
    let entry = downloaded_stanza_entry(DownloadedStanzaArgs {
        meta: &meta,
        cpv,
        rel_path: &rel_path,
        size: bytes.len(),
        mtime: &mtime,
        digests: &crate::binpkg::pkgindex_digests(&bytes),
    });
    let mut fields: Vec<(&str, &str)> = entry
        .iter()
        .map(|(k, v)| (k.as_str(), omit_stanza_default(k, v)))
        .collect();
    sort_stanza_fields_for_write(&mut fields);
    write_packages_index_entry(
        pkgdir,
        cpv,
        &fields,
        Some(&portage_profile::pkgindex_header(config).parent),
    )
}

/// Metadata keys of a `Packages` stanza taken from the archive itself.
// Portage: bintree.py, _aux_cache_keys and _init_aux_keys
const DOWNLOADED_STANZA_META_KEYS: &[&str] = &[
    "BDEPEND",
    "BUILD_TIME",
    "CHOST",
    "DEFINED_PHASES",
    "DEPEND",
    "EAPI",
    "IDEPEND",
    "IUSE",
    "KEYWORDS",
    "LICENSE",
    "MASKED_USE",
    "PDEPEND",
    "PROPERTIES",
    "PROVIDES",
    "RDEPEND",
    "REPO_REVISIONS",
    "REQUIRES",
    "RESTRICT",
    "SLOT",
    "USE",
    "USER_PATCHES",
];

/// Arguments of [`downloaded_stanza_entry`].
struct DownloadedStanzaArgs<'a> {
    meta: &'a std::collections::HashMap<String, String>,
    cpv: &'a str,
    rel_path: &'a str,
    size: usize,
    mtime: &'a str,
    digests: &'a [(&'static str, String)],
}

/// The `Packages` stanza map of a downloaded binpkg, with `MTIME` and `REPO`
/// already under their on-disk key names.
fn downloaded_stanza_entry(
    args: DownloadedStanzaArgs<'_>,
) -> std::collections::HashMap<String, String> {
    let DownloadedStanzaArgs {
        meta,
        cpv,
        rel_path,
        size,
        mtime,
        digests,
    } = args;
    let mut entry = std::collections::HashMap::new();
    for key in DOWNLOADED_STANZA_META_KEYS {
        if let Some(v) = meta.get(*key).filter(|v| !v.is_empty()) {
            entry.insert((*key).to_string(), v.clone());
        }
    }
    if let Some(repo) = meta
        .get("REPO")
        .or_else(|| meta.get("repository"))
        .filter(|v| !v.is_empty())
    {
        entry.insert("REPO".to_string(), repo.clone());
    }
    let embedded_id = meta.get("BUILD_ID").map_or("", String::as_str);
    let pf = cpv.split_once('/').map_or(cpv, |(_, pf)| pf);
    let build_id = stanza_build_id(StanzaBuildIdArgs {
        rel_path,
        pf,
        embedded: embedded_id,
    });
    if !build_id.is_empty() {
        entry.insert("BUILD_ID".to_string(), build_id);
    }
    entry.insert("CPV".to_string(), cpv.to_string());
    entry.insert("PATH".to_string(), rel_path.to_string());
    entry.insert("SIZE".to_string(), size.to_string());
    entry.insert("MTIME".to_string(), mtime.to_string());
    for (name, hex) in digests {
        entry.insert((*name).to_string(), hex.clone());
    }
    entry
}

/// Arguments of [`stanza_build_id`].
struct StanzaBuildIdArgs<'a> {
    rel_path: &'a str,
    pf: &'a str,
    embedded: &'a str,
}

/// `BUILD_ID` for a downloaded stanza: the numeric suffix of a multi-instance
/// `<cat>/<pn>/<pf>-<id>.<ext>` file name (matching portuale's local scan),
/// else the archive's own `BUILD_ID`.
fn stanza_build_id(args: StanzaBuildIdArgs<'_>) -> String {
    let StanzaBuildIdArgs {
        rel_path,
        pf,
        embedded,
    } = args;
    let path = Path::new(rel_path);
    let multi_instance = path
        .parent()
        .and_then(Path::parent)
        .is_some_and(|p| !p.as_os_str().is_empty());
    if multi_instance
        && let Some(name) = path.file_name().and_then(|n| n.to_str())
        && let Some(stem) = name
            .strip_suffix(".gpkg.tar")
            .or_else(|| name.strip_suffix(".xpak"))
        && let Some(rest) = stem.strip_prefix(pf)
        && let Some(id) = rest.strip_prefix('-')
        && !id.is_empty()
        && id.bytes().all(|b| b.is_ascii_digit())
    {
        return id.to_string();
    }
    embedded.to_string()
}

/// Portage's `_pkgindex_write` gzip half: the same bytes as `Packages`,
/// compressed at level 9 with no original-filename field and the header
/// mtime set to the index `TIMESTAMP`. Written through a same-directory
/// temp file renamed into place, like Portage's `atomic_ofstream`.
// Portage: bintree.py, _pkgindex_write
pub(crate) fn write_packages_gz(
    pkgdir: &Path,
    contents: &[u8],
    timestamp: u64,
) -> Result<(), String> {
    use std::io::Write as _;
    let gz_path = pkgdir.join("Packages.gz");
    let tmp_path = gz_path.with_extension(format!("gz.tmp{}", std::process::id()));
    let result = (|| {
        let file =
            std::fs::File::create(&tmp_path).map_err(|e| format!("{}: {e}", tmp_path.display()))?;
        let mut encoder = flate2::GzBuilder::new()
            .mtime(timestamp as u32)
            .write(file, flate2::Compression::new(9));
        encoder
            .write_all(contents)
            .map_err(|e| format!("{}: {e}", tmp_path.display()))?;
        encoder
            .finish()
            .map_err(|e| format!("{}: {e}", tmp_path.display()))?;
        if let Ok(old) = std::fs::metadata(&gz_path) {
            portage_util::perms::keep_from(&tmp_path, &old);
        }
        std::fs::rename(&tmp_path, &gz_path)
            .map_err(|e| format!("{} -> {}: {e}", tmp_path.display(), gz_path.display()))?;
        portage_util::perms::inherit(&gz_path, pkgdir);
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp_path);
    }
    result
}

/// With `FEATURES=binpkg-signing` on a gpkg build, the signing keyring and key
/// must be configured, else `!!! {var} is not set`. Checked by `run_package`
/// before the `install` chain and again by `package_after_install` for the
/// `FEATURES=buildpkg` side-effect path.
// Portage: _emerge/actions.py
fn require_signing_config(options: &PackageOptions) -> Result<(), String> {
    if options.binpkg_signing && options.binpkg_format == "gpkg" {
        for (var, value) in [
            (
                "BINPKG_GPG_SIGNING_GPG_HOME",
                options.binpkg_gpg_signing_gpg_home.as_str(),
            ),
            (
                "BINPKG_GPG_SIGNING_KEY",
                options.binpkg_gpg_signing_key.as_str(),
            ),
        ] {
            if value.is_empty() {
                return Err(format!("!!! {var} is not set"));
            }
        }
    }
    Ok(())
}

pub struct RunPackageArgs<'a> {
    pub ebuild_path: &'a Path,
    pub root: &'a Path,
    pub portage_tmpdir: &'a Path,
    pub options: &'a PackageOptions,
    pub build_env: &'a [(String, String)],
    pub use_flags: &'a str,
    /// Portage's scheduler-driven `--buildpkgonly` (`EbuildBuild`) goes
    /// through `EbuildExecuter`, so it skips the no-op source phases like a
    /// merge; a direct `ebuild <file> package` is manual `doebuild()` mode
    /// and runs every phase.
    /// Portage: _emerge/EbuildBuild.py, _emerge/EbuildExecuter.py
    pub skip_noop_src_phases: bool,
    /// The up-front `pkg_pretend` pass already ran it (scheduler /
    /// `--buildpkgonly` once threaded): start the chain at `setup`.
    /// Portage: _emerge/Scheduler.py, _run_pkg_pretend
    pub skip_pretend: bool,
}

/// Runs the `install` chain, then the packaging tail.
/// `build_env`: the resolved phase environment for the `install` chain
/// (`--buildpkgonly` passes the full env plus the entry's `USE`;
/// standalone passes `&[]`). `use_flags` is `Package.use.enabled`, written
/// to the index `USE` field; `""` for standalone.
// Portage: doebuild.py, actionmap_deps["package"] == ["install"]
pub fn run_package(args: RunPackageArgs<'_>) -> Result<i32, String> {
    let RunPackageArgs {
        ebuild_path,
        root,
        portage_tmpdir,
        options,
        build_env,
        use_flags,
        skip_noop_src_phases,
        skip_pretend,
    } = args;
    require_signing_config(options)?;
    let status = ebuild_phases::run_commands(ebuild_phases::RunCommandsArgs {
        ebuild_path,
        commands: &["install"],
        root,
        portage_tmpdir,
        distdir: &options.distdir,
        debug: options.debug,
        config_root: &options.config_root,
        shell: options.shell,
        // A direct `ebuild ... package` is foreground: Portage runs the
        // same `doebuild` install chain with its logging pipe.
        // Portage: doebuild.py, _spawn_phase
        log_file: ebuild_phases::PhaseLog::Foreground,
        build_env,
        // Scheduler-driven `--buildpkgonly` skips the no-op source phases
        // like a merge; a direct `ebuild <file> package`
        // runs every phase like `doebuild()`.
        skip_noop_src_phases,
        skip_pretend,
    })?;
    if status != 0 {
        return Ok(status);
    }
    // The per-entry multi-instance token comes from this run's own `build_env`,
    // falling back to the run-wide construction value for standalone runs.
    let per_entry_binpkg_multi_instance = build_env
        .iter()
        .rev()
        .find(|(k, _)| k == "FEATURES")
        .map(|(_, v)| v.split_whitespace().any(|t| t == "binpkg-multi-instance"))
        .unwrap_or(options.binpkg_multi_instance);
    package_after_install(PackageAfterInstallArgs {
        ebuild_path,
        root,
        portage_tmpdir,
        options,
        use_flags,
        per_entry_binpkg_multi_instance,
        captured_log: None,
    })
}

pub(crate) struct PackageAfterInstallArgs<'a> {
    pub(crate) ebuild_path: &'a Path,
    pub(crate) root: &'a Path,
    pub(crate) portage_tmpdir: &'a Path,
    pub(crate) options: &'a PackageOptions,
    pub(crate) use_flags: &'a str,
    pub(crate) per_entry_binpkg_multi_instance: bool,
    /// The build log of a captured (parallel) build; `None` tees to stdout.
    pub(crate) captured_log: Option<&'a Path>,
}

/// The packaging tail of `run_package`, also run as a side effect of a source
/// merge (`FEATURES=buildpkg` / `--buildpkg`, after `src_install`, before the
/// vdb merge). Assumes a populated `${D}` from a prior `install` chain.
/// `use_flags` is `Package.use.enabled` (space-joined enabled-only, the shape
/// an index `USE` field carries); `""` for standalone builds (no resolved
/// graph reaches that deep). `per_entry_binpkg_multi_instance` is the entry's
/// own resolved token: the layout stays run-wide while the `BUILD_ID` export
/// and index entry follow this gate. Run-wide single + per-entry token writes
/// no `BUILD_ID` anywhere here, where Portage writes index `None` and vdb
/// `-1`: a documented divergence, not mirrored.
// Portage: _emerge/EbuildBinpkg
pub(crate) fn package_after_install(args: PackageAfterInstallArgs<'_>) -> Result<i32, String> {
    let PackageAfterInstallArgs {
        ebuild_path,
        root,
        portage_tmpdir,
        options,
        use_flags,
        per_entry_binpkg_multi_instance,
        captured_log,
    } = args;
    // Repeated here so the `FEATURES=buildpkg` side-effect path through
    // `ebuild_merge::run_merge` hits the gate too.
    require_signing_config(options)?;
    let binpkg_extension = binpkg_extension(&options.binpkg_format)?;

    let env = ebuild_phases::compute_environment(ebuild_path, portage_tmpdir)?;

    let build_time = now_unix_time()?;
    let build_info_dir = env.build_info();
    std::fs::create_dir_all(&build_info_dir)
        .map_err(|e| format!("{}: {e}", build_info_dir.display()))?;
    std::fs::write(build_info_dir.join("BUILD_TIME"), build_time.to_string())
        .map_err(|e| format!("{}: {e}", build_info_dir.join("BUILD_TIME").display()))?;

    // Multi-instance layout (see `PackageOptions::binpkg_multi_instance`):
    // `<pkgdir>/<cat>/<pn>/<pf>-<build_id>.<suffix>`; the archive bytes are
    // the single-instance form either way.
    let multi_instance_suffix = multi_instance_binpkg_suffix(&options.binpkg_format)?;
    let build_id = options.binpkg_multi_instance.then(|| {
        allocate_binpkg_build_id(
            &options.pkgdir,
            &env.category,
            &env.split.pn,
            &env.split.pf,
            multi_instance_suffix,
        )
    });
    let binpkg_path = match build_id {
        Some(id) => options
            .pkgdir
            .join(&env.category)
            .join(&env.split.pn)
            .join(format!("{}-{id}.{multi_instance_suffix}", env.split.pf)),
        None => options
            .pkgdir
            .join(&env.category)
            .join(format!("{}.{binpkg_extension}", env.split.pf)),
    };
    if let Some(parent) = binpkg_path.parent() {
        portage_util::perms::create_dirs_inheriting(&options.pkgdir, parent)
            .map_err(|e| format!("{}: {e}", parent.display()))?;
    }

    // Temp-file-then-rename: `__dyn_package` writes a same-directory temp file,
    // renamed into place only after the phase exits success, so a mid-write
    // failure never leaves a corrupt archive at the final path.
    // Portage: _emerge/EbuildBinpkg
    let tmp_path = binpkg_path.with_extension(format!(
        "{}.tmp{}",
        binpkg_path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default(),
        std::process::id()
    ));
    let package_status = invoke_dyn_package(InvokeDynPackageArgs {
        ebuild_path,
        portage_tmpdir,
        root,
        options,
        binpkg_path: &tmp_path,
        // The `BUILD_ID` export follows the entry's own token, while the
        // allocation above stays run-wide.
        build_id: build_id.filter(|_| per_entry_binpkg_multi_instance),
        xattr_feature: false,
        log: captured_log.map_or(
            ebuild_phases::PhaseLog::Foreground,
            ebuild_phases::PhaseLog::Capture,
        ),
    })?;
    if package_status != 0 {
        let _ = std::fs::remove_file(&tmp_path);
        return Ok(package_status);
    }
    std::fs::rename(&tmp_path, &binpkg_path)
        .map_err(|e| format!("{} -> {}: {e}", tmp_path.display(), binpkg_path.display()))?;
    portage_util::perms::inherit(&binpkg_path, &options.pkgdir);

    let cpv = format!("{}/{}", env.category, env.split.pf);
    let metadata = ebuild_phases::repo_root_for(&env.pkg_dir)
        .and_then(|repo_root| {
            portage_repo::repo_aux_metadata(&repo_root, &env.category, &env.split.pf).ok()
        })
        .unwrap_or_default();
    let get = |key: &str| metadata.get(key).map(String::as_str).unwrap_or("");
    // `build-info` first (it carries what the install phase rewrote: `RDEPEND`,
    // `PROVIDES`/`REQUIRES`, `IUSE`, `SIZE`), `md5-cache` as fallback.
    let build_info = env.build_info();
    let build_info_value = |key: &str| -> Option<String> {
        std::fs::read_to_string(build_info.join(key))
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };
    let get_bi =
        |key: &str| -> String { build_info_value(key).unwrap_or_else(|| get(key).to_string()) };
    let build_time_str = build_time.to_string();
    // `PATH` is always written, in any format: a remote fetch falls back to a
    // bare `<pf>.<ext>` guess without it, and the local-pkgdir scan's
    // mtime-staleness fast path looks entries up by it. Derived from
    // `binpkg_path` relative to `$PKGDIR` so the two can never drift apart.
    // Portage: bintree.py, _pkgindex_entry
    let path_field = binpkg_path
        .strip_prefix(&options.pkgdir)
        .ok()
        .and_then(|rel| rel.to_str())
        .map(str::to_string)
        .unwrap_or_else(|| {
            format!(
                "{}/{}",
                env.category,
                binpkg_path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or_default()
            )
        });
    // The index `BUILD_ID` is the archive's own metadata, so it follows the
    // same per-entry gate as the export above, not the allocation.
    let build_id_str = build_id
        .filter(|_| per_entry_binpkg_multi_instance)
        .map(|id| id.to_string())
        .unwrap_or_default();
    let size_str = std::fs::metadata(&binpkg_path)
        .map(|st| st.len().to_string())
        .unwrap_or_default();
    let mtime_str = std::fs::metadata(&binpkg_path)
        .ok()
        .map(|st| binpkg::file_mtime(&st).to_string())
        .unwrap_or_default();
    let checksums = binpkg_checksums(&binpkg_path).unwrap_or_default();
    let (md5_str, sha1_str, blake2b_str, sha512_str) = (
        &checksums.md5,
        &checksums.sha1,
        &checksums.blake2b,
        &checksums.sha512,
    );

    // The stanza fields are the archive metadata's values in Portage's
    // `keys.sort()` order; every digest is always computed (Portage's fixed
    // `_pkgindex_hashes`, unaffected by `PORTAGE_CHECKSUM_FILTER`).
    let defined_phases = get_bi("DEFINED_PHASES");
    let eapi = get_bi("EAPI");
    let slot = get_bi("SLOT");
    let iuse = get_bi("IUSE");
    let keywords = get_bi("KEYWORDS");
    let license = get_bi("LICENSE");
    let masked_use = get_bi("MASKED_USE");
    let properties = get_bi("PROPERTIES");
    let restrict = get_bi("RESTRICT");
    let depend = get_bi("DEPEND");
    let rdepend = get_bi("RDEPEND");
    let bdepend = get_bi("BDEPEND");
    let pdepend = get_bi("PDEPEND");
    let idepend = get_bi("IDEPEND");
    let provides = get_bi("PROVIDES");
    let requires = get_bi("REQUIRES");
    let repo_revisions = get_bi("REPO_REVISIONS");
    let repository = build_info_value("repository").unwrap_or_default();
    // `build-info/USER_PATCHES`, written by the vendored `eapply_user`
    // (bin/phase-helpers.sh) when patches applied; absent (hence omitted
    // from the stanza, like every other empty field) when the build ran
    // patch-free -- the same rule that leaves host-built no-patch stanzas
    // (oracle `up-d`) without the key.
    // Portage: bintree.py, inject (`_read_metadata` packs every
    // build-info file into the gpkg, so the key rides the archive too).
    let user_patches = build_info_value("USER_PATCHES").unwrap_or_default();
    let stanza = BuiltBinpkgStanza {
        bdepend: &bdepend,
        build_id: &build_id_str,
        build_time: &build_time_str,
        cpv: &cpv,
        defined_phases: &defined_phases,
        depend: &depend,
        eapi: &eapi,
        idepend: &idepend,
        iuse: &iuse,
        keywords: &keywords,
        license: &license,
        masked_use: &masked_use,
        md5: md5_str,
        blake2b: blake2b_str,
        path: &path_field,
        pdepend: &pdepend,
        properties: &properties,
        provides: &provides,
        rdepend: &rdepend,
        repo_revisions: &repo_revisions,
        requires: &requires,
        restrict: &restrict,
        sha1: sha1_str,
        sha512: sha512_str,
        size: &size_str,
        slot: &slot,
        use_flags,
        user_patches: &user_patches,
        mtime: &mtime_str,
        repository: &repository,
    };
    write_packages_index_entry(
        &options.pkgdir,
        &cpv,
        &built_binpkg_stanza_fields(&stanza),
        options.pkgindex_header.as_ref().map(|h| &h.parent),
    )?;

    // Record the fresh archive in `build-info`: `BINPKGMD5` always, `BUILD_ID`
    // when the archive carries one. The vdb merge copies `build-info`
    // wholesale, so a from-source merge records the binpkg it produced too.
    // Portage: _emerge/EbuildBuild._record_binpkg_info; doebuild.py, package
    if !md5_str.is_empty() {
        std::fs::write(build_info.join("BINPKGMD5"), format!("{md5_str}\n"))
            .map_err(|e| format!("{}: {e}", build_info.join("BINPKGMD5").display()))?;
    }
    if !build_id_str.is_empty() {
        std::fs::write(build_info.join("BUILD_ID"), format!("{build_id_str}\n"))
            .map_err(|e| format!("{}: {e}", build_info.join("BUILD_ID").display()))?;
    }

    Ok(0)
}

/// Rejected here rather than letting the bash hit `die "Unknown BINPKG_FORMAT"`,
/// so the caller gets a clean `Err` instead of a phase-script failure.
fn binpkg_extension(binpkg_format: &str) -> Result<&'static str, String> {
    match binpkg_format {
        "xpak" => Ok("tbz2"),
        "gpkg" => Ok("gpkg.tar"),
        other => Err(format!("Unknown BINPKG_FORMAT {other}")),
    }
}

/// The multi-instance filename suffix: `xpak` for xpak (not `tbz2` -- a
/// multi-instance xpak file is `<pf>-<build_id>.xpak`, byte-identical to a
/// `.tbz2` but named for the layout), `gpkg.tar` for gpkg.
// Portage: bintree.py, _allocate_filename_multi
fn multi_instance_binpkg_suffix(binpkg_format: &str) -> Result<&'static str, String> {
    match binpkg_format {
        "xpak" => Ok("xpak"),
        "gpkg" => Ok("gpkg.tar"),
        other => Err(format!("Unknown BINPKG_FORMAT {other}")),
    }
}

/// The `BUILD_ID`s in use for this `cp/pf`, from the file names
/// `<pkgdir>/<cat>/<pn>/<pf>-*.<suffix>`, in listing order.
pub(crate) fn binpkg_build_ids(
    pkgdir: &Path,
    category: &str,
    pn: &str,
    pf: &str,
    suffix: &str,
) -> Vec<u64> {
    let entries = portage_util::read_dir_entries(&pkgdir.join(category).join(pn));
    entries
        .unwrap_or_default()
        .iter()
        .filter_map(|entry| {
            let name = entry.file_name();
            let id = name.to_str()?.strip_prefix(pf)?.strip_prefix('-')?;
            id.strip_suffix(suffix)?.strip_suffix('.')?.parse().ok()
        })
        .collect()
}

/// Allocates the next `BUILD_ID` for this `cp/pf`: one past the highest one in
/// use, re-derived from the filesystem each call (no long-lived index to
/// consult). Single-process: existence alone is enough, no placeholder-file dance.
// Portage: bintree.py, _allocate_filename_multi
pub(crate) fn allocate_binpkg_build_id(
    pkgdir: &Path,
    category: &str,
    pn: &str,
    pf: &str,
    suffix: &str,
) -> u64 {
    let used = binpkg_build_ids(pkgdir, category, pn, pf, suffix);
    used.into_iter().max().unwrap_or(0) + 1
}

#[derive(Default)]
struct BinpkgChecksums {
    md5: String,
    sha1: String,
    blake2b: String,
    sha512: String,
}

/// The whole binpkg file's `MD5`, `SHA1`, `BLAKE2B` and `SHA512` for the
/// `Packages` entry, in a single read. Without digests a self-built binpkg
/// would silently skip integrity checks for anyone fetching it as a remote
/// binhost.
// Portage: bintree.py, _pkgindex_entry
fn binpkg_checksums(path: &Path) -> Option<BinpkgChecksums> {
    let bytes = std::fs::read(path).ok()?;
    let fields = binpkg::pkgindex_digests(&bytes);
    let get = |name: &str| {
        fields
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| value.clone())
            .unwrap_or_default()
    };
    Some(BinpkgChecksums {
        md5: get("MD5"),
        sha1: get("SHA1"),
        blake2b: get("BLAKE2B"),
        sha512: get("SHA512"),
    })
}

/// `MAKEOPTS` for the package step's native gpkg compressor: the ebuild's own
/// resolved chain, else the global chain (which serves `quickpkg_from_vdb`,
/// whose scratch vdb-ebuild copy has no repo above it).
fn package_makeopts(ebuild_path: &Path, config_root: &Path, root: &Path) -> Option<String> {
    ebuild_phases::resolve_standalone_chain_scalar(ebuild_path, config_root, root, "MAKEOPTS")
        .or_else(|| {
            ebuild_phases::resolve_unmerge_config(config_root, root)
                .and_then(|config| config.other_vars.get("MAKEOPTS").cloned())
        })
}

struct InvokeDynPackageArgs<'a> {
    ebuild_path: &'a Path,
    portage_tmpdir: &'a Path,
    root: &'a Path,
    options: &'a PackageOptions,
    binpkg_path: &'a Path,
    build_id: Option<u64>,
    /// Whether the resolved `FEATURES` carries `xattr`; the unmodified
    /// `__dyn_package` reads it from the phase env to pass `--xattrs` to
    /// the xpak tar.
    xattr_feature: bool,
    /// Where `__dyn_package`'s output goes.
    log: ebuild_phases::PhaseLog<'a>,
}

/// Runs `bin/misc-functions.sh __dyn_package` against `ebuild_path` with the
/// compressor / `PKGDIR` / `PORTAGE_BINPKG_TMPFILE` environment Portage sets.
/// Shared by `run_package` (fresh `src_install` image) and `quickpkg_from_vdb`
/// (installed-files image).
///
/// `build_id`: exported exactly when the caller allocated one, so
/// `__dyn_package` writes `build-info/BUILD_ID` into the archive itself (and
/// `__generate_packdebug` gets the name it needs under `FEATURES=packdebug`).
// Portage: _emerge/EbuildBinpkg._start
fn invoke_dyn_package(args: InvokeDynPackageArgs<'_>) -> Result<i32, String> {
    let InvokeDynPackageArgs {
        ebuild_path,
        portage_tmpdir,
        root,
        options,
        binpkg_path,
        build_id,
        xattr_feature,
        log,
    } = args;
    let binpkg_format = options.binpkg_format.as_str();
    let mut extra_env = vec![
        ("PKGDIR".to_string(), options.pkgdir.display().to_string()),
        (
            "PORTAGE_BINPKG_TMPFILE".to_string(),
            binpkg_path.display().to_string(),
        ),
        ("BINPKG_FORMAT".to_string(), binpkg_format.to_string()),
    ];
    // The quickpkg scratch ebuild has no repo above it, so its phase env
    // cannot resolve the profile's `FEATURES`; hand the one token
    // `__dyn_package` checks for xpak xattrs to the phase env directly.
    if xattr_feature && binpkg_format == "xpak" {
        extra_env.push(("FEATURES".to_string(), "xattr".to_string()));
    }
    // The helper prefers `PORTAGE_PYTHONPATH` over `PORTAGE_PYM_PATH`: set it
    // directly so the helper imports `portage` from this checkout. Nothing is
    // pushed without a checkout.
    let checkout = ebuild_phases::portage_checkout();
    if let Some(pythonpath) = ebuild_phases::pythonpath_value(&checkout) {
        extra_env.push(("PORTAGE_PYTHONPATH".to_string(), pythonpath));
    }
    if let Some(id) = build_id {
        extra_env.push(("BUILD_ID".to_string(), id.to_string()));
    }
    if binpkg_format == "gpkg" {
        // The gpkg helper rebuilds its own settings in the subprocess and reads
        // the compressor from `BINPKG_COMPRESS`/`FLAGS` (not from
        // `PORTAGE_COMPRESSION_COMMAND`, which is xpak's tar-pipe only), so
        // the already-resolved values are exported for a deterministic build.
        extra_env.push((
            "BINPKG_COMPRESS".to_string(),
            options.binpkg_compress.clone(),
        ));
        extra_env.push((
            format!(
                "BINPKG_COMPRESS_FLAGS_{}",
                options.binpkg_compress.to_uppercase()
            ),
            options.binpkg_compress_flags.clone(),
        ));
        extra_env.push((
            "BINPKG_COMPRESS_FLAGS".to_string(),
            options.binpkg_compress_flags.clone(),
        ));
        extra_env.push((
            "PORTAGE_BZIP2_COMMAND".to_string(),
            options.portage_bzip2_command.clone(),
        ));
        // The helper takes `{JOBS}` from `MAKEOPTS` in its own settings; the
        // calling-env side already reaches it through the phase env, so only
        // the `make.conf`/profile side is exported here (left unset when
        // nothing resolves: the helper then counts CPUs, like Portage).
        if portage_profile::config_env_var("MAKEOPTS").is_none()
            && let Some(makeopts) = package_makeopts(ebuild_path, &options.config_root, root)
        {
            extra_env.push(("MAKEOPTS".to_string(), makeopts));
        }
        // Only non-empty signing values are exported, so an unset var falls back
        // to the helper's own default exactly as an unset `make.conf` would.
        // A signing request with no keyring/key never reaches here (rejected
        // by the pre-check).
        for (key, value) in [
            (
                "BINPKG_GPG_SIGNING_BASE_COMMAND",
                options.binpkg_gpg_signing_base_command.as_str(),
            ),
            (
                "BINPKG_GPG_SIGNING_DIGEST",
                options.binpkg_gpg_signing_digest.as_str(),
            ),
            (
                "BINPKG_GPG_SIGNING_GPG_HOME",
                options.binpkg_gpg_signing_gpg_home.as_str(),
            ),
            (
                "BINPKG_GPG_SIGNING_KEY",
                options.binpkg_gpg_signing_key.as_str(),
            ),
        ] {
            if !value.is_empty() {
                extra_env.push((key.to_string(), value.to_string()));
            }
        }
    } else if let Some(compression_command) = resolve_compression_command(
        &options.binpkg_compress,
        &options.binpkg_compress_flags,
        &options.portage_bzip2_command,
    ) {
        extra_env.push((
            "PORTAGE_COMPRESSION_COMMAND".to_string(),
            compression_command,
        ));
    }

    ebuild_phases::run_misc_function(ebuild_phases::RunMiscFunctionArgs {
        ebuild_path,
        portage_tmpdir,
        root,
        ebuild_phase_value: "package",
        dyn_command: "__dyn_package",
        extra_env: &extra_env,
        debug: options.debug,
        config_root: &options.config_root,
        shell: options.shell,
        log,
    })
}

pub struct QuickpkgFromVdbArgs<'a> {
    pub root: &'a Path,
    pub category: &'a str,
    pub package: &'a str,
    pub pf: &'a str,
    pub scratch_ebuild_dir: &'a Path,
    pub portage_tmpdir: &'a Path,
    pub options: &'a PackageOptions,
    pub config_protect: &'a str,
    pub config_protect_mask: &'a str,
}

/// `FEATURES=unmerge-backup`'s pre-unmerge binpkg of the **installed** package,
/// built from its files under `${ROOT}` per `CONTENTS` rather than from a
/// fresh `src_install`. Stages the installed tree into the image dir and a
/// verbatim copy of the vdb dir into `build-info`, then runs the same
/// `__dyn_package` the `ebuild package` path uses. The `Packages` entry is
/// written from the vdb's own recorded metadata (not md5-cache -- the package
/// may no longer be in any repo).
///
/// A CONFIG_PROTECT'd (not -MASK'd) file is left out of the image
/// (`include_config=False`); fifo/device nodes are skipped, and a missing
/// installed path is reported and skipped. Returns `Ok(None)`
/// -- silently building no backup -- only when the target archive path already
/// exists (Portage overwrites; this is a conservative cut against clobbering a
/// user-placed binpkg). Portage's `BUILD_TIME` idempotency check is
/// deliberately not mirrored (see body).
///
/// Under `FEATURES=binpkg-multi-instance` the archive goes to
/// `<pkgdir>/<cat>/<pn>/<pf>-<build_id>.<suffix>`; otherwise the bare
/// `<cat>/<pf>.<ext>`.
// Portage: vartree.py, dblink.quickpkg
pub fn quickpkg_from_vdb(args: QuickpkgFromVdbArgs<'_>) -> Result<Option<PathBuf>, String> {
    let QuickpkgFromVdbArgs {
        root,
        category,
        package,
        pf,
        scratch_ebuild_dir,
        portage_tmpdir,
        options,
        config_protect,
        config_protect_mask,
    } = args;
    let ext = binpkg_extension(&options.binpkg_format)?;
    // The entry is read through the root's installed-database backend: the entry
    // directory on `files`, a scratch materialized copy under
    // `scratch_ebuild_dir` on a database backend.
    let db = portage_vdb::for_root(root);
    let key = portage_vdb::EntryKey::new(category, pf);
    let vdb_dir = match db.entry_path(&key) {
        Some(dir) => dir,
        None => {
            let dir = scratch_ebuild_dir.join("vdb-entry").join(category).join(pf);
            if !portage_vdb::materialize_entry(db.as_ref(), &key, &dir)
                .map_err(|e| e.to_string())?
            {
                return Err(format!("{category}/{pf}: not installed"));
            }
            dir
        }
    };
    let vdb_build_time = ebuild_merge::read_entry_text(root, category, pf, "BUILD_TIME")
        .unwrap_or_default()
        .trim()
        .to_string();

    // No `BUILD_TIME` idempotency check: in every removal flow that reaches here
    // Portage's own bintree was never populated, so its check always rebuilds;
    // consulting the raw index here instead once skipped a backup whenever a
    // stale stanza shared the re-merged package's `BUILD_TIME`.
    let cpv = format!("{category}/{pf}");

    let multi_instance_suffix = multi_instance_binpkg_suffix(&options.binpkg_format)?;
    let build_id = options.binpkg_multi_instance.then(|| {
        allocate_binpkg_build_id(
            &options.pkgdir,
            category,
            package,
            pf,
            multi_instance_suffix,
        )
    });
    let binpkg_path = match build_id {
        Some(id) => options
            .pkgdir
            .join(category)
            .join(package)
            .join(format!("{pf}-{id}.{multi_instance_suffix}")),
        None => options.pkgdir.join(category).join(format!("{pf}.{ext}")),
    };
    if binpkg_path.exists() {
        return Ok(None);
    }
    if let Some(parent) = binpkg_path.parent() {
        portage_util::perms::create_dirs_inheriting(&options.pkgdir, parent)
            .map_err(|e| format!("{}: {e}", parent.display()))?;
    }

    // Error shapes mirror `read_to_string`: io error, ENOENT for missing, UTF-8
    // error text for non-UTF-8 CONTENTS.
    let contents_path = vdb_dir.join("CONTENTS");
    let contents_err = |e: &dyn std::fmt::Display| format!("{}: {e}", contents_path.display());
    let contents = match db.read_file(&key, "CONTENTS") {
        Ok(Some(bytes)) => String::from_utf8(bytes).map_err(|_| {
            contents_err(&std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "stream did not contain valid UTF-8",
            ))
        })?,
        Ok(None) => return Err(contents_err(&std::io::Error::from_raw_os_error(2))),
        Err(portage_vdb::Error::Io { source, .. }) => return Err(contents_err(&source)),
        Err(e) => return Err(contents_err(&e)),
    };
    let vdb_ebuild = vdb_dir.join(format!("{pf}.ebuild"));
    if !ebuild_merge::entry_file_is_regular(root, category, pf, &format!("{pf}.ebuild")) {
        return Err(format!(
            "{}: no vdb ebuild to package from (installed before portuale kept one?)",
            vdb_dir.display()
        ));
    }

    // The vdb layout is <cat>/<pf>/<pf>.ebuild; copy into a <cat>/<pn> layout
    // so `compute_environment`'s path parse works.
    let src_dir = scratch_ebuild_dir.join(category).join(package);
    std::fs::create_dir_all(&src_dir).map_err(|e| format!("{}: {e}", src_dir.display()))?;
    let scratch_ebuild = src_dir.join(format!("{pf}.ebuild"));
    std::fs::copy(&vdb_ebuild, &scratch_ebuild)
        .map_err(|e| format!("{}: {e}", vdb_ebuild.display()))?;

    let env = ebuild_phases::compute_environment(&scratch_ebuild, portage_tmpdir)?;

    // Fresh image dir, then stage every CONTENTS entry from ${ROOT}.
    let image = env.d();
    let _ = std::fs::remove_dir_all(&image);
    std::fs::create_dir_all(&image).map_err(|e| format!("{}: {e}", image.display()))?;
    let missing =
        stage_contents_for_quickpkg(&contents, root, &image, config_protect, config_protect_mask)?;
    for path in missing {
        eprintln!("Missing file from local system: \"{}\"", path.display());
    }

    // build-info/ is a verbatim copy of the vdb dir.
    let build_info = env.build_info();
    let _ = std::fs::remove_dir_all(&build_info);
    copy_dir_recursive(&vdb_dir, &build_info)?;

    // Same temp-file-then-rename as `package_after_install`, so a failed
    // compressor never leaves a corrupt archive at `binpkg_path`.
    let tmp_path = binpkg_path.with_extension(format!(
        "{}.tmp{}",
        binpkg_path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default(),
        std::process::id()
    ));
    let xattr_feature = ebuild_phases::resolve_unmerge_config(&options.config_root, root)
        .map(|config| {
            crate::pretend::config_features_string(&config)
                .split_whitespace()
                .any(|t| t == "xattr")
        })
        .unwrap_or(false);
    let status = invoke_dyn_package(InvokeDynPackageArgs {
        ebuild_path: &scratch_ebuild,
        portage_tmpdir,
        root,
        options,
        binpkg_path: &tmp_path,
        build_id: None,
        xattr_feature,
        log: ebuild_phases::PhaseLog::Inherit,
    })?;
    if status != 0 {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(format!("{category}/{pf}: __dyn_package failed ({status})"));
    }
    std::fs::rename(&tmp_path, &binpkg_path)
        .map_err(|e| format!("{} -> {}: {e}", tmp_path.display(), binpkg_path.display()))?;
    portage_util::perms::inherit(&binpkg_path, &options.pkgdir);

    // `$PKGDIR/Packages` entry from the vdb's own build-info files.
    let bi = |k: &str| {
        ebuild_merge::read_entry_text(root, category, pf, k)
            .unwrap_or_default()
            .trim()
            .to_string()
    };
    let build_time = vdb_build_time.as_str();
    // The stanza `BUILD_ID` is the installed entry's own, not the freshly
    // allocated filename suffix: a `quickpkg` archive carries no new
    // `BUILD_ID` (Portage never exports one on this path), so an entry for
    // a source-installed package omits it even in the multi-instance
    // layout. Same for the archive itself: no `BUILD_ID` export.
    // Portage: bin/quickpkg; bintree.py, _pkgindex_entry
    let build_id_str = bi("BUILD_ID");
    // `PATH` is always written (also needed by the local-pkgdir scan's
    // mtime-staleness fast path); derived from `binpkg_path` relative to
    // `$PKGDIR` so the multi-instance subdir path carries through.
    let path_field = binpkg_path
        .strip_prefix(&options.pkgdir)
        .ok()
        .and_then(|rel| rel.to_str())
        .map(str::to_string)
        .unwrap_or_else(|| format!("{category}/{pf}.{ext}"));
    let size_str = std::fs::metadata(&binpkg_path)
        .map(|st| st.len().to_string())
        .unwrap_or_default();
    let mtime_str = std::fs::metadata(&binpkg_path)
        .ok()
        .map(|st| binpkg::file_mtime(&st).to_string())
        .unwrap_or_default();
    let checksums = binpkg_checksums(&binpkg_path).unwrap_or_default();
    let (md5_str, sha1_str, blake2b_str, sha512_str) = (
        &checksums.md5,
        &checksums.sha1,
        &checksums.blake2b,
        &checksums.sha512,
    );
    // The stanza is whatever of the vdb dir survives `PackageIndex.write`:
    // `EAPI` verbatim unless `"0"`, `REPO_REVISIONS` verbatim when carried,
    // `repository` verbatim as last key `REPO`, keys in sorted order, no
    // `PF`/`CATEGORY` lines. Empty values are skipped, like Portage's guard.
    let slot = omit_stanza_default("SLOT", bi("SLOT").as_str()).to_string();
    let eapi = omit_stanza_default("EAPI", bi("EAPI").as_str()).to_string();
    let keywords = bi("KEYWORDS");
    let use_flags = bi("USE");
    let license = bi("LICENSE");
    let masked_use = bi("MASKED_USE");
    let iuse = bi("IUSE");
    let properties = bi("PROPERTIES");
    let restrict = bi("RESTRICT");
    let depend = bi("DEPEND");
    let rdepend = bi("RDEPEND");
    let bdepend = bi("BDEPEND");
    let pdepend = bi("PDEPEND");
    let idepend = bi("IDEPEND");
    let defined_phases = bi("DEFINED_PHASES");
    let repo_revisions = bi("REPO_REVISIONS");
    let repository = bi("repository");
    let mut fields: Vec<(&'static str, &str)> = vec![
        ("BDEPEND", &bdepend),
        ("BUILD_ID", &build_id_str),
        ("BUILD_TIME", build_time),
        ("CPV", &cpv),
        ("DEFINED_PHASES", &defined_phases),
        ("DEPEND", &depend),
        ("EAPI", &eapi),
        ("IDEPEND", &idepend),
        ("IUSE", &iuse),
        ("KEYWORDS", &keywords),
        ("LICENSE", &license),
        ("MASKED_USE", &masked_use),
        ("BLAKE2B", blake2b_str),
        ("MD5", md5_str),
        ("PATH", &path_field),
        ("PDEPEND", &pdepend),
        ("PROPERTIES", &properties),
        ("RDEPEND", &rdepend),
        ("REPO_REVISIONS", &repo_revisions),
        ("RESTRICT", &restrict),
        ("SHA1", sha1_str),
        ("SHA512", sha512_str),
        ("SIZE", &size_str),
        ("SLOT", &slot),
        ("USE", &use_flags),
        ("MTIME", &mtime_str),
        ("REPO", &repository),
    ];
    sort_stanza_fields_for_write(&mut fields);
    write_packages_index_entry(
        &options.pkgdir,
        &cpv,
        &fields,
        options.pkgindex_header.as_ref().map(|h| &h.child),
    )?;

    Ok(Some(binpkg_path))
}

/// Stage the installed files named by CONTENTS for the binary package.
/// Returns the installed paths their CONTENTS names that are gone.
pub(crate) fn stage_contents_for_quickpkg(
    contents: &str,
    root: &Path,
    image: &Path,
    config_protect: &str,
    config_protect_mask: &str,
) -> Result<Vec<PathBuf>, String> {
    // The staged copy of each installed file with several names, so the
    // package keeps them linked.
    let mut staged: HashMap<(u64, u64), PathBuf> = HashMap::new();
    let mut dirs: BTreeSet<PathBuf> = BTreeSet::new();
    let mut missing = Vec::new();
    for line in contents.lines() {
        let Some(entry) = portage_vdb::parse_line(line) else {
            continue;
        };
        let abs = entry.path();
        let src = root.join(abs.trim_start_matches('/'));
        let dst = image.join(abs.trim_start_matches('/'));
        if let Err(e) = std::fs::symlink_metadata(&src) {
            if e.kind() == std::io::ErrorKind::NotFound {
                missing.push(src);
                continue;
            }
            return Err(format!("quickpkg: {}: {e}", src.display()));
        }
        match entry {
            portage_vdb::ContentsLine::Dir { .. } => {
                ensure_staged_dir(image, &dst, &mut dirs)?;
            }
            portage_vdb::ContentsLine::Obj { .. } => {
                if ebuild_merge::is_protected(root, config_protect, config_protect_mask, &src) {
                    continue;
                }
                if let Some(parent) = dst.parent() {
                    ensure_staged_dir(image, parent, &mut dirs)?;
                }
                stage_quickpkg_file(&src, &dst, &mut staged)?;
            }
            portage_vdb::ContentsLine::Sym { .. } => {
                let target = std::fs::read_link(&src)
                    .map_err(|e| format!("quickpkg: {}: {e}", src.display()))?;
                if let Some(parent) = dst.parent() {
                    ensure_staged_dir(image, parent, &mut dirs)?;
                }
                std::os::unix::fs::symlink(&target, &dst)
                    .map_err(|e| format!("quickpkg: {}: {e}", dst.display()))?;
                apply_symlink_metadata(&src, &dst)?;
            }
            // "fif"/"dev"/"bin": documented cut ("fif"/"dev" need CAP_MKNOD).
            _ => {}
        }
    }
    apply_staged_dir_metadata(root, image, &dirs)?;
    Ok(missing)
}

/// Creates `dst` and records every directory between it and `image` so
/// their installed metadata is restored after all children are staged.
fn ensure_staged_dir(image: &Path, dst: &Path, dirs: &mut BTreeSet<PathBuf>) -> Result<(), String> {
    std::fs::create_dir_all(dst).map_err(|e| format!("{}: {e}", dst.display()))?;
    for ancestor in dst.ancestors() {
        let Ok(rel) = ancestor.strip_prefix(image) else {
            break;
        };
        if !rel.as_os_str().is_empty() {
            dirs.insert(rel.to_path_buf());
        }
    }
    Ok(())
}

/// Gives every staged directory its installed counterpart's owner, mode,
/// mtime and xattrs, deepest first after all children exist so a restrictive
/// mode cannot block a child's metadata.
fn apply_staged_dir_metadata(
    root: &Path,
    image: &Path,
    dirs: &BTreeSet<PathBuf>,
) -> Result<(), String> {
    for rel in dirs.iter().rev() {
        let src = root.join(rel);
        match std::fs::metadata(&src) {
            Ok(_) => apply_staged_metadata(&src, &image.join(rel))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("{}: {e}", src.display())),
        }
    }
    Ok(())
}

/// Copies `src` to `dst`, or links `dst` to the copy already staged for
/// another name of the same file.
fn stage_quickpkg_file(
    src: &Path,
    dst: &Path,
    staged: &mut HashMap<(u64, u64), PathBuf>,
) -> Result<(), String> {
    use std::os::unix::fs::MetadataExt;
    let meta = std::fs::metadata(src).map_err(|e| format!("quickpkg: {}: {e}", src.display()))?;
    if meta.nlink() > 1 {
        let id = (meta.dev(), meta.ino());
        if let Some(first) = staged.get(&id) {
            return std::fs::hard_link(first, dst)
                .map_err(|e| format!("quickpkg: {}: {e}", dst.display()));
        }
        staged.insert(id, dst.to_path_buf());
    }
    std::fs::copy(src, dst).map_err(|e| format!("quickpkg: {}: {e}", src.display()))?;
    apply_staged_metadata(src, dst)
}

/// Gives a staged file or directory its installed counterpart's owner, mode,
/// mtime and xattrs, so the binary package records them.
fn apply_staged_metadata(src: &Path, dst: &Path) -> Result<(), String> {
    use std::os::unix::fs::MetadataExt;
    let meta = std::fs::metadata(src).map_err(|e| format!("{}: {e}", src.display()))?;
    ebuild_merge::lchown_or_chown(dst, meta.uid(), meta.gid(), false)?;
    std::fs::set_permissions(dst, std::fs::Permissions::from_mode(meta.mode() & 0o7777))
        .map_err(|e| format!("{}: {e}", dst.display()))?;
    ebuild_merge::set_file_mtime(dst, ebuild_merge::mtime_secs(&meta)?)
        .map_err(|e| format!("{}: {e}", dst.display()))?;
    copy_staged_xattrs(src, dst)
}

/// Gives a staged symlink its installed counterpart's owner and mtime.
fn apply_symlink_metadata(src: &Path, dst: &Path) -> Result<(), String> {
    use std::os::unix::fs::MetadataExt;
    let meta = std::fs::symlink_metadata(src).map_err(|e| format!("{}: {e}", src.display()))?;
    ebuild_merge::lchown_or_chown(dst, meta.uid(), meta.gid(), true)?;
    ebuild_merge::set_symlink_file_times(dst, ebuild_merge::mtime_secs(&meta)?)
        .map_err(|e| format!("{}: {e}", dst.display()))
}

/// Copies every extended attribute from the installed path to its staged copy.
fn copy_staged_xattrs(src: &Path, dst: &Path) -> Result<(), String> {
    use std::os::unix::ffi::OsStrExt;
    crate::helpers::copy_xattr(src.as_os_str().as_bytes(), dst.as_os_str().as_bytes(), b"")
        .map_err(|line| format!("{}: {}", dst.display(), String::from_utf8_lossy(&line)))
}

/// Recursively copy `src` -> `dst` (files, symlinks-as-symlinks,
/// subdirs), creating `dst`. Used to stage the vdb dir as
/// `${PORTAGE_BUILDDIR}/build-info` for `quickpkg_from_vdb`.
fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dst).map_err(|e| format!("{}: {e}", dst.display()))?;
    for entry in
        portage_util::read_dir_entries(src).map_err(|e| format!("{}: {e}", src.display()))?
    {
        let ft = entry.file_type().map_err(|e| format!("{e}"))?;
        let from = entry.path();
        let to = dst.join(entry.file_name());
        if ft.is_dir() {
            copy_dir_recursive(&from, &to)?;
        } else if ft.is_symlink() {
            let target =
                std::fs::read_link(&from).map_err(|e| format!("{}: {e}", from.display()))?;
            std::os::unix::fs::symlink(&target, &to)
                .map_err(|e| format!("{}: {e}", to.display()))?;
        } else {
            std::fs::copy(&from, &to).map_err(|e| format!("{}: {e}", from.display()))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
