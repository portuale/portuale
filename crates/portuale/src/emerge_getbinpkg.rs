//! `emerge --getbinpkg` / `--getbinpkgonly` execution: refresh each remote
//! binhost's live index (in `--pretend` exactly like in a non-pretend merge),
//! resolve the graph, then merge every resolved entry -- per entry on its
//! `source` (a `Binary` candidate is downloaded+merged, anything else is
//! built+merged from source).
//!
//! Scope cuts a caller must know: a compressed remote index is tried
//! (`Packages.gz`/`Packages.zst`, then plain `Packages`); no `layout.conf`
//! negotiation (the index `PATH` is trusted); digest checks cover `SIZE` and
//! every checksum field present, plus a downloaded gpkg's internal
//! manifest and signature layer at merge time.

use crate::ebuild_merge::{self, MergeOptions};
use mrg_director::BinpkgIndex;
use mrg_director::MergeEngine;
use portage_profile::{BinRepo, Config};
use portage_repo::{GraphEntry, PretendOutcome, RepoConfig};
use std::path::Path;
use std::sync::OnceLock;

pub(crate) use portage_repo::{binrepo_download_dir, default_binpkg_rel, eprefix_from_env};

/// Portage's `fetch._hide_url_passwd`, verbatim: mask `//user:secret@` as
/// `//user:*password*@` with a single global substitution, so edge behaviour
/// matches (a password with whitespace is left alone; a user with `/` is
/// still masked).
pub(crate) fn hide_binhost_passwd(url: &str) -> String {
    static PASSWD: OnceLock<regex::Regex> = OnceLock::new();
    PASSWD
        .get_or_init(|| regex::Regex::new(r"//([^:\s]+):[^@\s]+@").expect("static regex is valid"))
        .replace_all(url, "//$1:*password*@")
        .into_owned()
}

/// Recover Portage's `HTTPError` string (`"HTTP Error {code}: {reason}"`,
/// verified against the stdlib) from a captured wget transcript's
/// `awaiting response... {code} {reason}` line -- byte-identical whenever the
/// server sent a reason phrase. `None` when the transcript holds no response
/// line: the caller falls back to the fetch summary (documented, not parity).
pub(crate) fn wget_http_error(stderr: &str) -> Option<String> {
    let status = wget_status_lines(stderr).into_iter().last()?;
    let (code, reason) = status.split_once(' ')?;
    if code.len() == 3 && code.bytes().all(|b| b.is_ascii_digit()) && !reason.trim().is_empty() {
        return Some(format!("HTTP Error {code}: {}", reason.trim()));
    }
    None
}

/// Every HTTP status line in a wget transcript, in order: the plain
/// `awaiting response... <status>` form and the `--server-response` header
/// block (a trimmed line starting `HTTP/`).
fn wget_status_lines(stderr: &str) -> Vec<&str> {
    let mut out = Vec::new();
    for line in stderr.lines() {
        if let Some((_, rest)) = line.split_once("awaiting response...") {
            let rest = rest.trim();
            if is_status_line(rest) {
                out.push(rest);
                continue;
            }
        }
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("HTTP/")
            && let Some((_, status)) = rest.split_once(' ')
            && is_status_line(status)
        {
            out.push(status);
        }
    }
    out
}

fn is_status_line(status: &str) -> bool {
    let mut parts = status.splitn(2, ' ');
    parts
        .next()
        .is_some_and(|code| code.len() == 3 && code.bytes().all(|b| b.is_ascii_digit()))
        && parts.next().is_some_and(|reason| !reason.trim().is_empty())
}

/// The leading-blank-line `!!! [<name>] Error fetching binhost package info`
/// line plus the `!!! [<name>] <detail>` line and trailing blank line, as one
/// stderr block. `detail` is the `HTTP Error` shape (see [`wget_http_error`]),
/// else the fetch summary.
// Portage: lib/portage/dbapi/bintree.py, _populate_remote
pub(crate) fn binhost_fetch_warning(binrepo_name: &str, sync_uri: &str, detail: &str) -> String {
    format!(
        "\n\n!!! [{binrepo_name}] Error fetching binhost package info from '{}'\n!!! [{binrepo_name}] {detail}\n\n",
        hide_binhost_passwd(sync_uri)
    )
}

/// `\n\n!!! [<name>] Binhost package index  has no TIMESTAMP field.\n` on
/// stderr. The double space is Portage's own implicit concatenation, kept
/// byte-identical.
// Portage: lib/portage/dbapi/bintree.py, _populate_remote_repo
pub(crate) fn binhost_no_timestamp_warning(binrepo_name: &str) -> String {
    format!("\n\n!!! [{binrepo_name}] Binhost package index  has no TIMESTAMP field.\n")
}

/// `\n\n!!! [<name>] Binhost package index version is not supported: '<ver>'\n`
/// on stderr, where `<ver>` is the raw `VERSION` header (`'None'` when absent).
// Portage: lib/portage/dbapi/bintree.py, _populate_remote_repo
pub(crate) fn binhost_unsupported_version_warning(
    binrepo_name: &str,
    version: Option<&str>,
) -> String {
    format!(
        "\n\n!!! [{binrepo_name}] Binhost package index version is not supported: '{}'\n",
        version.unwrap_or("None")
    )
}

/// Refresh every binrepo's live `Packages` index and hand it to the resolver
/// in memory -- in `--pretend` exactly like in a non-pretend merge. Per
/// binrepo: a `frozen` or still-valid (`TTL`) cache is used with a `Local
/// copy ... will be used.` note; otherwise the remote index is fetched
/// (`file://` read from its own directory, `Packages.gz` first). A fetched
/// index no newer than the cache keeps the cache silently; a newer one is
/// cached with a fresh `DOWNLOAD_TIMESTAMP` and used. A failed fetch warns
/// and -- under `--pretend` -- resolves from the stale cache; otherwise even
/// the stale cache is dropped. A failed refresh is non-fatal either way:
/// resolution proceeds against whatever pool the rules leave.
///
/// Remote entries matching the effective `--getbinpkg-exclude` (or missing
/// from a non-empty `--getbinpkg-include`) never reach the in-memory pool:
/// each binrepo's own keys fold with the CLI sets and conflicting atoms
/// warn per repo, like Portage. Under this binrepo's `gpkg_only` rule
/// (Portage 3.0.83: `FEATURES=binpkg-request-signature` or its own
/// `verify-signature`) xpak `PATH` entries are dropped with the ignored
/// warning, and unknown `PATH`s with an `Unsupported …` line. The on-disk/EDB
/// cache keeps the unfiltered index (Portage filters when reading, not when
/// writing, so a later run without the option is unpoisoned). Local
/// `PKGDIR` instances are never filtered.
///
/// A cached `TIMESTAMP` turns the fetch into a conditional GET
/// (`If-Modified-Since: TIMESTAMP + 5 s`; 304 keeps the cache). Deliberate
/// narrowings: Portage's "did not respect If-Modified-Since" warning is not
/// modelled; a
/// fetched index with no/unparseable `TIMESTAMP` or an unsupported `VERSION`
/// is dropped with Portage's own warning, discarding even a stale cache; no
/// `--verbose` detail, `ssh://`, pool filtering, or trust-helper gating.
// Portage: lib/portage/dbapi/bintree.py, _populate_remote
/// Arguments of [`refresh_binhost_indexes`].
pub struct RefreshBinhostIndexesArgs<'a> {
    pub binrepos: &'a [BinRepo],
    pub root: &'a Path,
    pub pretend: bool,
    pub cli_exclude: &'a [String],
    pub cli_include: &'a [String],
    pub binpkg_request_signature: bool,
}

pub fn refresh_binhost_indexes(args: RefreshBinhostIndexesArgs<'_>) {
    let RefreshBinhostIndexesArgs {
        binrepos,
        root,
        pretend,
        cli_exclude,
        cli_include,
        binpkg_request_signature,
    } = args;
    // Descending priority: Portage's `_populate_remote` runs
    // `reversed(...)` over the ascending config, so every per-repo message
    // (fetch warnings, the exclude/include conflict warnings, the `Local
    // copy …` notes, the `gpkg_only` warnings) prints highest-priority
    // first. `seen` is the cross-repo `cpv_exists` gate: an instance a
    // higher-priority repo already injected shadows the same instance
    // below, before its `gpkg_only` check.
    let mut seen: std::collections::HashSet<RemoteInstanceKey> = std::collections::HashSet::new();
    let mut prefetched = prefetch_remote_indexes(binrepos, root);
    for binrepo in binrepos.iter().rev() {
        let filter = GetbinpkgFilter::for_binrepo(binrepo, cli_exclude, cli_include);
        let gpkg_only = binrepo_gpkg_only(binrepo, binpkg_request_signature);
        let outcome = refresh_one_binrepo(RefreshOneBinrepoArgs {
            binrepo,
            root,
            pretend,
            filter: &filter,
            gpkg_only,
            accept_hint: !binpkg_request_signature && binrepo.is_implicit(),
            seen: &mut seen,
            prefetched: &mut prefetched,
        });
        if let Some(warning) = outcome.stderr_warning {
            eprint!("{warning}");
        }
        if let Some(note) = outcome.stdout_note {
            eprint!("{note}");
        }
    }
}

/// One binrepo's effective `--getbinpkg-exclude/include` sets: its own
/// `binrepos.conf` keys folded with the CLI sets, minus the atoms each
/// side loses to a conflict warning (warned here, in refresh order, like
/// Portage's `_populate_remote`, which runs before the CLI-overlap pass).
// Portage: lib/portage/dbapi/bintree.py, _populate_remote
struct GetbinpkgFilter {
    exclude: Vec<String>,
    include: Vec<String>,
}

impl GetbinpkgFilter {
    fn for_binrepo(binrepo: &BinRepo, cli_exclude: &[String], cli_include: &[String]) -> Self {
        fn split_atoms(values: &[String]) -> std::collections::BTreeSet<String> {
            values
                .iter()
                .flat_map(|s| s.split_whitespace())
                .map(str::to_string)
                .collect()
        }
        let mut exclude: std::collections::BTreeSet<String> =
            binrepo.getbinpkg_exclude.iter().cloned().collect();
        exclude.extend(split_atoms(cli_exclude));
        let mut include: std::collections::BTreeSet<String> =
            binrepo.getbinpkg_include.iter().cloned().collect();
        include.extend(split_atoms(cli_include));
        // `--getbinpkg-include` overrides `getbinpkg-exclude` in binrepos.conf.
        let conflicted_exclude: Vec<String> = exclude
            .intersection(&split_atoms(cli_include))
            .cloned()
            .collect();
        if !conflicted_exclude.is_empty() {
            eprint!(
                "\n!!! The following getbinpkg-exclude atoms for [{}] have been \
                 overridden by the --getbinpkg-include option:\n\n    {}\n",
                binrepo.name,
                conflicted_exclude.join("\n    ")
            );
            for a in &conflicted_exclude {
                exclude.remove(a);
            }
        }
        // `--getbinpkg-exclude` overrides `getbinpkg-include` in binrepos.conf.
        let conflicted_include: Vec<String> = include
            .intersection(&split_atoms(cli_exclude))
            .cloned()
            .collect();
        if !conflicted_include.is_empty() {
            eprint!(
                "\n!!! The following getbinpkg-include atoms for [{}] have been \
                 overridden by the --getbinpkg-exclude option:\n\n    {}\n",
                binrepo.name,
                conflicted_include.join("\n    ")
            );
            for a in &conflicted_include {
                include.remove(a);
            }
        }
        GetbinpkgFilter {
            exclude: exclude.into_iter().collect(),
            include: include.into_iter().collect(),
        }
    }

    /// Drop the filtered records, keeping order. Local `PKGDIR` records
    /// never pass through here.
    fn apply(
        &self,
        entries: Vec<std::collections::HashMap<String, String>>,
    ) -> Vec<std::collections::HashMap<String, String>> {
        entries
            .into_iter()
            .filter(|e| !portage_repo::getbinpkg_record_excluded(e, &self.exclude, &self.include))
            .collect()
    }
}

/// Portage `_emerge/actions.py` `binpkg_selection_config`: atoms in both
/// CLI lists warn and cancel from both. Runs after the refresh, like
/// Portage (which populates before adjusting configs, so the per-repo
/// warnings print first — S0 cell `g03-both`).
pub(crate) fn warn_getbinpkg_cli_overlap(exclude: &[String], include: &[String]) {
    let exclude_set: std::collections::BTreeSet<&str> =
        exclude.iter().flat_map(|s| s.split_whitespace()).collect();
    let mut seen = std::collections::BTreeSet::new();
    let mut conflicted: Vec<&str> = Vec::new();
    for a in include.iter().flat_map(|s| s.split_whitespace()) {
        if exclude_set.contains(a) && seen.insert(a) {
            conflicted.push(a);
        }
    }
    if !conflicted.is_empty() {
        eprint!(
            "\n!!! The following atoms appear in both the --getbinpkg-exclude and \
             --getbinpkg-include command line arguments:\n\n    {}\n",
            conflicted.join("\n    ")
        );
    }
}

/// Per-binrepo `gpkg_only`: a repo whose index must be signature-clean
/// serves no xpak entry (`bintree._populate_remote`). True when the run
/// requests signed binaries
/// (`FEATURES=binpkg-request-signature`, which also covers local binpkgs)
/// or when this binrepo verifies signatures. An absent
/// `verify-signature` key counts as true (stock Portage ships
/// `[DEFAULT] verify-signature = true` in the global `binrepos.conf`).
// Portage: lib/portage/dbapi/bintree.py, _populate_remote
pub(crate) fn binrepo_gpkg_only(binrepo: &BinRepo, binpkg_request_signature: bool) -> bool {
    binpkg_request_signature || binrepo.verify_signature
}

/// The ignored-remote-xpak warning: printed once per binrepo, naming
/// the index's `URI` header (else the sync URI, which Portage does not
/// mask here). Plain text: the colour Portage's
/// `colorize("WARN", …)` adds under `--color=y` is not modelled, like the
/// other binhost warnings here.
// Portage: lib/portage/dbapi/bintree.py, _populate_remote_repo
pub(crate) fn remote_xpak_ignored_warning(binrepo_name: &str, remote_base_uri: &str) -> String {
    format!(
        "[{binrepo_name}] Remote XPAK binpkgs in '{remote_base_uri}' ignored: signatures are missing (FEATURES=binpkg-request-signature or verify-signature in binrepos.conf).\n"
    )
}

/// How to accept a binary package refused for lacking a signature. Not for
/// `binpkg-request-signature`, which neither setting overrides.
const ACCEPT_UNSIGNED_HINT: &str = "To accept them, set FEATURES=binpkg-ignore-signature, or add a binrepos.conf section for this host with verify-signature = false.\n";

/// Portage's `InvalidBinaryPackageFormat` text for a remote `PATH` with an
/// unknown extension (an absent `PATH` reads as `''`): one line per entry,
/// with no once-per-repo gate.
// Portage: lib/portage/binpkg.py, get_binpkg_format (remote=True)
pub(crate) fn unsupported_binpkg_format_warning(path: &str) -> String {
    format!("Unsupported binary package format from '{path}'\n")
}

/// Python's `repr()` of a string, for the invalid-CPV warning. Single-quoted
/// unless the value holds a single quote and no double quote.
fn python_str_repr(s: &str) -> String {
    let quote = if s.contains('\'') && !s.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::with_capacity(s.len() + 2);
    out.push(quote);
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == quote => {
                out.push('\\');
                out.push(c);
            }
            c if c.is_control() => {
                let code = c as u32;
                if code < 0x100 {
                    out.push_str(&format!("\\x{code:02x}"));
                } else {
                    out.push_str(&format!("\\u{code:04x}"));
                }
            }
            c => out.push(c),
        }
    }
    out.push(quote);
    out
}

/// Portage's warning for one remote index entry whose `CPV` does not parse:
/// `[<name>] Ignoring remote binpkg with invalid CPV in '<uri>': '<cpv>'`.
// Portage: lib/portage/dbapi/bintree.py, _populate_remote_repo
pub(crate) fn invalid_remote_cpv_warning(
    binrepo_name: &str,
    remote_base_uri: &str,
    cpv: &str,
) -> String {
    format!(
        "[{binrepo_name}] Ignoring remote binpkg with invalid CPV in '{remote_base_uri}': {}\n",
        python_str_repr(cpv)
    )
}

/// Drop remote `Packages` entries whose `CPV` is not a valid category/package
/// version, returning the survivors in order plus the per-entry warnings.
/// The index comes from a remote server and is unverified, so one malformed
/// CPV must warn and be skipped instead of killing the run.
// Portage: lib/portage/dbapi/bintree.py, _populate_remote_repo
pub(crate) fn filter_invalid_remote_cpv(
    entries: Vec<std::collections::HashMap<String, String>>,
    binrepo_name: &str,
    remote_base_uri: &str,
) -> (Vec<std::collections::HashMap<String, String>>, String) {
    let mut kept = Vec::with_capacity(entries.len());
    let mut stderr = String::new();
    for entry in entries {
        if let Some(cpv) = entry.get("CPV").map(String::as_str)
            && portage_dep::parse_candidate(cpv).is_none()
        {
            stderr.push_str(&invalid_remote_cpv_warning(
                binrepo_name,
                remote_base_uri,
                cpv,
            ));
            continue;
        }
        kept.push(entry);
    }
    (kept, stderr)
}

/// The inter-repo overlap gate (`bintree._populate_remote_repo`): an
/// entry whose instance a higher-priority repo already injected is skipped before its `gpkg_only` check, so neither the
/// `Unsupported …` line nor the once-per-repo xpak warning fires for it.
/// The key mirrors `dbapi._instance_key` under binpkg-multi-instance
/// (`(cpv, build_id, file_size, build_time, mtime)`); the index carries no
/// `MTIME` key, so same-`(CPV, BUILD_ID, SIZE, BUILD_TIME)` entries share
/// one key. Like Portage, only injected (kept) entries populate the set.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct RemoteInstanceKey {
    cpv: String,
    build_id: String,
    size: String,
    build_time: String,
}

