// Portage SRC_URI flattening, Manifest digest parsing, and content-digest
// verification -- the non-network half of fetching a package's sources
// (`portuale/src/fetch.rs` holds the network half, the `wget` subprocess
// invocation this crate deliberately has nothing to do with, so its logic
// stays 100% testable offline).
//
// SRC_URI grammar (PMS 3.1.6, plus Portage's `mirror://`, `mirror+` and
// `fetch+` extensions): whitespace-separated URIs with optional `-> name`
// renames, under recursively nested `flag? ( ... )` / `!flag? ( ... )`
// groups. No `||` groups (PMS 8.2.6.5). See `SrcUriEntry` and `layout`
// for how a mirror root becomes a file URL.
//
// Manifest2 `DIST` lines (`lib/portage/manifest.py`), verified via the
// ten hash algorithms Portage accepts. Known v1 scope cuts (see
// notes): deterministic (unshuffled) `mirror://` candidates, no
// `custommirrors["local"]` fast path, `DIST` lines only.

pub mod layout;
pub mod manifest_write;
pub mod mirror_cache;

use std::collections::HashMap;
use std::path::Path;

/// One Portage `Manifest` `DIST` line's digest record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DistfileDigests {
    pub size: u64,
    /// Hash algorithm name (one of [`MANIFEST_HASH_NAMES`], Portage
    /// Manifest2 casing) -> lowercase hex digest, as the `Manifest`
    /// records it.
    pub hashes: HashMap<String, String>,
}

/// Error from Manifest/SRC_URI/digest handling. The variants mirror
/// Portage `lib/portage/manifest.py` / `fetch.py` message shapes so
/// `Display` reproduces them byte-for-byte (the contract suite pins them).
#[derive(Debug)]
pub enum Error {
    /// `{path}: {source}` -- an `io::Error` while reading a real file.
    Io {
        path: String,
        source: std::io::Error,
    },
    /// `SRC_URI: expected "(" after {tok:?}`
    SrcUriExpectedOpenAfter { tok: String },
    /// `SRC_URI: unterminated {tok:?} group`
    SrcUriUnterminated { tok: String },
    /// `SRC_URI: unexpected {tok:?}`
    SrcUriUnexpected { tok: String },
    /// `SRC_URI: missing filename after "->"`
    SrcUriMissingFilename,
    /// `SRC_URI: unexpected token {tok:?}`
    SrcUriUnexpectedToken { tok: String },
    /// `{path}: size mismatch (expected {expected}, got {got})`
    SizeMismatch {
        path: String,
        expected: u64,
        got: usize,
    },
    /// `{path}: {algo} mismatch (expected {expected}, got {actual})`
    HashMismatch {
        path: String,
        algo: String,
        expected: String,
        actual: String,
    },
    /// `{path}: incomplete digests: {algos}` -- the Manifest names hashes
    /// but none of them is one this build can compute.
    IncompleteDigests { path: String, algos: Vec<String> },
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Io { path, source } => write!(f, "{path}: {source}"),
            Error::SrcUriExpectedOpenAfter { tok } => {
                write!(f, "SRC_URI: expected \"(\" after {tok:?}")
            }
            Error::SrcUriUnterminated { tok } => {
                write!(f, "SRC_URI: unterminated {tok:?} group")
            }
            Error::SrcUriUnexpected { tok } => write!(f, "SRC_URI: unexpected {tok:?}"),
            Error::SrcUriMissingFilename => {
                write!(f, "SRC_URI: missing filename after \"->\"")
            }
            Error::SrcUriUnexpectedToken { tok } => {
                write!(f, "SRC_URI: unexpected token {tok:?}")
            }
            Error::SizeMismatch {
                path,
                expected,
                got,
            } => write!(f, "{path}: size mismatch (expected {expected}, got {got})"),
            Error::HashMismatch {
                path,
                algo,
                expected,
                actual,
            } => write!(
                f,
                "{path}: {algo} mismatch (expected {expected}, got {actual})"
            ),
            Error::IncompleteDigests { path, algos } => {
                write!(f, "{path}: incomplete digests: {}", algos.join(" "))
            }
        }
    }
}

impl std::error::Error for Error {}

impl From<Error> for String {
    fn from(e: Error) -> String {
        e.to_string()
    }
}

/// Portage `Manifest.parseManifest2`, narrowed to `DIST` lines only. A
/// missing `Manifest` file is an empty map, not an error.
pub fn parse_manifest(manifest_path: &Path) -> Result<HashMap<String, DistfileDigests>, Error> {
    let text = match std::fs::read_to_string(manifest_path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(HashMap::new()),
        Err(e) => {
            return Err(Error::Io {
                path: manifest_path.display().to_string(),
                source: e,
            });
        }
    };

    let mut out = HashMap::new();
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        if parts.next() != Some("DIST") {
            continue;
        }
        let Some(name) = parts.next() else { continue };
        let Some(size) = parts.next().and_then(|s| s.parse::<u64>().ok()) else {
            continue;
        };
        let rest: Vec<&str> = parts.collect();
        let mut hashes = HashMap::new();
        let mut i = 0;
        while i + 1 < rest.len() {
            hashes.insert(rest[i].to_string(), rest[i + 1].to_string());
            i += 2;
        }
        out.insert(name.to_string(), DistfileDigests { size, hashes });
    }
    Ok(out)
}

/// One flattened `SRC_URI` entry: the remote URI, and the local filename
/// it should be saved as (the `->` rename, or the URI's own basename).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SrcUriEntry {
    pub uri: String,
    pub filename: String,
    /// Portage `override_mirror` (`fetch.py`): this URI token had a
    /// `mirror+` prefix, re-permitting the public mirror list even under
    /// `RESTRICT=mirror`. Implies `override_fetch` too.
    pub override_mirror: bool,
    /// Portage `override_fetch` (`fetch.py`): `mirror+` or `fetch+`
    /// prefix, exempting this one URI under `RESTRICT=fetch`. (See notes.)
    pub override_fetch: bool,
}

fn basename(uri: &str) -> String {
    uri.rsplit('/').next().unwrap_or(uri).to_string()
}

/// Recursive-descent parser for the module grammar. `active(negated, flag)`
/// decides whether a `flag?`/`!flag?` group's contents are collected (see notes).
fn parse_list(
    tokens: &[&str],
    pos: &mut usize,
    active: &impl Fn(bool, &str) -> bool,
) -> Result<Vec<SrcUriEntry>, Error> {
    let mut out = Vec::new();
    while *pos < tokens.len() && tokens[*pos] != ")" {
        let tok = tokens[*pos];
        if let Some(flag) = tok.strip_suffix('?') {
            *pos += 1;
            if tokens.get(*pos) != Some(&"(") {
                return Err(Error::SrcUriExpectedOpenAfter {
                    tok: tok.to_string(),
                });
            }
            *pos += 1;
            let (negated, flag) = match flag.strip_prefix('!') {
                Some(f) => (true, f),
                None => (false, flag),
            };
            let inner = parse_list(tokens, pos, active)?;
            if tokens.get(*pos) != Some(&")") {
                return Err(Error::SrcUriUnterminated {
                    tok: tok.to_string(),
                });
            }
            *pos += 1;
            if active(negated, flag) {
                out.extend(inner);
            }
        } else if tok == "(" || tok == ")" {
            return Err(Error::SrcUriUnexpected {
                tok: tok.to_string(),
            });
        } else {
            *pos += 1;
            // Portage `fetch.py`: strip a `mirror+`/`fetch+`
            // prefix and record the override (`mirror+` implies `fetch+`).
            let (uri, override_mirror, override_fetch) =
                if let Some(rest) = tok.strip_prefix("mirror+") {
                    (rest, true, true)
                } else if let Some(rest) = tok.strip_prefix("fetch+") {
                    (rest, false, true)
                } else {
                    (tok, false, false)
                };
            let filename = if tokens.get(*pos) == Some(&"->") {
                *pos += 1;
                let Some(name) = tokens.get(*pos) else {
                    return Err(Error::SrcUriMissingFilename);
                };
                *pos += 1;
                name.to_string()
            } else {
                basename(uri)
            };
            out.push(SrcUriEntry {
                uri: uri.to_string(),
                filename,
                override_mirror,
                override_fetch,
            });
        }
    }
    Ok(out)
}

/// Flattens a Portage `SRC_URI` string into its ordered `(uri, filename)`
/// pairs; see the module docs for the grammar and `active`'s meaning.
pub fn flatten_src_uri(
    src_uri: &str,
    active: impl Fn(bool, &str) -> bool,
) -> Result<Vec<SrcUriEntry>, Error> {
    let tokens: Vec<&str> = src_uri.split_whitespace().collect();
    let mut pos = 0;
    let entries = parse_list(&tokens, &mut pos, &active)?;
    if pos != tokens.len() {
        return Err(Error::SrcUriUnexpectedToken {
            tok: tokens.get(pos).copied().unwrap_or("").to_string(),
        });
    }
    Ok(entries)
}

/// Portage `grabdict()` (`lib/portage/util/__init__.py`), narrowed to
/// `profiles/thirdpartymirrors`: one `<name> <url1> [<url2> ...]` entry
/// per line. `#` starts a comment; lines left with fewer than 2 tokens
/// are skipped; a missing file is an empty map (see notes).
pub fn parse_thirdpartymirrors(path: &Path) -> Result<HashMap<String, Vec<String>>, Error> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(HashMap::new()),
        Err(e) => {
            return Err(Error::Io {
                path: path.display().to_string(),
                source: e,
            });
        }
    };

    let mut out = HashMap::new();
    for line in text.lines() {
        let tokens: Vec<&str> = line
            .split_whitespace()
            .take_while(|t| !t.starts_with('#'))
            .collect();
        if tokens.len() < 2 {
            continue;
        }
        out.insert(
            tokens[0].to_string(),
            tokens[1..].iter().map(|s| (*s).to_string()).collect(),
        );
    }
    Ok(out)
}

/// Portage `mirror://<name>/<path>` resolution (Portage `fetch.py`):
/// `<name>` is looked up in `custommirrors` first, then
/// `thirdpartymirrors`, expanding to `<mirror_root>/<path>` per root.
/// Unknown names and malformed tokens yield no candidates (Portage warns;
/// the caller still fails loudly when no candidate works). A
/// non-`mirror://` URI is returned unchanged (see notes).
pub fn resolve_mirror_candidates(
    uri: &str,
    custommirrors: &HashMap<String, Vec<String>>,
    thirdpartymirrors: &HashMap<String, Vec<String>>,
) -> Vec<String> {
    let Some(rest) = uri.strip_prefix("mirror://") else {
        return vec![uri.to_string()];
    };
    let Some(slash) = rest.find('/') else {
        return Vec::new();
    };
    let name = &rest[..slash];
    let path = &rest[slash + 1..];
    let expand = |roots: &HashMap<String, Vec<String>>| -> Vec<String> {
        roots
            .get(name)
            .map(|roots| {
                roots
                    .iter()
                    .map(|root| format!("{}/{}", root.trim_end_matches('/'), path))
                    .collect()
            })
            .unwrap_or_default()
    };
    let mut candidates = expand(custommirrors);
    candidates.extend(expand(thirdpartymirrors));
    candidates
}

