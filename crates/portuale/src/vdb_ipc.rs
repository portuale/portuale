// The parent pipe (`PORTUALE_VDB_IPC`): installed-package lookups while
// `mrg` holds a redb database read-write.
//
// redb allows one writer process per database file, so the native
// `portuale portageq` that an ebuild phase runs for `has_version` /
// `best_version` cannot open it mid-merge. The parent `mrg` answers over a
// Unix domain socket and exports its path in `PORTUALE_VDB_IPC`.
// Portage: ebuild-ipc (a phase asks the parent emerge over a FIFO).
//
// One connection, one request line, one reply line; fields are separated
// by TAB, and no field may hold a TAB or a newline.
//
// ```text
// match\t<eroot>\t<atom>\t<unevaluated atom or empty>\t<implicit IUSE>\n
//     -> ok\t<version>\n          (the highest matching installed version)
//     -> none\n                   (nothing matches)
// categories\t<eroot>\t<pn>\n
//     -> ok\t<cat> <cat> ...\n    (categories with <pn> installed)
// anything else, or a request the server cannot answer
//     -> err\t<message>\n
// ```
//
// The installed-DB commands add versioned requests: every one starts
// with the tag `v2`, so a server that predates it answers
// `err\tunknown request "v2"`, which tells the client the server is
// too old (the client then reports exit 4 instead of hanging). A reply
// value escapes `%`, TAB, newline, CR, `\x1e` and `\x1f` as `%XX`; TAB
// separates values, and `\x1f` separates the package from its files
// inside one value.
//
// ```text
// v2\tmatches\t<eroot>\t<atom>\n
//     -> ok\t<cpv> ...\n         (empty after the TAB: valid, no match)
// v2\tcontents\t<eroot>\t<cpv>\n
//     -> ok\t<path> ...\n        (absolute paths, sorted)
//     -> none\n                   (no such entry, or no CONTENTS)
// v2\towners\t<eroot>\t<query> ...\n
//     -> ok\t<cpv>\x1f<file> ...\n (one value per claiming package)
// v2\tpreserved\t<eroot>\n
//     -> ok\t<cpv>\x1f<path> ...\n (by cpv, as printed)
// v2\tauxget\t<eroot>\t<cpv>\t<key> ...\n
//     -> ok\t<value> ...\n
//     -> none\n                   (no such entry)
// v2\texpand\t<eroot>\t<atom>\n
//     -> ok\t<atom> ...\n         (the printed expansion, sorted)
// anything else -> err\t<message>\n
// ```
//
// The `owners` queries are absolute install paths or bare basenames,
// already normalised by the caller; the server only does the claim
// lookup. `expand` prints the same expansion the command prints
// (first satisfied `||` branch, blockers dropped).
//
// `<eroot>` must name the ROOT the server serves; the implicit IUSE is sent
// only when the atom has USE dependencies.
//
// `mrg` starts the server (redb, not `--pretend`) before `pretend::run` and
// keeps the returned [`Server`] alive for the whole run. Dropping it stops
// the accept thread and removes the socket and its directory.
//
// The server thread only reads, and each connection is served on its own
// short-lived thread with timeouts, so a stuck client never blocks the
// merge. A read sees the last committed state, never the merge's open write
// transaction nor its pending entry.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// The variable that carries the socket path to the children.
pub(crate) const IPC_VAR: &str = "PORTUALE_VDB_IPC";

/// The largest request line the server reads (the implicit IUSE of a
/// profile is a few KiB).
const MAX_REQUEST: u64 = 1 << 20;
/// The largest reply line the client reads.
const MAX_REPLY: u64 = 1 << 20;
/// Per-connection read/write timeout in the server.
const SERVER_IO_TIMEOUT: Duration = Duration::from_secs(10);
/// Read/write timeout in the client.
const CLIENT_IO_TIMEOUT: Duration = Duration::from_secs(60);
/// Name prefix of the private socket directory.
const DIR_PREFIX: &str = "portuale-vdb-ipc-";
/// `sockaddr_un.sun_path` holds 108 bytes including the NUL.
pub(crate) const MAX_SOCKET_PATH: usize = 107;

/// A running server. Dropping it stops the accept thread and removes the
/// socket and, when the server created it, its directory.
#[derive(Debug)]
pub(crate) struct Server {
    dir: PathBuf,
    socket: PathBuf,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
    /// Whether `dir` belongs to the server (`start_in`) or to the caller
    /// (`start_in_dir`, which only removes the socket).
    remove_dir: bool,
}

impl Server {
    /// Serve the database registered for `root` (`portage_vdb::for_root`)
    /// from a socket under `$TMPDIR`, or under `/tmp` when that path is
    /// too long for a socket address.
    pub(crate) fn start(root: &Path) -> std::io::Result<Server> {
        let tmp = std::env::temp_dir();
        match Server::start_in(&tmp, root) {
            Err(e) if e.kind() == std::io::ErrorKind::InvalidInput && tmp != Path::new("/tmp") => {
                Server::start_in(Path::new("/tmp"), root)
            }
            other => other,
        }
    }

    /// [`Server::start`] with the socket directory under `parent`.
    pub(crate) fn start_in(parent: &Path, root: &Path) -> std::io::Result<Server> {
        sweep_stale(parent);
        let dir = make_private_dir(parent)?;
        let socket = dir.join("s");
        Server::bind(dir, socket, root, true)
    }

    /// Bind `socket` (inside `dir`) and start the accept thread. `remove_dir`
    /// says whether `dir` belongs to the server or to the caller.
    fn bind(
        dir: PathBuf,
        socket: PathBuf,
        root: &Path,
        remove_dir: bool,
    ) -> std::io::Result<Server> {
        if socket.as_os_str().len() > MAX_SOCKET_PATH {
            if remove_dir {
                let _ = std::fs::remove_dir(&dir);
            }
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!(
                    "socket path {} is too long for a Unix socket",
                    socket.display()
                ),
            ));
        }
        let listener = match UnixListener::bind(&socket) {
            Ok(l) => l,
            Err(e) => {
                if remove_dir {
                    let _ = std::fs::remove_dir(&dir);
                }
                return Err(e);
            }
        };
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let stop = stop.clone();
            let root = root.to_path_buf();
            std::thread::Builder::new()
                .name("vdb-ipc".into())
                .spawn(move || accept_loop(&listener, &root, &stop))
        };
        let thread = match thread {
            Ok(t) => t,
            Err(e) => {
                let _ = std::fs::remove_file(&socket);
                if remove_dir {
                    let _ = std::fs::remove_dir(&dir);
                }
                return Err(e);
            }
        };
        cleanup::register(&dir);
        Ok(Server {
            dir,
            socket,
            stop,
            thread: Some(thread),
            remove_dir,
        })
    }

    /// The socket path (the value of `PORTUALE_VDB_IPC`).
    pub(crate) fn socket(&self) -> &Path {
        &self.socket
    }
}