fn remote_instance_key(entry: &std::collections::HashMap<String, String>) -> RemoteInstanceKey {
    let get = |k: &str| entry.get(k).cloned().unwrap_or_default();
    RemoteInstanceKey {
        cpv: get("CPV"),
        build_id: get("BUILD_ID"),
        size: get("SIZE"),
        build_time: get("BUILD_TIME"),
    }
}

/// Split a binrepo's fetched `Packages` entries into the pool
/// (`kept`) plus the `gpkg_only` stderr text. A `.gpkg.tar` `PATH` is kept;
/// an xpak one (`.tbz2`/`.xpak`, Portage's `SUPPORTED_XPAK_EXTENSIONS`) is
/// dropped with the once-per-repo ignored warning; anything else (unknown
/// or absent `PATH`) is dropped with its own `Unsupported …` line. Runs
/// after the exclude/include filter, like Portage's populate order.
// Portage: lib/portage/dbapi/bintree.py, _populate_remote_repo
pub(crate) fn apply_gpkg_only(
    entries: Vec<std::collections::HashMap<String, String>>,
    binrepo_name: &str,
    remote_base_uri: &str,
) -> (Vec<std::collections::HashMap<String, String>>, String) {
    let mut kept = Vec::with_capacity(entries.len());
    let mut stderr = String::new();
    let mut warned = false;
    for entry in entries {
        let path = entry.get("PATH").map(String::as_str).unwrap_or("");
        if path.ends_with(".gpkg.tar") {
            kept.push(entry);
        } else if path.ends_with(".tbz2") || path.ends_with(".xpak") {
            if !warned {
                warned = true;
                stderr.push_str(&remote_xpak_ignored_warning(binrepo_name, remote_base_uri));
            }
        } else {
            stderr.push_str(&unsupported_binpkg_format_warning(path));
        }
    }
    (kept, stderr)
}

/// One binrepo's run index (installed via the remote-index override, keyed by
/// the same `packages_dir` the resolver reads) plus Portage's messages for the
/// caller to print.
struct RefreshOutcome {
    stderr_warning: Option<String>,
    stdout_note: Option<String>,
}

/// The cache file `<EROOT>/var/cache/edb/binhost/<host>/<url-path>/Packages`.
/// For `http(s)`/`ssh` that is [`BinRepo::packages_dir`]; for `file://` the
/// EROOT-side copy (Portage caches even local indexes).
// Portage: lib/portage/dbapi/bintree.py, _populate_remote_repo
fn edb_cache_packages_file(root: &Path, sync_uri: &str) -> std::path::PathBuf {
    let uri = sync_uri.trim_end_matches('/');
    if let Some(rest) = uri.strip_prefix("file://") {
        return root
            .join("var/cache/edb/binhost")
            .join(rest.trim_start_matches('/'))
            .join("Packages");
    }
    // Single mapping, so the cache is always written where the resolver reads.
    BinRepo {
        name: String::new(),
        sync_uri: uri.to_string(),
        priority: 0,
        location: None,
        verify_signature: true,
        frozen: false,
        fetchcommand: None,
        resumecommand: None,
        getbinpkg_exclude: Vec::new(),
        getbinpkg_include: Vec::new(),
    }
    .packages_dir(root)
    .join("Packages")
}
/// Arguments of [`refresh_one_binrepo`].
struct RefreshOneBinrepoArgs<'a> {
    binrepo: &'a BinRepo,
    root: &'a Path,
    pretend: bool,
    filter: &'a GetbinpkgFilter,
    gpkg_only: bool,
    /// Say how to accept ignored xpak packages.
    accept_hint: bool,
    seen: &'a mut std::collections::HashSet<RemoteInstanceKey>,
    /// Index fetches already done ahead of time, by (fetch URL, `If-Modified-Since`).
    prefetched: &'a mut PrefetchedIndexes,
}

/// What [`fetch_remote_index_text`] returned, by the arguments it was given.
type PrefetchedIndexes = std::collections::HashMap<(String, Option<i64>), FetchedIndex>;

/// The plain body of one fetched remote index and the HTTP `Last-Modified`
/// timestamp (Unix seconds) from its response, if any.
struct FetchedRemoteIndex {
    text: String,
    last_modified: Option<i64>,
}

/// The result of one [`fetch_remote_index_text`]: `Ok(None)` is a 304.
type FetchedIndex = Result<Option<FetchedRemoteIndex>, Vec<portage_fetch::QuietFetchError>>;

/// Why a binrepo's cached index is used with no fetch: a frozen repo keeps
/// whatever it has, and an index inside its `TTL` is still valid.
fn cache_serves_without_fetch(
    have_cache: bool,
    header: &std::collections::HashMap<String, String>,
    binrepo: &BinRepo,
) -> Option<&'static str> {
    if have_cache && header.get("TIMESTAMP").is_some_and(|s| !s.is_empty()) && binrepo.frozen {
        return Some("frozen");
    }
    let ttl_secs: f64 = header
        .get("TTL")
        .and_then(|s| s.parse().ok())
        .unwrap_or(0.0);
    let downloaded_at: f64 = header
        .get("DOWNLOAD_TIMESTAMP")
        .and_then(|s| s.parse().ok())
        .unwrap_or(0.0);
    (downloaded_at > 0.0 && ttl_secs > 0.0 && downloaded_at + ttl_secs > unix_now())
        .then_some("within TTL")
}

/// The fetches [`refresh_one_binrepo`] will make, started together: network
/// latency is out of our hands and varies a lot, so the waits overlap
/// instead of adding up. Only the fetch runs here; the cache checks, the
/// cross-repo `seen` gate and every message stay in refresh order. A fetch
/// whose `If-Modified-Since` changed meanwhile (two binrepos on one host
/// share a cache file, so the first one's write moves the second's) is not
/// in the map and is simply made when its turn comes.
fn prefetch_remote_indexes(binrepos: &[BinRepo], root: &Path) -> PrefetchedIndexes {
    let mut wanted: Vec<(String, Option<i64>)> = Vec::new();
    for binrepo in binrepos {
        let uri = binrepo.sync_uri.trim_end_matches('/').to_string();
        let cached_text =
            std::fs::read_to_string(edb_cache_packages_file(root, &binrepo.sync_uri)).ok();
        // The header is the first block; the rest of a big index is not read twice.
        let (header, _) = portage_repo::parse_packages_index(
            cached_text
                .as_deref()
                .and_then(|t| t.split("\n\n").next())
                .unwrap_or_default(),
        );
        if cache_serves_without_fetch(cached_text.is_some(), &header, binrepo).is_some() {
            continue;
        }
        let ims = header
            .get("TIMESTAMP")
            .and_then(|s| s.parse::<i64>().ok())
            .filter(|_| cached_text.is_some());
        if !wanted.contains(&(uri.clone(), ims)) {
            wanted.push((uri, ims));
        }
    }
    if wanted.len() < 2 {
        return PrefetchedIndexes::new();
    }
    std::thread::scope(|scope| {
        let handles: Vec<_> = wanted
            .iter()
            .map(|(uri, ims)| scope.spawn(|| fetch_remote_index_text(uri, *ims)))
            .collect();
        wanted
            .iter()
            .cloned()
            .zip(handles)
            .map(|(key, h)| {
                (
                    key,
                    h.join().unwrap_or_else(|e| std::panic::resume_unwind(e)),
                )
            })
            .collect()
    })
}

fn refresh_one_binrepo(args: RefreshOneBinrepoArgs<'_>) -> RefreshOutcome {
    let RefreshOneBinrepoArgs {
        binrepo,
        root,
        pretend,
        filter,
        gpkg_only,
        accept_hint,
        seen,
        prefetched,
    } = args;
    // Messages print the configured URI; fetch URLs use the stripped form.
    let raw = binrepo.sync_uri.as_str();
    let uri = raw.trim_end_matches('/');
    let ok = |overlay: portage_repo::BinaryIndex| {
        portage_repo::set_remote_binary_index_override(
            &binrepo.packages_dir(root),
            Some(std::sync::Arc::new(overlay)),
        );
    };
    // Filtered entries feed the in-memory pool; the cache write below
    // keeps the unfiltered index (see `refresh_binhost_indexes`). Under
    // `gpkg_only` the exclude/include survivors are split once more (xpak
    // dropped with the warning, unknown `PATH`s with their own line).
    let mut ok_entries =
        |header: &std::collections::HashMap<String, String>,
         entries: Vec<std::collections::HashMap<String, String>>| {
            // Portage reads the index's own `URI` header, else the base URL.
            let base = header.get("URI").map(String::as_str).unwrap_or(uri);
            let (entries, invalid_warning) =
                filter_invalid_remote_cpv(entries, &binrepo.name, base);
            if !invalid_warning.is_empty() {
                eprint!("{invalid_warning}");
            }
            let entries = filter.apply(entries);
            // Inter-repo overlap, before the `gpkg_only` check: an instance
            // a higher-priority repo already injected never reaches this
            // repo's format check or warnings.
            let entries: Vec<_> = entries
                .into_iter()
                .filter(|e| !seen.contains(&remote_instance_key(e)))
                .collect();
            let (entries, gpkg_warning) = if gpkg_only {
                apply_gpkg_only(entries, &binrepo.name, base)
            } else {
                (entries, String::new())
            };
            // Only injected entries populate the gate: dropped ones must not
            // shadow the same instance below.
            for e in &entries {
                seen.insert(remote_instance_key(e));
            }
            if !gpkg_warning.is_empty() {
                eprint!("{gpkg_warning}");
                if accept_hint && gpkg_warning.contains("Remote XPAK binpkgs") {
                    eprint!("{ACCEPT_UNSIGNED_HINT}");
                }
            }
            ok(portage_repo::BinaryIndex::from_entries(entries));
        };
    let cached_file = edb_cache_packages_file(root, raw);
    let cached_text = std::fs::read_to_string(&cached_file).ok();
    let (cached_header, cached_entries) = cached_text
        .as_deref()
        .map(portage_repo::parse_packages_index)
        .unwrap_or_default();

    // Refresh is always requested here, so a cached index on a frozen repo is
    // used as-is, and a still-valid cache is used without any fetch.
    if let Some(why) = cache_serves_without_fetch(cached_text.is_some(), &cached_header, binrepo) {
        ok_entries(&cached_header, cached_entries.clone());
        return RefreshOutcome {
            stderr_warning: None,
            stdout_note: Some(use_cached_note(&binrepo.name, why)),
        };
    }

    // A conditional GET against the cached `TIMESTAMP`, like Portage's `_urlopen`.
    let if_modified_since = cached_header
        .get("TIMESTAMP")
        .and_then(|s| s.parse::<i64>().ok())
        .filter(|_| cached_text.is_some());
    // The fetch runs BEFORE any cache-dir write and lands in temp files, never
    // straight into the cache: a stale cache must survive a failed or older
    // remote index.
    let fetched = prefetched
        .remove(&(uri.to_string(), if_modified_since))
        .unwrap_or_else(|| fetch_remote_index_text(uri, if_modified_since));
    match fetched {
        Err(failures) => {
            let warning = Some(binhost_fetch_warning(
                &binrepo.name,
                raw,
                &http_or_summary(&failures),
            ));
            if pretend {
                // Keep the stale copy and say so.
                ok_entries(&cached_header, cached_entries.clone());
                RefreshOutcome {
                    stderr_warning: warning,
                    stdout_note: Some(format!(
                        "[{}] Local copy of unavailable remote index will be used due to --pretend\n",
                        binrepo.name
                    )),
                }
            } else {
                // Drop even the stale copy: the override suppresses the disk cache
                // for the rest of the run.
                portage_repo::set_remote_binary_index_override(&binrepo.packages_dir(root), None);
                RefreshOutcome {
                    stderr_warning: warning,
                    stdout_note: None,
                }
            }
        }
        Ok(None) => {
            // 304: Portage's `UseCachedCopyOfRemoteIndex("up-to-date")`, no rewrite.
            ok_entries(&cached_header, cached_entries.clone());
            RefreshOutcome {
                stderr_warning: None,
                stdout_note: Some(use_cached_note(&binrepo.name, "up-to-date")),
            }
        }
        Ok(Some(remote)) => {
            let (remote_header, remote_entries) = portage_repo::parse_packages_index(&remote.text);
            let remote_ts = remote_header
                .get("TIMESTAMP")
                .and_then(|s| s.parse::<i64>().ok())
                .or(remote.last_modified);
            // Drop a fetched index with no (or unparseable) `TIMESTAMP` and no
            // HTTP `Last-Modified` with the warning.
            if remote_ts.is_none() {
                portage_repo::set_remote_binary_index_override(&binrepo.packages_dir(root), None);
                return RefreshOutcome {
                    stderr_warning: Some(binhost_no_timestamp_warning(&binrepo.name)),
                    stdout_note: None,
                };
            }
            // Drop an index whose `VERSION` is missing, unparseable, or newer than
            // Portage's `_pkgindex_version` (0) with the warning.
            if !remote_header
                .get("VERSION")
                .and_then(|s| s.parse::<i64>().ok())
                .is_some_and(|v| v <= 0)
            {
                portage_repo::set_remote_binary_index_override(&binrepo.packages_dir(root), None);
                return RefreshOutcome {
                    stderr_warning: Some(binhost_unsupported_version_warning(
                        &binrepo.name,
                        remote_header.get("VERSION").map(String::as_str),
                    )),
                    stdout_note: None,
                };
            }
            // The remote index is served only when strictly newer; an equally-old
            // or older remote keeps the cache, with no rewrite.
            let local_ts = cached_header
                .get("TIMESTAMP")
                .and_then(|s| s.parse::<i64>().ok());
            let stale_remote = match (local_ts, remote_ts) {
                (Some(local), Some(remote)) => local >= remote,
                _ => false,
            };
            if stale_remote {
                ok_entries(&cached_header, cached_entries.clone());
                let up_to_date =
                    !uri.starts_with("file://") && local_ts.is_some() && local_ts == remote_ts;
                return RefreshOutcome {
                    stderr_warning: None,
                    stdout_note: up_to_date.then(|| use_cached_note(&binrepo.name, "up-to-date")),
                };
            }
            let now = unix_now() as u64;
            let staged = stamp_download_timestamp(&remote.text, now);
            ok_entries(&remote_header, remote_entries);
            // Best-effort cache write: an unwritable cache dir is ignored; only a
            // write error on a writable dir warns (refreshes stay non-fatal).
            // Either way the in-memory index above is what the run resolves from.
            let write_error = (|| {
                if let Some(parent) = cached_file.parent() {
                    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
                }
                portage_fetch::manifest_write::write_atomic(&cached_file, staged.as_bytes())
            })();
            let stderr_warning = match write_error {
                Ok(()) => None,
                Err(_) if !cache_dir_writable(&cached_file) => None,
                Err(e) => Some(binhost_fetch_warning(&binrepo.name, raw, &e)),
            };
            RefreshOutcome {
                stderr_warning,
                stdout_note: None,
            }
        }
    }
}

/// `[name] Local copy of remote index is <why> and will be used.` on stdout
/// (Portage appends `Last-Modified` detail only under `--verbose`, unmodelled).
fn use_cached_note(binrepo_name: &str, why: &str) -> String {
    format!("[{binrepo_name}] Local copy of remote index is {why} and will be used.\n")
}

/// Seconds since the epoch as `f64` (Portage's `time.time()`).
fn unix_now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

/// `os.access(dirname, W_OK)` without libc: the parent dir's mode bits decide
/// (no probe file is ever created, so nothing can linger in the EROOT cache
/// dir). A missing directory counts as unwritable. Refreshes stay non-fatal,
/// so a failed write still only warns.
fn cache_dir_writable(cache_file: &Path) -> bool {
    let dir = cache_file.parent().unwrap_or_else(|| Path::new("."));
    std::fs::metadata(dir).is_ok_and(|m| !m.permissions().readonly())
}

/// Stamp (or replace) the `DOWNLOAD_TIMESTAMP` header before caching a fetched
/// index, so a later run's `TTL` check sees it.
// Portage: lib/portage/dbapi/bintree.py, _populate_remote
fn stamp_download_timestamp(text: &str, now_secs: u64) -> String {
    let marker = format!("DOWNLOAD_TIMESTAMP: {now_secs}");
    // `rest` keeps the blank separator line; the header lines below each end
    // with their own newline, so cut at the header's last newline (Portage
    // reads a second blank line as the end of the index: zero packages).
    let (header, rest) = match text.find("\n\n") {
        Some(i) => text.split_at(i + 1),
        None => (text, ""),
    };
    let mut out = String::new();
    let mut stamped = false;
    for line in header.lines() {
        if line.starts_with("DOWNLOAD_TIMESTAMP:") && !stamped {
            out.push_str(&marker);
            stamped = true;
        } else {
            out.push_str(line);
        }
        out.push('\n');
    }
    if !stamped {
        out.push_str(&marker);
        out.push('\n');
    }
    out.push_str(rest);
    out
}