/// The `<name>` of a `mirror://<name>/<path>` URI that neither mirror map
/// knows, for Portage's `No known mirror by the name` warning. `None` for a
/// non-`mirror://` URI, a malformed one, or a known name.
pub fn unknown_mirror_name<'a>(
    uri: &'a str,
    custommirrors: &HashMap<String, Vec<String>>,
    thirdpartymirrors: &HashMap<String, Vec<String>>,
) -> Option<&'a str> {
    let rest = uri.strip_prefix("mirror://")?;
    let (name, _) = rest.split_once('/')?;
    (!custommirrors.contains_key(name) && !thirdpartymirrors.contains_key(name)).then_some(name)
}

fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Portage `make.globals`'s default `FETCHCOMMAND` template, verbatim.
pub const DEFAULT_FETCHCOMMAND: &str = concat!(
    "wget -t 3 -T 60 --passive-ftp -U \"Portage (Gentoo, gentoo.org) ",
    "distfile-fetch\" -O \"${DISTDIR}/${FILE}\" \"${URI}\""
);

/// Portage `make.globals`'s `RESUMECOMMAND`: `FETCHCOMMAND` plus `-c`.
pub const DEFAULT_RESUMECOMMAND: &str = concat!(
    "wget -c -t 3 -T 60 --passive-ftp -U \"Portage (Gentoo, gentoo.org) ",
    "distfile-fetch\" -O \"${DISTDIR}/${FILE}\" \"${URI}\""
);

/// Portage `fetch.py`'s fetch-command family, resolved from the
/// config. `None` (and an absent protocol key) means the `make.globals` default.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchCommands {
    pub fetchcommand: Option<String>,
    pub resumecommand: Option<String>,
    /// Keys are the upper-cased URI scheme (`HTTP`, `HTTPS`, ...).
    pub fetchcommand_proto: std::collections::HashMap<String, String>,
    pub resumecommand_proto: std::collections::HashMap<String, String>,
}

impl Default for FetchCommands {
    /// The `make.globals` defaults, no overrides.
    fn default() -> Self {
        Self {
            fetchcommand: Some(DEFAULT_FETCHCOMMAND.to_string()),
            resumecommand: Some(DEFAULT_RESUMECOMMAND.to_string()),
            fetchcommand_proto: std::collections::HashMap::new(),
            resumecommand_proto: std::collections::HashMap::new(),
        }
    }
}

/// A process-wide [`FetchCommands`] holding only the `make.globals`
/// defaults, for callers with no resolved config (`WgetFetcher`'s absent
/// override).
pub fn default_commands() -> &'static FetchCommands {
    static DEFAULT: std::sync::LazyLock<FetchCommands> =
        std::sync::LazyLock::new(FetchCommands::default);
    &DEFAULT
}

/// Portage `fetch.py`'s non-path substitution inputs: the
/// distfile's `DIGESTS` string and the `PORTAGE_SSH_OPTS` setting.
/// `None` and `Some("")` expand identically (both to empty).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FetchCommandVars<'a> {
    /// `" ".join(f"{k.lower()}:{v}" ...)` over the Manifest hashes, size
    /// excluded -- build it with [`digests_variable`].
    pub digests: Option<&'a str>,
    /// Portage `mysettings.get("PORTAGE_SSH_OPTS")` (used by the shipped
    /// `FETCHCOMMAND_SSH`/`_SFTP` templates as `"${PORTAGE_SSH_OPTS}"`).
    pub portage_ssh_opts: Option<&'a str>,
    /// The user the fetch command runs as (`FEATURES=userfetch`), in the
    /// distfiles directory; `None` runs it as the caller.
    pub run_as: Option<&'a portage_util::PortageUser>,
}

/// The `DIGESTS` fetch-command variable for one Manifest entry (Portage
/// `fetch.py`): `" ".join(f"{k.lower()}:{v}")` over every hash
/// (the `size` entry excluded), e.g. `blake2b:<hex> sha512:<hex>`.
/// Names are sorted (see notes); the shipped tree's order matches the sort.
pub fn digests_variable(digests: &DistfileDigests) -> String {
    let mut names: Vec<&String> = digests.hashes.keys().collect();
    names.sort();
    names
        .iter()
        .map(|name| format!("{}:{}", name.to_ascii_lowercase(), digests.hashes[*name]))
        .collect::<Vec<_>>()
        .join(" ")
}

impl FetchCommands {
    /// Portage's selection (Portage `fetch.py`): the protocol variant
    /// first, then the plain name.
    fn select(&self, proto: &str, resume: bool) -> Result<(String, String), String> {
        let (plain_var, plain, proto_var, proto_map) = if resume {
            (
                "RESUMECOMMAND",
                &self.resumecommand,
                format!("RESUMECOMMAND_{proto}"),
                &self.resumecommand_proto,
            )
        } else {
            (
                "FETCHCOMMAND",
                &self.fetchcommand,
                format!("FETCHCOMMAND_{proto}"),
                &self.fetchcommand_proto,
            )
        };
        if let Some(cmd) = proto_map.get(proto) {
            return Ok((proto_var, cmd.clone()));
        }
        match plain {
            Some(cmd) => Ok((plain_var.to_string(), cmd.clone())),
            None => Err(format!(
                "!!! {plain_var} is unset. It should have been defined in\n\
                 !!! /usr/share/portage/config/make.globals.\n"
            )),
        }
    }
}

/// Applies `PORTAGE_CHECKSUM_FILTER` to `hashes`: keeps the hashes the
/// filter accepts, but always at least one (`portage.checksum._hash_filter`
/// / `_apply_hash_filter`). A `None` / empty filter or one whose last token
/// is `*` leaves every name in place.
pub fn apply_checksum_filter(mut hashes: Vec<String>, filter_str: Option<&str>) -> Vec<String> {
    let Some(filter_str) = filter_str else {
        return hashes;
    };
    let tokens: Vec<String> = filter_str
        .split_whitespace()
        .map(|s| s.to_ascii_uppercase())
        .collect();
    if tokens.is_empty() || tokens.last().map(String::as_str) == Some("*") || hashes.len() <= 1 {
        return hashes;
    }
    let accepts = |hash_name: &str| -> bool {
        let hash_name = hash_name.to_ascii_uppercase();
        for token in tokens.iter().rev() {
            if token == "*" || *token == hash_name {
                return true;
            }
            if let Some(rest) = token.strip_prefix('-')
                && (rest == "*" || rest == hash_name)
            {
                return false;
            }
        }
        false
    };
    let mut i = 0;
    while i < hashes.len() && hashes.len() > 1 {
        if !accepts(&hashes[i]) {
            hashes.remove(i);
        } else {
            i += 1;
        }
    }
    hashes
}

/// Narrows a Manifest entry's hashes with `PORTAGE_CHECKSUM_FILTER`, keeping
/// the size and at least one verifiable hash (`_apply_hash_filter`).
pub fn filter_distfile_digests(
    digests: &DistfileDigests,
    filter_str: Option<&str>,
) -> DistfileDigests {
    let Some(filter_str) = filter_str else {
        return digests.clone();
    };
    let mut known: Vec<String> = digests
        .hashes
        .keys()
        .filter(|name| canonical_manifest_hash(name).is_some())
        .cloned()
        .collect();
    // One hash always survives the filter: the same one on every run.
    known.sort();
    let kept = apply_checksum_filter(known.clone(), Some(filter_str));
    if kept.len() == known.len() {
        return digests.clone();
    }
    let kept: std::collections::HashSet<String> = kept.into_iter().collect();
    let hashes = digests
        .hashes
        .iter()
        .filter(|(name, _)| kept.contains(*name))
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect();
    DistfileDigests {
        size: digests.size,
        hashes,
    }
}

/// Portage `varexpand` + `shlex.split` over the selected command
/// (Portage `fetch.py`): variables are substituted, then the string is
/// split into argv with POSIX quoting rules -- never run through a shell.
pub fn expand_and_split(command: &str, vars: &HashMap<String, String>) -> Vec<String> {
    shell_split(&portage_util::varexpand(command, |name| {
        vars.get(name).cloned()
    }))
}

/// POSIX-ish argv splitting, public for callers parsing a config value
/// Portage runs through `shlex.split` (e.g. `PORTAGE_RO_DISTDIRS`).
pub fn split_shell_words(s: &str) -> Vec<String> {
    shell_split(s)
}

/// Python `shlex.split` (posix) argv splitting: whitespace separates,
/// single quotes are literal, a backslash escapes the next character
/// outside single quotes, and inside double quotes only `\"`/`\\` lose
/// the backslash.
fn shell_split(s: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut cur = String::new();
    let mut has_cur = false;
    let mut chars = s.chars().peekable();
    let mut in_single = false;
    let mut in_double = false;
    while let Some(c) = chars.next() {
        if in_single {
            if c == '\'' {
                in_single = false;
            } else {
                cur.push(c);
            }
            has_cur = true;
            continue;
        }
        if in_double {
            if c == '"' {
                in_double = false;
            } else if c == '\\'
                && let Some(&next) = chars.peek()
                && matches!(next, '"' | '\\')
            {
                // Python `shlex` (posix) removes the backslash only before
                // the closing quote and before another backslash.
                cur.push(chars.next().unwrap());
            } else {
                cur.push(c);
            }
            has_cur = true;
            continue;
        }
        match c {
            ' ' | '\t' | '\n' => {
                if has_cur {
                    args.push(std::mem::take(&mut cur));
                    has_cur = false;
                }
            }
            '\'' => {
                in_single = true;
                has_cur = true;
            }
            '"' => {
                in_double = true;
                has_cur = true;
            }
            '\\' => {
                if let Some(next) = chars.next() {
                    cur.push(next);
                    has_cur = true;
                }
            }
            _ => {
                cur.push(c);
                has_cur = true;
            }
        }
    }
    if has_cur {
        args.push(cur);
    }
    args
}