#[cfg(test)]
impl Server {
    /// Bind `<dir>/s` for a caller that already owns the directory. The
    /// directory is made private like `make_private_dir` would, and `Drop`
    /// removes only the socket (the caller keeps the directory).
    fn start_in_dir(dir: &Path, root: &Path) -> std::io::Result<Server> {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
        Server::bind(dir.to_path_buf(), dir.join("s"), root, false)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // Wake the blocking `accept`; it sees the flag and returns.
        if UnixStream::connect(&self.socket).is_ok()
            && let Some(t) = self.thread.take()
        {
            let _ = t.join();
        }
        let _ = std::fs::remove_file(&self.socket);
        if self.remove_dir {
            let _ = std::fs::remove_dir(&self.dir);
        }
        cleanup::unregister(&self.dir);
    }
}

/// `mkdir <parent>/portuale-vdb-ipc-<pid>-<nanos>` with mode 0700 (never
/// an existing directory).
fn make_private_dir(parent: &Path) -> std::io::Result<PathBuf> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let mut last = None;
    for attempt in 0..16u128 {
        let dir = parent.join(format!(
            "{DIR_PREFIX}{}-{}",
            std::process::id(),
            nanos + attempt
        ));
        match std::fs::DirBuilder::new().mode(0o700).create(&dir) {
            Ok(()) => {
                // The umask can only remove bits; make sure of 0700.
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;
                return Ok(dir);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => last = Some(e),
            Err(e) => return Err(e),
        }
    }
    Err(last.unwrap_or_else(|| std::io::Error::other("no free socket directory name")))
}

/// Remove the socket directories of processes that no longer run (a
/// killed `mrg`). Only this user's directories are touched.
fn sweep_stale(parent: &Path) {
    use std::os::unix::fs::MetadataExt;
    let Ok(entries) = std::fs::read_dir(parent) else {
        return;
    };
    // SAFETY: `geteuid` takes no arguments and returns a plain uid.
    let uid = unsafe { libc::geteuid() };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(rest) = name.to_str().and_then(|n| n.strip_prefix(DIR_PREFIX)) else {
            continue;
        };
        let Some(pid) = rest.split('-').next().and_then(|p| p.parse::<u32>().ok()) else {
            continue;
        };
        if pid == std::process::id() || Path::new(&format!("/proc/{pid}")).exists() {
            continue;
        }
        let Ok(meta) = std::fs::symlink_metadata(entry.path()) else {
            continue;
        };
        if meta.is_dir() && meta.uid() == uid {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

fn accept_loop(listener: &UnixListener, root: &Path, stop: &AtomicBool) {
    for stream in listener.incoming() {
        if stop.load(Ordering::SeqCst) {
            return;
        }
        match stream {
            Ok(stream) => {
                let root = root.to_path_buf();
                let spawned = std::thread::Builder::new()
                    .name("vdb-ipc-conn".into())
                    .spawn(move || serve_connection(stream, &root));
                if let Err(e) = spawned {
                    eprintln!("mrg: {IPC_VAR}: cannot start a thread for a query: {e}");
                }
            }
            // EMFILE and friends: do not spin.
            Err(_) => std::thread::sleep(Duration::from_millis(20)),
        }
    }
}

/// Read one request line, write one reply line, close.
fn serve_connection(stream: UnixStream, root: &Path) {
    let _ = stream.set_read_timeout(Some(SERVER_IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(SERVER_IO_TIMEOUT));
    let mut line = Vec::new();
    let reply = match BufReader::new((&stream).take(MAX_REQUEST + 1)).read_until(b'\n', &mut line) {
        Err(e) => format!("err\tcannot read the request: {e}\n"),
        Ok(_) if line.len() as u64 > MAX_REQUEST => {
            format!("err\trequest longer than {MAX_REQUEST} bytes\n")
        }
        Ok(_) if line.last() != Some(&b'\n') => "err\trequest not terminated by a newline\n".into(),
        Ok(_) => match std::str::from_utf8(&line[..line.len() - 1]) {
            Ok(text) => answer(text, root),
            Err(_) => "err\trequest is not UTF-8\n".into(),
        },
    };
    let _ = (&stream).write_all(reply.as_bytes());
}

/// Whether `eroot` names the database this server answers for.
fn check_served_root(eroot: &str, root: &Path) -> Result<(), String> {
    if crate::portageq::same_root(Path::new(eroot), root) {
        Ok(())
    } else {
        Err(format!(
            "this pipe serves the database of {}, not {eroot}",
            root.display()
        ))
    }
}

/// The reply line for one request line (without its newline).
pub(crate) fn answer(request: &str, root: &Path) -> String {
    let fields: Vec<&str> = request.split('\t').collect();
    let result = match fields.as_slice() {
        ["match", eroot, atom, unevaluated, implicit] => {
            check_served_root(eroot, root).and_then(|()| {
                if portage_dep::parse_atom(atom).is_none() {
                    return Err(format!("invalid atom: {atom:?}"));
                }
                let implicit: HashSet<String> =
                    implicit.split_whitespace().map(str::to_string).collect();
                let unevaluated = Some(*unevaluated).filter(|u| !u.is_empty());
                Ok(
                    portage_repo::best_installed_match(root, atom, unevaluated, &|| {
                        implicit.clone()
                    })
                    .map_or_else(|| "none\n".to_string(), |v| format!("ok\t{v}\n")),
                )
            })
        }
        ["categories", eroot, pn] => check_served_root(eroot, root).and_then(|()| {
            if pn.is_empty() {
                return Err("empty package name".into());
            }
            Ok(format!(
                "ok\t{}\n",
                crate::portageq::installed_categories_of(root, pn).join(" ")
            ))
        }),
        ["v2", op, rest @ ..] => answer_v2(op, rest, root),
        ["v2"] => Err("v2: wrong number of fields (1)".into()),
        [cmd @ ("match" | "categories"), ..] => {
            Err(format!("{cmd}: wrong number of fields ({})", fields.len()))
        }
        [cmd, ..] => Err(format!("unknown request {cmd:?}")),
        [] => Err("empty request".into()),
    };
    result.unwrap_or_else(|e| format!("err\t{}\n", e.replace(['\t', '\n'], " ")))
}

// ---------------------------------------------------------------------
// The `v2` requests (read-only installed-DB lookups)
// ---------------------------------------------------------------------

/// The tag heading every request added for the installed-DB commands.
/// A server that predates it answers `unknown request "v2"`, which
/// [`is_old_server_error`] recognises.
//
// The client surface below is wired by the follow-up client slice;
// until then it is only used by the loopback tests, hence the allows.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) const PROTO_V2: &str = "v2";

/// Escape a reply value so TAB never appears in it (`%XX` for `%`,
/// TAB, newline, CR, `\x1e` and `\x1f`; everything else byte-identical).
fn esc(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            '%' => out.push_str("%25"),
            '\t' => out.push_str("%09"),
            '\n' => out.push_str("%0A"),
            '\r' => out.push_str("%0D"),
            '\u{1e}' => out.push_str("%1E"),
            '\u{1f}' => out.push_str("%1F"),
            _ => out.push(c),
        }
    }
    out
}

/// Undo [`esc`]; `Err` on a truncated or non-hex `%` escape.
#[cfg_attr(not(test), allow(dead_code))]
fn unesc(value: &str) -> Result<String, String> {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = bytes
                .get(i + 1..i + 3)
                .and_then(|h| std::str::from_utf8(h).ok())
                .and_then(|h| u8::from_str_radix(h, 16).ok())
                .ok_or_else(|| format!("bad escape in {value:?}"))?;
            out.push(hex);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|_| format!("decoded reply is not UTF-8: {value:?}"))
}