/// Fetch one binrepo's remote `Packages` body as text. A `file://` repo is
/// read from its own directory (`Packages.gz` first; a missing `.gz` falls
/// through, a corrupt one fails outright); anything else goes over quiet wget
/// into temp files (never the cache), preferring a compressed index
/// (`Packages.gz`, then the `Packages.zst` superset, then plain `Packages`).
/// Every attempt runs quiet: the transcript is captured for message shaping.
// Portage: lib/portage/dbapi/bintree.py, _populate_remote
fn fetch_remote_index_text(uri: &str, if_modified_since: Option<i64>) -> FetchedIndex {
    if let Some(rest) = uri.strip_prefix("file://") {
        let dir = Path::new(rest);
        let gz = dir.join("Packages.gz");
        if gz.is_file() {
            let out = std::process::Command::new("gzip")
                .arg("-dc")
                .arg(&gz)
                .output();
            return match out {
                Ok(out) if out.status.success() => Ok(Some(FetchedRemoteIndex {
                    text: String::from_utf8_lossy(&out.stdout).into_owned(),
                    last_modified: None,
                })),
                Ok(out) => Err(vec![portage_fetch::QuietFetchError {
                    summary: "gzip -dc Packages.gz failed".to_string(),
                    stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
                }]),
                Err(e) => Err(vec![portage_fetch::QuietFetchError {
                    summary: format!("gzip -dc {}: {e}", gz.display()),
                    stderr: String::new(),
                }]),
            };
        }
        let plain = dir.join("Packages");
        return std::fs::read_to_string(&plain)
            .map(|text| {
                Some(FetchedRemoteIndex {
                    text,
                    last_modified: None,
                })
            })
            .map_err(|e| {
                vec![portage_fetch::QuietFetchError {
                    summary: format!("{}: {e}", plain.display()),
                    stderr: String::new(),
                }]
            });
    }

    static FETCH_TMP_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let mut tmps: Vec<std::path::PathBuf> = Vec::new();
    let tmp = |tmps: &mut Vec<std::path::PathBuf>, suffix: &str| {
        let path = std::env::temp_dir().join(format!(
            "portuale-binhost-{}-{}-{suffix}",
            std::process::id(),
            FETCH_TMP_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        tmps.push(path.clone());
        path
    };
    let cleanup = |tmps: &[std::path::PathBuf]| {
        for t in tmps {
            let _ = std::fs::remove_file(t);
        }
    };
    // A downloaded-but-corrupt compressed index fails immediately, with NO
    // plain-`Packages` attempt: Portage's `gzip.BadGzipFile` subclasses
    // `OSError` (verified against the stdlib), so it escapes the fetch loop
    // straight to the outer handler.
    let mut extra_args: Vec<String> = vec!["--server-response".to_string()];
    if let Some(ts) = if_modified_since {
        extra_args.push(format!("--header=If-Modified-Since: {}", http_date(ts + 5)));
    }
    let mut failures: Vec<portage_fetch::QuietFetchError> = Vec::new();
    for (ext, tool) in [("gz", "gzip"), ("zst", "zstd")] {
        let compressed = tmp(&mut tmps, ext);
        match crate::fetch::wget_fetch_quiet(
            &format!("{uri}/Packages.{ext}"),
            &compressed,
            &extra_args,
        ) {
            Err(e) if is_not_modified(&e.stderr) => {
                cleanup(&tmps);
                return Ok(None);
            }
            Err(e) => failures.push(e),
            Ok(transcript) => {
                let plain_tmp = tmp(&mut tmps, "plain");
                let decompressed = match std::fs::File::create(&plain_tmp) {
                    Err(e) => {
                        failures.push(portage_fetch::QuietFetchError {
                            summary: format!("{}: {e}", plain_tmp.display()),
                            stderr: String::new(),
                        });
                        cleanup(&tmps);
                        return Err(failures);
                    }
                    Ok(out) => std::process::Command::new(tool)
                        .arg("-dc")
                        .arg(&compressed)
                        .stdout(std::process::Stdio::from(out))
                        .status()
                        .is_ok_and(|s| s.success()),
                };
                match std::fs::read_to_string(&plain_tmp) {
                    Ok(text) if decompressed => {
                        let last_modified = last_modified_from_transcript(&transcript);
                        cleanup(&tmps);
                        return Ok(Some(FetchedRemoteIndex {
                            text,
                            last_modified,
                        }));
                    }
                    _ => {
                        cleanup(&tmps);
                        failures.push(portage_fetch::QuietFetchError {
                            summary: format!("{tool} -dc Packages.{ext} failed"),
                            stderr: String::new(),
                        });
                        return Err(failures);
                    }
                }
            }
        }
    }
    let plain_tmp = tmp(&mut tmps, "plain");
    match crate::fetch::wget_fetch_quiet(&format!("{uri}/Packages"), &plain_tmp, &extra_args) {
        Ok(transcript) => {
            let last_modified = last_modified_from_transcript(&transcript);
            let result = std::fs::read_to_string(&plain_tmp)
                .map(|text| {
                    Some(FetchedRemoteIndex {
                        text,
                        last_modified,
                    })
                })
                .map_err(|e| {
                    vec![portage_fetch::QuietFetchError {
                        summary: format!("{}: {e}", plain_tmp.display()),
                        stderr: String::new(),
                    }]
                });
            cleanup(&tmps);
            result
        }
        Err(e) if is_not_modified(&e.stderr) => {
            cleanup(&tmps);
            Ok(None)
        }
        Err(e) => {
            failures.push(e);
            cleanup(&tmps);
            Err(failures)
        }
    }
}

/// The wget transcript of a conditional GET the server answered with 304.
// Portage: lib/portage/dbapi/bintree.py, _populate_remote (`err.code == 304`)
fn is_not_modified(stderr: &str) -> bool {
    wget_status_lines(stderr)
        .last()
        .is_some_and(|status| status.starts_with("304 "))
}

/// The HTTP `Last-Modified` header from a `--server-response` wget
/// transcript as Unix seconds. The final occurrence wins when a redirect
/// printed more than one response.
// Portage: lib/portage/util/_urlopen.py, http_to_timestamp
fn last_modified_from_transcript(transcript: &str) -> Option<i64> {
    transcript.lines().rev().find_map(|line| {
        let (key, value) = line.trim().split_once(':')?;
        key.eq_ignore_ascii_case("Last-Modified")
            .then(|| parse_http_date(value.trim()))
            .flatten()
    })
}

/// Parse an IMF-fixdate HTTP date (`Sat, 26 Dec 2026 13:04:07 GMT`) as Unix
/// seconds, the inverse of [`http_date`].
// Portage: lib/portage/util/_urlopen.py, http_to_timestamp
fn parse_http_date(value: &str) -> Option<i64> {
    let rest = value.split_once(',').map_or(value, |(_, rest)| rest).trim();
    let mut parts = rest.split_whitespace();
    let day: i64 = parts.next()?.parse().ok()?;
    let month = match parts.next()? {
        "Jan" => 1,
        "Feb" => 2,
        "Mar" => 3,
        "Apr" => 4,
        "May" => 5,
        "Jun" => 6,
        "Jul" => 7,
        "Aug" => 8,
        "Sep" => 9,
        "Oct" => 10,
        "Nov" => 11,
        "Dec" => 12,
        _ => return None,
    };
    let year: i64 = parts.next()?.parse().ok()?;
    let mut clock = parts.next()?.split(':');
    let hour: i64 = clock.next()?.parse().ok()?;
    let minute: i64 = clock.next()?.parse().ok()?;
    let second: i64 = clock.next()?.parse().ok()?;
    if clock.next().is_some()
        || !(1..=31).contains(&day)
        || !(0..=23).contains(&hour)
        || !(0..=59).contains(&minute)
        || !(0..=60).contains(&second)
    {
        return None;
    }
    if let Some(zone) = parts.next()
        && !zone.eq_ignore_ascii_case("GMT")
        && !zone.eq_ignore_ascii_case("UTC")
    {
        return None;
    }
    Some(days_from_civil(year, month, day) * 86_400 + hour * 3_600 + minute * 60 + second)
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = if month > 2 { month - 3 } else { month + 9 };
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// RFC 1123 GMT date of a Unix timestamp, as Python's `formatdate(usegmt=True)`.
// Portage: lib/portage/util/_urlopen.py, timestamp_to_http
fn http_date(ts: i64) -> String {
    const DAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let days = ts.div_euclid(86_400);
    let secs = ts.rem_euclid(86_400);
    // Civil-from-days (Howard Hinnant).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{}, {day:02} {} {year} {:02}:{:02}:{:02} GMT",
        DAYS[days.rem_euclid(7) as usize],
        MONTHS[(month - 1) as usize],
        secs / 3600,
        secs % 3600 / 60,
        secs % 60
    )
}

/// Prefer a server status line (`HTTP Error 500: ...`, from the first attempt
/// that has one) over the wget summary. Attempts hit the same server, so the
/// first parseable one is representative.
fn http_or_summary(failures: &[portage_fetch::QuietFetchError]) -> String {
    failures
        .iter()
        .find_map(|f| wget_http_error(&f.stderr))
        .unwrap_or_else(|| {
            failures
                .last()
                .map(|f| f.summary.clone())
                .unwrap_or_else(|| "index refresh failed".to_string())
        })
}

/// Whether an index record carries a `pkg_pretend` the pass must run:
/// EAPI 4+ with `pretend` in `DEFINED_PHASES`.
fn index_record_needs_pretend(record: &std::collections::HashMap<String, String>) -> bool {
    let get = |key: &str| record.get(key).map(|s| s.trim().to_string());
    let eapi_ok = !matches!(get("EAPI").as_deref(), Some("0" | "1" | "2" | "3"));
    let pretend_defined =
        get("DEFINED_PHASES").is_some_and(|d| d.split_whitespace().any(|p| p == "pretend"));
    eapi_ok && pretend_defined
}

/// Arguments of [`binary_entry_needs_pretend`].
pub(crate) struct BinaryEntryNeedsPretendArgs<'a> {
    pub(crate) entry: &'a GraphEntry,
    pub(crate) pkgdir: &'a Path,
    pub(crate) config: &'a Config,
    pub(crate) root: &'a Path,
}

/// Portage's `_pkg_needs_pretend` EAPI/`DEFINED_PHASES` half for a binary
/// entry: a local `$PKGDIR` file is gated on its `<pkgdir>/Packages`
/// stanza; a remote entry with no local file is gated on the remote index
/// record (Portage reads `x.metadata`, the bintree record), like the file
/// the pass is about to fetch. Unreadable local metadata fails open so the
/// pretend itself reports; a remote entry with no record stays silent (the
/// merge reports the missing file).
// Portage: _emerge/Scheduler.py, `_pkg_needs_pretend`
fn binary_entry_needs_pretend(args: BinaryEntryNeedsPretendArgs<'_>) -> bool {
    let BinaryEntryNeedsPretendArgs {
        entry,
        pkgdir,
        config,
        root,
    } = args;
    let Some(version) = crate::emerge_build::entry_version(entry) else {
        return false;
    };
    let Some(binpkg_path) = local_binpkg_of(pkgdir, entry, version) else {
        // No local file: only a remote entry may still pretend, from its
        // index record. A resumed or fresh local entry with no file fails
        // at merge, never in the pass.
        if !entry.remote_binary {
            return false;
        }
        let local = portage_repo::BinaryIndex::from_pkgdir(pkgdir);
        let remote = mrg_director::RemoteBinhostIndex {
            config,
            root,
            local: &local,
        };
        let Some((_, record)) = remote.metadata_with_source_instance(
            &entry.category,
            &entry.package,
            version,
            portage_repo::BinaryBuild::of_entry(entry),
        ) else {
            return false;
        };
        return index_record_needs_pretend(&record);
    };
    // The gate reads the `<pkgdir>/Packages` stanza, never the file: a
    // truncated archive still filters exactly like Portage (whose
    // `_pkg_needs_pretend` reads `x.metadata`, the index record), so a
    // pretend-less truncated binpkg reaches the merge-time verifier with
    // its `>>> Emerging binary` + digest block instead of dying in the
    // pass on the unreadable file (pinned by the pmtest contract suite).
    // No vouching stanza fails open: the merge reports it.
    let record = local_index_record(LocalIndexRecordArgs {
        pkgdir,
        category: &entry.category,
        package: &entry.package,
        version,
        build_id: entry.build_id.as_deref(),
        binpkg_path: &binpkg_path,
    });
    let Some(record) = record else { return true };
    index_record_needs_pretend(&record)
}

/// Arguments of [`pretend_one_mixed_entry`].
pub(crate) struct PretendOneMixedEntryArgs<'a> {
    pub(crate) entry: &'a GraphEntry,
    pub(crate) config: &'a Config,
    pub(crate) repos: &'a [RepoConfig],
    pub(crate) root: &'a Path,
    pub(crate) pkgdir: &'a Path,
    pub(crate) portage_tmpdir: &'a Path,
    pub(crate) merge_options: &'a MergeOptions,
    pub(crate) log_path: &'a Path,
}

/// Arguments of [`pretend_binary_entry_from_path`].
struct PretendBinaryEntryFromPathArgs<'a> {
    entry: &'a GraphEntry,
    binpkg_path: &'a Path,
    version: &'a str,
    root: &'a Path,
    portage_tmpdir: &'a Path,
    merge_options: &'a MergeOptions,
    log_path: &'a Path,
}

/// Run one binary entry's up-front `pkg_pretend` from an already-located
/// (local or just-fetched remote) binpkg file.
fn pretend_binary_entry_from_path(args: PretendBinaryEntryFromPathArgs<'_>) -> Result<(), String> {
    let PretendBinaryEntryFromPathArgs {
        entry,
        binpkg_path,
        version,
        root,
        portage_tmpdir,
        merge_options,
        log_path,
    } = args;
    let entry_tmpdir = crate::emerge_build::binary_entry_portage_tmpdir(
        merge_options,
        entry,
        version,
        portage_tmpdir,
    );
    let mut pretend_options = merge_options.clone();
    pretend_options.log_file = Some(log_path.to_path_buf());
    crate::ebuild_merge::pretend_binary_entry(crate::ebuild_merge::PretendBinaryEntryArgs {
        binpkg_path,
        root,
        portage_tmpdir: &entry_tmpdir,
        options: &pretend_options,
    })
}

/// One mixed-plan entry's up-front `pkg_pretend`, captured to
/// `log_path`. Source entries pretend from their ebuild (the scheduler's
/// own helper); binary entries with a local `$PKGDIR` file pretend from
/// the extracted binpkg metadata; a remote entry is fetched and verified
/// first (the merge reuses the fetched file). A resumed or fresh local
/// entry with no file stays silent here and fails at merge instead.
// Portage: _emerge/Scheduler.py, _run_pkg_pretend_one
fn pretend_one_mixed_entry(args: PretendOneMixedEntryArgs<'_>) -> Result<(), String> {
    let PretendOneMixedEntryArgs {
        entry,
        config,
        repos,
        root,
        pkgdir,
        portage_tmpdir,
        merge_options,
        log_path,
    } = args;
    if entry.source != portage_repo::CandidateSource::Binary {
        return crate::emerge_build::pretend_one_entry(crate::emerge_build::PretendOneEntryArgs {
            entry,
            repos,
            root,
            portage_tmpdir,
            options: merge_options,
            log_path,
        });
    }
    let Some(version) = crate::emerge_build::entry_version(entry) else {
        return Ok(());
    };
    let Some(binpkg_path) = local_binpkg_of(pkgdir, entry, version) else {
        // No local file: only a remote entry may still pretend, fetched
        // and verified up front like Portage; the merge reuses the file.
        // A resumed or fresh local entry with no file fails at merge.
        if !entry.remote_binary {
            return Ok(());
        }
        let fetched = fetch_remote_binpkg_for_pretend(FetchRemoteBinpkgArgs {
            entry,
            version,
            config,
            root,
            pkgdir,
            log_path,
            merge_options,
        })?;
        return pretend_binary_entry_from_path(PretendBinaryEntryFromPathArgs {
            entry,
            binpkg_path: &fetched,
            version,
            root,
            portage_tmpdir,
            merge_options,
            log_path,
        });
    };
    pretend_binary_entry_from_path(PretendBinaryEntryFromPathArgs {
        entry,
        binpkg_path: &binpkg_path,
        version,
        root,
        portage_tmpdir,
        merge_options,
        log_path,
    })
}

/// One mixed-plan entry plus everything the pretend pass needs for it.
/// A binary with no local `$PKGDIR` file stays silent up front and fails
/// at merge instead, unless it is a remote entry (fetched in the pass).
struct MixedPretendEntry<'a> {
    entry: &'a GraphEntry,
    config: &'a Config,
    repos: &'a [RepoConfig],
    root: &'a Path,
    pkgdir: &'a Path,
    portage_tmpdir: &'a Path,
    options: &'a MergeOptions,
}

impl crate::emerge_build::PretendEntry for MixedPretendEntry<'_> {
    fn entry(&self) -> &GraphEntry {
        self.entry
    }
    fn needs_pretend(&self) -> bool {
        if !crate::emerge_build::pretend_needs_run(self.entry) {
            return false;
        }
        if self.entry.source == portage_repo::CandidateSource::Binary {
            binary_entry_needs_pretend(BinaryEntryNeedsPretendArgs {
                entry: self.entry,
                pkgdir: self.pkgdir,
                config: self.config,
                root: self.root,
            })
        } else {
            crate::emerge_build::source_entry_needs_pretend(self.entry, self.repos)
        }
    }
    fn entry_tmpdir(&self) -> Result<std::path::PathBuf, String> {
        let Some(version) = self.version() else {
            return Err(format!(
                "{}/{}: no version to pretend",
                self.entry.category, self.entry.package
            ));
        };
        if self.entry.source == portage_repo::CandidateSource::Binary {
            Ok(crate::emerge_build::binary_entry_portage_tmpdir(
                self.options,
                self.entry,
                version,
                self.portage_tmpdir,
            ))
        } else {
            crate::emerge_build::entry_portage_tmpdir(
                self.options,
                self.entry,
                version,
                self.portage_tmpdir,
            )
        }
    }
    fn run_pretend(&self) -> crate::emerge_build::PretendRun {
        if self.entry.source == portage_repo::CandidateSource::Binary {
            // The capture stages outside the builddir: the binary hook
            // resets the builddir (and with it any pre-created log).
            let (cp, version) = match crate::emerge_build::scheduler_cp_version(self.entry) {
                Ok(found) => found,
                Err(_) => {
                    return crate::emerge_build::PretendRun {
                        log: None,
                        result: Ok(()),
                    };
                }
            };
            let t_base = match self.entry_tmpdir() {
                Ok(t_base) => t_base,
                Err(e) => {
                    return crate::emerge_build::PretendRun {
                        log: None,
                        result: Err(e),
                    };
                }
            };
            return crate::emerge_build::run_staged_pretend(
                crate::emerge_build::RunStagedPretendArgs {
                    entry: self.entry,
                    cp: &cp,
                    version: &version,
                    portage_tmpdir: self.portage_tmpdir,
                    t_base: &t_base,
                    run: &|staging| {
                        pretend_one_mixed_entry(PretendOneMixedEntryArgs {
                            entry: self.entry,
                            config: self.config,
                            repos: self.repos,
                            root: self.root,
                            pkgdir: self.pkgdir,
                            portage_tmpdir: self.portage_tmpdir,
                            merge_options: self.options,
                            log_path: staging,
                        })
                    },
                },
            );
        }
        crate::emerge_build::SourcePretendEntry {
            entry: self.entry,
            repos: self.repos,
            root: self.root,
            portage_tmpdir: self.portage_tmpdir,
            options: self.options,
        }
        .run_pretend()
    }
}