/// Portage `fetch.py`: select `FETCHCOMMAND`
/// (or its protocol variant) and `RESUMECOMMAND`, substitute the
/// variables, and spawn the subprocess (never an in-process HTTP
/// client). A failed fetch keeps a non-empty partial so the next
/// candidate or run can resume it; an empty file is removed.
///
/// The `${FILE}` refusal is Portage's (see notes): each command missing
/// the parameter is reported, and the fetch aborts only when the
/// distfile name differs from the URL basename.
///
/// `FILE` is `dest`'s own basename, **not** Portage's
/// `basename(download_path)` (see notes).
/// The fetch command's selection + `${FILE}` check + substitution reduce
/// to: the make.conf variable name to blame, the program, and its argv
/// -- everything short of the spawn itself, so the inheriting transport
/// ([`download_with_commands`]) and the capturing one
/// ([`download_with_commands_quiet`]) run byte-identical command lines
/// and differ only in where the child's output goes.
struct PlannedFetch {
    prog: String,
    args: Vec<String>,
    /// Portage's `${FILE}`-less-command warning (emitted when the
    /// distfile name matched the URL basename so Portage runs the
    /// command anyway). The caller decides where it goes: stderr for the
    /// inheriting transport, the captured stream for the quiet one.
    file_param_warning: Option<String>,
}
/// Arguments of [`plan_fetch_command`].
struct PlanFetchCommandArgs<'a> {
    uri: &'a str,
    dest: &'a Path,
    resume: bool,
    distdir: &'a Path,
    vars: FetchCommandVars<'a>,
    commands: &'a FetchCommands,
}

fn plan_fetch_command(args: PlanFetchCommandArgs<'_>) -> Result<PlannedFetch, String> {
    let PlanFetchCommandArgs {
        uri,
        dest,
        resume,
        distdir,
        vars,
        commands,
    } = args;
    let proto = uri
        .split_once("://")
        .map(|(p, _)| p.to_ascii_uppercase())
        .unwrap_or_default();
    let (fetch_var, fetch_command) = commands.select(&proto, false)?;
    let (resume_var, resume_command) = commands.select(&proto, true)?;
    let file = dest
        .file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_default();
    let missing_file_param: String = [(&fetch_var, &fetch_command), (&resume_var, &resume_command)]
        .iter()
        .filter(|(_, command)| !command.contains("${FILE}"))
        .map(|(var, _)| format!("!!! {var} does not contain the required ${{FILE}} parameter.\n"))
        .collect();
    let mut file_param_warning = None;
    if !missing_file_param.is_empty() {
        let hint = "!!! Refer to the make.conf(5) man page for information about how to\n\
                    !!! correctly specify FETCHCOMMAND and RESUMECOMMAND.\n";
        let message = format!("{missing_file_param}{hint}");
        let url_basename = uri.rsplit('/').next().unwrap_or("");
        if file != url_basename {
            // Portage `return 0`: abort the fetch, never spawn.
            return Err(message);
        }
        // Names match: Portage still prints the warning before running
        // the command; there is no `Err` to carry it here, so the caller
        // emits it on the transport's own channel.
        file_param_warning = Some(message);
    }
    let (var, command) = if resume {
        (resume_var, resume_command)
    } else {
        (fetch_var, fetch_command)
    };
    let mut variables: HashMap<String, String> = HashMap::new();
    variables.insert("URI".to_string(), uri.to_string());
    variables.insert("FILE".to_string(), file.clone());
    variables.insert("DISTDIR".to_string(), distdir.display().to_string());
    if let Some(digests) = vars.digests {
        variables.insert("DIGESTS".to_string(), digests.to_string());
    }
    if let Some(opts) = vars.portage_ssh_opts {
        variables.insert("PORTAGE_SSH_OPTS".to_string(), opts.to_string());
    }
    let argv = expand_and_split(&command, &variables);
    let Some((prog, rest)) = argv.split_first() else {
        return Err(format!("!!! {var} is empty.\n"));
    };
    Ok(PlannedFetch {
        prog: prog.clone(),
        args: rest.to_vec(),
        file_param_warning,
    })
}

/// The child process of one planned fetch.
fn fetch_process(
    planned: &PlannedFetch,
    distdir: &Path,
    run_as: Option<&portage_util::PortageUser>,
) -> std::process::Command {
    let mut command = std::process::Command::new(&planned.prog);
    command.args(&planned.args);
    if let Some(user) = run_as {
        // The caller's working directory may be closed to that user.
        command.current_dir(distdir);
        user.run_command_as(&mut command);
    }
    command
}

/// How often a running download's destination is measured.
const PROGRESS_INTERVAL: std::time::Duration = std::time::Duration::from_millis(250);

/// The size of a download reported while the child runs.
///
/// The bytes are read from the destination file, never from the child's
/// output: a `FETCHCOMMAND` may be any command, and wget's progress bar
/// depends on its version, locale and flags.
pub type FetchProgress<'a> = &'a (dyn Fn(u64) + Sync);

/// The size of `path`, or 0 when it does not exist yet.
fn size_of(path: &Path) -> u64 {
    std::fs::metadata(path).map_or(0, |metadata| metadata.len())
}

/// A failed fetch keeps a non-empty partial so the next candidate or run
/// can resume it; an empty file is not worth keeping.
fn drop_empty_partial(dest: &Path) {
    if std::fs::metadata(dest).is_ok_and(|metadata| metadata.len() == 0) {
        let _ = std::fs::remove_file(dest);
    }
}

/// Waits for `child`, reporting the size of `dest` every [`PROGRESS_INTERVAL`]
/// and once more after it exits. Without a callback this is a plain wait.
///
/// The reported size never decreases: a truncated or removed destination keeps
/// the largest size seen, because the last line a caller writes must not step
/// backwards.
fn wait_reporting(
    child: &mut std::process::Child,
    dest: &Path,
    progress: Option<FetchProgress<'_>>,
) -> std::io::Result<std::process::ExitStatus> {
    let Some(progress) = progress else {
        return child.wait();
    };
    let mut largest = 0;
    loop {
        let running = child.try_wait()?;
        largest = size_of(dest).max(largest);
        progress(largest);
        if let Some(status) = running {
            return Ok(status);
        }
        std::thread::sleep(PROGRESS_INTERVAL);
    }
}

/// Arguments of [`download_with_commands`].
pub struct DownloadWithCommandsArgs<'a> {
    pub uri: &'a str,
    pub dest: &'a Path,
    pub resume: bool,
    pub distdir: &'a Path,
    pub vars: FetchCommandVars<'a>,
    pub commands: &'a FetchCommands,
    /// Reports the size of `dest` while the fetch command runs; `None` waits
    /// without polling.
    pub progress: Option<FetchProgress<'a>>,
}

pub fn download_with_commands(args: DownloadWithCommandsArgs<'_>) -> Result<(), String> {
    let DownloadWithCommandsArgs {
        uri,
        dest,
        resume,
        distdir,
        vars,
        commands,
        progress,
    } = args;
    let planned = plan_fetch_command(PlanFetchCommandArgs {
        uri,
        dest,
        resume,
        distdir,
        vars,
        commands,
    })?;
    if let Some(warning) = &planned.file_param_warning {
        // Names match: Portage still prints the warning before running
        // the command; there is no `Err` to carry it here, so it goes to
        // stderr.
        eprint!("{warning}");
    }
    let mut child = fetch_process(&planned, distdir, vars.run_as)
        .spawn()
        .map_err(|e| format!("failed to spawn {}: {e}", planned.prog))?;
    let status = wait_reporting(&mut child, dest, progress)
        .map_err(|e| format!("failed to spawn {}: {e}", planned.prog))?;
    if !status.success() {
        drop_empty_partial(dest);
        return Err(format!(
            "{} failed to fetch {uri:?} ({status})",
            planned.prog
        ));
    }
    Ok(())
}

/// [`download_with_commands`], with the child's stderr sent to stdout like
/// `BinpkgFetcher` does (`fd_pipes[2] = sys.__stdout__`): wget writes its
/// transcript to stderr and Portage shows it on stdout.
// Portage: _emerge/BinpkgFetcher.py, _start
pub fn download_with_commands_stdout(args: DownloadWithCommandsArgs<'_>) -> Result<(), String> {
    use std::io::Write as _;
    use std::os::fd::AsFd as _;
    let DownloadWithCommandsArgs {
        uri,
        dest,
        resume,
        distdir,
        vars,
        commands,
        progress,
    } = args;
    let planned = plan_fetch_command(PlanFetchCommandArgs {
        uri,
        dest,
        resume,
        distdir,
        vars,
        commands,
    })?;
    if let Some(warning) = &planned.file_param_warning {
        eprint!("{warning}");
    }
    let _ = std::io::stdout().flush();
    let out = std::io::stdout()
        .as_fd()
        .try_clone_to_owned()
        .map_err(|e| format!("stdout: {e}"))?;
    let mut child = fetch_process(&planned, distdir, vars.run_as)
        .stderr(std::process::Stdio::from(out))
        .spawn()
        .map_err(|e| format!("failed to spawn {}: {e}", planned.prog))?;
    let status = wait_reporting(&mut child, dest, progress)
        .map_err(|e| format!("failed to spawn {}: {e}", planned.prog))?;
    if !status.success() {
        drop_empty_partial(dest);
        return Err(format!(
            "{} failed to fetch {uri:?} ({status})",
            planned.prog
        ));
    }
    Ok(())
}

/// A quiet fetch failure: the same one-line summary
/// [`download_with_commands`] would return, plus everything the fetch
/// command wrote to stderr (its stdout is discarded).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuietFetchError {
    pub summary: String,
    pub stderr: String,
}

/// Arguments of [`download_with_commands_quiet`].
pub struct DownloadWithCommandsQuietArgs<'a> {
    pub uri: &'a str,
    pub dest: &'a Path,
    pub resume: bool,
    pub distdir: &'a Path,
    pub vars: FetchCommandVars<'a>,
    pub commands: &'a FetchCommands,
    /// Extra arguments appended to the expanded command (e.g. a conditional
    /// `--header=If-Modified-Since: ...`).
    pub extra_args: &'a [String],
    /// Reports the final size of `dest`, after the command exits; `None`
    /// reports nothing.
    pub progress: Option<FetchProgress<'a>>,
}

/// The capturing sibling of [`download_with_commands`]: the same command
/// selection, `${FILE}` check, and substitution, but the child's stdout
/// is dropped and its stderr captured -- never inherited. Returns the
/// captured stderr on success, for callers that read response headers
/// from it (Portage `bintree._populate_remote_repo`'s `Last-Modified`),
/// and a [`QuietFetchError`] carrying it on failure.
pub fn download_with_commands_quiet(
    args: DownloadWithCommandsQuietArgs<'_>,
) -> Result<String, QuietFetchError> {
    let DownloadWithCommandsQuietArgs {
        uri,
        dest,
        resume,
        distdir,
        vars,
        commands,
        extra_args,
        progress,
    } = args;
    let planned = plan_fetch_command(PlanFetchCommandArgs {
        uri,
        dest,
        resume,
        distdir,
        vars,
        commands,
    })
    .map_err(|summary| QuietFetchError {
        summary,
        stderr: String::new(),
    })?;
    let output = fetch_process(&planned, distdir, vars.run_as)
        .args(extra_args)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .output()
        .map_err(|e| QuietFetchError {
            summary: format!("failed to spawn {}: {e}", planned.prog),
            stderr: planned.file_param_warning.clone().unwrap_or_default(),
        })?;
    // `output()` consumes the child and drains both pipes, so polling for the
    // size while it runs would need a reader thread to keep a full stderr pipe
    // from deadlocking the child. These callers only need the final size, so
    // the one call after the wait is enough.
    if let Some(progress) = progress {
        progress(size_of(dest));
    }
    if !output.status.success() {
        drop_empty_partial(dest);
        let mut stderr = planned.file_param_warning.clone().unwrap_or_default();
        stderr.push_str(&String::from_utf8_lossy(&output.stderr));
        return Err(QuietFetchError {
            summary: format!(
                "{} failed to fetch {uri:?} ({})",
                planned.prog, output.status
            ),
            stderr,
        });
    }
    Ok(String::from_utf8_lossy(&output.stderr).into_owned())
}