/// An `ok` reply line from already-escaped values. The TAB is always
/// present, even with no values, so the client never sees a bare `ok`.
fn ok_line(values: impl Iterator<Item = String>) -> String {
    let mut line = String::from("ok\t");
    for (i, value) in values.enumerate() {
        if i > 0 {
            line.push('\t');
        }
        line.push_str(&value);
    }
    line.push('\n');
    line
}

/// One `ok` value for a claiming package: the package, `\x1f`, then
/// its files (already escaped).
fn group_value(cpv: &str, files: impl Iterator<Item = String>) -> String {
    let mut value = esc(cpv);
    for file in files {
        value.push('\u{1f}');
        value.push_str(&file);
    }
    value
}

/// The reply line for one `v2` request (`op` is the word after the tag,
/// `rest` the remaining fields).
fn answer_v2(op: &str, rest: &[&str], root: &Path) -> Result<String, String> {
    match (op, rest) {
        ("matches", [eroot, atom]) => check_served_root(eroot, root).and_then(|()| {
            portage_repo::installed_matches(Path::new(eroot), atom)
                .map(|list| ok_line(list.iter().map(|cpv| esc(cpv))))
                .ok_or_else(|| format!("invalid atom: {atom:?}"))
        }),
        ("contents", [eroot, cpv]) => check_served_root(eroot, root).and_then(|()| {
            let Some((category, pf)) = cpv.split_once('/') else {
                return Ok("none\n".into());
            };
            let key = portage_vdb::EntryKey::new(category, pf);
            let db = portage_vdb::for_root(Path::new(eroot));
            let present = db.has_entry(&key).map_err(|e| e.to_string())?;
            let bytes = db.read_file(&key, "CONTENTS").map_err(|e| e.to_string())?;
            let Some(bytes) = bytes.filter(|_| present) else {
                return Ok("none\n".into());
            };
            let text = String::from_utf8_lossy(&bytes);
            let prefix = eroot.trim_end_matches('/');
            let mut files: Vec<String> = portage_vdb::paths(&text)
                .map(|(_, path)| format!("{prefix}{path}"))
                .collect();
            files.sort();
            Ok(ok_line(files.iter().map(|f| esc(f))))
        }),
        ("owners", [eroot, queries @ ..]) if !queries.is_empty() => check_served_root(eroot, root)
            .and_then(|()| {
                let prefix = eroot.trim_end_matches('/');
                let db = portage_vdb::for_root(Path::new(eroot));
                let mut found: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
                for query in queries {
                    if !query.contains('/') {
                        continue;
                    }
                    let rel = query
                        .strip_prefix(prefix)
                        .ok_or_else(|| format!("file paths must begin with <eroot>: {query:?}"))?;
                    let spelled = portage_vdb::spellings(rel, Path::new(eroot));
                    let wanted: Vec<&[u8]> = spelled.iter().map(String::as_bytes).collect();
                    for (path, key) in db.owners(&wanted).map_err(|e| e.to_string())? {
                        found
                            .entry(format!("{}/{}", key.category, key.pf))
                            .or_default()
                            .insert(format!("{prefix}{}", String::from_utf8_lossy(&path)));
                    }
                }
                if queries.iter().any(|q| !q.contains('/'))
                    && let Ok(all) = db.read_file_all("CONTENTS")
                {
                    for (key, bytes) in &all {
                        let Some(bytes) = bytes else { continue };
                        let text = String::from_utf8_lossy(bytes);
                        for (_, path) in portage_vdb::paths(&text) {
                            let base = path.rsplit('/').next().unwrap_or(path);
                            if queries.contains(&base) {
                                found
                                    .entry(format!("{}/{}", key.category, key.pf))
                                    .or_default()
                                    .insert(format!("{prefix}{path}"));
                            }
                        }
                    }
                }
                Ok(ok_line(found.iter().map(|(cpv, files)| {
                    group_value(cpv, files.iter().map(|f| esc(f)))
                })))
            }),
        ("preserved", [eroot]) => check_served_root(eroot, root).and_then(|()| {
            let libs = portage_vdb::for_root(Path::new(eroot))
                .preserved_libs()
                .map_err(|e| e.to_string())?;
            let mut entries: Vec<_> = libs.entries.values().collect();
            entries.sort_by(|a, b| a.cpv.cmp(&b.cpv));
            Ok(ok_line(entries.iter().map(|e| {
                group_value(&e.cpv, e.paths.iter().map(|p| esc(p)))
            })))
        }),
        ("auxget", [eroot, cpv, keys @ ..]) if !keys.is_empty() => check_served_root(eroot, root)
            .and_then(|()| {
                let Some((category, pf)) = cpv.split_once('/') else {
                    return Ok("none\n".into());
                };
                let key = portage_vdb::EntryKey::new(category, pf);
                let db = portage_vdb::for_root(Path::new(eroot));
                if !db.has_entry(&key).map_err(|e| e.to_string())? {
                    return Ok("none\n".into());
                }
                let mut values = Vec::with_capacity(keys.len());
                for k in keys {
                    values.push(
                        db.aux_get(&key, k)
                            .map_err(|e| e.to_string())?
                            .unwrap_or_default(),
                    );
                }
                Ok(ok_line(values.iter().map(|v| esc(v))))
            }),
        ("expand", [eroot, atom]) => check_served_root(eroot, root).and_then(|()| {
            portage_dep::parse_atom(atom).ok_or_else(|| format!("invalid atom: {atom:?}"))?;
            let mut out = BTreeSet::new();
            expand_virtual_atom(Path::new(eroot), atom, &mut HashSet::new(), &mut out);
            Ok(ok_line(
                out.iter().filter(|a| !a.starts_with('!')).map(|a| esc(a)),
            ))
        }),
        (op, rest) => {
            const KNOWN: &[&str] = &[
                "matches",
                "contents",
                "owners",
                "preserved",
                "auxget",
                "expand",
            ];
            if KNOWN.contains(&op) {
                Err(format!(
                    "v2 {op}: wrong number of fields ({})",
                    rest.len() + 2
                ))
            } else {
                Err(format!("unknown request \"v2 {op}\""))
            }
        }
    }
}