/// Arguments of [`run_merge_plan`].
pub struct RunMergePlanArgs<'a> {
    pub entries: &'a [GraphEntry],
    pub config: &'a Config,
    pub repos: &'a [RepoConfig],
    pub root: &'a Path,
    pub pkgdir: &'a Path,
    pub portage_tmpdir: &'a Path,
    pub merge_options: &'a MergeOptions,
    pub keep_going: bool,
    pub buildpkg: Option<&'a crate::ebuild_package::PackageOptions>,
    pub buildpkg_exclude: &'a [String],
    /// `--jobs` after the interactive-package fallback; the up-front
    /// `pkg_pretend` pass runs up to this many pretends at once.
    pub jobs: usize,
    /// The scheduler-display mode, computed once by the caller. The mixed plan
    /// runs serially, so the mode only carries the blank/`>>>` rule; `Jobs:`
    /// events for the mixed plan are a later slice.
    pub mode: crate::emerge_build::StatusMode,
}

/// Merge every resolved entry (already in dependency-first merge order),
/// dispatching per entry on `entry.source` (Portage's "prefer a binary, fall
/// back to source" is the resolver's job, stamped on each `GraphEntry`):
/// a `Binary` entry is downloaded (if remote) and merged; anything else is
/// built+merged from source; `AlreadyInstalled` is a silent no-op; an
/// `Uninstall` row unmerges its package at its place in the list.
/// `--getbinpkgonly` (binary-only resolve) never yields a non-`Binary` entry.
pub fn run_merge_plan(
    args: RunMergePlanArgs<'_>,
) -> Result<crate::emerge_build::MergePassReport, crate::emerge_build::MergePassError> {
    let RunMergePlanArgs {
        entries,
        config,
        repos,
        root,
        pkgdir,
        portage_tmpdir,
        merge_options,
        keep_going,
        buildpkg,
        buildpkg_exclude,
        jobs,
        mode,
    } = args;
    // Per-build/install cgroup accounting (silent no-op unless FEATURES=cgroup
    // and cgroupfs is writable).
    let _cgroup = crate::emerge_build::CgroupGuard::start_for_options(
        merge_options,
        mode.background,
        mode.verbose_level,
    );
    // `^C` / `SIGTERM` stop the phases and exit 128+N, like Portage.
    let _exit_on_signal =
        crate::ebuild_phases::ExitOnSignalGuard::install(|code| std::process::exit(code));
    // A source build always runs ebuild phases, so a binary that cannot find
    // the vendored runtime fails before anything is fetched. Binary merges are
    // not gated here (a hookless gpkg never spawns a shell).
    if entries.iter().any(|e| {
        e.source != portage_repo::CandidateSource::Binary
            && !matches!(
                e.outcome,
                portage_repo::PretendOutcome::AlreadyInstalled { .. }
                    | portage_repo::PretendOutcome::NoVisibleCandidate
            )
    }) {
        crate::ebuild_phases::require_phase_runtime()?;
    }
    // One display per merge run.
    let total_builds = entries
        .iter()
        .filter(|e| {
            e.source == portage_repo::CandidateSource::Binary
                || crate::emerge_build::entry_counts_toward_progress(e)
        })
        .count();
    let display = crate::emerge_build::StatusDisplay::new(
        mode,
        total_builds,
        crate::emerge_build::progress_color(),
    );
    let source_paths = |entry: &GraphEntry| {
        crate::emerge_build::source_paths_for(merge_options, entry, portage_tmpdir)
    };
    let report = crate::emerge_build::FailReport {
        root,
        source_paths: &source_paths,
        features: crate::emerge_build::resolved_features(merge_options),
        quiet: merge_options.quiet,
        background: mode.background,
        quiet_fail: merge_options.quiet_fail,
        implicit_iuse: crate::emerge_build::profile_implicit_iuse(merge_options),
    };
    // The up-front `pkg_pretend` pass runs before any merge, its outputs
    // replayed in merge-list order; a failure aborts before anything merges.
    // Source entries and binaries pretend here (a remote binary is fetched
    // and verified first); a resumed or fresh local entry with no file
    // fails at merge instead.
    // Portage: _emerge/Scheduler.py, _run_pkg_pretend
    //
    // The pass borrows `merge_options` read-only; the merges below run on a
    // clone with `skip_pretend` set, so neither the source engine nor the
    // binary hook replays `pretend` a second time.
    let failures = {
        let stdout = std::io::stdout();
        let mut replay = stdout.lock();
        let wrapped: Vec<MixedPretendEntry<'_>> = entries
            .iter()
            .map(|entry| MixedPretendEntry {
                entry,
                config,
                repos,
                root,
                pkgdir,
                portage_tmpdir,
                options: merge_options,
            })
            .collect();
        crate::emerge_build::run_pretend_pass(crate::emerge_build::RunPretendPassArgs {
            entries: &wrapped,
            jobs,
            replay: &mut replay,
        })
    };
    if crate::emerge_build::finish_failed_pretend(crate::emerge_build::FinishFailedPretendArgs {
        report: &report,
        entries,
        failures,
        keep_going,
    })? {
        return Ok(crate::emerge_build::MergePassReport::default());
    }
    let mut merge_options = merge_options.clone();
    merge_options.skip_pretend = true;
    let merge_options = &merge_options;
    // This loop merges one entry at a time and fires no `>>> Jobs:` events,
    // so the observability counters are kept here.
    let observed = crate::emerge_build::ObservedRun::new(total_builds);
    crate::emerge_build::run_merge_loop(entries, keep_going, &report, |_, entry, entry_progress| {
        // An `IDEPEND` dep merges into the running root, like Portage.
        let entry_root = crate::emerge_build::entry_merge_root(entry, root);
        let root = entry_root.as_path();
        if crate::emerge_build::is_uninstall(entry) {
            return crate::emerge_build::run_uninstall_entry(
                crate::emerge_build::RunUninstallEntryArgs {
                    entry,
                    root,
                    portage_tmpdir,
                    options: merge_options,
                },
            );
        }
        // Derive the entry's `MergeUnit` and dispatch on its kind through the
        // source/binary engines. An entry with nothing to merge stays a silent
        // no-op, exactly the merge functions' own early return.
        let Some(unit) = crate::merge_engines::merge_unit_for_entry(entry, root, entry_progress)
        else {
            return Ok(());
        };
        let ctx = mrg_director::MergeContext {
            root: root.to_path_buf(),
            builddir: portage_tmpdir.to_path_buf(),
            jobs: 1,
            keep_going,
        };
        let binary = matches!(unit.kind, mrg_director::MergeKind::Binary);
        observed.start(entry, root, binary);
        if binary {
            // A binary package has no build half: its row is a merge from the start.
            crate::emerge_build::observe_task_built(entry, root);
        }
        let outcome = match unit.kind {
            mrg_director::MergeKind::Source => {
                let bp = buildpkg.filter(|opts| {
                    crate::emerge_build::entry_buildpkg_wanted(
                        entry,
                        repos,
                        buildpkg_exclude,
                        opts.buildpkg_live,
                    )
                });
                crate::merge_engines::SourceEngine {
                    repos,
                    root,
                    portage_tmpdir,
                    options: merge_options,
                    buildpkg: bp,
                    buildpkg_exclude,
                    display: &display,
                    // The up-front pass above already replayed `pretend`.
                    skip_pretend: true,
                }
                .execute(&unit, &ctx)
            }
            mrg_director::MergeKind::Binary => match (crate::merge_engines::BinaryEngine {
                config,
                root,
                pkgdir,
                portage_tmpdir,
                options: merge_options,
                display: &display,
            })
            // MergeUnit drops build_time, which a remote build lookup needs.
            .merge_entry(entry, entry_progress)
            {
                Ok(()) => mrg_director::MergeOutcome::Merged,
                Err(e) => mrg_director::MergeOutcome::Failed(e),
            },
        };
        observed.finish(
            entry,
            root,
            !matches!(outcome, mrg_director::MergeOutcome::Failed(_)),
        );
        match outcome {
            mrg_director::MergeOutcome::Merged | mrg_director::MergeOutcome::Skipped(_) => Ok(()),
            mrg_director::MergeOutcome::Failed(e) => Err(e),
        }
    })
}

/// Arguments of [`merge_one_binary_entry`].
pub(crate) struct MergeOneBinaryEntryArgs<'a> {
    pub(crate) entry: &'a GraphEntry,
    pub(crate) config: &'a Config,
    pub(crate) root: &'a Path,
    pub(crate) pkgdir: &'a Path,
    pub(crate) portage_tmpdir: &'a Path,
    pub(crate) merge_options: &'a MergeOptions,
    pub(crate) progress: mrg_director::MergeProgress,
    pub(crate) display: &'a crate::emerge_build::StatusDisplay,
}

/// One `Binary` entry of the merge loop: `AlreadyInstalled` is a silent no-op;
/// `New`/`Upgrade`/`Downgrade`/`Reinstall` are fetched (remote) or located
/// (`$PKGDIR`) and merged (a replaced same-slot version is unmerged itself).
pub(crate) fn merge_one_binary_entry(args: MergeOneBinaryEntryArgs<'_>) -> Result<(), String> {
    let MergeOneBinaryEntryArgs {
        entry,
        config,
        root,
        pkgdir,
        portage_tmpdir,
        merge_options,
        progress,
        display,
    } = args;
    let cp = format!("{}/{}", entry.category, entry.package);
    let version = match &entry.outcome {
        // A removal installs no binary.
        PretendOutcome::AlreadyInstalled { .. } | PretendOutcome::Uninstall { .. } => return Ok(()),
        PretendOutcome::New { version } | PretendOutcome::Reinstall { version, .. } => {
            version.clone()
        }
        PretendOutcome::Upgrade { to, .. } | PretendOutcome::Downgrade { to, .. } => to.clone(),
        PretendOutcome::NoVisibleCandidate => {
            return Err(format!("no binary package available for {cp}"));
        }
    };
    let cpv_full = format!("{cp}-{version}");

    // The entry's own `PORTAGE_TMPDIR` (`package.env`) holds its build
    // directory, log and elog, like the source path.
    // Portage: _emerge/Binpkg.py, _start
    let entry_tmpdir = crate::emerge_build::binary_entry_portage_tmpdir(
        merge_options,
        entry,
        &version,
        portage_tmpdir,
    );
    let portage_tmpdir = entry_tmpdir.as_path();

    // The per-package `Emerging binary (N of M) cpv::repo` line: the `>>> Merging
    // binary package ...` line's shape.
    let color = crate::emerge_build::progress_color();
    crate::events::pkg_start(progress.cur, progress.max, &cpv_full, true);
    display.status(&crate::emerge_build::emerging_line(
        entry, &version, progress, root, &color,
    ));
    crate::emerge_build::merge_started(progress, &cpv_full, root);

    let (binpkg_path, fetched_verify) = resolve_binpkg(ResolveBinpkgArgs {
        entry,
        version: &version,
        cp: &cp,
        config,
        root,
        pkgdir,
        portage_tmpdir,
        merge_options,
    })?;

    // A local binpkg the `<pkgdir>/Packages` index vouches for is verified at
    // merge -- size first, then every digest the record carries -- against the
    // index's own values. A mismatch prints the `!!! Digest verification
    // failed:` block to stdout AND the package `build.log`, renames the file
    // to `._checksum_failure_.<rand>`, and fails the package with the `>>>
    // Failed to emerge ...` tail. A binpkg no record vouches for skips this
    // (nothing to verify against); remote downloads were already checked
    // against the remote record, so only a purely local binpkg is re-checked
    // here. The returned error is a silent sentinel the CLI boundary drops
    // (exit 1, no resume notice, no `emerge:` line).
    verify_and_announce_binpkg(VerifyBinpkgArgs {
        entry,
        version: &version,
        cp: &cp,
        binpkg_path: &binpkg_path,
        pkgdir,
        config,
        root,
        portage_tmpdir,
        merge_options,
        display,
        color: &color,
    })?;
    // The per-package line between locating/fetching above and the vdb merge
    // below.
    display.status(&crate::emerge_build::installing_line(
        entry, &version, progress, root, &color,
    ));
    // A binary merge is a package task too: refresh the protect lists its
    // `dblink` reads.
    let reloaded_protect = crate::emerge_build::reloaded_config_protect(merge_options);
    let mut entry_options;
    let merge_options = if fetched_verify.is_some() || reloaded_protect.is_some() {
        entry_options = merge_options.clone();
        if let Some(gpg) = fetched_verify {
            entry_options.gpg_verify = gpg;
        }
        if let Some((protect, mask)) = reloaded_protect {
            entry_options.config_protect = protect;
            entry_options.config_protect_mask = mask;
        }
        &entry_options
    } else {
        merge_options
    };
    // The hooks' output is captured to this entry's build log in
    // background mode (like the scheduler's merge half): the `Failed to
    // install` tail and the end-of-run `Messages` flush read it back. In
    // the foreground the hooks inherit the terminal, like the source
    // serial path (the failure tail's log path is derived at record
    // time instead).
    // Portage: _emerge/Binpkg (PORTAGE_LOG_FILE)
    let mut per_entry = merge_options.clone();
    if display.mode.background {
        per_entry.log_file = Some(crate::emerge_build::build_log_path(
            portage_tmpdir,
            &entry.category,
            &entry.package,
            &version,
            &crate::emerge_build::resolved_features(merge_options),
        ));
    }
    let base_log = per_entry.log_file.clone().unwrap_or_else(|| {
        crate::emerge_build::build_log_path(
            portage_tmpdir,
            &entry.category,
            &entry.package,
            &version,
            &crate::emerge_build::resolved_features(merge_options),
        )
    });
    let t_dir = portage_tmpdir
        .join("portage")
        .join(&entry.category)
        .join(format!("{}-{version}", entry.package))
        .join("temp");
    let install_log = crate::elog::echo_logfile_for(&t_dir)
        .map(std::path::PathBuf::from)
        .unwrap_or(base_log);
    let outcome = match ebuild_merge::merge_binpkg(&binpkg_path, root, portage_tmpdir, &per_entry) {
        Ok(outcome) => outcome,
        Err(e) => {
            crate::emerge_build::finish_install(&cpv_full, Some(&install_log), display);
            let emsg = e.to_string();
            // Asked again rather than read from the message: whatever the
            // signature policy refuses must not stay for a later local run.
            let refused = binpkg_path.to_string_lossy().ends_with(".gpkg.tar")
                && crate::binpkg::verify_gpkg_manifest(&binpkg_path, &per_entry.gpg_verify)
                    .is_err();
            if refused {
                discard_refused_download(DiscardRefusedDownloadArgs {
                    entry,
                    pkgdir,
                    binpkg_path: &binpkg_path,
                    config,
                });
            }
            let requested = crate::emerge_build::resolved_features(&per_entry)
                .split_whitespace()
                .any(|f| f == "binpkg-request-signature");
            if !requested && emsg.contains("binpkg appears unsigned") {
                eprint!("{ACCEPT_UNSIGNED_HINT}");
            }
            return Err(e);
        }
    };
    if outcome.postinst_failed {
        // The merge landed (files and vdb entry are live): `>>> Completed`
        // prints like `PackageMerge._install_exit`, and the world record
        // below is skipped for this entry. The clean never runs after a
        // postinst failure (the `_postinst_failure` builddir rule); the
        // error carries the endgame wording.
        // Portage: _emerge/PackageMerge.py, _install_exit; vartree.py
        display.status(&crate::emerge_build::completed_line(
            entry, &version, progress, root, &color,
        ));
        crate::emerge_build::merge_completed(progress, &cpv_full, root);
        crate::emerge_build::finish_install(&cpv_full, Some(&install_log), display);
        return Err(crate::emerge_build::postinst_failed_error(
            &cp,
            &version,
            outcome.status,
        ));
    }
    if outcome.status != 0 {
        crate::emerge_build::finish_install(&cpv_full, Some(&install_log), display);
        return Err(format!(
            "{cp}-{version}: binpkg merge failed ({})",
            outcome.status
        ));
    }
    for line in &outcome.world_lines {
        display.status(line);
    }
    // The per-package `Completed (N of M) cpv::repo` line.
    display.status(&crate::emerge_build::completed_line(
        entry, &version, progress, root, &color,
    ));
    crate::emerge_build::merge_completed(progress, &cpv_full, root);
    crate::emerge_build::finish_install(&cpv_full, Some(&install_log), display);
    Ok(())
}

/// Arguments of [`resolve_binpkg`].
struct ResolveBinpkgArgs<'a> {
    entry: &'a GraphEntry,
    version: &'a str,
    cp: &'a str,
    config: &'a Config,
    root: &'a Path,
    pkgdir: &'a Path,
    portage_tmpdir: &'a Path,
    merge_options: &'a MergeOptions,
}