/// The `make.globals` default transport, for callers with no resolved
/// config: `download_with_commands` over the defaults, no extra
/// variables. Shared by the `portuale` fetch path and the `mrg-director`
/// `Fetcher` seam so the transport is never duplicated per caller.
pub fn download_via_wget(uri: &str, dest: &Path, resume: bool) -> Result<(), String> {
    download_via_wget_with_progress(uri, dest, resume, None)
}

/// [`download_via_wget`] reporting the destination's size while it downloads.
pub fn download_via_wget_with_progress(
    uri: &str,
    dest: &Path,
    resume: bool,
    progress: Option<FetchProgress<'_>>,
) -> Result<(), String> {
    download_via_wget_vars(uri, dest, resume, FetchCommandVars::default(), progress)
}

/// [`download_via_wget_with_progress`] with the variables and the user of the
/// fetch given.
///
/// # Errors
///
/// The command cannot be run or fails.
pub fn download_via_wget_vars(
    uri: &str,
    dest: &Path,
    resume: bool,
    vars: FetchCommandVars<'_>,
    progress: Option<FetchProgress<'_>>,
) -> Result<(), String> {
    let distdir = dest.parent().unwrap_or_else(|| Path::new("."));
    download_with_commands(DownloadWithCommandsArgs {
        uri,
        dest,
        resume,
        distdir,
        vars,
        commands: &FetchCommands::default(),
        progress,
    })
}

/// [`download_via_wget`] with its output captured, for callers that shape the
/// failure themselves; `extra_args` are appended to the wget command
/// line (a binhost index refresh passes `--header=If-Modified-Since: ...`).
pub fn download_via_wget_quiet(
    uri: &str,
    dest: &Path,
    extra_args: &[String],
) -> Result<String, QuietFetchError> {
    download_via_wget_quiet_progress(uri, dest, extra_args, None)
}

/// [`download_via_wget_quiet`] reporting the destination's final size.
pub fn download_via_wget_quiet_progress(
    uri: &str,
    dest: &Path,
    extra_args: &[String],
    progress: Option<FetchProgress<'_>>,
) -> Result<String, QuietFetchError> {
    let distdir = dest.parent().unwrap_or_else(|| Path::new("."));
    download_with_commands_quiet(DownloadWithCommandsQuietArgs {
        uri,
        dest,
        resume: false,
        distdir,
        vars: FetchCommandVars::default(),
        commands: &FetchCommands::default(),
        extra_args,
        progress,
    })
}

/// Every hash name Portage accepts in a `Manifest`
/// (`LLM/evidence/02.941`): the ten `hashfunc_map` keys of
/// `lib/portage/checksum.py` (plus the `size` pseudo-entry, kept in
/// [`DistfileDigests::size`], never requested by name).
pub const MANIFEST_HASH_NAMES: [&str; 10] = [
    "BLAKE2B",
    "BLAKE2S",
    "MD5",
    "RMD160",
    "SHA1",
    "SHA256",
    "SHA3_256",
    "SHA3_512",
    "SHA512",
    "WHIRLPOOL",
];

/// The canonical (uppercase) table entry for `name`, or `None` when
/// Portage would not compute it. Input is uppercased first, so a
/// lowercase entry still matches.
pub fn canonical_manifest_hash(name: &str) -> Option<&'static str> {
    let upper = name.to_ascii_uppercase();
    MANIFEST_HASH_NAMES
        .iter()
        .find(|known| **known == upper)
        .copied()
}

/// One streaming hasher per [`MANIFEST_HASH_NAMES`] entry, so one pass
/// over the bytes feeds every requested hash at once.
pub(crate) enum ManifestHasher {
    Blake2b(blake2::Blake2b512),
    Blake2s(blake2::Blake2s256),
    Md5(md5::Md5),
    Rmd160(ripemd::Ripemd160),
    Sha1(sha1::Sha1),
    Sha256(sha2::Sha256),
    Sha3_256(sha3::Sha3_256),
    Sha3_512(sha3::Sha3_512),
    Sha512(sha2::Sha512),
    Whirlpool(whirlpool::Whirlpool),
}

impl ManifestHasher {
    /// The hasher for a canonical name (`None` outside the table).
    pub(crate) fn new(canonical: &str) -> Option<Self> {
        // `blake2`/`sha2`/`md5`/`ripemd`/`sha3`/`whirlpool` re-export the
        // same `digest::Digest` trait -- one import covers every
        // constructor below.
        use blake2::Digest as _;
        Some(match canonical {
            "BLAKE2B" => Self::Blake2b(blake2::Blake2b512::new()),
            "BLAKE2S" => Self::Blake2s(blake2::Blake2s256::new()),
            "MD5" => Self::Md5(md5::Md5::new()),
            "RMD160" => Self::Rmd160(ripemd::Ripemd160::new()),
            "SHA1" => Self::Sha1(sha1::Sha1::new()),
            "SHA256" => Self::Sha256(sha2::Sha256::new()),
            "SHA3_256" => Self::Sha3_256(sha3::Sha3_256::new()),
            "SHA3_512" => Self::Sha3_512(sha3::Sha3_512::new()),
            "SHA512" => Self::Sha512(sha2::Sha512::new()),
            "WHIRLPOOL" => Self::Whirlpool(whirlpool::Whirlpool::new()),
            _ => return None,
        })
    }

    pub(crate) fn update(&mut self, bytes: &[u8]) {
        use blake2::Digest as _;
        match self {
            Self::Blake2b(h) => h.update(bytes),
            Self::Blake2s(h) => h.update(bytes),
            Self::Md5(h) => h.update(bytes),
            Self::Rmd160(h) => h.update(bytes),
            Self::Sha1(h) => h.update(bytes),
            Self::Sha256(h) => h.update(bytes),
            Self::Sha3_256(h) => h.update(bytes),
            Self::Sha3_512(h) => h.update(bytes),
            Self::Sha512(h) => h.update(bytes),
            Self::Whirlpool(h) => h.update(bytes),
        }
    }

    pub(crate) fn finalize(self) -> String {
        use blake2::Digest as _;
        match self {
            Self::Blake2b(h) => to_hex(&h.finalize()),
            Self::Blake2s(h) => to_hex(&h.finalize()),
            Self::Md5(h) => to_hex(&h.finalize()),
            Self::Rmd160(h) => to_hex(&h.finalize()),
            Self::Sha1(h) => to_hex(&h.finalize()),
            Self::Sha256(h) => to_hex(&h.finalize()),
            Self::Sha3_256(h) => to_hex(&h.finalize()),
            Self::Sha3_512(h) => to_hex(&h.finalize()),
            Self::Sha512(h) => to_hex(&h.finalize()),
            Self::Whirlpool(h) => to_hex(&h.finalize()),
        }
    }
}

/// Hex digest of `bytes` under a canonical table name.
pub(crate) fn digest_hex(canonical: &str, bytes: &[u8]) -> Option<String> {
    let mut hasher = ManifestHasher::new(canonical)?;
    hasher.update(bytes);
    Some(hasher.finalize())
}

/// Checks that `digests` names at least one hash this build can compute.
///
/// A Manifest line with only unknown algorithms would otherwise pass on its
/// size alone. A line with no hashes at all is left to the caller, and a
/// line that mixes a known and an unknown name is usable through the known
/// one.
///
/// # Errors
///
/// [`Error::IncompleteDigests`] naming the unusable algorithms, sorted.
pub fn digests_usable(name: &str, digests: &DistfileDigests) -> Result<(), Error> {
    let usable = |algo: &str| {
        canonical_manifest_hash(algo).is_some_and(|c| ManifestHasher::new(c).is_some())
    };
    if digests.hashes.is_empty() || digests.hashes.keys().any(|a| usable(a)) {
        return Ok(());
    }
    let mut algos: Vec<String> = digests.hashes.keys().cloned().collect();
    algos.sort();
    Err(Error::IncompleteDigests {
        path: name.to_string(),
        algos,
    })
}

/// Portage digest verification: file size first (Portage `_check_distfile`'s
/// cheap pre-check before hashing) plus every entry `digests` carries
/// that names a [`MANIFEST_HASH_NAMES`] hash (see notes). Any other hash
/// name is silently skipped. An empty `digests.hashes` still passes once
/// the size matches (Portage's "size alone is still something" tolerance).
pub fn verify_digests(path: &Path, digests: &DistfileDigests) -> Result<(), Error> {
    let bytes = std::fs::read(path).map_err(|e| Error::Io {
        path: path.display().to_string(),
        source: e,
    })?;
    if bytes.len() as u64 != digests.size {
        return Err(Error::SizeMismatch {
            path: path.display().to_string(),
            expected: digests.size,
            got: bytes.len(),
        });
    }
    digests_usable(&path.display().to_string(), digests)?;
    for (algo, expected) in &digests.hashes {
        let Some(canonical) = canonical_manifest_hash(algo) else {
            continue;
        };
        let Some(actual) = digest_hex(canonical, &bytes) else {
            continue;
        };
        if !actual.eq_ignore_ascii_case(expected) {
            return Err(Error::HashMismatch {
                path: path.display().to_string(),
                algo: algo.to_string(),
                expected: expected.to_string(),
                actual,
            });
        }
    }
    Ok(())
}