/// One element of a dependency string (as the `expand_virtual` command
/// parses it: atoms, `( ... )` groups and `|| ( ... )` choices).
enum ExpandDep {
    Atom(String),
    AnyOf(Vec<ExpandDep>),
    All(Vec<ExpandDep>),
}

/// Parse reduced dependency tokens; kept in sync with the
/// `expand_virtual` command's own parser (a `||` takes the first
/// satisfied branch, else the first; blockers never print).
fn expand_parse_deps(tokens: &[String], pos: &mut usize) -> Vec<ExpandDep> {
    let mut out = Vec::new();
    while let Some(t) = tokens.get(*pos) {
        *pos += 1;
        match t.as_str() {
            ")" => break,
            "(" => out.push(ExpandDep::All(expand_parse_deps(tokens, pos))),
            "||" => {
                *pos += 1; // the "("
                out.push(ExpandDep::AnyOf(expand_parse_deps(tokens, pos)));
            }
            atom => out.push(ExpandDep::Atom(atom.to_string())),
        }
    }
    out
}

/// Whether every non-blocker atom of `d` has an installed match.
fn expand_satisfied(root: &Path, d: &ExpandDep) -> bool {
    match d {
        ExpandDep::Atom(a) => {
            a.starts_with('!')
                || portage_repo::installed_matches(root, a).is_some_and(|l| !l.is_empty())
        }
        ExpandDep::All(v) => v.iter().all(|d| expand_satisfied(root, d)),
        ExpandDep::AnyOf(v) => v.iter().any(|d| expand_satisfied(root, d)),
    }
}

/// Collect the atoms `deps` selects: all of a group, and of a `||` the
/// first satisfied branch (else the first).
fn expand_pick(root: &Path, deps: &[ExpandDep], out: &mut Vec<String>) {
    for d in deps {
        match d {
            ExpandDep::Atom(a) => out.push(a.clone()),
            ExpandDep::All(v) => expand_pick(root, v, out),
            ExpandDep::AnyOf(v) => {
                let branch = v
                    .iter()
                    .find(|b| expand_satisfied(root, b))
                    .or_else(|| v.first());
                if let Some(b) = branch {
                    expand_pick(root, std::slice::from_ref(b), out);
                }
            }
        }
    }
}

/// Expand one virtual atom through its installed `RDEPEND`,
/// recursively. An unsatisfied or non-virtual atom is yielded as is.
fn expand_virtual_atom(
    root: &Path,
    atom: &str,
    seen: &mut HashSet<String>,
    out: &mut BTreeSet<String>,
) {
    let parsed = portage_dep::parse_atom(atom);
    let is_virtual = parsed
        .as_ref()
        .is_some_and(|a| a.category == "virtual" && a.blocker == portage_dep::Blocker::None);
    if !is_virtual {
        out.insert(atom.to_string());
        return;
    }
    let Some(cpv) = portage_repo::installed_matches(root, atom).and_then(|l| l.into_iter().last())
    else {
        out.insert(atom.to_string());
        return;
    };
    if !cpv.starts_with("virtual/") {
        out.insert(atom.to_string());
        return;
    }
    if !seen.insert(cpv.clone()) {
        return;
    }
    let db = portage_vdb::for_root(root);
    let (category, pf) = cpv.split_once('/').unwrap_or_default();
    let key = portage_vdb::EntryKey::new(category, pf);
    let aux = |f: &str| db.aux_get(&key, f).ok().flatten().unwrap_or_default();
    let (rdepend, use_str) = (aux("RDEPEND"), aux("USE"));
    let uses: HashSet<String> = use_str.split_whitespace().map(String::from).collect();
    let tokens: Vec<String> = rdepend.split_whitespace().map(String::from).collect();
    let Ok(reduced) = portage_use_reduce::use_reduce_structured(
        &tokens,
        &uses,
        portage_use_reduce::MatchMode::Normal,
    ) else {
        out.insert(atom.to_string());
        return;
    };
    let mut atoms = Vec::new();
    expand_pick(root, &expand_parse_deps(&reduced, &mut 0), &mut atoms);
    for a in atoms {
        expand_virtual_atom(root, &a, seen, out);
    }
}

// ---------------------------------------------------------------------
// Client
// ---------------------------------------------------------------------

/// A non-error reply.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Reply {
    Ok(String),
    None,
}