/// Finds the local binpkg or fetches and verifies a remote one.
fn resolve_binpkg(
    args: ResolveBinpkgArgs<'_>,
) -> Result<(std::path::PathBuf, Option<crate::binpkg::GpgVerify>), String> {
    let ResolveBinpkgArgs {
        entry,
        version,
        cp,
        config,
        root,
        pkgdir,
        portage_tmpdir,
        merge_options,
    } = args;
    let local = local_binpkg_of(pkgdir, entry, version);
    // A local entry's `$PKGDIR` file; only a *remote* entry fetches from a
    // binhost. A resumed or fresh local entry with no file is an error,
    // not a refetch. A repo-fetched binary uses that repo's own signature
    // policy; a local `$PKGDIR` file keeps `merge_options.gpg_verify`.
    let mut fetched_verify = None;
    let binpkg_path = match local {
        Some(path) => path,
        None if entry.remote_binary => {
            let target = remote_binpkg_target(RemoteBinpkgLocationArgs {
                entry,
                version,
                config,
                root,
                pkgdir,
            })?;
            // The pass fetched and verified this file already (or an
            // earlier run left it): reuse it instead of downloading again.
            let filter = checksum_filter_from_config(config);
            let verified = target.dest.is_file()
                && crate::binpkg::index_has_size_and_checksum(&target.record)
                && crate::binpkg::verify_binpkg_against_index(
                    &target.dest,
                    &target.record,
                    filter.as_deref(),
                )
                .is_ok();
            let downloaded = if verified {
                Ok(target.dest.clone())
            } else {
                download_and_verify(DownloadAndVerifyArgs {
                    sync_uri: &target.binrepo.sync_uri,
                    record: &target.record,
                    category: &entry.category,
                    package: &entry.package,
                    version,
                    pkgdir: &target.dest_dir,
                    config,
                })
            };
            let path = match downloaded {
                Ok(path) => path,
                Err(DownloadError::MissingDigests { partial }) => {
                    let block = crate::binpkg::missing_digests_block(&partial);
                    return Err(report_digest_failure(
                        &block,
                        &DigestFailureCtx {
                            entry,
                            version,
                            root,
                            portage_tmpdir,
                            merge_options,
                            has_log: false,
                        },
                    ));
                }
                Err(DownloadError::Other(e)) => return Err(e),
            };
            let portage_quiet = portage_quiet_enabled(merge_options);
            if !portage_quiet
                && let Some(names) =
                    verified_digest_names_filtered(&target.record, filter.as_deref())
            {
                let names: Vec<&str> = names.iter().map(String::as_str).collect();
                let file = path
                    .file_name()
                    .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
                crate::fetch::print_verified_names(&file, &names);
            }
            let features = if merge_options.features.is_empty() {
                std::env::var("FEATURES").unwrap_or_default()
            } else {
                merge_options.features.clone()
            };
            fetched_verify = Some(crate::binpkg::GpgVerify::from_binrepo(
                target.binrepo.verify_signature,
                &features,
            ));
            path
        }
        None => {
            // The `>>> Emerging binary` line already printed, so what remains is
            // the verifier's own output -- to stdout AND the package `build.log` --
            // plus the `>>> Failed to emerge ...` tail. The log holds exactly this
            // block. The branch condition is whether the local index still lists
            // the cpv.
            // Portage: _emerge/BinpkgVerifier.py, _start
            let cpv = format!("{cp}-{version}");
            let block = missing_binpkg_block(
                &cpv,
                local_index_lists_cpv(
                    pkgdir,
                    &entry.category,
                    &entry.package,
                    version,
                    entry.build_id.as_deref(),
                ),
            );
            let log_path = crate::emerge_build::build_log_path(
                portage_tmpdir,
                &entry.category,
                &entry.package,
                version,
                &crate::emerge_build::resolved_features(merge_options),
            );
            let log_ready = log_path
                .parent()
                .is_some_and(|dir| std::fs::create_dir_all(dir).is_ok())
                && std::fs::write(&log_path, block.as_bytes()).is_ok()
                && std::fs::metadata(&log_path).is_ok_and(|st| st.len() > 0);
            print!("{block}");
            print!(
                "{}",
                failed_pkg_msg(&cpv, root, log_ready.then_some(log_path.as_path()))
            );
            return Err(binpkg_missing_failure(&cpv));
        }
    };
    Ok((binpkg_path, fetched_verify))
}

/// Arguments of [`verify_and_announce_binpkg`].
struct VerifyBinpkgArgs<'a> {
    entry: &'a GraphEntry,
    version: &'a str,
    cp: &'a str,
    binpkg_path: &'a Path,
    pkgdir: &'a Path,
    config: &'a Config,
    root: &'a Path,
    portage_tmpdir: &'a Path,
    merge_options: &'a MergeOptions,
    display: &'a crate::emerge_build::StatusDisplay,
    color: &'a crate::color::Colorizer,
}

/// Verifies a vouched local binpkg and prints the foreground extract lines.
fn verify_and_announce_binpkg(args: VerifyBinpkgArgs<'_>) -> Result<(), String> {
    let VerifyBinpkgArgs {
        entry,
        version,
        cp,
        binpkg_path,
        pkgdir,
        config,
        root,
        portage_tmpdir,
        merge_options,
        display,
        color,
    } = args;
    // A local binpkg the `<pkgdir>/Packages` index vouches for is verified at
    // merge -- size first, then every digest the record carries -- against the
    // index's own values. A mismatch prints the `!!! Digest verification
    // failed:` block to stdout AND the package `build.log`, renames the file
    // to `._checksum_failure_.<rand>`, and fails the package with the `>>>
    // Failed to emerge ...` tail. A binpkg no record vouches for skips this
    // (nothing to verify against); remote downloads were already checked
    // against the remote record, so only a purely local binpkg is re-checked
    // here. The returned error is a silent sentinel the CLI boundary drops
    // (exit 1, no resume notice, no `emerge:` line).
    let local_record = (!entry.remote_binary)
        .then(|| {
            local_index_record(LocalIndexRecordArgs {
                pkgdir,
                category: &entry.category,
                package: &entry.package,
                version,
                build_id: entry.build_id.as_deref(),
                binpkg_path,
            })
        })
        .flatten();
    if let Some(record) = &local_record
        && let Err(mismatch) = crate::binpkg::verify_binpkg_against_index(
            binpkg_path,
            record,
            checksum_filter_from_config(config).as_deref(),
        )
    {
        let renamed = crate::binpkg::checksum_failure_rename(binpkg_path)
            .unwrap_or_else(|| binpkg_path.to_path_buf());
        let block = crate::binpkg::digest_failure_block(binpkg_path, &mismatch, &renamed);
        return Err(report_digest_failure(
            &block,
            &DigestFailureCtx {
                entry,
                version,
                root,
                portage_tmpdir,
                merge_options,
                has_log: true,
            },
        ));
    }

    // A vouched local binpkg's verifier line, then the extract steps: all
    // of them terminal output only in the foreground (the build log gets
    // the extract steps in `merge_binpkg`).
    // Portage: _emerge/BinpkgVerifier.py, _display_success; _emerge/Binpkg.py
    if !display.mode.background {
        if let Some(names) = local_record.as_ref().and_then(|record| {
            let filter = checksum_filter_from_config(config);
            verified_digest_names_filtered(record, filter.as_deref())
        }) {
            let names: Vec<&str> = names.iter().map(String::as_str).collect();
            let file = binpkg_path
                .file_name()
                .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
            crate::fetch::print_verified_names(&file, &names);
        }
        println!(">>> Extracting info");
        print_user_patch_table(PrintUserPatchTableArgs {
            binpkg_path,
            config,
            category: &entry.category,
            package: &entry.package,
            version,
            slot: entry.slot.as_deref(),
            color,
        });
        println!(">>> Extracting {cp}-{version}");
    }
    Ok(())
}

/// `>>> Failed to emerge <cpv>[ for <root>][, Log file:]` plus, when the
/// non-empty build log is found, `>>>  '<log>'`. Each message writes its own
/// leading blank line first; the log line's extra space is Portage's own
/// `f" '{log}'"`. The ` for <root>` suffix appears when `ROOT != "/"`.
// Portage: lib/_emerge/Scheduler.py, _failed_pkg_msg
pub(crate) fn failed_pkg_msg(cpv: &str, root: &Path, log_path: Option<&Path>) -> String {
    let for_root = if root == Path::new("/") {
        String::new()
    } else {
        format!(" for {}", portage_repo::root_with_trailing_slash(root))
    };
    match log_path {
        Some(log) => format!(
            "\n>>> Failed to emerge {cpv}{for_root}, Log file:\n\n>>>  '{}'\n",
            log.display()
        ),
        None => format!("\n>>> Failed to emerge {cpv}{for_root}\n"),
    }
}

/// `>>> Failed to install <cpv>[ to <root>][, Log file:]` plus, when
/// `log_path` is `Some`, the `>>>  '<log>'` tail: the merge-phase half of
/// [`failed_pkg_msg`] (a postinst failure still merges, so the run reports
/// `install`/`to`, never `emerge`/`for`).
// Portage: lib/_emerge/Scheduler.py, _failed_pkg_msg
pub(crate) fn failed_install_pkg_msg(cpv: &str, root: &Path, log_path: Option<&Path>) -> String {
    let for_root = if root == Path::new("/") {
        String::new()
    } else {
        format!(" to {}", portage_repo::root_with_trailing_slash(root))
    };
    match log_path {
        Some(log) => format!(
            "\n>>> Failed to install {cpv}{for_root}, Log file:\n\n>>>  '{}'\n",
            log.display()
        ),
        None => format!("\n>>> Failed to install {cpv}{for_root}\n"),
    }
}

/// What [`report_digest_failure`] needs to name the package and find its log.
struct DigestFailureCtx<'a> {
    entry: &'a GraphEntry,
    version: &'a str,
    root: &'a Path,
    portage_tmpdir: &'a Path,
    merge_options: &'a MergeOptions,
    /// Whether the package has a `build.log` to hold the block. A local
    /// binpkg does; a remote one is refused before Portage initialises
    /// `PORTAGE_LOG_FILE`, so it has none and the tail names no log.
    // Portage: _emerge/Binpkg.py, _start_fetcher / _fetcher_exit
    has_log: bool,
}

/// Print a verifier failure `block` to stdout and (with `has_log`) the
/// package `build.log` (the log holds exactly this block), then the `>>> Failed to emerge ...`
/// tail, and return the silent sentinel error the CLI boundary drops (exit
/// 1, no resume notice, no `emerge:` line).
// Portage: _emerge/BinpkgVerifier.py, _digest_exception / _missing_digests_exception
fn report_digest_failure(block: &str, ctx: &DigestFailureCtx<'_>) -> String {
    let DigestFailureCtx {
        entry,
        version,
        root,
        portage_tmpdir,
        merge_options,
        has_log,
    } = ctx;
    let cpv = format!("{}/{}-{version}", entry.category, entry.package);
    let log_path = crate::emerge_build::build_log_path(
        portage_tmpdir,
        &entry.category,
        &entry.package,
        version,
        &crate::emerge_build::resolved_features(merge_options),
    );
    // Only a log that exists and is non-empty is reported (`, Log file:`
    // suffix), exactly like Portage with no located log.
    let log_ready = *has_log
        && log_path
            .parent()
            .is_some_and(|dir| std::fs::create_dir_all(dir).is_ok())
        && std::fs::write(&log_path, block.as_bytes()).is_ok()
        && std::fs::metadata(&log_path).is_ok_and(|st| st.len() > 0);
    print!("{block}");
    print!(
        "{}",
        failed_pkg_msg(&cpv, root, log_ready.then_some(log_path.as_path()))
    );
    binpkg_digest_failure(&cpv)
}

/// The error for a merge-time binpkg digest failure whose output is already
/// printed: the CLI boundary exits 1 with no resume notice and no `emerge:` line.
pub(crate) fn binpkg_digest_failure(cpv: &str) -> String {
    format!("{cpv}: binpkg digest verification failed")
}

/// Whether `e` is exactly one `binpkg_digest_failure`. A `--keep-going`
/// combined message embeds the same text among newlines and must keep
/// the normal tail, so only a lone single-line failure matches.
pub(crate) fn is_binpkg_digest_failure(e: &str) -> bool {
    !e.contains('\n') && e.ends_with(": binpkg digest verification failed")
}

/// The missing-file block as one unit (each line `\n`-terminated, no
/// surrounding blanks): the stale-index arm when the cpv is still in the
/// `<pkgdir>/Packages` index, else the `!!! Fetching Binary failed` arm.
/// Pure shaper, for tests and the `build.log` write alike.
// Portage: _emerge/BinpkgVerifier.py, _start
pub(crate) fn missing_binpkg_block(cpv: &str, index_lists_cpv: bool) -> String {
    if index_lists_cpv {
        format!(
            "!!! Tried to use non-existent binary for '{cpv}'\n\
             !!! Likely caused by an outdated index. Run 'emaint binhost -f'.\n"
        )
    } else {
        format!("!!! Fetching Binary failed for '{cpv}'\n")
    }
}

/// Whether the local `<pkgdir>/Packages` index still lists this cpv. Like
/// [`local_index_record`] minus the basename tie-break (no file to name it
/// after): with several same-`CPV` stanzas the entry's `BUILD_ID` picks.
// Portage: _emerge/BinpkgVerifier.py, _start
fn local_index_lists_cpv(
    pkgdir: &Path,
    category: &str,
    package: &str,
    version: &str,
    build_id: Option<&str>,
) -> bool {
    let cpv = format!("{category}/{package}-{version}");
    let entries = portage_repo::cached_packages_index(pkgdir);
    let mut candidates = entries
        .iter()
        .filter(|e| e.get("CPV").is_some_and(|c| c == &cpv))
        .peekable();
    if candidates.peek().is_none() {
        return false;
    }
    if let Some(want) = build_id.filter(|s| !s.is_empty()) {
        let narrowed: Vec<_> = candidates
            .filter(|e| e.get("BUILD_ID").is_some_and(|b| b == want))
            .collect();
        // A `BUILD_ID` matching nothing still leaves the plain `CPV` hit: Portage
        // resolves a plain string to the latest instance, so any surviving
        // instance keeps this true.
        if !narrowed.is_empty() {
            return true;
        }
    }
    true
}

/// The error for a merge-time missing binpkg whose output is already printed:
/// exit 1 with no resume notice and no `emerge:` line (a merge failure exits
/// via `FAILURE`, exactly like the digest arm).
pub(crate) fn binpkg_missing_failure(cpv: &str) -> String {
    format!("{cpv}: non-existent binary package")
}

/// Whether `e` is exactly one `binpkg_missing_failure` (same lone-
/// failure shape as [`is_binpkg_digest_failure`]).
pub(crate) fn is_binpkg_missing_failure(e: &str) -> bool {
    !e.contains('\n') && e.ends_with(": non-existent binary package")
}

/// Arguments of [`local_index_record`].
struct LocalIndexRecordArgs<'a> {
    pkgdir: &'a Path,
    category: &'a str,
    package: &'a str,
    version: &'a str,
    build_id: Option<&'a str>,
    binpkg_path: &'a Path,
}

/// The `<pkgdir>/Packages` stanza vouching for a local binpkg merge: the one
/// whose `CPV` matches, narrowed by `BUILD_ID`, else by the located file's
/// basename (a moved file still verifies against its own record). `None` when
/// no stanza vouches. A record without `SIZE` still returns here: "verifies
/// nothing" lives in `verify_binpkg_against_index`, not the lookup.
// Portage: lib/portage/dbapi/bintree.py, _get_digests
fn local_index_record(
    args: LocalIndexRecordArgs<'_>,
) -> Option<std::collections::HashMap<String, String>> {
    let LocalIndexRecordArgs {
        pkgdir,
        category,
        package,
        version,
        build_id,
        binpkg_path,
    } = args;
    let cpv = format!("{category}/{package}-{version}");
    let basename = binpkg_path.file_name()?.to_str()?;
    let entries = portage_repo::cached_packages_index(pkgdir);
    let mut candidates: Vec<std::collections::HashMap<String, String>> = entries
        .iter()
        .filter(|e| e.get("CPV").is_some_and(|c| c == &cpv))
        .cloned()
        .collect();
    if candidates.is_empty() {
        return None;
    }
    if candidates.len() > 1
        && let Some(want) = build_id.filter(|s| !s.is_empty())
    {
        candidates.retain(|e| e.get("BUILD_ID").is_some_and(|b| b == want));
    }
    if candidates.len() > 1 {
        candidates.retain(|e| {
            e.get("PATH")
                .and_then(|p| Path::new(p).file_name()?.to_str())
                .is_some_and(|b| b == basename)
        });
    }
    candidates.into_iter().next()
}

/// The `$PKGDIR` file of a local binary entry ([`resolve_local_binpkg`]).
/// A binhost entry has none: a local file with the same version and
/// `BUILD_ID` is another build, so the chosen one is downloaded instead.
fn local_binpkg_of(pkgdir: &Path, entry: &GraphEntry, version: &str) -> Option<std::path::PathBuf> {
    if entry.remote_binary {
        return None;
    }
    // A build the index names is that file or none: a file with a similar
    // name is another build.
    if let Some(path) = indexed_binpkg(pkgdir, entry, version) {
        return path.is_file().then_some(path);
    }
    resolve_local_binpkg(
        pkgdir,
        &entry.category,
        &entry.package,
        version,
        entry.build_id.as_deref(),
    )
}

/// The file the `Packages` index names for the entry's build, present or not. A `$PKGDIR` may
/// hold a single-instance file beside the numbered ones, so the name alone
/// does not say which build a file is.
fn indexed_binpkg(pkgdir: &Path, entry: &GraphEntry, version: &str) -> Option<std::path::PathBuf> {
    let id = entry.build_id.as_deref()?;
    let cpv = format!("{}/{}-{version}", entry.category, entry.package);
    let entries = portage_repo::cached_packages_index(pkgdir);
    let record = entries.iter().find(|e| {
        e.get("CPV") == Some(&cpv)
            && e.get("BUILD_ID").map(String::as_str) == Some(id)
            && entry.build_time.is_none_or(|time| {
                e.get("BUILD_TIME").and_then(|t| t.trim().parse().ok()) == Some(time)
            })
    })?;
    Some(pkgdir.join(record.get("PATH").filter(|p| !p.is_empty())?))
}