/// The streaming sibling of [`verify_digests`]: the same size-first check
/// and the same ten-hash set, but the bytes come from a reader --
/// the gpkg outer-container member stream, so a large member is neither
/// buffered nor copied to scratch. `name` labels the member in errors.
pub fn verify_digests_reader<R: std::io::Read>(
    name: &str,
    mut reader: R,
    digests: &DistfileDigests,
) -> Result<(), Error> {
    let mut wanted: Vec<(String, String, ManifestHasher)> = Vec::new();
    for (algo, expected) in &digests.hashes {
        let Some(canonical) = canonical_manifest_hash(algo) else {
            continue;
        };
        let Some(hasher) = ManifestHasher::new(canonical) else {
            continue;
        };
        wanted.push((algo.clone(), expected.clone(), hasher));
    }
    let mut buffer = [0u8; 64 * 1024];
    let mut size: u64 = 0;
    loop {
        let n = reader.read(&mut buffer).map_err(|source| Error::Io {
            path: name.to_string(),
            source,
        })?;
        if n == 0 {
            break;
        }
        size += n as u64;
        for (_, _, hasher) in &mut wanted {
            hasher.update(&buffer[..n]);
        }
    }
    if size != digests.size {
        return Err(Error::SizeMismatch {
            path: name.to_string(),
            expected: digests.size,
            got: size as usize,
        });
    }
    digests_usable(name, digests)?;
    for (algo, expected, hasher) in wanted {
        let actual = hasher.finalize();
        if !actual.eq_ignore_ascii_case(&expected) {
            return Err(Error::HashMismatch {
                path: name.to_string(),
                algo,
                expected,
                actual,
            });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use portage_util::TempDir;
    use std::fs;

    /// Serialises stub-script creation against every stub spawn across
    /// the parallel test threads (see notes for the `ETXTBSY` story).
    static SPAWN_SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn spawn_guard() -> std::sync::MutexGuard<'static, ()> {
        // Recover from poisoning: a panicking test must not cascade into
        // every other spawn test.
        SPAWN_SERIAL.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn tempdir() -> TempDir {
        // Unique per call across parallel test threads (pid + counter);
        // the timestamp is a run marker only (see notes).
        static COUNTER: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let dir = TempDir::new(&format!("portage_fetch_test_{}_{}", std::process::id(), n));
        fs::create_dir_all(dir.path()).unwrap();
        dir
    }

    /// Oracle: host `portageq envvar FETCHCOMMAND RESUMECOMMAND` (Portage
    /// 3.0.83-r1, User-Agent `Portage (Gentoo, gentoo.org)`, bug 983844).
    #[test]
    fn default_commands_match_make_globals_and_portage_3_0_83() {
        let globals = include_str!("../../../cnf/make.globals");
        for (name, value) in [
            ("FETCHCOMMAND", DEFAULT_FETCHCOMMAND),
            ("RESUMECOMMAND", DEFAULT_RESUMECOMMAND),
        ] {
            let escaped = value
                .replace('\\', "\\\\")
                .replace('"', "\\\"")
                .replace('$', "\\$");
            assert!(
                globals
                    .lines()
                    .any(|l| l == format!("{name}=\"{escaped}\"")),
                "{name} differs from cnf/make.globals"
            );
        }
        assert!(
            DEFAULT_FETCHCOMMAND.contains("-U \"Portage (Gentoo, gentoo.org) distfile-fetch\"")
        );
    }

    #[test]
    fn fetch_commands_select_the_protocol_variant_then_the_plain_name() {
        let mut commands = FetchCommands::default();
        commands
            .fetchcommand_proto
            .insert("HTTP".to_string(), "curl ${URI}".to_string());
        commands.fetchcommand = Some("wget ${FILE}".to_string());
        assert_eq!(
            commands.select("HTTP", false).unwrap(),
            ("FETCHCOMMAND_HTTP".to_string(), "curl ${URI}".to_string())
        );
        assert_eq!(
            commands.select("HTTPS", false).unwrap(),
            ("FETCHCOMMAND".to_string(), "wget ${FILE}".to_string())
        );
        // Resume picks the RESUMECOMMAND family.
        commands
            .resumecommand_proto
            .insert("HTTPS".to_string(), "curl -C - ${URI}".to_string());
        assert_eq!(
            commands.select("HTTPS", true).unwrap(),
            (
                "RESUMECOMMAND_HTTPS".to_string(),
                "curl -C - ${URI}".to_string()
            )
        );
        // A default-constructed family selects the shipped make.globals
        // templates: an absent config key means "default", never "unset".
        let defaults = FetchCommands::default();
        assert_eq!(
            defaults.select("HTTPS", false).unwrap(),
            ("FETCHCOMMAND".to_string(), DEFAULT_FETCHCOMMAND.to_string())
        );
        assert_eq!(
            defaults.select("HTTPS", true).unwrap(),
            (
                "RESUMECOMMAND".to_string(),
                DEFAULT_RESUMECOMMAND.to_string()
            )
        );
        // An unset plain command is Portage's own error, reachable only
        // from a hand-built family.
        let empty = FetchCommands {
            fetchcommand: None,
            resumecommand: None,
            ..FetchCommands::default()
        };
        let err = empty.select("HTTPS", false).unwrap_err();
        assert!(err.contains("FETCHCOMMAND is unset"), "{err}");
    }

    fn vars(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn expand_and_split_substitutes_and_quotes_like_shlex() {
        let argv = expand_and_split(
            "wget -O \"${DISTDIR}/${FILE}\" \"${URI}\" -U 'Mozilla x'",
            &vars(&[
                ("DISTDIR", "/var/cache/distfiles"),
                ("FILE", "foo-1.0.tar.gz"),
                ("URI", "https://example.com/foo-1.0.tar.gz"),
            ]),
        );
        assert_eq!(
            argv,
            vec![
                "wget",
                "-O",
                "/var/cache/distfiles/foo-1.0.tar.gz",
                "https://example.com/foo-1.0.tar.gz",
                "-U",
                "Mozilla x",
            ]
        );
        // The bare `$VAR` form is Portage `varexpand`'s too.
        let argv = expand_and_split(
            "cp $URI ${DISTDIR}/${FILE}",
            &vars(&[
                ("URI", "file:///src/foo"),
                ("DISTDIR", "/d"),
                ("FILE", "foo"),
            ]),
        );
        assert_eq!(argv, vec!["cp", "file:///src/foo", "/d/foo"]);
    }

    /// Oracle: Portage's `FETCHCOMMAND_SSH` expanded with the fetch
    /// variables (see notes for the verbatim vectors).
    #[test]
    fn expand_and_split_matches_portage_varexpand_on_fetchcommand_ssh() {
        let command = r#"bash -c "x=\${2#ssh://} ; host=\${x%%/*} ; port=\${host##*:} ; host=\${host%:*} ; [[ \${host} = \${port} ]] && port= ; exec rsync --rsh=\"ssh \${port:+-p\${port}} \${3}\" -avP \"\${host}:/\${x#*/}\" \"\$1\"" rsync "${DISTDIR}/${FILE}" "${URI}" "${PORTAGE_SSH_OPTS}""#;
        let base = vars(&[
            ("DISTDIR", "/var/cache/distfiles"),
            ("URI", "https://example.org/distfiles/foo-1.0.tar.gz"),
            ("FILE", "foo-1.0.tar.gz"),
            ("DIGESTS", "blake2b:aa sha512:bb"),
        ]);
        let bash_script = r#"x=${2#ssh://} ; host=${x%%/*} ; port=${host##*:} ; host=${host%:*} ; [[ ${host} = ${port} ]] && port= ; exec rsync --rsh="ssh ${port:+-p${port}} ${3}" -avP "${host}:/${x#*/}" "$1""#;
        let mut unset = base.clone();
        assert_eq!(
            expand_and_split(command, &unset),
            vec![
                "bash",
                "-c",
                bash_script,
                "rsync",
                "/var/cache/distfiles/foo-1.0.tar.gz",
                "https://example.org/distfiles/foo-1.0.tar.gz",
                "",
            ]
        );
        unset.insert(
            "PORTAGE_SSH_OPTS".to_string(),
            "-o ServerAliveInterval=5 -o User=portage".to_string(),
        );
        assert_eq!(
            expand_and_split(command, &unset),
            vec![
                "bash",
                "-c",
                bash_script,
                "rsync",
                "/var/cache/distfiles/foo-1.0.tar.gz",
                "https://example.org/distfiles/foo-1.0.tar.gz",
                "-o ServerAliveInterval=5 -o User=portage",
            ]
        );
    }

    /// Portage fetch-time `varexpand` over a command template: unknown
    /// names empty, `\$` literal, `\\` unescaped, single-quote suspension.
    #[test]
    fn expand_and_split_varexpand_unknown_vars_and_escapes_match_portage() {
        assert_eq!(
            expand_and_split("cp $NOSUCH ${ALSO_MISSING} x", &vars(&[("FILE", "f")])),
            vec!["cp", "x"]
        );
        assert_eq!(
            expand_and_split(
                r#"cp "\$FILE" "\${URI}" "\\$FILE""#,
                &vars(&[("FILE", "f"), ("URI", "u")]),
            ),
            vec!["cp", "$FILE", "${URI}", "\\$FILE"]
        );
        assert_eq!(
            expand_and_split("cp '$FILE' x", &vars(&[("FILE", "f")])),
            vec!["cp", "$FILE", "x"]
        );
    }

    #[test]
    fn digests_variable_formats_like_portage_and_skips_size() {
        let mut hashes = HashMap::new();
        hashes.insert("SHA512".to_string(), "bb".to_string());
        hashes.insert("BLAKE2B".to_string(), "aa".to_string());
        let digests = DistfileDigests { size: 11, hashes };
        assert_eq!(digests_variable(&digests), "blake2b:aa sha512:bb");
    }

    /// A stub "fetch command": `cp <uri-path> <dest>`. Spawned directly,
    /// exactly the way a Portage `FETCHCOMMAND` is.
    fn stub_fetch_script(dir: &std::path::Path, name: &str, body: &str) -> std::path::PathBuf {
        // Under the spawn lock: no other test may fork (spawn) while
        // this write-fd is open — see `SPAWN_SERIAL`.
        let _guard = spawn_guard();
        let path = dir.join(name);
        fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        let mut perms = fs::metadata(&path).unwrap().permissions();
        use std::os::unix::fs::PermissionsExt;
        perms.set_mode(0o755);
        fs::set_permissions(&path, perms).unwrap();
        path
    }

    /// Arguments of [`download_serialized`].
    struct DownloadSerializedArgs<'a> {
        uri: &'a str,
        dest: &'a std::path::Path,
        resume: bool,
        distdir: &'a std::path::Path,
        vars: FetchCommandVars<'a>,
        commands: &'a FetchCommands,
        progress: Option<FetchProgress<'a>>,
    }

    /// The only way these tests spawn a stub: [`download_with_commands`]
    /// under the spawn lock (see `SPAWN_SERIAL`).
    fn download_serialized(args: DownloadSerializedArgs<'_>) -> Result<(), String> {
        let DownloadSerializedArgs {
            uri,
            dest,
            resume,
            distdir,
            vars,
            commands,
            progress,
        } = args;
        let _guard = spawn_guard();
        download_with_commands(DownloadWithCommandsArgs {
            uri,
            dest,
            resume,
            distdir,
            vars,
            commands,
            progress,
        })
    }

    #[test]
    fn download_with_commands_runs_a_stub_command_and_refuses_one_without_file() {
        let dir = tempdir();
        let source = dir.join("source.tar.gz");
        fs::write(&source, b"payload").unwrap();
        let dest = dir.join("dest.tar.gz");
        let script = stub_fetch_script(&dir, "fetch.sh", "cp \"${2#file://}\" \"$1\"");
        let mut commands = FetchCommands {
            fetchcommand: Some(format!(
                "{} \"${{DISTDIR}}/${{FILE}}\" \"${{URI}}\"",
                script.display()
            )),
            ..FetchCommands::default()
        };
        let uri = format!("file://{}", source.display());
        download_serialized(DownloadSerializedArgs {
            uri: &uri,
            dest: &dest,
            resume: false,
            distdir: &dir,
            vars: FetchCommandVars::default(),
            commands: &commands,
            progress: None,
        })
        .unwrap();
        assert_eq!(fs::read(&dest).unwrap(), b"payload");

        // A command without ${FILE} is refused with Portage's message and
        // never spawned.
        commands.fetchcommand = Some(format!("{} \"${{URI}}\"", script.display()));
        let err = download_serialized(DownloadSerializedArgs {
            uri: &uri,
            dest: &dest,
            resume: false,
            distdir: &dir,
            vars: FetchCommandVars::default(),
            commands: &commands,
            progress: None,
        })
        .unwrap_err();
        assert!(
            err.contains("does not contain the required ${FILE} parameter"),
            "{err}"
        );

        // The protocol variant wins for a file:// URI.
        commands.fetchcommand_proto.insert(
            "FILE".to_string(),
            format!(
                "{} \"${{DISTDIR}}/${{FILE}}\" \"${{URI}}\"",
                script.display()
            ),
        );
        commands.fetchcommand = Some("false".to_string());
        let dest2 = dir.join("dest2.tar.gz");
        download_serialized(DownloadSerializedArgs {
            uri: &uri,
            dest: &dest2,
            resume: false,
            distdir: &dir,
            vars: FetchCommandVars::default(),
            commands: &commands,
            progress: None,
        })
        .unwrap();
        assert!(dest2.exists());
    }

    /// Portage checks both fetch and resume commands for `${FILE}`
    /// and aborts only when the distfile name differs from the URL
    /// basename (see notes).
    #[test]
    fn download_with_commands_warns_for_both_commands_and_aborts_only_when_renamed() {
        let srcdir = tempdir();
        let dldir = tempdir();
        let source = srcdir.join("source.tar.gz");
        fs::write(&source, b"payload").unwrap();
        let marker = dldir.join("spawned");
        let script = stub_fetch_script(
            &dldir,
            "wget-p.sh",
            // The stub of `wget -P "${DISTDIR}" "${URI}"`: copy the URI's
            // basename into the directory, no ${FILE} anywhere.
            &format!("touch {}\ncp \"${{2#file://}}\" \"$1/\"", marker.display()),
        );
        let uri = format!("file://{}", source.display());
        let no_file = format!("{} \"${{DISTDIR}}\" \"${{URI}}\"", script.display());

        // (a) the distfile name equals the URL basename: the warning is
        // printed to stderr and the command still runs.
        let dest = dldir.join("source.tar.gz");
        let commands = FetchCommands {
            fetchcommand: Some(no_file.clone()),
            ..FetchCommands::default()
        };
        download_serialized(DownloadSerializedArgs {
            uri: &uri,
            dest: &dest,
            resume: false,
            distdir: &dldir,
            vars: FetchCommandVars::default(),
            commands: &commands,
            progress: None,
        })
        .unwrap();
        assert!(marker.is_file(), "the ${{FILE}}-less command ran");
        assert_eq!(fs::read(&dest).unwrap(), b"payload");
        fs::remove_file(&marker).unwrap();

        // (b) a renamed distfile differs from the URL basename: Portage
        // aborts before spawning.
        let renamed = dldir.join("renamed.tar.gz");
        let err = download_serialized(DownloadSerializedArgs {
            uri: &uri,
            dest: &renamed,
            resume: false,
            distdir: &dldir,
            vars: FetchCommandVars::default(),
            commands: &commands,
            progress: None,
        })
        .unwrap_err();
        assert!(
            err.contains("FETCHCOMMAND does not contain the required ${FILE} parameter"),
            "{err}"
        );
        assert!(err.contains("make.conf(5)"), "{err}");
        assert!(!marker.exists(), "no spawn after the abort");
        assert!(!renamed.exists());

        // (c) only RESUMECOMMAND lacks ${FILE}: it is selected and named
        // even though this is a fresh fetch, and it aborts the renamed
        // case.
        let commands = FetchCommands {
            resumecommand: Some(no_file),
            ..FetchCommands::default()
        };
        let err = download_serialized(DownloadSerializedArgs {
            uri: &uri,
            dest: &renamed,
            resume: false,
            distdir: &dldir,
            vars: FetchCommandVars::default(),
            commands: &commands,
            progress: None,
        })
        .unwrap_err();
        assert!(
            err.contains("RESUMECOMMAND does not contain the required ${FILE} parameter"),
            "{err}"
        );
        assert!(!marker.exists(), "no spawn after the abort");
    }

    #[test]
    fn download_with_commands_keeps_a_nonempty_partial_and_drops_an_empty_one() {
        let dir = tempdir();
        let dest = dir.join("dest.tar.gz");
        let script = stub_fetch_script(&dir, "fail.sh", "echo partial > \"$1\"; exit 1");
        let mut commands = FetchCommands {
            fetchcommand: Some(format!(
                "{} \"${{DISTDIR}}/${{FILE}}\" \"${{URI}}\"",
                script.display()
            )),
            ..FetchCommands::default()
        };
        commands.resumecommand = commands.fetchcommand.clone();
        download_serialized(DownloadSerializedArgs {
            uri: "file:///nonexistent",
            dest: &dest,
            resume: false,
            distdir: &dir,
            vars: FetchCommandVars::default(),
            commands: &commands,
            progress: None,
        })
        .unwrap_err();
        assert_eq!(
            fs::read(&dest).unwrap(),
            b"partial\n",
            "a failed fresh fetch keeps the partial for resume"
        );
        download_serialized(DownloadSerializedArgs {
            uri: "file:///nonexistent",
            dest: &dest,
            resume: true,
            distdir: &dir,
            vars: FetchCommandVars::default(),
            commands: &commands,
            progress: None,
        })
        .unwrap_err();
        assert_eq!(
            fs::read(&dest).unwrap(),
            b"partial\n",
            "a failed resume keeps it for the next candidate"
        );
        fs::remove_file(&dest).unwrap();
        let empty = stub_fetch_script(&dir, "empty.sh", ": > \"$1\"; exit 1");
        let commands = FetchCommands {
            fetchcommand: Some(format!(
                "{} \"${{DISTDIR}}/${{FILE}}\" \"${{URI}}\"",
                empty.display()
            )),
            ..FetchCommands::default()
        };
        download_serialized(DownloadSerializedArgs {
            uri: "file:///nonexistent",
            dest: &dest,
            resume: false,
            distdir: &dir,
            vars: FetchCommandVars::default(),
            commands: &commands,
            progress: None,
        })
        .unwrap_err();
        assert!(
            !dest.exists(),
            "an empty file from a failed fetch is dropped"
        );
    }

    /// The stub writes `$DISTDIR/$FILE` in three steps, so the polling thread
    /// sees it grow while the child runs.
    #[test]
    fn progress_follows_the_file_while_the_command_runs() {
        let dir = tempdir();
        let dest = dir.join("slow.tar.gz");
        let script = stub_fetch_script(
            &dir,
            "slow.sh",
            "printf a >> \"$1\"; sleep 0.3; printf b >> \"$1\"; sleep 0.3; \
             printf c >> \"$1\"",
        );
        let commands = FetchCommands {
            fetchcommand: Some(format!(
                "{} \"${{DISTDIR}}/${{FILE}}\" \"${{URI}}\"",
                script.display()
            )),
            ..FetchCommands::default()
        };
        let seen = std::sync::Mutex::new(Vec::new());
        let record = |bytes: u64| seen.lock().unwrap().push(bytes);
        download_serialized(DownloadSerializedArgs {
            uri: "file:///unused",
            dest: &dest,
            resume: false,
            distdir: &dir,
            vars: FetchCommandVars::default(),
            commands: &commands,
            progress: Some(&record),
        })
        .unwrap();
        let sizes = seen.into_inner().unwrap();
        assert!(
            sizes.len() >= 2,
            "the poll must report more than once: {sizes:?}"
        );
        assert!(
            sizes.windows(2).all(|pair| pair[0] <= pair[1]),
            "the reported size must never decrease: {sizes:?}"
        );
        assert_eq!(
            sizes.last(),
            Some(&3),
            "the last call carries the final size: {sizes:?}"
        );
        assert_eq!(fs::read(&dest).unwrap(), b"abc");
    }

    /// Without a callback the wait is a plain `Child::wait`: the same result
    /// and exit status, and the same partial handling.
    #[test]
    fn no_progress_keeps_the_plain_wait() {
        let dir = tempdir();
        let dest = dir.join("dest.tar.gz");
        let fail = stub_fetch_script(&dir, "fail.sh", "echo partial > \"$1\"; exit 1");
        let mut commands = FetchCommands {
            fetchcommand: Some(format!(
                "{} \"${{DISTDIR}}/${{FILE}}\" \"${{URI}}\"",
                fail.display()
            )),
            ..FetchCommands::default()
        };
        commands.resumecommand = commands.fetchcommand.clone();
        let err = download_serialized(DownloadSerializedArgs {
            uri: "file:///nonexistent",
            dest: &dest,
            resume: false,
            distdir: &dir,
            vars: FetchCommandVars::default(),
            commands: &commands,
            progress: None,
        })
        .unwrap_err();
        assert!(err.contains("failed to fetch"), "{err}");
        assert!(err.contains("exit status: 1"), "{err}");
        assert_eq!(
            fs::read(&dest).unwrap(),
            b"partial\n",
            "a failed fresh fetch keeps the partial"
        );

        let source = dir.join("source.tar.gz");
        fs::write(&source, b"payload").unwrap();
        let copy = stub_fetch_script(&dir, "copy.sh", "cp \"${2#file://}\" \"$1\"");
        let commands = FetchCommands {
            fetchcommand: Some(format!(
                "{} \"${{DISTDIR}}/${{FILE}}\" \"${{URI}}\"",
                copy.display()
            )),
            ..FetchCommands::default()
        };
        let uri = format!("file://{}", source.display());
        download_serialized(DownloadSerializedArgs {
            uri: &uri,
            dest: &dest,
            resume: false,
            distdir: &dir,
            vars: FetchCommandVars::default(),
            commands: &commands,
            progress: None,
        })
        .unwrap();
        assert_eq!(fs::read(&dest).unwrap(), b"payload");
    }

    #[test]
    fn parse_manifest_reads_a_real_dist_line_with_both_hashes() {
        let dir = tempdir();
        let manifest = dir.join("Manifest");
        fs::write(
            &manifest,
            "DIST fuse-3.18.2.tar.gz 4933779 BLAKE2B aaaa SHA512 bbbb\n\
             EBUILD fuse-3.18.2.ebuild 123 BLAKE2B cccc SHA512 dddd\n",
        )
        .unwrap();
        let parsed = parse_manifest(&manifest).unwrap();
        assert_eq!(parsed.len(), 1, "EBUILD lines must not be parsed as DIST");
        let entry = &parsed["fuse-3.18.2.tar.gz"];
        assert_eq!(entry.size, 4933779);
        assert_eq!(entry.hashes["BLAKE2B"], "aaaa");
        assert_eq!(entry.hashes["SHA512"], "bbbb");
    }

    #[test]
    fn parse_manifest_is_empty_for_a_missing_file() {
        let dir = tempdir();
        let parsed = parse_manifest(&dir.join("Manifest")).unwrap();
        assert!(parsed.is_empty());
    }

    #[test]
    fn flatten_src_uri_handles_plain_uris_with_no_conditionals() {
        let entries = flatten_src_uri("https://example.com/a-1.0.tar.gz", |_, _| true).unwrap();
        assert_eq!(
            entries,
            vec![SrcUriEntry {
                uri: "https://example.com/a-1.0.tar.gz".to_string(),
                filename: "a-1.0.tar.gz".to_string(),
                override_mirror: false,
                override_fetch: false,
            }]
        );
    }

    #[test]
    fn flatten_src_uri_honors_the_arrow_rename() {
        let entries =
            flatten_src_uri("https://example.com/dl?id=1 -> a-1.0.tar.gz", |_, _| true).unwrap();
        assert_eq!(entries[0].filename, "a-1.0.tar.gz");
        assert_eq!(entries[0].uri, "https://example.com/dl?id=1");
    }

    #[test]
    fn flatten_src_uri_strips_a_mirror_prefix_and_records_both_overrides() {
        let entries =
            flatten_src_uri("mirror+https://example.com/a-1.0.tar.gz", |_, _| true).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].uri, "https://example.com/a-1.0.tar.gz");
        assert_eq!(entries[0].filename, "a-1.0.tar.gz");
        assert!(entries[0].override_mirror);
        assert!(entries[0].override_fetch, "mirror+ implies fetch+");
    }

    #[test]
    fn flatten_src_uri_strips_a_fetch_prefix_and_records_only_override_fetch() {
        let entries = flatten_src_uri(
            "fetch+https://example.com/dl?v=1 -> a-1.0.tar.gz",
            |_, _| true,
        )
        .unwrap();
        assert_eq!(entries[0].uri, "https://example.com/dl?v=1");
        assert_eq!(entries[0].filename, "a-1.0.tar.gz");
        assert!(!entries[0].override_mirror);
        assert!(entries[0].override_fetch);
    }

    #[test]
    fn flatten_src_uri_a_plain_uri_has_neither_override() {
        let entries = flatten_src_uri("https://example.com/a-1.0.tar.gz", |_, _| true).unwrap();
        assert!(!entries[0].override_mirror);
        assert!(!entries[0].override_fetch);
    }

    #[test]
    fn flatten_src_uri_includes_a_positive_conditional_only_when_active() {
        let src = "unconditional-1.0.tar.gz test? ( test-only-1.0.tar.gz )";
        let with_test = flatten_src_uri(src, |negated, flag| !negated && flag == "test").unwrap();
        assert_eq!(with_test.len(), 2);

        let without_test = flatten_src_uri(src, |_, _| false).unwrap();
        assert_eq!(without_test.len(), 1);
        assert_eq!(without_test[0].filename, "unconditional-1.0.tar.gz");
    }

    #[test]
    fn flatten_src_uri_negated_conditional_is_active_when_the_flag_is_unset() {
        // Portuale's always-empty USE set means every `!flag?` group is
        // active -- the common way an optional dependency's SRC_URI still
        // gets fetched by default.
        let is_set = |_flag: &str| false;
        let active = |negated: bool, flag: &str| {
            if negated { !is_set(flag) } else { is_set(flag) }
        };
        let entries = flatten_src_uri("!test? ( a-1.0.tar.gz )", active).unwrap();
        assert_eq!(entries.len(), 1);

        let entries = flatten_src_uri("test? ( a-1.0.tar.gz )", active).unwrap();
        assert_eq!(
            entries.len(),
            0,
            "a positive conditional on an unset flag must not fire"
        );
    }

    #[test]
    fn flatten_src_uri_supports_nested_groups() {
        let src = "outer? ( a-1.0.tar.gz inner? ( b-1.0.tar.gz ) )";
        let all_active = flatten_src_uri(src, |_, _| true).unwrap();
        assert_eq!(all_active.len(), 2);

        let outer_only = flatten_src_uri(src, |_, flag| flag == "outer").unwrap();
        assert_eq!(outer_only.len(), 1);
        assert_eq!(outer_only[0].filename, "a-1.0.tar.gz");
    }

    #[test]
    fn flatten_src_uri_rejects_a_double_bar_any_of_group() {
        // Portage's SRC_URI grammar has no `||` at all (PMS 8.2.6.5):
        // `"||"` is an ordinary URI token, and `"("` with no preceding
        // `"flag?"` is the syntax error.
        let entries = flatten_src_uri("|| ( a-1.0.tar.gz )", |_, _| true);
        assert!(
            entries.is_err(),
            "\"(\" with no preceding \"flag?\" token is a real syntax error"
        );
    }

    #[test]
    fn flatten_src_uri_reports_an_unterminated_group() {
        assert!(flatten_src_uri("test? ( a-1.0.tar.gz", |_, _| true).is_err());
    }

    #[test]
    fn flatten_src_uri_reports_a_dangling_arrow() {
        assert!(flatten_src_uri("https://example.com/a ->", |_, _| true).is_err());
    }

    #[test]
    fn verify_digests_accepts_a_real_matching_file() {
        let dir = tempdir();
        let path = dir.join("hello.txt");
        fs::write(&path, b"hello world").unwrap();
        // Standard BLAKE2b-512 / SHA-512 test vectors for "hello world".
        let mut hashes = HashMap::new();
        hashes.insert(
            "BLAKE2B".to_string(),
            "021ced8799296ceca557832ab941a50b4a11f83478cf141f51f933f653ab9fbcc05a037cddbed06e309bf334942c4e58cdf1a46e237911ccd7fcf9787cbc7fd0".to_string(),
        );
        hashes.insert(
            "SHA512".to_string(),
            "309ecc489c12d6eb4cc40f50c902f2b4d0ed77ee511a7c7a9bcd3ca86d4cd86f989dd35bc5ff499670da34255b45b0cfd830e81f605dcf7dc5542e93ae9cd76f".to_string(),
        );
        let digests = DistfileDigests { size: 11, hashes };
        assert!(verify_digests(&path, &digests).is_ok());
    }

    #[test]
    fn verify_digests_rejects_a_size_mismatch_without_hashing() {
        let dir = tempdir();
        let path = dir.join("hello.txt");
        fs::write(&path, b"hello world").unwrap();
        let digests = DistfileDigests {
            size: 999,
            hashes: HashMap::new(),
        };
        let err = verify_digests(&path, &digests).unwrap_err();
        assert!(err.to_string().contains("size mismatch"), "{err}");
    }

    #[test]
    fn verify_digests_rejects_a_hash_mismatch() {
        let dir = tempdir();
        let path = dir.join("hello.txt");
        fs::write(&path, b"hello world").unwrap();
        let mut hashes = HashMap::new();
        hashes.insert("SHA512".to_string(), "0".repeat(128));
        let digests = DistfileDigests { size: 11, hashes };
        let err = verify_digests(&path, &digests).unwrap_err();
        assert!(err.to_string().contains("SHA512 mismatch"), "{err}");
    }

    #[test]
    fn apply_checksum_filter_matches_portage() {
        let names = || vec!["BLAKE2B".to_string(), "SHA512".to_string()];
        assert_eq!(apply_checksum_filter(names(), None), names());
        assert_eq!(apply_checksum_filter(names(), Some("")), names());
        assert_eq!(apply_checksum_filter(names(), Some("*")), names());
        assert_eq!(
            apply_checksum_filter(names(), Some("-* SHA512")),
            vec!["SHA512".to_string()]
        );
        assert_eq!(
            apply_checksum_filter(names(), Some("* -SHA512")),
            vec!["BLAKE2B".to_string()]
        );
        assert_eq!(
            apply_checksum_filter(names(), Some("sha512")),
            vec!["SHA512".to_string()]
        );
        assert_eq!(
            apply_checksum_filter(vec!["SHA512".to_string()], Some("-* SHA512")),
            vec!["SHA512".to_string()],
            "a lone hash always survives"
        );
    }

    #[test]
    fn filter_distfile_digests_keeps_the_size_and_the_surviving_hash() {
        let mut hashes = HashMap::new();
        hashes.insert("BLAKE2B".to_string(), "bad".to_string());
        hashes.insert("SHA512".to_string(), "good".to_string());
        let digests = DistfileDigests { size: 5000, hashes };
        let filtered = filter_distfile_digests(&digests, Some("-* SHA512"));
        assert_eq!(filtered.size, 5000);
        assert_eq!(filtered.hashes.len(), 1);
        assert_eq!(
            filtered.hashes.get("SHA512").map(String::as_str),
            Some("good")
        );
        assert_eq!(filter_distfile_digests(&digests, None), digests);
        assert_eq!(filter_distfile_digests(&digests, Some("*")), digests);
    }

    #[test]
    fn verify_digests_ignores_an_unrecognized_hash_name_beside_a_known_one() {
        let dir = tempdir();
        let path = dir.join("hello.txt");
        fs::write(&path, b"hello world").unwrap();
        let mut hashes = HashMap::new();
        hashes.insert("FOO256".to_string(), "not-even-hex".to_string());
        hashes.insert(
            "BLAKE2B".to_string(),
            digest_hex("BLAKE2B", b"hello world").unwrap(),
        );
        let digests = DistfileDigests { size: 11, hashes };
        assert!(verify_digests(&path, &digests).is_ok());
        assert!(verify_digests_reader("hello.txt", &b"hello world"[..], &digests).is_ok());
    }

    #[test]
    fn verify_digests_refuses_unknown_algorithms_only() {
        let dir = tempdir();
        let path = dir.join("hello.txt");
        fs::write(&path, b"hello world").unwrap();
        let mut hashes = HashMap::new();
        hashes.insert("NOSUCHHASH".to_string(), "00".to_string());
        let digests = DistfileDigests { size: 11, hashes };
        let err = verify_digests(&path, &digests).unwrap_err();
        assert!(matches!(err, Error::IncompleteDigests { .. }), "{err}");
        assert!(
            err.to_string().ends_with("incomplete digests: NOSUCHHASH"),
            "{err}"
        );
    }

    #[test]
    fn verify_digests_reader_refuses_unknown_algorithms_only() {
        let mut hashes = HashMap::new();
        hashes.insert("NOSUCHHASH".to_string(), "00".to_string());
        let digests = DistfileDigests { size: 11, hashes };
        let err = verify_digests_reader("hello.txt", &b"hello world"[..], &digests).unwrap_err();
        assert!(matches!(err, Error::IncompleteDigests { .. }), "{err}");
    }

    /// Every [`MANIFEST_HASH_NAMES`] entry verifies on both the file and
    /// the streaming paths, and a wrong newly-supported hash fails naming
    /// it. Literals are the `printf 'hello'` outputs of `md5sum`/`sha1sum`/
    /// `sha256sum`/`sha512sum`/`b2sum`, `python3 -c hashlib` (BLAKE2S,
    /// RMD160, SHA3_256, SHA3_512 -- matching `portage.checksum`), and
    /// Portage's own `perform_checksum` (WHIRLPOOL, which host `hashlib`
    /// lacks; `LLM/evidence/02.941`).
    #[test]
    fn verify_digests_checks_every_manifest_hash_name() {
        let all: &[(&str, &str)] = &[
            (
                "BLAKE2B",
                "e4cfa39a3d37be31c59609e807970799caa68a19bfaa15135f165085e01d41a65ba1e1b146aeb6bd0092b49eac214c103ccfa3a365954bbbe52f74a2b3620c94",
            ),
            (
                "BLAKE2S",
                "19213bacc58dee6dbde3ceb9a47cbb330b3d86f8cca8997eb00be456f140ca25",
            ),
            ("MD5", "5d41402abc4b2a76b9719d911017c592"),
            ("RMD160", "108f07b8382412612c048d07d13f814118445acd"),
            ("SHA1", "aaf4c61ddcc5e8a2dabede0f3b482cd9aea9434d"),
            (
                "SHA256",
                "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824",
            ),
            (
                "SHA3_256",
                "3338be694f50c5f338814986cdf0686453a888b84f424d792af4b9202398f392",
            ),
            (
                "SHA3_512",
                "75d527c368f2efe848ecf6b073a36767800805e9eef2b1857d5f984f036eb6df891d75f72d9b154518c1cd58835286d1da9a38deba3de98b5a53e5ed78a84976",
            ),
            (
                "SHA512",
                "9b71d224bd62f3785d96d46ad3ea3d73319bfbc2890caadae2dff72519673ca72323c3d99ba5c11d7c7acc6e14b8c5da0c4663475c2e5c3adef46f73bcdec043",
            ),
            (
                "WHIRLPOOL",
                "0a25f55d7308eca6b9567a7ed3bd1b46327f0f1ffdc804dd8bb5af40e88d78b88df0d002a89e2fdbd5876c523f1b67bc44e9f87047598e7548298ea1c81cfd73",
            ),
        ];
        assert_eq!(all.len(), MANIFEST_HASH_NAMES.len());
        let dir = tempdir();
        let path = dir.join("hello.txt");
        fs::write(&path, b"hello").unwrap();
        let hashes: HashMap<String, String> = all
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        let digests = DistfileDigests { size: 5, hashes };
        assert!(verify_digests(&path, &digests).is_ok());
        assert!(verify_digests_reader("member", &b"hello"[..], &digests).is_ok());
        // Lowercase names still verify (canonicalized, not refused).
        let lower = DistfileDigests {
            size: 5,
            hashes: HashMap::from([("sha256".to_string(), all[5].1.to_string())]),
        };
        assert!(verify_digests(&path, &lower).is_ok());
        assert!(verify_digests_reader("member", &b"hello"[..], &lower).is_ok());
        // A wrong newly-supported hash fails, naming it.
        for (algo, hex_len) in [("RMD160", 40), ("SHA256", 64), ("WHIRLPOOL", 128)] {
            let wrong = DistfileDigests {
                size: 5,
                hashes: HashMap::from([(algo.to_string(), "0".repeat(hex_len))]),
            };
            let err = verify_digests(&path, &wrong).unwrap_err();
            assert!(
                err.to_string().contains(&format!("{algo} mismatch")),
                "{err}"
            );
            let err = verify_digests_reader("member", &b"hello"[..], &wrong).unwrap_err();
            assert!(
                err.to_string()
                    .contains(&format!("member: {algo} mismatch")),
                "{err}"
            );
        }
    }

    #[test]
    fn verify_digests_reader_matches_verify_digests_on_the_same_bytes() {
        // The gpkg outer-container path streams a member through this
        // variant; same "hello world" vectors as the file tests above.
        let mut hashes = HashMap::new();
        hashes.insert(
            "BLAKE2B".to_string(),
            "021ced8799296ceca557832ab941a50b4a11f83478cf141f51f933f653ab9fbcc05a037cddbed06e309bf334942c4e58cdf1a46e237911ccd7fcf9787cbc7fd0".to_string(),
        );
        hashes.insert(
            "SHA512".to_string(),
            "309ecc489c12d6eb4cc40f50c902f2b4d0ed77ee511a7c7a9bcd3ca86d4cd86f989dd35bc5ff499670da34255b45b0cfd830e81f605dcf7dc5542e93ae9cd76f".to_string(),
        );
        let digests = DistfileDigests { size: 11, hashes };
        assert!(verify_digests_reader("member", &b"hello world"[..], &digests).is_ok());
        // A size mismatch is reported before hashing.
        let wrong_size = DistfileDigests {
            size: 999,
            hashes: HashMap::new(),
        };
        let err = verify_digests_reader("member", &b"hello world"[..], &wrong_size).unwrap_err();
        assert!(err.to_string().contains("size mismatch"), "{err}");
        // A hash mismatch names the member and the algorithm.
        let mut hashes = HashMap::new();
        hashes.insert("SHA512".to_string(), "0".repeat(128));
        let digests = DistfileDigests { size: 11, hashes };
        let err = verify_digests_reader("member", &b"hello world"[..], &digests).unwrap_err();
        assert!(err.to_string().contains("member: SHA512 mismatch"), "{err}");
    }

    #[test]
    fn parse_thirdpartymirrors_reads_a_real_grabdict_style_file() {
        let dir = tempdir();
        let path = dir.join("thirdpartymirrors");
        fs::write(
            &path,
            "# a comment line, skipped entirely\n\
             gentoo\thttps://distfiles.gentoo.org/distfiles https://gentoo.osuosl.org/distfiles\n\
             \n\
             gnu https://ftp.gnu.org/gnu/ # trailing comment truncates the rest\n\
             bare-name-no-urls\n",
        )
        .unwrap();
        let mirrors = parse_thirdpartymirrors(&path).unwrap();
        assert_eq!(
            mirrors.get("gentoo").unwrap(),
            &vec![
                "https://distfiles.gentoo.org/distfiles".to_string(),
                "https://gentoo.osuosl.org/distfiles".to_string(),
            ]
        );
        assert_eq!(
            mirrors.get("gnu").unwrap(),
            &vec!["https://ftp.gnu.org/gnu/".to_string()]
        );
        assert!(
            !mirrors.contains_key("bare-name-no-urls"),
            "a name with zero URLs must be skipped, matching real grabdict's own empty=0 default"
        );
    }

    #[test]
    fn parse_thirdpartymirrors_is_empty_for_a_missing_file() {
        let dir = tempdir();
        let mirrors = parse_thirdpartymirrors(&dir.join("does-not-exist")).unwrap();
        assert!(mirrors.is_empty());
    }

    #[test]
    fn resolve_mirror_candidates_expands_every_root_under_the_named_mirror() {
        let mut mirrors = HashMap::new();
        mirrors.insert(
            "gentoo".to_string(),
            vec![
                "https://distfiles.gentoo.org/distfiles".to_string(),
                "https://gentoo.osuosl.org/distfiles/".to_string(),
            ],
        );
        let candidates = resolve_mirror_candidates(
            "mirror://gentoo/app-arch/foo-1.0.tar.gz",
            &HashMap::new(),
            &mirrors,
        );
        assert_eq!(
            candidates,
            vec![
                "https://distfiles.gentoo.org/distfiles/app-arch/foo-1.0.tar.gz".to_string(),
                "https://gentoo.osuosl.org/distfiles/app-arch/foo-1.0.tar.gz".to_string(),
            ]
        );
    }

    #[test]
    fn resolve_mirror_candidates_tries_custommirrors_before_thirdpartymirrors() {
        // Portage "Try user-defined mirrors first".
        let mut custommirrors = HashMap::new();
        custommirrors.insert(
            "gentoo".to_string(),
            vec!["https://my-local-mirror.example/distfiles".to_string()],
        );
        let mut thirdpartymirrors = HashMap::new();
        thirdpartymirrors.insert(
            "gentoo".to_string(),
            vec!["https://distfiles.gentoo.org/distfiles".to_string()],
        );
        let candidates = resolve_mirror_candidates(
            "mirror://gentoo/app-arch/foo-1.0.tar.gz",
            &custommirrors,
            &thirdpartymirrors,
        );
        assert_eq!(
            candidates,
            vec![
                "https://my-local-mirror.example/distfiles/app-arch/foo-1.0.tar.gz".to_string(),
                "https://distfiles.gentoo.org/distfiles/app-arch/foo-1.0.tar.gz".to_string(),
            ]
        );
    }

    #[test]
    fn resolve_mirror_candidates_is_empty_for_an_unknown_mirror_name() {
        let candidates = resolve_mirror_candidates(
            "mirror://unknown/foo.tar.gz",
            &HashMap::new(),
            &HashMap::new(),
        );
        assert!(candidates.is_empty());
    }

    #[test]
    fn unknown_mirror_name_reports_only_an_unknown_named_mirror() {
        let mut custommirrors = HashMap::new();
        custommirrors.insert("mine".to_string(), vec!["https://a".to_string()]);
        let mut thirdpartymirrors = HashMap::new();
        thirdpartymirrors.insert("gentoo".to_string(), vec!["https://b".to_string()]);
        assert_eq!(
            unknown_mirror_name(
                "mirror://unknown/foo.tar.gz",
                &custommirrors,
                &thirdpartymirrors
            ),
            Some("unknown")
        );
        assert_eq!(
            unknown_mirror_name(
                "mirror://mine/foo.tar.gz",
                &custommirrors,
                &thirdpartymirrors
            ),
            None
        );
        assert_eq!(
            unknown_mirror_name(
                "mirror://gentoo/foo.tar.gz",
                &custommirrors,
                &thirdpartymirrors
            ),
            None
        );
        assert_eq!(
            unknown_mirror_name("mirror://gentoo", &custommirrors, &thirdpartymirrors),
            None
        );
        assert_eq!(
            unknown_mirror_name(
                "https://example.com/foo",
                &custommirrors,
                &thirdpartymirrors
            ),
            None
        );
    }

    #[test]
    fn resolve_mirror_candidates_is_empty_for_a_malformed_mirror_uri() {
        let candidates =
            resolve_mirror_candidates("mirror://gentoo", &HashMap::new(), &HashMap::new());
        assert!(candidates.is_empty());
    }

    #[test]
    fn resolve_mirror_candidates_returns_a_non_mirror_uri_unchanged() {
        let candidates = resolve_mirror_candidates(
            "https://example.com/foo.tar.gz",
            &HashMap::new(),
            &HashMap::new(),
        );
        assert_eq!(
            candidates,
            vec!["https://example.com/foo.tar.gz".to_string()]
        );
    }
}