/// Send one request and read its reply. Every failure (cannot connect,
/// timeout, `err` reply, malformed reply) is an `Err` naming the cause.
pub(crate) fn request(socket: &Path, fields: &[&str]) -> Result<Reply, String> {
    if fields.iter().any(|f| f.contains(['\t', '\n'])) {
        return Err("a query field holds a TAB or a newline".into());
    }
    let mut stream = UnixStream::connect(socket).map_err(|e| {
        format!(
            "cannot reach the parent mrg over {IPC_VAR}={}: {e}",
            socket.display()
        )
    })?;
    let _ = stream.set_read_timeout(Some(CLIENT_IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(CLIENT_IO_TIMEOUT));
    let io = |e: std::io::Error| format!("query over {IPC_VAR}={} failed: {e}", socket.display());
    stream
        .write_all(format!("{}\n", fields.join("\t")).as_bytes())
        .map_err(io)?;
    let _ = stream.shutdown(std::net::Shutdown::Write);
    let mut line = Vec::new();
    BufReader::new((&stream).take(MAX_REPLY))
        .read_until(b'\n', &mut line)
        .map_err(io)?;
    let Some(text) = line
        .strip_suffix(b"\n")
        .and_then(|l| std::str::from_utf8(l).ok())
    else {
        return Err(format!(
            "malformed or truncated reply over {IPC_VAR}={}",
            socket.display()
        ));
    };
    if text == "none" {
        Ok(Reply::None)
    } else if let Some(v) = text.strip_prefix("ok\t") {
        Ok(Reply::Ok(v.to_string()))
    } else if let Some(msg) = text.strip_prefix("err\t") {
        Err(format!("the parent mrg refused the query: {msg}"))
    } else {
        Err(format!(
            "malformed reply over {IPC_VAR}={}: {text:?}",
            socket.display()
        ))
    }
}

/// `best_installed_match` in the parent. `implicit_iuse` is only called
/// when the atom (or its unevaluated original) has USE dependencies.
pub(crate) fn query_match(
    socket: &Path,
    eroot: &Path,
    atom: &str,
    unevaluated: Option<&str>,
    implicit_iuse: &dyn Fn() -> HashSet<String>,
) -> Result<Option<String>, String> {
    let has_use_deps = std::iter::once(atom)
        .chain(unevaluated)
        .filter_map(portage_dep::parse_atom)
        .any(|a| a.use_deps.is_some_and(|d| !d.is_empty()));
    let implicit = if has_use_deps {
        let mut flags: Vec<String> = implicit_iuse().into_iter().collect();
        flags.sort();
        flags.join(" ")
    } else {
        String::new()
    };
    let eroot = eroot.to_string_lossy();
    match request(
        socket,
        &["match", &eroot, atom, unevaluated.unwrap_or(""), &implicit],
    )? {
        Reply::Ok(v) if !v.is_empty() => Ok(Some(v)),
        Reply::Ok(_) => Err(format!(
            "malformed reply over {IPC_VAR}={}: empty version",
            socket.display()
        )),
        Reply::None => Ok(None),
    }
}

/// `installed_categories_of` in the parent.
pub(crate) fn query_categories(
    socket: &Path,
    eroot: &Path,
    pn: &str,
) -> Result<Vec<String>, String> {
    let eroot = eroot.to_string_lossy();
    match request(socket, &["categories", &eroot, pn])? {
        Reply::Ok(v) => Ok(v.split_whitespace().map(str::to_string).collect()),
        Reply::None => Err(format!(
            "malformed reply over {IPC_VAR}={}: none",
            socket.display()
        )),
    }
}

/// Whether a query failure only says the server predates the `v2` tag:
/// its `unknown request "v2"` reply. The caller falls back to exit 4
/// (never hangs: the refusal already arrived).
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn is_old_server_error(e: &str) -> bool {
    e.contains("unknown request \"v2\"")
}

/// The payload values of an `ok` reply, unescaped. `none` is a caller
/// error here (only the option queries use it, through [`request`]).
#[cfg_attr(not(test), allow(dead_code))]
fn request_values(socket: &Path, fields: &[&str]) -> Result<Vec<String>, String> {
    match request(socket, fields)? {
        Reply::Ok(v) if v.is_empty() => Ok(Vec::new()),
        Reply::Ok(v) => v.split('\t').map(unesc).collect(),
        Reply::None => Err(format!(
            "malformed reply over {IPC_VAR}={}: none",
            socket.display()
        )),
    }
}

/// One `ok` value of a claiming package: the package, `\x1f`, then its
/// claimed files.
#[cfg_attr(not(test), allow(dead_code))]
fn split_group(value: &str) -> Result<(String, Vec<String>), String> {
    let mut parts = value.split('\u{1f}');
    let cpv = parts
        .next()
        .filter(|cpv| !cpv.is_empty())
        .ok_or_else(|| format!("malformed group: {value:?}"))?;
    let mut files = Vec::new();
    for file in parts {
        files.push(unesc(file)?);
    }
    Ok((unesc(cpv)?, files))
}

/// The payload groups of an `ok` reply (`owners`, `preserved`).
#[cfg_attr(not(test), allow(dead_code))]
fn request_groups(socket: &Path, fields: &[&str]) -> Result<Vec<(String, Vec<String>)>, String> {
    match request(socket, fields)? {
        Reply::Ok(v) if v.is_empty() => Ok(Vec::new()),
        Reply::Ok(v) => v.split('\t').map(split_group).collect(),
        Reply::None => Err(format!(
            "malformed reply over {IPC_VAR}={}: none",
            socket.display()
        )),
    }
}

/// Every installed `cat/pf` matching `atom` (empty when none matches).
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn query_matches(
    socket: &Path,
    eroot: &Path,
    atom: &str,
) -> Result<Vec<String>, String> {
    let eroot = eroot.to_string_lossy();
    request_values(socket, &[PROTO_V2, "matches", &eroot, atom])
}

/// The sorted absolute paths of an entry's CONTENTS, `None` without
/// the entry or its CONTENTS.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn query_contents(
    socket: &Path,
    eroot: &Path,
    cpv: &str,
) -> Result<Option<Vec<String>>, String> {
    let eroot = eroot.to_string_lossy();
    match request(socket, &[PROTO_V2, "contents", &eroot, cpv])? {
        Reply::Ok(v) if v.is_empty() => Ok(Some(Vec::new())),
        Reply::Ok(v) => v.split('\t').map(unesc).collect::<Result<_, _>>().map(Some),
        Reply::None => Ok(None),
    }
}