/// The on-disk binpkg for `<cat>/<package>-<version>` in `$PKGDIR`: the
/// single-instance `<cat>/<pf>.{tbz2,gpkg.tar}`, or the multi-instance
/// `<cat>/<pn>/<pf>-<build_id>.{xpak,gpkg.tar}` (a `<pn>/` subdir plus a
/// `-<build_id>` suffix). A `build_id` picks the exact file; without one the
/// `<pn>/` subdir is scanned (highest `<id>` first).
// Portage: lib/portage/dbapi/bintree.py, getname
pub(crate) fn resolve_local_binpkg(
    pkgdir: &Path,
    category: &str,
    package: &str,
    version: &str,
    build_id: Option<&str>,
) -> Option<std::path::PathBuf> {
    let pf = format!("{package}-{version}");

    // Single-instance layout.
    for ext in ["tbz2", "gpkg.tar"] {
        let p = pkgdir.join(category).join(format!("{pf}.{ext}"));
        if p.is_file() {
            return Some(p);
        }
    }

    // Multi-instance layout: `<cat>/<pn>/<pf>-<build_id>.<ext>`.
    let instance_dir = pkgdir.join(category).join(package);
    if let Some(build_id) = build_id.filter(|s| !s.is_empty()) {
        for ext in ["gpkg.tar", "xpak"] {
            let p = instance_dir.join(format!("{pf}-{build_id}.{ext}"));
            if p.is_file() {
                return Some(p);
            }
        }
    }

    // Fallback: any `<pf>-<id>.{gpkg.tar,xpak}` in the instance dir,
    // highest numeric `<id>` first.
    let mut candidates: Vec<(u64, std::path::PathBuf)> =
        portage_util::read_dir_entries(&instance_dir)
            .ok()?
            .into_iter()
            .filter_map(|e| {
                let name = e.file_name().into_string().ok()?;
                let stem = name
                    .strip_suffix(".gpkg.tar")
                    .or_else(|| name.strip_suffix(".xpak"))?;
                let id = stem.strip_prefix(&format!("{pf}-"))?;
                Some((id.parse::<u64>().ok()?, e.path()))
            })
            .collect();
    candidates.sort_by_key(|(id, _)| std::cmp::Reverse(*id));
    candidates.into_iter().map(|(_, p)| p).next()
}

/// Arguments of [`download_and_verify`].
pub(crate) struct DownloadAndVerifyArgs<'a> {
    pub(crate) sync_uri: &'a str,
    pub(crate) record: &'a std::collections::HashMap<String, String>,
    pub(crate) category: &'a str,
    pub(crate) package: &'a str,
    pub(crate) version: &'a str,
    pub(crate) pkgdir: &'a Path,
    /// The resolved `FETCHCOMMAND` family and `PORTAGE_SSH_OPTS`, from the config.
    pub(crate) config: &'a portage_profile::Config,
}

/// `PORTAGE_CHECKSUM_FILTER`: process env first, then `config.other_vars`.
pub(crate) fn checksum_filter_from_config(config: &portage_profile::Config) -> Option<String> {
    crate::fetch::checksum_filter_from_config(Some(config))
}

/// Arguments of [`print_user_patch_table`].
pub(crate) struct PrintUserPatchTableArgs<'a> {
    pub(crate) binpkg_path: &'a Path,
    pub(crate) config: &'a portage_profile::Config,
    pub(crate) category: &'a str,
    pub(crate) package: &'a str,
    pub(crate) version: &'a str,
    pub(crate) slot: Option<&'a str>,
    pub(crate) color: &'a crate::color::Colorizer,
}

/// The merge-time user-patch table on the foreground terminal, between
/// `>>> Extracting info` and `>>> Extracting <cpv>`: the table from the
/// binpkg's `user_patch.digests` member (stdout) plus the mismatch /
/// malformed warnings (stderr). A binpkg without the member prints nothing;
/// an unreadable archive prints nothing either (the merge itself fails just
/// below with its own error). The local half mirrors the resolve filter's
/// (`binary_user_patches_ok`): whether any patch set matches, and the
/// combined digest -- with no `--binpkg-respect-user-patches` exemption,
/// like Portage (the oracle `16-merge-mismatch` warns under `=n`).
// Portage: _emerge/Binpkg.py, `_unpack_metadata`
pub(crate) fn print_user_patch_table(args: PrintUserPatchTableArgs<'_>) {
    let PrintUserPatchTableArgs {
        binpkg_path,
        config,
        category,
        package,
        version,
        slot,
        color,
    } = args;
    let name = binpkg_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    let meta = if name.ends_with(".gpkg.tar") {
        crate::binpkg::read_gpkg_metadata(binpkg_path)
    } else {
        crate::binpkg::read_xpak_metadata(binpkg_path)
    };
    let Ok(meta) = meta else { return };
    let Some(raw) = meta.get("user_patch.digests") else {
        return;
    };
    let slot = slot.unwrap_or("0");
    let local_has = config
        .user_patches
        .as_ref()
        .is_some_and(|set| set.has(category, package, version, slot));
    let local_digest = config
        .user_patches
        .as_ref()
        .map(|set| set.digest(category, package, version, slot))
        .unwrap_or_default();
    let index_digest = meta
        .get("USER_PATCHES")
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let Some((stdout, stderr)) = crate::ebuild_merge::user_patch_extract_report(
        Some(raw.as_bytes()),
        local_has,
        &local_digest,
        &index_digest,
        crate::ebuild_merge::merge_term_columns(),
    ) else {
        return;
    };
    for line in stdout {
        println!("{}{line}", color.c("INFORM", " * "));
    }
    for line in stderr {
        eprintln!("{}{line}", color.c("WARN", " * "));
    }
}

/// The digest names Portage prints on a binary's verify line: the same
/// selection the verifier checks (the uppercase checksum keys present in
/// the index record, filtered by `PORTAGE_CHECKSUM_FILTER`) plus `size`,
/// ASCII-sorted (`RMD160 SHA512 WHIRLPOOL size`). `None` without a
/// parseable `SIZE`: then nothing is verified and no line prints.
// Portage: _emerge/BinpkgVerifier.py (_start, _display_success); bintree.py, _get_digests
pub(crate) fn verified_digest_names_filtered(
    record: &std::collections::HashMap<String, String>,
    checksum_filter: Option<&str>,
) -> Option<Vec<String>> {
    record.get("SIZE")?.trim().parse::<u64>().ok()?;
    let mut names = crate::binpkg::selected_digest_names(record, checksum_filter);
    names.push("size".to_string());
    names.sort();
    Some(names)
}

/// Why [`download_and_verify`] failed.
#[derive(Debug)]
pub(crate) enum DownloadError {
    /// The index record lacks a `SIZE` or every checksum; the downloaded
    /// `.partial` stays on disk.
    MissingDigests { partial: std::path::PathBuf },
    /// Any other failure, as the one-line message.
    Other(String),
}

impl From<String> for DownloadError {
    fn from(e: String) -> Self {
        Self::Other(e)
    }
}

impl std::fmt::Display for DownloadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MissingDigests { partial } => write!(
                f,
                "{}: binhost's Packages index lacks size and checksum",
                partial.display()
            ),
            Self::Other(e) => f.write_str(e),
        }
    }
}

/// Arguments of [`fetch_binpkg_bytes`].
pub(crate) struct FetchBinpkgBytesArgs<'a> {
    /// The owning binrepo's `sync-uri`.
    pub(crate) sync_uri: &'a str,
    /// The index `PATH` (or the default `<cat>/<pf>.tbz2` name) fetched over the URL.
    pub(crate) rel: &'a str,
    /// The local relative path under `dest_dir` (allocated; may differ from `rel`).
    pub(crate) dest_rel: &'a str,
    /// The directory the file lands in.
    pub(crate) dest_dir: &'a Path,
    /// The resolved `FETCHCOMMAND` family and `PORTAGE_SSH_OPTS`, from the config.
    pub(crate) config: &'a portage_profile::Config,
    /// The package the download serves, for its `fetch` event.
    pub(crate) cpv: &'a str,
    /// The index `SIZE`, the event's `total`; `None` when the record lacks it.
    pub(crate) total: Option<u64>,
}

/// Copy/wget `<sync_uri>/<rel>` to `<dest_dir>/<dest_rel>.partial` (resuming a
/// leftover `.partial`), creating the parent dirs. Returns the `.partial`
/// path; verification and the rename stay with the caller, which differs
/// between the pass fetch and the merge download.
pub(crate) fn fetch_binpkg_bytes(
    args: FetchBinpkgBytesArgs<'_>,
) -> Result<std::path::PathBuf, String> {
    let FetchBinpkgBytesArgs {
        sync_uri,
        rel,
        dest_rel,
        dest_dir,
        config,
        cpv,
        total,
    } = args;
    let final_dest = dest_dir.join(dest_rel);
    if let Some(parent) = final_dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let uri = format!("{}/{rel}", sync_uri.trim_end_matches('/'));
    // Downloaded as `<file>.partial`, renamed once verified.
    // Portage: _emerge/BinpkgFetcher.py, Binpkg.py (`_verifier_exit`)
    let mut partial = final_dest.clone().into_os_string();
    partial.push(".partial");
    let dest = std::path::PathBuf::from(partial);
    let resume = dest.is_file();

    if let Some(local) = uri.strip_prefix("file://") {
        std::fs::copy(local, &dest).map_err(|e| format!("{local}: {e}"))?;
    } else {
        let mut commands = crate::fetch::fetch_commands_from_config(config);
        if let Some(binrepo) = config
            .binrepos
            .iter()
            .find(|b| b.sync_uri.trim_end_matches('/') == sync_uri.trim_end_matches('/'))
        {
            if let Some(fc) = &binrepo.fetchcommand {
                commands.fetchcommand_proto.clear();
                commands.fetchcommand = Some(fc.clone());
            }
            if let Some(rc) = &binrepo.resumecommand {
                commands.resumecommand_proto.clear();
                commands.resumecommand = Some(rc.clone());
            }
        }
        let ssh_opts = crate::fetch::portage_ssh_opts_from_config(config);
        let emit = crate::progress::has_sink();
        let file = final_dest
            .file_name()
            .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
        let report = |bytes: u64| crate::events::fetch(cpv, &file, bytes, total, false);
        let outcome =
            portage_fetch::download_with_commands_stdout(portage_fetch::DownloadWithCommandsArgs {
                uri: &uri,
                dest: &dest,
                resume,
                distdir: dest.parent().unwrap_or(dest_dir),
                vars: portage_fetch::FetchCommandVars {
                    digests: None,
                    portage_ssh_opts: ssh_opts.as_deref(),
                },
                commands: &commands,
                progress: emit.then_some(&report as &(dyn Fn(u64) + Sync)),
            });
        if emit {
            let final_size = std::fs::metadata(&dest).map_or(0, |metadata| metadata.len());
            crate::events::fetch(cpv, &file, final_size, total, true);
        }
        outcome?;
    }
    Ok(dest)
}

/// Fetch `<sync_uri>/<PATH>` (or the default `<cat>/<pf>.tbz2`) into `$PKGDIR`,
/// then verify it against the index `SIZE` and every checksum field present.
/// A mismatch removes the file and fails. A download into `$PKGDIR` never
/// overwrites a different local build of the same name and records the
/// landed file in `$PKGDIR/Packages`.
// Portage: lib/portage/dbapi/bintree.py, gettbz2
pub(crate) fn download_and_verify(
    args: DownloadAndVerifyArgs<'_>,
) -> Result<std::path::PathBuf, DownloadError> {
    let dest_rel = allocated_download_rel(DownloadRelArgs {
        dest_dir: args.pkgdir,
        config: args.config,
        rel: args.record.get("PATH").map_or("", String::as_str),
        category: args.category,
        package: args.package,
        version: args.version,
        record: args.record,
    });
    let final_dest = args.pkgdir.join(&dest_rel);
    let cpv = format!("{}/{}-{}", args.category, args.package, args.version);
    let filter = checksum_filter_from_config(args.config);
    // The lock file lives beside the destination, so its directory must
    // exist before the lock is taken.
    if let Some(parent) = final_dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    // Hold the destination lock across fetch, verify and rename so two runs
    // for the same file never read a half-written `.partial` or remove the
    // winner's bytes.
    let _lock = crate::portage_lock::PortageLockfile::acquire_new_lockfile(&final_dest)?;
    // A verified file another run already renamed into place is reused
    // rather than downloaded again.
    if !(crate::binpkg::index_has_size_and_checksum(args.record)
        && final_dest.is_file()
        && crate::binpkg::verify_binpkg_against_index(&final_dest, args.record, filter.as_deref())
            .is_ok())
    {
        fetch_verify_and_place(FetchPlaceArgs {
            dl: &args,
            final_dest: &final_dest,
            dest_rel: &dest_rel,
            filter: filter.as_deref(),
        })?;
    }
    sync_binpkg_timestamp(&final_dest, args.record);
    record_pkgdir_download(DownloadRecordArgs {
        dest_dir: args.pkgdir,
        binpkg_path: &final_dest,
        cpv: &cpv,
        config: args.config,
    })?;
    Ok(final_dest)
}

/// Set the downloaded binpkg's mtime to the index record's `MTIME` (or
/// `_mtime_`), so the next run's download-required check sees it present.
// Portage: lib/_emerge/BinpkgFetcher.py, sync_timestamp
fn sync_binpkg_timestamp(path: &Path, record: &std::collections::HashMap<String, String>) {
    let Some(mtime) = record
        .get("MTIME")
        .or_else(|| record.get("_mtime_"))
        .and_then(|s| s.trim().parse::<i64>().ok())
        .filter(|m| *m >= 0)
    else {
        return;
    };
    let Ok(file) = std::fs::OpenOptions::new().write(true).open(path) else {
        return;
    };
    let _ = file.set_times(
        std::fs::FileTimes::new()
            .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(mtime as u64)),
    );
}

/// Arguments of [`fetch_verify_and_place`]. Callers hold the destination lock.
struct FetchPlaceArgs<'a, 'b> {
    dl: &'a DownloadAndVerifyArgs<'b>,
    final_dest: &'a Path,
    dest_rel: &'a str,
    filter: Option<&'a str>,
}

/// The one-line binpkg digest failure error, naming the moved-aside file.
fn digest_mismatch_error(
    dest: &Path,
    mismatch: &crate::binpkg::BinpkgDigestMismatch,
    renamed: &Path,
) -> DownloadError {
    if mismatch.name == "size" {
        return DownloadError::Other(format!(
            "{}: downloaded size {} != index SIZE {} (file renamed to '{}')",
            dest.display(),
            mismatch.got,
            mismatch.expected,
            renamed.display()
        ));
    }
    DownloadError::Other(format!(
        "{}: {} mismatch (index {}, got {}) (file renamed to '{}')",
        dest.display(),
        mismatch.name,
        mismatch.expected,
        mismatch.got,
        renamed.display()
    ))
}

/// Fetch `<sync_uri>/<PATH>` into `<final_dest>.partial` and rename it to
/// `final_dest` once verified against the index record.
// Portage: _emerge/BinpkgVerifier.py, _start
fn fetch_verify_and_place(args: FetchPlaceArgs<'_, '_>) -> Result<(), DownloadError> {
    let FetchPlaceArgs {
        dl,
        final_dest,
        dest_rel,
        filter,
    } = args;
    let rel = dl
        .record
        .get("PATH")
        .filter(|s| !s.is_empty())
        .cloned()
        .unwrap_or_else(|| default_binpkg_rel(dl.category, dl.package, dl.version));
    let cpv = format!("{}/{}-{}", dl.category, dl.package, dl.version);
    let dest = fetch_binpkg_bytes(FetchBinpkgBytesArgs {
        sync_uri: dl.sync_uri,
        rel: &rel,
        dest_rel,
        dest_dir: dl.pkgdir,
        config: dl.config,
        cpv: &cpv,
        total: dl
            .record
            .get("SIZE")
            .and_then(|s| s.trim().parse::<u64>().ok()),
    })?;
    // A remote record needs both a SIZE and a checksum; one without leaves
    // nothing to compare against. Refused after the download, with the
    // `.partial` left in place.
    // Portage: _emerge/BinpkgVerifier.py, _start
    if !crate::binpkg::index_has_size_and_checksum(dl.record) {
        return Err(DownloadError::MissingDigests { partial: dest });
    }
    // The downloaded bytes are verified against the remote record exactly
    // like a local binpkg: `SIZE` first, then every digest the record
    // carries that survives `PORTAGE_CHECKSUM_FILTER`. A mismatch renames the
    // `.partial` to `._checksum_failure_.<rand>` and fails, leaving it as
    // evidence and never under the real name.
    // Portage: _emerge/BinpkgVerifier.py, _start
    if let Err(mismatch) = crate::binpkg::verify_binpkg_against_index(&dest, dl.record, filter) {
        let renamed = crate::binpkg::checksum_failure_rename(&dest).unwrap_or_else(|| dest.clone());
        return Err(digest_mismatch_error(&dest, &mismatch, &renamed));
    }
    std::fs::rename(&dest, final_dest).map_err(|e| format!("{}: {e}", final_dest.display()))?;
    Ok(())
}

/// Arguments of [`allocated_download_rel`].
pub(crate) struct DownloadRelArgs<'a> {
    pub(crate) dest_dir: &'a Path,
    pub(crate) config: &'a Config,
    pub(crate) rel: &'a str,
    pub(crate) category: &'a str,
    pub(crate) package: &'a str,
    pub(crate) version: &'a str,
    pub(crate) record: &'a std::collections::HashMap<String, String>,
}

/// Relative destination path of a download into `$PKGDIR`: the index `PATH`
/// (or default `<cat>/<pf>.tbz2`) when free, else a `<cat>/<pn>/<pf>-<id>.<ext>`
/// name, so an existing local build of the same name is never overwritten. A
/// file that already holds the exact remote bytes, under either name, is the
/// answer before any free one. Unchanged outside `$PKGDIR`.
// Portage: lib/portage/dbapi/bintree.py, _allocate_filename_multi
pub(crate) fn allocated_download_rel(args: DownloadRelArgs<'_>) -> String {
    let DownloadRelArgs {
        dest_dir,
        config,
        rel,
        category,
        package,
        version,
        record,
    } = args;
    let rel = if rel.is_empty() {
        default_binpkg_rel(category, package, version)
    } else {
        rel.to_string()
    };
    if config.pkgdir.is_empty() || dest_dir != Path::new(&config.pkgdir) {
        return rel;
    }
    let filter = checksum_filter_from_config(config);
    let holds_the_bytes = |rel: &str| {
        let file = dest_dir.join(rel);
        crate::binpkg::index_has_size_and_checksum(record)
            && crate::binpkg::verify_binpkg_against_index(&file, record, filter.as_deref()).is_ok()
    };
    let taken = dest_dir.join(&rel).exists();
    if taken && holds_the_bytes(&rel) {
        return rel;
    }
    let suffix = if rel.ends_with(".gpkg.tar") {
        "gpkg.tar"
    } else {
        "xpak"
    };
    let pf = format!("{package}-{version}");
    let numbered = |id: u64| format!("{category}/{package}/{pf}-{id}.{suffix}");
    let used = crate::ebuild_package::binpkg_build_ids(dest_dir, category, package, &pf, suffix);
    let next = used.iter().max().map_or(1, |id| id + 1);
    used.into_iter()
        .map(numbered)
        .find(|rel| holds_the_bytes(rel))
        .unwrap_or_else(|| if taken { numbered(next) } else { rel })
}

/// Arguments of [`record_pkgdir_download`].
struct DownloadRecordArgs<'a> {
    dest_dir: &'a Path,
    binpkg_path: &'a Path,
    cpv: &'a str,
    config: &'a Config,
}

/// Write the `Packages` stanza of a download that landed in `$PKGDIR`; a
/// no-op for a separate binrepo cache directory (`location` != `$PKGDIR`).
fn record_pkgdir_download(args: DownloadRecordArgs<'_>) -> Result<(), String> {
    let DownloadRecordArgs {
        dest_dir,
        binpkg_path,
        cpv,
        config,
    } = args;
    if config.pkgdir.is_empty() || dest_dir != Path::new(&config.pkgdir) {
        return Ok(());
    }
    crate::ebuild_package::record_downloaded_binpkg_index(
        crate::ebuild_package::RecordDownloadedBinpkgIndexArgs {
            pkgdir: dest_dir,
            binpkg_path,
            cpv,
            config,
        },
    )
}

/// Arguments of [`discard_refused_download`].
pub(crate) struct DiscardRefusedDownloadArgs<'a> {
    pub(crate) entry: &'a GraphEntry,
    pub(crate) pkgdir: &'a Path,
    pub(crate) binpkg_path: &'a Path,
    pub(crate) config: &'a Config,
}

/// Remove a refused remote download from `$PKGDIR` and drop any `Packages`
/// stanza naming it, so a later local `-K` cannot install it without the
/// remote signature policy. Best-effort: the refusal error is already set.
fn discard_refused_download(args: DiscardRefusedDownloadArgs<'_>) {
    let DiscardRefusedDownloadArgs {
        entry,
        pkgdir,
        binpkg_path,
        config,
    } = args;
    if !entry.remote_binary || !binpkg_path.starts_with(pkgdir) {
        return;
    }
    let _ = std::fs::remove_file(binpkg_path);
    if let Ok(rel) = binpkg_path.strip_prefix(pkgdir) {
        let rel_path = rel.to_string_lossy().replace('\\', "/");
        let _ = crate::ebuild_package::remove_packages_index_path(
            crate::ebuild_package::RemovePackagesIndexPathArgs {
                pkgdir,
                rel_path: &rel_path,
                header: Some(&portage_profile::pkgindex_header(config).parent),
            },
        );
    }
}

/// Arguments of [`remote_binpkg_target`].
pub(crate) struct RemoteBinpkgLocationArgs<'a> {
    pub(crate) entry: &'a GraphEntry,
    pub(crate) version: &'a str,
    pub(crate) config: &'a Config,
    pub(crate) root: &'a Path,
    pub(crate) pkgdir: &'a Path,
}

/// A remote entry's download target: the owning binrepo (cloned), its
/// index record, and the destination file (the binrepo's download
/// directory plus the index `PATH`, else the default name). The `Packages`
/// lookup goes through the director's `BinpkgIndex` seam, which scans the
/// configured binrepos in order; the record travels with the owning
/// binrepo's name. Shared by the pass fetch and the merge download, so the
/// merge reuses the pass's file instead of downloading a second time. The
/// errors are the merge's own missing-file texts.
// Portage: _emerge/Binpkg.py, _start_fetcher; bintree, getname
pub(crate) struct RemoteBinpkgTarget {
    pub(crate) binrepo: BinRepo,
    pub(crate) record: std::collections::HashMap<String, String>,
    /// The binrepo's download directory (`location`, `$PKGDIR` for a
    /// `PORTAGE_BINHOST` repo, else the `var/cache/binhost` dir).
    pub(crate) dest_dir: std::path::PathBuf,
    /// Local relative path of `dest` under `dest_dir` (allocated away from an
    /// existing different file when downloading into `$PKGDIR`).
    pub(crate) rel: String,
    pub(crate) dest: std::path::PathBuf,
}

/// The download target of a remote entry (see [`RemoteBinpkgTarget`]). When
/// the download lands in `$PKGDIR`, `rel` and `dest` never overwrite a
/// different local build of the same name.
// Portage: _emerge/Binpkg.py, _start_fetcher
pub(crate) fn remote_binpkg_target(
    args: RemoteBinpkgLocationArgs<'_>,
) -> Result<RemoteBinpkgTarget, String> {
    let RemoteBinpkgLocationArgs {
        entry,
        version,
        config,
        root,
        pkgdir,
    } = args;
    let cp = format!("{}/{}", entry.category, entry.package);
    let local = portage_repo::BinaryIndex::from_pkgdir(pkgdir);
    let remote = mrg_director::RemoteBinhostIndex {
        config,
        root,
        local: &local,
    };
    let (binrepo_name, record) = remote
        .metadata_with_source_instance(
            &entry.category,
            &entry.package,
            version,
            portage_repo::BinaryBuild::of_entry(entry),
        )
        .ok_or_else(|| {
            format!(
                "{cp}-{version}: no binpkg file under {} and not in any binhost `Packages` index",
                pkgdir.display()
            )
        })?;
    let binrepo = config
        .binrepos
        .iter()
        .find(|b| b.name == binrepo_name)
        .cloned()
        .ok_or_else(|| {
            format!("{cp}-{version}: binhost record names unknown repo {binrepo_name:?}")
        })?;
    let rel = record
        .get("PATH")
        .filter(|s| !s.is_empty())
        .cloned()
        .unwrap_or_else(|| default_binpkg_rel(&entry.category, &entry.package, version));
    let dest_dir = binrepo_download_dir(config, &binrepo, &eprefix_from_env(), pkgdir);
    let dest_rel = allocated_download_rel(DownloadRelArgs {
        dest_dir: &dest_dir,
        config,
        rel: &rel,
        category: &entry.category,
        package: &entry.package,
        version,
        record: &record,
    });
    let dest = dest_dir.join(&dest_rel);
    Ok(RemoteBinpkgTarget {
        binrepo,
        record,
        dest_dir,
        rel: dest_rel,
        dest,
    })
}

/// Whether `PORTAGE_QUIET=1` silences the verifier's success line: the
/// merge env first, then the process env.
// Portage: _emerge/BinpkgVerifier.py, _digester_exit
pub(crate) fn portage_quiet_enabled(merge_options: &MergeOptions) -> bool {
    merge_options
        .build_env
        .iter()
        .rev()
        .find(|(k, _)| k == "PORTAGE_QUIET")
        .is_some_and(|(_, v)| v == "1")
        || std::env::var("PORTAGE_QUIET").as_deref() == Ok("1")
}

/// Append `text` to a pretend pass staging capture (created by the runner
/// before the entry runs).
fn append_pretend_log(log_path: &Path, text: &str) -> Result<(), String> {
    use std::io::Write as _;
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_path)
        .and_then(|mut file| file.write_all(text.as_bytes()))
        .map_err(|e| format!("{}: {e}", log_path.display()))
}

/// Arguments of [`fetch_remote_binpkg_for_pretend`].
pub(crate) struct FetchRemoteBinpkgArgs<'a> {
    pub(crate) entry: &'a GraphEntry,
    pub(crate) version: &'a str,
    pub(crate) config: &'a Config,
    pub(crate) root: &'a Path,
    pub(crate) pkgdir: &'a Path,
    /// This entry's staging capture: the verifier's success line (or the
    /// failure block with its tail) lands here, ahead of the hook output.
    pub(crate) log_path: &'a Path,
    /// Merge options, for the `PORTAGE_QUIET` check on the success line.
    pub(crate) merge_options: &'a MergeOptions,
}

/// Whether a lock-file error is the destination directory refusing the
/// lock file itself (permission denied), not a genuinely broken lock.
fn lock_dir_refuses_lockfile(error: &str) -> bool {
    // The lock error carries the raw `io::Error`, which renders the errno
    // as a trailing ` (os error N)`; EACCES is 13.
    error.ends_with("(os error 13)")
}