/// `(cpv, claimed files)` claiming any of `queries`: absolute install
/// paths or bare basenames, already normalised (the argument rules stay
/// with the caller). Empty when nothing claims them.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn query_owners(
    socket: &Path,
    eroot: &Path,
    queries: &[&str],
) -> Result<Vec<(String, Vec<String>)>, String> {
    let eroot = eroot.to_string_lossy();
    let mut fields = vec![PROTO_V2, "owners", &eroot];
    fields.extend(queries);
    request_groups(socket, &fields)
}

/// `(cpv, paths)` of the preserved-libs registry, by cpv.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn query_preserved_libs(
    socket: &Path,
    eroot: &Path,
) -> Result<Vec<(String, Vec<String>)>, String> {
    let eroot = eroot.to_string_lossy();
    request_groups(socket, &[PROTO_V2, "preserved", &eroot])
}

/// The `keys` values of an entry, `None` without the entry.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn query_aux_get(
    socket: &Path,
    eroot: &Path,
    cpv: &str,
    keys: &[&str],
) -> Result<Option<Vec<String>>, String> {
    let eroot = eroot.to_string_lossy();
    let mut fields = vec![PROTO_V2, "auxget", &eroot, cpv];
    fields.extend(keys);
    match request(socket, &fields)? {
        // One value per key, so an empty payload is one empty value.
        Reply::Ok(v) => v.split('\t').map(unesc).collect::<Result<_, _>>().map(Some),
        Reply::None => Ok(None),
    }
}

/// The printed `expand_virtual` expansion of `atom`, sorted.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn query_expand_virtual(
    socket: &Path,
    eroot: &Path,
    atom: &str,
) -> Result<Vec<String>, String> {
    let eroot = eroot.to_string_lossy();
    request_values(socket, &[PROTO_V2, "expand", &eroot, atom])
}

// ---------------------------------------------------------------------
// Cleanup on panic (release builds abort, so `Drop` never runs)
// ---------------------------------------------------------------------

mod cleanup {
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;

    static LIVE: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

    pub(super) fn register(dir: &Path) {
        if let Ok(mut live) = LIVE.lock() {
            live.push(dir.to_path_buf());
        }
        install_hook();
    }

    pub(super) fn unregister(dir: &Path) {
        if let Ok(mut live) = LIVE.lock() {
            live.retain(|d| d != dir);
        }
    }

    /// Unit tests unwind (and run servers in parallel threads, where one
    /// test's expected panic must not remove another's socket): there
    /// `Drop` is enough, so no hook.
    #[cfg(not(test))]
    fn install_hook() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            let previous = std::panic::take_hook();
            std::panic::set_hook(Box::new(move |info| {
                if let Ok(live) = LIVE.try_lock() {
                    for dir in live.iter() {
                        let _ = std::fs::remove_dir_all(dir);
                    }
                }
                previous(info);
            }));
        });
    }

    #[cfg(test)]
    fn install_hook() {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "vdb-redb")]
    fn fixtures() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures")
            .canonicalize()
            .unwrap()
    }

    /// Send raw bytes and read the raw reply.
    #[cfg(feature = "vdb-redb")]
    fn raw(socket: &Path, bytes: &[u8]) -> String {
        let mut s = UnixStream::connect(socket).unwrap();
        s.write_all(bytes).unwrap();
        let _ = s.shutdown(std::net::Shutdown::Write);
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        out
    }

    /// The server answers like the direct lookup on a redb copy, and
    /// survives garbage requests.
    #[cfg(feature = "vdb-redb")]
    #[test]
    fn server_answers_like_the_direct_match_and_survives_garbage() {
        let fx = fixtures();
        let tmp = portage_util::TempDir::new("vdb_ipc");
        let root = tmp.join("root");
        std::fs::create_dir_all(&root).unwrap();
        let db = std::sync::Arc::new(portage_vdb::RedbDb::open(tmp.join("vdb.redb")).unwrap());
        portage_vdb::copy_all(&portage_vdb::FilesDb::new(&fx), db.as_ref(), false).unwrap();
        portage_vdb::register(&root, db.clone());
        // Held read-write by this process, as under mrg.
        assert!(matches!(
            portage_vdb::RedbDb::open_readonly(tmp.join("vdb.redb")),
            Err(portage_vdb::Error::Busy { .. })
        ));

        let server = Server::start_in_dir(&tmp, &root).unwrap();
        let socket = server.socket().to_path_buf();
        let dir = socket.parent().unwrap().to_path_buf();
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
            0o700
        );

        // `root` has no files VDB at all: a hit can only come from redb.
        assert!(!root.join("var/db/pkg").exists());
        let implicit = || HashSet::new();
        let cases: &[(&str, Option<&str>)] = &[
            ("dev-libs/keeper", None),
            ("dev-libs/nonexistent", None),
            (">=dev-libs/dualslotpkg-1.5", None),
            (">dev-libs/dualslotpkg-2.0", None),
            ("=dev-libs/unmergepkg-1.0", None),
            ("~dev-libs/unmergepkg-2.0", None),
            ("=dev-libs/unmergepkg-1*", None),
            ("dev-libs/dualslotpkg:1", None),
            ("dev-libs/dualslotpkg:3", None),
            ("dev-libs/r25lib:0/1", None),
            ("dev-libs/r25lib:0/2", None),
            ("dev-libs/newrepopkg::oldrepo", None),
            ("dev-libs/newrepopkg::testrepo", None),
            ("dev-libs/infoinstpkg[alpha]", None),
            ("dev-libs/infoinstpkg[beta]", None),
            ("dev-libs/infoinstpkg[-beta]", None),
            ("dev-libs/infoinstpkg[nosuchflag]", None),
            ("dev-libs/infoinstpkg[nosuchflag(+)]", None),
            // `[beta?]` evaluated with USE="" (the child's job), and the
            // unevaluated original sent along.
            ("dev-libs/infoinstpkg", Some("dev-libs/infoinstpkg[beta?]")),
            (
                "dev-libs/infoinstpkg",
                Some("dev-libs/infoinstpkg[nosuchflag?]"),
            ),
            ("dev-libs/unmergepkg", None),
            ("<dev-libs/unmergepkg-2", None),
            ("dev-libs/blk0y", None),
        ];
        let mut hits = 0;
        for (atom, unevaluated) in cases {
            let direct = portage_repo::best_installed_match(&root, atom, *unevaluated, &implicit);
            let piped = query_match(&socket, &root, atom, *unevaluated, &implicit).unwrap();
            assert_eq!(piped, direct, "{atom} {unevaluated:?}");
            hits += usize::from(direct.is_some());
        }
        assert!(hits > 10, "the redb copy answers (hits: {hits})");
        assert_eq!(
            query_match(&socket, &root, "dev-libs/unmergepkg", None, &implicit).unwrap(),
            Some("2.0".into())
        );
        assert_eq!(
            query_match(&socket, &root, "dev-libs/nonexistent", None, &implicit).unwrap(),
            None
        );
        // dep_expand's lookup.
        assert_eq!(
            query_categories(&socket, &root, "keeper").unwrap(),
            crate::portageq::installed_categories_of(&root, "keeper")
        );
        assert_eq!(
            query_categories(&socket, &root, "keeper").unwrap(),
            ["dev-libs"]
        );
        assert!(
            query_categories(&socket, &root, "no-such-pn")
                .unwrap()
                .is_empty()
        );
        // Another spelling of the root is the same root; another root is
        // refused.
        assert!(query_match(&socket, &root.join("."), "dev-libs/keeper", None, &implicit).is_ok());
        let e = query_match(&socket, &fx, "dev-libs/keeper", None, &implicit).unwrap_err();
        assert!(e.contains("this pipe serves"), "{e}");

        // (d) Garbage: an `err` reply each time, and the server still
        // answers afterwards.
        for bad in [
            &b"hello\n"[..],
            b"match\tonly-two\n",
            b"match\t/x\tnot an atom\t\t\n",
            b"\xff\xfe\n",
            b"match\t/\tdev-libs/keeper\t\t",
            b"\n",
        ] {
            let reply = raw(&socket, bad);
            assert!(reply.starts_with("err\t"), "{bad:?}: {reply:?}");
            assert!(reply.ends_with('\n'), "{bad:?}: {reply:?}");
        }
        let reply = raw(
            &socket,
            format!("match\t{}\tdev-libs/[[[\t\t\n", root.display()).as_bytes(),
        );
        assert!(reply.starts_with("err\tinvalid atom"), "{reply:?}");
        // Over-long request: refused once the bound is crossed. (Exactly
        // one byte over, so the server has read everything the client
        // sent: closing with unread input would reset the connection
        // before the client reads the reply.)
        let long = vec![b'a'; MAX_REQUEST as usize + 1];
        let reply = raw(&socket, &long);
        assert!(reply.starts_with("err\trequest longer"), "{reply:?}");
        // A client that connects and says nothing does not stop others.
        let idle = UnixStream::connect(&socket).unwrap();
        assert_eq!(
            query_match(&socket, &root, "dev-libs/keeper", None, &implicit).unwrap(),
            Some("1.0".into())
        );
        drop(idle);
        // The client refuses fields that would break the framing.
        assert!(request(&socket, &["match", "a\tb"]).is_err());

        // (c) Cleanup: the socket goes, the caller's directory stays (the
        // `TempDir` guard removes it).
        drop(server);
        assert!(!socket.exists());
        assert!(dir.exists());
        let e = query_match(&socket, &root, "dev-libs/keeper", None, &implicit).unwrap_err();
        assert!(e.contains("cannot reach the parent mrg"), "{e}");
        portage_vdb::register(&root, std::sync::Arc::new(portage_vdb::FilesDb::new(&root)));
    }

    /// The `v2` requests answer exactly as the direct lookups do while
    /// this process holds the redb file read-write (as `mrg` does): the
    /// six installed-DB queries, the escaping round-trip, the old-server
    /// detector, and the old `match` request still working.
    #[cfg(feature = "vdb-redb")]
    #[test]
    fn ipc_answers_contents_and_owners_while_held() {
        // A hand-built files source: one entry with CONTENTS (a space
        // and a `%` in the paths), a virtual entry pointing at it, and
        // a preserved-libs registry (one entry with no paths).
        let src = portage_util::TempDir::new("vdb_ipc_v2_src");
        let pkg = src.join("var/db/pkg/dev-libs/hc-1.0");
        std::fs::create_dir_all(&pkg).unwrap();
        let write = |dir: &Path, name: &str, text: &str| {
            std::fs::write(dir.join(name), text).unwrap();
        };
        write(&pkg, "CATEGORY", "dev-libs");
        write(&pkg, "SLOT", "0");
        write(&pkg, "USE", "alpha");
        write(&pkg, "IUSE", "alpha beta%gamma");
        write(&pkg, "RDEPEND", "");
        write(&pkg, "repository", "testrepo");
        write(
            &pkg,
            "CONTENTS",
            "obj /usr/bin/hc-tool d41d8cd98f00b204e9800998ecf8427e 1792105216\n\
             obj /usr/share/hc/100%legit.txt d41d8cd98f00b204e9800998ecf8427e 1792105216\n\
             obj /usr/share/hc/a b.txt d41d8cd98f00b204e9800998ecf8427e 1792105216\n\
             dir /usr/share/hc\n\
             sym /usr/bin/hc-link -> hc-tool 1792105216\n",
        );
        let virt = src.join("var/db/pkg/virtual/hcvirt-1.0");
        std::fs::create_dir_all(&virt).unwrap();
        write(&virt, "CATEGORY", "virtual");
        write(&virt, "SLOT", "0");
        write(&virt, "RDEPEND", "dev-libs/hc");
        write(&virt, "repository", "testrepo");
        std::fs::create_dir_all(src.join("var/lib/portage")).unwrap();
        std::fs::write(
            src.join("var/lib/portage/preserved_libs_registry"),
            "{\"dev-libs/hc:0\": [\"dev-libs/hc-1.0\", \"1\", [\"/usr/lib/libhc.so.1\"]], \
             \"dev-libs/gone:0\": [\"dev-libs/gone-1.0\", \"2\", []]}",
        )
        .unwrap();

        let tmp = portage_util::TempDir::new("vdb_ipc_v2");
        let root = tmp.join("root");
        std::fs::create_dir_all(&root).unwrap();
        let redb = portage_vdb::RedbDb::open(tmp.join("vdb.redb")).unwrap();
        portage_vdb::copy_all(&portage_vdb::FilesDb::new(&src), &redb, false).unwrap();
        portage_vdb::register(&root, std::sync::Arc::new(redb));
        // Held read-write by this process, as under mrg.
        assert!(matches!(
            portage_vdb::RedbDb::open_readonly(tmp.join("vdb.redb")),
            Err(portage_vdb::Error::Busy { .. })
        ));

        let server = Server::start_in_dir(&tmp, &root).unwrap();
        let socket = server.socket();
        let prefixed = |s: &str| format!("{}{s}", root.display());

        // `matches`: one hit, no hits, an invalid atom.
        assert_eq!(
            query_matches(socket, &root, "dev-libs/hc").unwrap(),
            ["dev-libs/hc-1.0"]
        );
        assert!(
            query_matches(socket, &root, "dev-libs/nothing-installed")
                .unwrap()
                .is_empty()
        );
        assert!(query_matches(socket, &root, "dev-libs/[[[").is_err());

        // `auxget`: values round-trip (the `%` proves the escaping),
        // a missing entry is `None`, a foreign key is an error.
        assert_eq!(
            query_aux_get(socket, &root, "dev-libs/hc-1.0", &["SLOT", "IUSE"]).unwrap(),
            Some(vec!["0".to_string(), "alpha beta%gamma".to_string()])
        );
        assert_eq!(
            query_aux_get(socket, &root, "dev-libs/nope-1.0", &["SLOT"]).unwrap(),
            None
        );
        assert!(
            query_aux_get(socket, &root, "dev-libs/hc-1.0", &["NOPE"])
                .unwrap_err()
                .contains("invalid")
        );

        // `contents`: sorted absolute paths; a missing entry is `None`
        // (an entry without CONTENTS reads the same way).
        let mut want = vec![
            prefixed("/usr/bin/hc-link"),
            prefixed("/usr/bin/hc-tool"),
            prefixed("/usr/share/hc"),
            prefixed("/usr/share/hc/100%legit.txt"),
            prefixed("/usr/share/hc/a b.txt"),
        ];
        want.sort();
        assert_eq!(
            query_contents(socket, &root, "dev-libs/hc-1.0").unwrap(),
            Some(want)
        );
        assert_eq!(
            query_contents(socket, &root, "dev-libs/nope-1.0").unwrap(),
            None
        );
        assert_eq!(
            query_contents(socket, &root, "virtual/hcvirt-1.0").unwrap(),
            None
        );

        // `owners`: the absolute query and the basenames claim files of
        // one package; orphans under the root claim nothing. The space
        // and the `%` survive the framing both ways.
        let tool = prefixed("/usr/bin/hc-tool");
        assert_eq!(
            query_owners(
                socket,
                &root,
                &[
                    tool.as_str(),
                    "hc-link",
                    "100%legit.txt",
                    prefixed("/nonexistent/path").as_str(),
                    "nosuchbase",
                ]
            )
            .unwrap(),
            [(
                "dev-libs/hc-1.0".to_string(),
                vec![
                    prefixed("/usr/bin/hc-link"),
                    tool.clone(),
                    prefixed("/usr/share/hc/100%legit.txt"),
                ]
            )]
        );
        // A query outside the root is refused, not silently skipped.
        assert!(
            query_owners(socket, &root, &["/other-root/usr/bin/x"])
                .unwrap_err()
                .contains("must begin with")
        );

        // `preserved`: by cpv, the pathless entry kept with no files.
        assert_eq!(
            query_preserved_libs(socket, &root).unwrap(),
            [
                ("dev-libs/gone-1.0".to_string(), Vec::new()),
                (
                    "dev-libs/hc-1.0".to_string(),
                    vec!["/usr/lib/libhc.so.1".to_string()]
                ),
            ]
        );

        // `expand`: a plain atom yields itself, the virtual follows its
        // installed RDEPEND, garbage is an error.
        assert_eq!(
            query_expand_virtual(socket, &root, "dev-libs/hc").unwrap(),
            ["dev-libs/hc"]
        );
        assert_eq!(
            query_expand_virtual(socket, &root, "virtual/hcvirt").unwrap(),
            ["dev-libs/hc"]
        );
        assert!(query_expand_virtual(socket, &root, "not an atom [[[").is_err());

        // The escaping helpers round-trip every framed byte; broken
        // escapes are errors, not silent rewrites.
        assert_eq!(
            unesc(&esc("a\tb\nc\rd%e\x1ef\x1fg")),
            Ok("a\tb\nc\rd%e\x1ef\x1fg".to_string())
        );
        assert!(unesc("%zz").is_err());
        assert!(unesc("%").is_err());

        // An unknown `v2` op gets the `unknown request` refusal whose
        // shape an old server gives to every `v2` request; the detector
        // recognises exactly that, and nothing else.
        let refused = raw(socket, b"v2\tbogus\t/\n");
        assert!(
            refused.starts_with("err\tunknown request \"v2 bogus\""),
            "{refused:?}"
        );
        assert!(is_old_server_error(
            "the parent mrg refused the query: unknown request \"v2\""
        ));
        assert!(!is_old_server_error(
            "the parent mrg refused the query: boom"
        ));
        // The old `match` request still works on the new server.
        assert_eq!(
            raw(
                socket,
                format!("match\t{}\tdev-libs/hc\t\t\n", root.display()).as_bytes()
            ),
            "ok\t1.0\n"
        );

        drop(server);
        portage_vdb::register(&root, std::sync::Arc::new(portage_vdb::FilesDb::new(&root)));
    }

    /// The stale sweep removes a dead pid's directory and keeps a live
    /// one's.
    #[test]
    fn stale_directories_of_dead_processes_are_swept() {
        let tmp = portage_util::TempDir::new("vdb_ipc_sweep");
        let dead = tmp.join(format!("{DIR_PREFIX}{}-1", u32::MAX - 1));
        let live = tmp.join(format!("{DIR_PREFIX}{}-1", std::process::id()));
        std::fs::create_dir_all(dead.join("x")).unwrap();
        std::fs::create_dir_all(&live).unwrap();
        sweep_stale(&tmp);
        assert!(!dead.exists());
        assert!(live.exists());
    }

    /// A socket path longer than `sun_path` is refused before binding,
    /// leaving nothing behind.
    #[test]
    fn too_long_socket_path_is_refused() {
        let tmp = portage_util::TempDir::new("vdb_ipc_long");
        let deep = tmp.join("d".repeat(120));
        std::fs::create_dir_all(&deep).unwrap();
        let e = Server::start_in(&deep, Path::new("/")).err().unwrap();
        assert_eq!(e.kind(), std::io::ErrorKind::InvalidInput);
        assert_eq!(std::fs::read_dir(&deep).unwrap().count(), 0);
    }
}