/// Fetch and verify a remote binary for the up-front pretend pass, reusing
/// an already-verified file the pass (or an earlier run) left in the
/// binrepo download directory, so the hook pretends from the fetched
/// bytes. A read-only download directory admits no lock file (and no
/// concurrent writer either), so its verified final is reused without the
/// lock. The verifier's success line -- or, on failure, Portage's
/// failure block with the `>>> Failed to emerge` tail -- is appended to
/// the staging capture; a failure returns the silent sentinel the pass
/// reports without a second tail.
// Portage: _emerge/Scheduler.py, _run_pkg_pretend_one (the `x.built` arm:
// BinpkgFetcher, then BinpkgVerifier, then the metadata unpack)
pub(crate) fn fetch_remote_binpkg_for_pretend(
    args: FetchRemoteBinpkgArgs<'_>,
) -> Result<std::path::PathBuf, String> {
    let FetchRemoteBinpkgArgs {
        entry,
        version,
        config,
        root,
        pkgdir,
        log_path,
        merge_options,
    } = args;
    let cpv = format!("{}/{}-{version}", entry.category, entry.package);
    let failed = |output: String| -> Result<std::path::PathBuf, String> {
        append_pretend_log(log_path, &output)?;
        Err(binpkg_digest_failure(&cpv))
    };
    let target = match remote_binpkg_target(RemoteBinpkgLocationArgs {
        entry,
        version,
        config,
        root,
        pkgdir,
    }) {
        Ok(target) => target,
        Err(_) => {
            // The gate saw a record, so the index lost it mid-run; report
            // it like the merge reports a missing file (no build log in
            // the pass).
            let block = missing_binpkg_block(
                &cpv,
                local_index_lists_cpv(
                    pkgdir,
                    &entry.category,
                    &entry.package,
                    version,
                    entry.build_id.as_deref(),
                ),
            );
            let mut output = block;
            output.push_str(&failed_pkg_msg(&cpv, root, None));
            return failed(output);
        }
    };
    let filter = checksum_filter_from_config(config);
    // The lock file lives beside the destination, so its directory must
    // exist before the lock is taken.
    if let Some(parent) = target.dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let success_line = |dest: &Path| -> Result<(), String> {
        if portage_quiet_enabled(merge_options) {
            return Ok(());
        }
        let Some(names) = verified_digest_names_filtered(&target.record, filter.as_deref()) else {
            return Ok(());
        };
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let file = dest
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        append_pretend_log(log_path, &crate::fetch::verified_names_line(&file, &names))
    };
    let verified_final = || {
        crate::binpkg::index_has_size_and_checksum(&target.record)
            && target.dest.is_file()
            && crate::binpkg::verify_binpkg_against_index(
                &target.dest,
                &target.record,
                filter.as_deref(),
            )
            .is_ok()
    };
    let record_index = |path: &Path| -> Result<(), String> {
        if target.dest_dir == pkgdir {
            crate::ebuild_package::record_downloaded_binpkg_index(
                crate::ebuild_package::RecordDownloadedBinpkgIndexArgs {
                    pkgdir,
                    binpkg_path: path,
                    cpv: &cpv,
                    config,
                },
            )
        } else {
            Ok(())
        }
    };
    // Serialize with the merge's own download of this destination: the
    // fetch, verify and rename below must not race another run. A
    // read-only destination directory admits no lock file and no
    // concurrent writer either, so its verified final is reused without
    // one; every other lock failure still surfaces.
    let lock = crate::portage_lock::PortageLockfile::acquire_new_lockfile(&target.dest);
    let _lock = match lock {
        Ok(lock) => lock,
        Err(e) if lock_dir_refuses_lockfile(&e) => {
            if verified_final() {
                success_line(&target.dest)?;
                return Ok(target.dest);
            }
            return Err(e);
        }
        Err(e) => return Err(e),
    };
    // A verified file the pass (or an earlier run) left behind is reused:
    // the merge finds the same file, so nothing is fetched twice.
    if verified_final() {
        record_index(&target.dest)?;
        success_line(&target.dest)?;
        return Ok(target.dest);
    }
    let rel = target
        .record
        .get("PATH")
        .filter(|s| !s.is_empty())
        .cloned()
        .unwrap_or_else(|| default_binpkg_rel(&entry.category, &entry.package, version));
    // A fetch failure carries the merge's one-line text, with no block:
    // the merge reports it the same way.
    let partial = fetch_binpkg_bytes(FetchBinpkgBytesArgs {
        sync_uri: &target.binrepo.sync_uri,
        rel: &rel,
        dest_rel: &target.rel,
        dest_dir: &target.dest_dir,
        config,
        cpv: &cpv,
        total: target
            .record
            .get("SIZE")
            .and_then(|size| size.trim().parse::<u64>().ok()),
    })?;
    // A remote record needs both a SIZE and a checksum; one without leaves
    // nothing to compare against. Refused after the download, with the
    // `.partial` left in place.
    // Portage: _emerge/BinpkgVerifier.py, _start
    if !crate::binpkg::index_has_size_and_checksum(&target.record) {
        let mut output = crate::binpkg::missing_digests_block(&partial);
        output.push_str(&failed_pkg_msg(&cpv, root, None));
        return failed(output);
    }
    if let Err(mismatch) =
        crate::binpkg::verify_binpkg_against_index(&partial, &target.record, filter.as_deref())
    {
        let renamed =
            crate::binpkg::checksum_failure_rename(&partial).unwrap_or_else(|| partial.clone());
        let mut output = crate::binpkg::digest_failure_block(&partial, &mismatch, &renamed);
        output.push_str(&failed_pkg_msg(&cpv, root, None));
        return failed(output);
    }
    std::fs::rename(&partial, &target.dest)
        .map_err(|e| format!("{}: {e}", target.dest.display()))?;
    record_index(&target.dest)?;
    success_line(&target.dest)?;
    Ok(target.dest)
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod mixed_pretend_tests {
    use super::*;
    use portage_repo::CandidateSource;

    fn fixtures_root() -> std::path::PathBuf {
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
    }

    fn tempdir() -> portage_util::TempDir {
        portage_util::TempDir::new("portuale-mixed-pretend")
    }

    fn graph_entry(package: &str, source: CandidateSource, version: &str) -> GraphEntry {
        GraphEntry {
            bootstrap: None,
            discovery: 0,
            dep_input: None,
            category: "dev-libs".into(),
            package: package.into(),
            outcome: PretendOutcome::New {
                version: version.into(),
            },
            blockers: vec![],
            slot: Some("0".into()),
            sub_slot: Some("0".into()),
            repo_name: Some("testrepo".into()),
            oldbest: vec![],
            use_flags_display: vec![],
            use_expand_display: vec![],
            use_expand_display_p: vec![],
            keyword_mask: None,
            new_slot: false,
            interactive: false,
            fetch_restrict: false,
            fetch_restrict_satisfied: false,
            download_files: Vec::new(),
            required_by: vec![],
            source,
            provenance: Default::default(),
            keyword_suggestion: None,
            use_suggestion: None,
            parent_use_suggestion: None,
            targets_running_root: false,
            remote_binary: false,
            build_id: None,
            build_time: None,
            deps: Vec::new(),
            cycle_use_changes: None,
            cycle_targets: Vec::new(),
        }
    }

    /// The mixed plan replays binary pretends up front, in merge-list
    /// order, before any merge. The `binpkgpretendpkg` local `.tbz2`
    /// pretends from its extracted metadata; the source `schedppa` entry
    /// pretends from its ebuild. Both blocks replay, binary first
    /// (mergelist order), with no vdb entry written by the pass itself.
    #[test]
    fn mixed_pretend_pass_replays_binary_and_source_in_merge_list_order() {
        let tmp = tempdir();
        let root = tmp.join("root");
        let pkgdir = tmp.join("pkgdir");
        std::fs::create_dir_all(pkgdir.join("dev-libs")).unwrap();
        std::fs::copy(
            fixtures_root().join("pkgdir/dev-libs/binpkgpretendpkg-1.0.tbz2"),
            pkgdir.join("dev-libs/binpkgpretendpkg-1.0.tbz2"),
        )
        .unwrap();

        let config_root = fixtures_root();
        let repos = portage_repo::find_repos(&config_root).unwrap();
        let options = MergeOptions {
            distdir: tmp.join("distdir"),
            config_root: config_root.clone(),
            ..MergeOptions::default()
        };
        let config = Config {
            pkgdir: pkgdir.to_string_lossy().to_string(),
            ..Config::default()
        };
        let entries = [
            graph_entry("binpkgpretendpkg", CandidateSource::Binary, "1.0"),
            graph_entry("schedppa", CandidateSource::Ebuild, "1.0"),
        ];
        let mut replay: Vec<u8> = Vec::new();
        let portage_tmpdir = tmp.join("portage_tmpdir");
        let wrapped: Vec<MixedPretendEntry<'_>> = entries
            .iter()
            .map(|entry| MixedPretendEntry {
                entry,
                config: &config,
                repos: &repos,
                root: &root,
                pkgdir: &pkgdir,
                portage_tmpdir: &portage_tmpdir,
                options: &options,
            })
            .collect();
        let failures =
            crate::emerge_build::run_pretend_pass(crate::emerge_build::RunPretendPassArgs {
                entries: &wrapped,
                jobs: 2,
                replay: &mut replay,
            });
        assert!(failures.is_empty(), "{failures:?}");
        // The source pretend replays to stdout (its `einfo` marker); the
        // binary pretend has no hook stdout of its own (the fixture's hook
        // only appends to `${EROOT}/var/lib/<pn>.log`), so its run is proven
        // by the log file -- while both entries' `Running pre-merge checks`
        // status lines replay in merge-list order (binary first).
        // Portage: _emerge/Scheduler.py, `_status_msg`.
        let text = String::from_utf8_lossy(&replay);
        assert!(
            text.contains("SCHED-PRETEND schedppa"),
            "source pretend replays:\n{text}"
        );
        let b = text
            .find(">>> Running pre-merge checks for dev-libs/binpkgpretendpkg-1.0")
            .expect("binary status line replays");
        let s = text
            .find(">>> Running pre-merge checks for dev-libs/schedppa-1.0")
            .expect("source status line replays");
        assert!(b < s, "merge-list order, not finish order:\n{text}");
        assert_eq!(
            std::fs::read_to_string(root.join("var/lib/binpkgpretendpkg.log")).unwrap(),
            "pretend\n",
            "binary pretend ran up front, from the extracted metadata"
        );
        assert!(
            !root
                .join("var/db/pkg/dev-libs/binpkgpretendpkg-1.0")
                .exists(),
            "the pass pretends without merging"
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// A dying binary pretend aborts the mixed pass before anything
    /// merges. The `binpkgpretendpkg` hook dies when the payload is
    /// already visible, so pre-creating it makes its pretend fail.
    #[test]
    fn mixed_pretend_pass_binary_failure_aborts_before_anything_merges() {
        let tmp = tempdir();
        let root = tmp.join("root");
        let pkgdir = tmp.join("pkgdir");
        std::fs::create_dir_all(pkgdir.join("dev-libs")).unwrap();
        std::fs::copy(
            fixtures_root().join("pkgdir/dev-libs/binpkgpretendpkg-1.0.tbz2"),
            pkgdir.join("dev-libs/binpkgpretendpkg-1.0.tbz2"),
        )
        .unwrap();
        // The fixture's `pkg_pretend` dies when the payload is already
        // merged: pre-create it to force the failure.
        let payload = root.join("usr/share/binpkgpretendpkg/payload.txt");
        std::fs::create_dir_all(payload.parent().unwrap()).unwrap();
        std::fs::write(&payload, "already here\n").unwrap();

        let config_root = fixtures_root();
        let repos = portage_repo::find_repos(&config_root).unwrap();
        let options = MergeOptions {
            distdir: tmp.join("distdir"),
            config_root: config_root.clone(),
            ..MergeOptions::default()
        };
        let config = Config {
            pkgdir: pkgdir.to_string_lossy().to_string(),
            ..Config::default()
        };
        let entries = [
            graph_entry("binpkgpretendpkg", CandidateSource::Binary, "1.0"),
            graph_entry("schedppa", CandidateSource::Ebuild, "1.0"),
        ];
        let mut replay: Vec<u8> = Vec::new();
        let portage_tmpdir = tmp.join("portage_tmpdir");
        let wrapped: Vec<MixedPretendEntry<'_>> = entries
            .iter()
            .map(|entry| MixedPretendEntry {
                entry,
                config: &config,
                repos: &repos,
                root: &root,
                pkgdir: &pkgdir,
                portage_tmpdir: &portage_tmpdir,
                options: &options,
            })
            .collect();
        let failures =
            crate::emerge_build::run_pretend_pass(crate::emerge_build::RunPretendPassArgs {
                entries: &wrapped,
                jobs: 2,
                replay: &mut replay,
            });
        assert_eq!(failures.len(), 1, "{failures:?}");
        assert_eq!(failures[0].0, 0);
        assert!(
            failures[0].1.contains("pkg_pretend failed"),
            "{}",
            failures[0].1
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// A `file://` binhost serving the `binpkgpretendpkg` fixture: the
    /// committed `.tbz2` bytes with the stanza a live index would carry
    /// (`pretend` in `DEFINED_PHASES`, like the binpkg's own metadata).
    /// The `SIZE`/`MD5`/`SHA1` are the fixture's own (`md5sum`/`sha1sum`,
    /// not invented); `size_override` stands in for a corrupt index row.
    fn pretend_binhost(binhost: &Path, size_override: Option<u64>) {
        std::fs::create_dir_all(binhost.join("dev-libs")).unwrap();
        std::fs::copy(
            fixtures_root().join("pkgdir/dev-libs/binpkgpretendpkg-1.0.tbz2"),
            binhost.join("dev-libs/binpkgpretendpkg-1.0.tbz2"),
        )
        .unwrap();
        let size = size_override.unwrap_or(3394);
        let stanza = format!(
            "CPV: dev-libs/binpkgpretendpkg-1.0\nDEFINED_PHASES: install postinst preinst pretend setup\n\
             EAPI: 8\nKEYWORDS: amd64\nPATH: dev-libs/binpkgpretendpkg-1.0.tbz2\nREPO: testrepo\n\
             SIZE: {size}\nMD5: 2891327f6efd7961432a0a2434431ade\nSHA1: e4d92ef1d47b305068a4efcc32a21abf27ace619\nSLOT: 0\nUSE:"
        );
        std::fs::write(
            binhost.join("Packages"),
            format!("TIMESTAMP: 0\nVERSION: 0\nPACKAGES: 1\n\n{stanza}\n\n"),
        )
        .unwrap();
    }

    fn remote_graph_entry(package: &str, version: &str) -> GraphEntry {
        let mut entry = graph_entry(package, CandidateSource::Binary, version);
        entry.remote_binary = true;
        entry
    }

    fn pretend_binrepo(binhost: &Path, cache: &Path) -> BinRepo {
        BinRepo {
            name: "test".into(),
            sync_uri: format!("file://{}", binhost.display()),
            priority: 1,
            location: Some(cache.to_string_lossy().to_string()),
            // `false`: a verifying repo would drop the `.tbz2` under
            // `gpkg_only`; policy is covered by the `gpkg_only` unit tests.
            verify_signature: false,
            frozen: false,
            fetchcommand: None,
            resumecommand: None,
            getbinpkg_exclude: Vec::new(),
            getbinpkg_include: Vec::new(),
        }
    }

    /// A remote binary whose index record carries `pretend` pretends up
    /// front in the pass, in merge-list order, before anything merges: the
    /// pass fetches and verifies it (the `MD5 SHA1 size` line) and runs its
    /// hook from the fetched metadata. Ground: `t6/portage-ok` (Portage's
    /// `>>> Running pre-merge checks`, then the verifier's `;-) ...
    /// [ ok ]`, then `>>> Emerging binary`) and
    /// `lib/_emerge/Scheduler.py:1147-1180` (fetch, then verify, then
    /// unpack to `build-info` before the `pretend` phase).
    #[test]
    fn remote_binary_pretends_in_the_pass_before_any_merge() {
        let tmp = tempdir();
        let root = tmp.join("root");
        let pkgdir = tmp.join("pkgdir");
        let binhost = tmp.join("binhost");
        let cache = tmp.join("cache");
        pretend_binhost(&binhost, None);

        let binrepos = vec![pretend_binrepo(&binhost, &cache)];
        refresh_binhost_indexes(RefreshBinhostIndexesArgs {
            binrepos: &binrepos,
            root: &root,
            pretend: false,
            cli_exclude: &[],
            cli_include: &[],
            binpkg_request_signature: false,
        });
        let config = Config {
            binrepos,
            pkgdir: pkgdir.to_string_lossy().to_string(),
            ..Config::default()
        };

        let config_root = fixtures_root();
        let repos = portage_repo::find_repos(&config_root).unwrap();
        let options = MergeOptions {
            distdir: tmp.join("distdir"),
            config_root: config_root.clone(),
            ..MergeOptions::default()
        };
        let entries = [
            remote_graph_entry("binpkgpretendpkg", "1.0"),
            graph_entry("schedppa", CandidateSource::Ebuild, "1.0"),
        ];
        let mut replay: Vec<u8> = Vec::new();
        let portage_tmpdir = tmp.join("portage_tmpdir");
        let wrapped: Vec<MixedPretendEntry<'_>> = entries
            .iter()
            .map(|entry| MixedPretendEntry {
                entry,
                config: &config,
                repos: &repos,
                root: &root,
                pkgdir: &pkgdir,
                portage_tmpdir: &portage_tmpdir,
                options: &options,
            })
            .collect();
        let failures =
            crate::emerge_build::run_pretend_pass(crate::emerge_build::RunPretendPassArgs {
                entries: &wrapped,
                jobs: 2,
                replay: &mut replay,
            });
        assert!(failures.is_empty(), "{failures:?}");
        let text = String::from_utf8_lossy(&replay);
        // Portage's pass order: the status line, then the fetch's verify
        // line, then the pretend output -- binary before source.
        let status = text
            .find(">>> Running pre-merge checks for dev-libs/binpkgpretendpkg-1.0")
            .expect("binary status line replays");
        let verified = text
            .find("binpkgpretendpkg-1.0.tbz2 MD5 SHA1 size ;-)")
            .expect("verify line replays");
        assert!(status < verified, "status before verify:\n{text}");
        assert!(text.contains("[ ok ]"), "verify ok:\n{text}");
        let source = text
            .find(">>> Running pre-merge checks for dev-libs/schedppa-1.0")
            .expect("source status line replays");
        assert!(verified < source, "merge-list order, binary first:\n{text}");
        assert_eq!(
            std::fs::read_to_string(root.join("var/lib/binpkgpretendpkg.log")).unwrap(),
            "pretend\n",
            "the hook ran up front, from the fetched metadata"
        );
        assert!(
            cache.join("dev-libs/binpkgpretendpkg-1.0.tbz2").is_file(),
            "the pass fetched the remote binary"
        );
        assert!(
            !root
                .join("var/db/pkg/dev-libs/binpkgpretendpkg-1.0")
                .exists(),
            "the pass pretends without merging"
        );
        portage_repo::set_remote_binary_index_override(
            &config.binrepos[0].packages_dir(&root),
            None,
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// A dying remote pretend aborts the plan before anything merges.
    /// Ground: `t6/portage-fail-pretend` (Portage's `* ERROR ... failed
    /// (pretend phase)`, then `>>> Failed to emerge ... Log file:`, rc 1,
    /// no `>>> Emerging binary`) and `lib/_emerge/Scheduler.py:1310-1315`
    /// (the pretend phase runs before any merge).
    #[test]
    fn remote_binary_pretend_failure_aborts_before_anything_merges() {
        let tmp = tempdir();
        let root = tmp.join("root");
        let pkgdir = tmp.join("pkgdir");
        let binhost = tmp.join("binhost");
        let cache = tmp.join("cache");
        pretend_binhost(&binhost, None);
        // The fixture's `pkg_pretend` dies when the payload is already
        // visible: pre-create it to force the failure.
        let payload = root.join("usr/share/binpkgpretendpkg/payload.txt");
        std::fs::create_dir_all(payload.parent().unwrap()).unwrap();
        std::fs::write(&payload, "already here\n").unwrap();

        let binrepos = vec![pretend_binrepo(&binhost, &cache)];
        refresh_binhost_indexes(RefreshBinhostIndexesArgs {
            binrepos: &binrepos,
            root: &root,
            pretend: false,
            cli_exclude: &[],
            cli_include: &[],
            binpkg_request_signature: false,
        });
        let config = Config {
            binrepos,
            pkgdir: pkgdir.to_string_lossy().to_string(),
            ..Config::default()
        };

        let config_root = fixtures_root();
        let repos = portage_repo::find_repos(&config_root).unwrap();
        let options = MergeOptions {
            distdir: tmp.join("distdir"),
            config_root: config_root.clone(),
            ..MergeOptions::default()
        };
        let entries = [remote_graph_entry("binpkgpretendpkg", "1.0")];
        let mut replay: Vec<u8> = Vec::new();
        let portage_tmpdir = tmp.join("portage_tmpdir");
        let wrapped: Vec<MixedPretendEntry<'_>> = entries
            .iter()
            .map(|entry| MixedPretendEntry {
                entry,
                config: &config,
                repos: &repos,
                root: &root,
                pkgdir: &pkgdir,
                portage_tmpdir: &portage_tmpdir,
                options: &options,
            })
            .collect();
        let failures =
            crate::emerge_build::run_pretend_pass(crate::emerge_build::RunPretendPassArgs {
                entries: &wrapped,
                jobs: 1,
                replay: &mut replay,
            });
        assert_eq!(failures.len(), 1, "{failures:?}");
        assert_eq!(failures[0].0, 0);
        assert!(
            failures[0].1.contains("pkg_pretend failed"),
            "{}",
            failures[0].1
        );
        let text = String::from_utf8_lossy(&replay);
        assert!(
            text.contains(">>> Running pre-merge checks for dev-libs/binpkgpretendpkg-1.0"),
            "status line replays:\n{text}"
        );
        assert!(
            text.contains("pkg_pretend ran after the image was merged"),
            "the hook's death replays:\n{text}"
        );
        // The whole plan aborts: the merge never runs.
        let err = run_merge_plan(RunMergePlanArgs {
            entries: &entries,
            config: &config,
            repos: &repos,
            root: &root,
            pkgdir: &pkgdir,
            portage_tmpdir: &tmp.join("portage_tmpdir"),
            merge_options: &options,
            keep_going: false,
            buildpkg: None,
            buildpkg_exclude: &[],
            jobs: 1,
            mode: crate::emerge_build::StatusMode::for_tests(),
        })
        .expect_err("a failing remote pretend aborts the plan");
        assert!(
            err.to_string().contains("pkg_pretend failed"),
            "the failure, not a silent sentinel, got: {err}"
        );
        assert!(
            !root
                .join("var/db/pkg/dev-libs/binpkgpretendpkg-1.0")
                .exists(),
            "nothing merged"
        );
        assert!(
            !root.join("var/lib/binpkgpretendpkg.log").exists(),
            "the hook died before appending"
        );
        portage_repo::set_remote_binary_index_override(
            &config.binrepos[0].packages_dir(&root),
            None,
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// The merge reuses the file the pass fetched: no second download.
    /// Ground: `t6/portage-ok` (one fetch in the pass, then the merge goes
    /// straight to `>>> Emerging binary`) and
    /// `lib/_emerge/Scheduler.py:1154-1180` (the pass owns the fetch; the
    /// merge finds the file local).
    #[test]
    fn remote_binary_is_fetched_once() {
        let tmp = tempdir();
        let root = tmp.join("root");
        let pkgdir = tmp.join("pkgdir");
        std::fs::create_dir_all(&pkgdir).unwrap();
        let binhost = tmp.join("binhost");
        let cache = tmp.join("cache");
        pretend_binhost(&binhost, None);

        let binrepos = vec![pretend_binrepo(&binhost, &cache)];
        refresh_binhost_indexes(RefreshBinhostIndexesArgs {
            binrepos: &binrepos,
            root: &root,
            pretend: false,
            cli_exclude: &[],
            cli_include: &[],
            binpkg_request_signature: false,
        });
        let config = Config {
            binrepos,
            pkgdir: pkgdir.to_string_lossy().to_string(),
            ..Config::default()
        };

        let config_root = fixtures_root();
        let repos = portage_repo::find_repos(&config_root).unwrap();
        let options = MergeOptions {
            distdir: tmp.join("distdir"),
            config_root: config_root.clone(),
            ..MergeOptions::default()
        };
        let entry = remote_graph_entry("binpkgpretendpkg", "1.0");
        let wrapped = [MixedPretendEntry {
            entry: &entry,
            config: &config,
            repos: &repos,
            root: &root,
            pkgdir: &pkgdir,
            portage_tmpdir: &tmp.join("portage_tmpdir"),
            options: &options,
        }];
        let mut replay: Vec<u8> = Vec::new();
        let failures =
            crate::emerge_build::run_pretend_pass(crate::emerge_build::RunPretendPassArgs {
                entries: &wrapped,
                jobs: 1,
                replay: &mut replay,
            });
        assert!(failures.is_empty(), "{failures:?}");
        assert!(
            cache.join("dev-libs/binpkgpretendpkg-1.0.tbz2").is_file(),
            "the pass fetched the remote binary"
        );
        // The binhost file vanishes: any second fetch would fail. The merge
        // must reuse the pass's file.
        std::fs::remove_file(binhost.join("dev-libs/binpkgpretendpkg-1.0.tbz2")).unwrap();
        merge_one_binary_entry(MergeOneBinaryEntryArgs {
            entry: &entry,
            config: &config,
            root: &root,
            pkgdir: &pkgdir,
            portage_tmpdir: &tmp.join("pt"),
            merge_options: &MergeOptions::default(),
            progress: mrg_director::MergeProgress::single(),
            display: &crate::emerge_build::StatusDisplay::for_tests(),
        })
        .expect("the merge reuses the pass's fetched file");
        assert!(
            root.join("usr/share/binpkgpretendpkg/payload.txt")
                .is_file(),
            "the binpkg image was merged"
        );
        assert!(
            root.join("var/db/pkg/dev-libs/binpkgpretendpkg-1.0/CONTENTS")
                .is_file(),
            "the vdb entry is live"
        );
        assert!(
            portage_util::read_dir_entries(&pkgdir).unwrap().is_empty(),
            "nothing was fetched into $PKGDIR"
        );
        portage_repo::set_remote_binary_index_override(
            &config.binrepos[0].packages_dir(&root),
            None,
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
