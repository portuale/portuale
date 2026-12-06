//! `mirrorselect`: rank distfile mirrors by speed and print (or, with `-w`,
//! store) the best as `GENTOO_MIRRORS`. With `-r` it ranks rsync mirrors
//! instead and prints (or, with `-o`, stores in `repos.conf/gentoo.conf`)
//! the fastest as `sync-uri`. The mirror list comes from a local
//! file (`-m`); nothing is fetched from the network except the probes.

use std::fs;
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::args;
use crate::common::{Common, Output};
use crate::json;

const USAGE: &str = "usage: mirrorselect -m FILE [-s N] [-b BYTES] [-t SECONDS] [-D] [-H|-F] \
     [-c COUNTRY] [-R REGION] [-o] [-w] [-q] [-r]";
const WITH_VALUE: &[&str] = &[
    "s",
    "servers",
    "b",
    "blocksize",
    "t",
    "timeout",
    "c",
    "country",
    "R",
    "region",
    "m",
    "mirror-list",
];
const KNOWN: &[&str] = &[
    "s",
    "servers",
    "b",
    "blocksize",
    "t",
    "timeout",
    "D",
    "deep",
    "H",
    "http",
    "F",
    "ftp",
    "c",
    "country",
    "R",
    "region",
    "m",
    "mirror-list",
    "o",
    "output",
    "w",
    "write",
    "q",
    "quiet",
    "h",
    "help",
    "i",
    "interactive",
    "r",
    "rsync",
];
const MAKE_CONF: &str = "etc/portage/make.conf";
const GENTOO_CONF: &str = "etc/portage/repos.conf/gentoo.conf";
const THREADS_AT_ONCE: usize = 64;

/// A mirror from the list.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Mirror {
    url: String,
    region: String,
    country: String,
}

/// A mirror that answered, with its time in milliseconds.
struct Timed {
    url: String,
    ms: u128,
}

/// Runs `mirrorselect`; 0 when a mirror was chosen, 1 when none answered, 2
/// for a usage error or a file that cannot be written.
pub fn run(common: &Common, argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let fail = |err: &mut dyn Write, msg: &str| {
        let _ = writeln!(err, "mirrorselect: {msg}");
        crate::EXIT_ERROR
    };
    let p = match args::parse(argv, WITH_VALUE) {
        Ok(p) => p,
        Err(e) => return fail(err, &e),
    };
    if p.has(&["h", "help"]) {
        let _ = writeln!(out, "{USAGE}");
        return 0;
    }
    if let Some(bad) = p.unknown(KNOWN) {
        return fail(err, &format!("{bad} is not an option of mirrorselect"));
    }
    if p.has(&["i", "interactive"]) {
        return fail(
            err,
            "interactive selection is not done: nothing here prompts",
        );
    }
    if p.has(&["r", "rsync"]) && p.has(&["w", "write"]) {
        return fail(
            err,
            "with -r the choice is written with -o (repos.conf/gentoo.conf), not -w",
        );
    }
    let rsync = p.has(&["r", "rsync"]);
    let Some(list_path) = p.value(&["m", "mirror-list"]) else {
        return fail(
            err,
            &format!("a mirror list is needed (-m FILE): nothing is downloaded\n{USAGE}"),
        );
    };
    let servers = match number(&p, &["s", "servers"], 1) {
        Ok(n) if n > 0 => n as usize,
        _ => return fail(err, "the number of servers must be a positive whole number"),
    };
    let blocksize = match number(&p, &["b", "blocksize"], 32 * 1024) {
        Ok(n) if n > 0 => n as usize,
        _ => return fail(err, "the block size must be a positive whole number"),
    };
    let timeout = match p.value(&["t", "timeout"]).map(str::parse::<f64>) {
        None => Duration::from_secs(1),
        Some(Ok(t)) if t > 0.0 && t < 3600.0 => Duration::from_secs_f64(t),
        Some(_) => return fail(err, "the timeout must be a number of seconds above 0"),
    };
    let text = match fs::read_to_string(list_path) {
        Ok(t) => t,
        Err(e) => return fail(err, &format!("{list_path}: {e}")),
    };
    let mut mirrors = parse_list(&text);
    filter(&mut mirrors, &p);
    if rsync {
        // Only an rsync mirror can serve a repository sync.
        mirrors.retain(|m| split_url(&m.url).is_some_and(|u| u.scheme == "rsync"));
    }
    let deep = p.has(&["D", "deep"]);
    let mut timed = measure(&mirrors, timeout, deep.then_some(blocksize));
    // Equal times fall back to the url so the choice does not depend on the thread order.
    timed.sort_by(|a, b| a.ms.cmp(&b.ms).then_with(|| a.url.cmp(&b.url)));
    timed.truncate(servers);
    if !p.has(&["q", "quiet"]) {
        let _ = writeln!(
            err,
            "mirrorselect: {} of {} mirrors chosen",
            timed.len(),
            mirrors.len()
        );
    }
    if timed.is_empty() {
        return 1;
    }
    let line = if rsync {
        format!("sync-uri = {}", timed[0].url)
    } else {
        assignment(&timed)
    };
    if common.output == Output::Json {
        for t in &timed {
            let _ = writeln!(
                out,
                "{}",
                json::object(&[("url", json::string(&t.url)), ("ms", t.ms.to_string())])
            );
        }
    } else {
        let _ = writeln!(out, "{line}");
    }
    if rsync {
        if p.has(&["o", "output"])
            && let Err(e) = write_gentoo_conf(&common.root, &line)
        {
            return fail(err, &e);
        }
    } else if p.has(&["w", "write"])
        && let Err(e) = write_make_conf(&common.root, &line)
    {
        return fail(err, &e);
    }
    0
}

/// A whole-number option, or `default` when it is absent.
fn number(p: &args::Parsed, names: &[&str], default: u64) -> Result<u64, ()> {
    match p.value(names) {
        None => Ok(default),
        Some(v) => v.parse().map_err(|_| ()),
    }
}

/// `GENTOO_MIRRORS="a b"`.
fn assignment(timed: &[Timed]) -> String {
    let urls: Vec<&str> = timed.iter().map(|t| t.url.as_str()).collect();
    format!("GENTOO_MIRRORS=\"{}\"", urls.join(" "))
}

/// Reads a `mirrors3a.xml`-style file (`<mirrorgroup region= country=>` with
/// `<uri>` children) or a plain list of URLs, one per line. Duplicates go.
fn parse_list(text: &str) -> Vec<Mirror> {
    let mut found: Vec<Mirror> = Vec::new();
    if text.contains("<uri") {
        let (mut region, mut country) = (String::new(), String::new());
        let mut rest = text;
        while let Some(i) = rest.find('<') {
            rest = &rest[i + 1..];
            let Some(end) = rest.find('>') else { break };
            let tag = &rest[..end];
            if tag.starts_with("mirrorgroup") {
                region = attr(tag, "region").unwrap_or_default();
                country = attr(tag, "countryname")
                    .or_else(|| attr(tag, "country"))
                    .unwrap_or_default();
            } else if tag.starts_with("uri") && !tag.ends_with('/') {
                let body = &rest[end + 1..];
                if let Some(close) = body.find("</uri>") {
                    found.push(Mirror {
                        url: unescape(body[..close].trim()),
                        region: region.clone(),
                        country: country.clone(),
                    });
                }
            }
        }
    } else {
        for line in text.lines() {
            let url = line.trim();
            if !url.is_empty() && !url.starts_with('#') {
                found.push(Mirror {
                    url: url.to_string(),
                    region: String::new(),
                    country: String::new(),
                });
            }
        }
    }
    let mut seen = std::collections::HashSet::new();
    found.retain(|m| split_url(&m.url).is_some() && seen.insert(m.url.clone()));
    found
}

/// The value of attribute `name` in a tag's text.
fn attr(tag: &str, name: &str) -> Option<String> {
    let key = format!("{name}=");
    let mut from = 0;
    while let Some(i) = tag[from..].find(&key) {
        let at = from + i;
        let boundary = at == 0 || tag.as_bytes()[at - 1].is_ascii_whitespace();
        let after = &tag[at + key.len()..];
        if boundary && let Some(q) = after.chars().next().filter(|c| *c == '"' || *c == '\'') {
            let inner = &after[1..];
            return inner.find(q).map(|e| unescape(&inner[..e]));
        }
        from = at + key.len();
    }
    None
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// Keeps the mirrors that `-H`, `-F`, `-c` and `-R` allow.
fn filter(mirrors: &mut Vec<Mirror>, p: &args::Parsed) {
    let http = p.has(&["H", "http"]);
    let ftp = p.has(&["F", "ftp"]);
    let country = p.value(&["c", "country"]).map(str::to_lowercase);
    let region = p.value(&["R", "region"]).map(str::to_lowercase);
    mirrors.retain(|m| {
        let scheme = split_url(&m.url).map(|u| u.scheme).unwrap_or_default();
        let proto_ok = match (http, ftp) {
            (false, false) => true,
            (h, f) => (h && (scheme == "http" || scheme == "https")) || (f && scheme == "ftp"),
        };
        proto_ok
            && country
                .as_ref()
                .is_none_or(|c| m.country.to_lowercase() == *c)
            && region
                .as_ref()
                .is_none_or(|r| m.region.to_lowercase() == *r)
    });
}

/// The parts of a URL the probes need.
struct Url {
    scheme: String,
    host: String,
    port: u16,
    path: String,
}

fn split_url(url: &str) -> Option<Url> {
    let (scheme, rest) = url.split_once("://")?;
    let scheme = scheme.to_lowercase();
    let default = match scheme.as_str() {
        "http" => 80,
        "https" => 443,
        "ftp" => 21,
        "rsync" => 873,
        _ => return None,
    };
    let (auth, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let auth = auth.rsplit_once('@').map_or(auth, |(_, h)| h);
    let (host, port) = if let Some(v6) = auth.strip_prefix('[') {
        let (h, tail) = v6.split_once(']')?;
        (h, tail.strip_prefix(':'))
    } else {
        match auth.rsplit_once(':') {
            Some((h, p)) => (h, Some(p)),
            None => (auth, None),
        }
    };
    let port = match port {
        Some(p) => p.parse().ok()?,
        None => default,
    };
    if host.is_empty() {
        return None;
    }
    Some(Url {
        scheme,
        host: host.to_string(),
        port,
        path: path.to_string(),
    })
}

/// Probes every mirror in parallel and keeps those that answered.
fn measure(mirrors: &[Mirror], timeout: Duration, deep: Option<usize>) -> Vec<Timed> {
    let mut done = Vec::new();
    for chunk in mirrors.chunks(THREADS_AT_ONCE) {
        std::thread::scope(|s| {
            let handles: Vec<_> = chunk
                .iter()
                .map(|m| s.spawn(move || probe(&m.url, timeout, deep)))
                .collect();
            for (m, h) in chunk.iter().zip(handles) {
                if let Ok(Some(ms)) = h.join() {
                    done.push(Timed {
                        url: m.url.clone(),
                        ms,
                    });
                }
            }
        });
    }
    done
}

/// Milliseconds to connect, or with `deep` to fetch up to that many bytes
/// over plain HTTP. Only plain `http` is fetched; the others are connect-timed.
fn probe(url: &str, timeout: Duration, deep: Option<usize>) -> Option<u128> {
    let u = split_url(url)?;
    let start = Instant::now();
    let addr = (u.host.as_str(), u.port).to_socket_addrs().ok()?.next()?;
    let mut stream = TcpStream::connect_timeout(&addr, timeout).ok()?;
    match deep {
        Some(block) if u.scheme == "http" => fetch(&mut stream, &u, block, timeout, start)?,
        _ => {}
    }
    Some(start.elapsed().as_millis())
}

/// Asks for the first `block` bytes of the URL's path and reads them.
fn fetch(
    stream: &mut TcpStream,
    u: &Url,
    block: usize,
    timeout: Duration,
    start: Instant,
) -> Option<()> {
    stream.set_read_timeout(Some(timeout)).ok()?;
    stream.set_write_timeout(Some(timeout)).ok()?;
    let request = format!(
        "GET {} HTTP/1.0\r\nHost: {}\r\nRange: bytes=0-{}\r\nConnection: close\r\n\r\n",
        u.path,
        u.host,
        block - 1
    );
    stream.write_all(request.as_bytes()).ok()?;
    let mut got = Vec::new();
    let mut buf = [0u8; 8192];
    // Read the head and `block` bytes of body, but never past the timeout.
    while start.elapsed() < timeout * 4 {
        let n = match stream.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(_) => return None,
        };
        got.extend_from_slice(&buf[..n]);
        if let Some(split) = find_head_end(&got)
            && got.len() - split >= block
        {
            break;
        }
    }
    let split = find_head_end(&got)?;
    let head = String::from_utf8_lossy(&got[..split]);
    let status = head.lines().next()?.split_whitespace().nth(1)?;
    (matches!(status, "200" | "206") && got.len() > split).then_some(())
}

/// Where the body starts, once the head is complete.
fn find_head_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n").map(|i| i + 4)
}

/// Sets `GENTOO_MIRRORS` in `<root>/etc/portage/make.conf`: the last
/// assignment is replaced, other lines stay as they are, and a missing line
/// is appended. A symlink that leaves the root is refused.
fn write_make_conf(root: &Path, line: &str) -> Result<(), String> {
    let path = root.join(MAKE_CONF);
    let target = resolve_inside(root, &path)?;
    if target.is_dir() {
        return Err(format!("{}: is a directory", path.display()));
    }
    let old = match fs::read_to_string(&target) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("{}: {e}", target.display())),
    };
    let new = replace_assignment(&old, line);
    if let Some(dir) = target.parent() {
        fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    replace_file(&target, &new)
}

/// Sets `sync-uri` in `<root>/etc/portage/repos.conf/gentoo.conf`: the line
/// inside the `[gentoo]` section is replaced, other lines and sections stay
/// as they are, and a missing section or line is appended. A symlink that
/// leaves the root is refused.
fn write_gentoo_conf(root: &Path, line: &str) -> Result<(), String> {
    let path = root.join(GENTOO_CONF);
    let target = resolve_inside(root, &path)?;
    if target.is_dir() {
        return Err(format!("{}: is a directory", path.display()));
    }
    let old = match fs::read_to_string(&target) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("{}: {e}", target.display())),
    };
    let new = replace_sync_uri(&old, line);
    if let Some(dir) = target.parent() {
        fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    replace_file(&target, &new)
}

/// `text` with the `sync-uri` line of its last `[gentoo]` section replaced
/// by `line`: before the next section header when one follows, at the end of
/// the file otherwise. Without a `[gentoo]` section the section and the line
/// are appended. Other sections, keys and comments stay as they are.
fn replace_sync_uri(text: &str, line: &str) -> String {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    // (header, sync-uri line, end) of every `[gentoo]` section.
    let mut sections: Vec<(usize, Option<usize>, usize)> = Vec::new();
    let mut cur: Option<(usize, Option<usize>)> = None;
    for (i, l) in lines.iter().enumerate() {
        let t = l.trim();
        if is_section(t) {
            if let Some((h, k)) = cur.take() {
                sections.push((h, k, i));
            }
            if t.eq_ignore_ascii_case("[gentoo]") {
                cur = Some((i, None));
            }
        } else if let Some((_, k)) = cur.as_mut()
            && k.is_none()
            && is_sync_uri_key(t)
        {
            *k = Some(i);
        }
    }
    if let Some((h, k)) = cur {
        sections.push((h, k, lines.len()));
    }
    match sections.last() {
        Some(&(_, Some(k), _)) => replace_at(&lines, k, line),
        Some(&(_, None, end)) => insert_at(&lines, end, line),
        None => {
            let mut out = text.to_string();
            if !text.is_empty() && !text.ends_with('\n') {
                out.push('\n');
            }
            out.push_str("[gentoo]\n");
            out.push_str(line);
            out.push('\n');
            out
        }
    }
}

/// Whether the trimmed line opens an INI section (`[name]`, nothing after).
fn is_section(t: &str) -> bool {
    t.starts_with('[') && t.find(']').is_some_and(|i| t[i + 1..].trim().is_empty())
}

/// Whether the trimmed line sets `sync-uri` (any spacing around `=`).
fn is_sync_uri_key(t: &str) -> bool {
    match t.split_once('=') {
        Some((k, _)) => k.trim().eq_ignore_ascii_case("sync-uri"),
        None => false,
    }
}

/// `lines` with line `at` replaced by `line`.
fn replace_at(lines: &[&str], at: usize, line: &str) -> String {
    let mut out = String::new();
    for (i, l) in lines.iter().enumerate() {
        if i == at {
            out.push_str(line);
            out.push('\n');
        } else {
            out.push_str(l);
        }
    }
    out
}

/// `lines` with `line` inserted before line `at` (or at the end).
fn insert_at(lines: &[&str], at: usize, line: &str) -> String {
    let mut out = String::new();
    // The inserted line always starts on its own line, even when the line
    // before it has no trailing newline.
    let push_line = |out: &mut String| {
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(line);
        out.push('\n');
    };
    for (i, l) in lines.iter().enumerate() {
        if i == at {
            push_line(&mut out);
        }
        out.push_str(l);
    }
    if at >= lines.len() {
        push_line(&mut out);
    }
    out
}

/// Where `path` will be written, refusing anything that resolves outside
/// `root`: the file when it exists, and otherwise its nearest existing parent
/// directory, so `create_dir_all` cannot follow a link out of the root.
fn resolve_inside(root: &Path, path: &Path) -> Result<PathBuf, String> {
    let base = fs::canonicalize(root).map_err(|e| format!("{}: {e}", root.display()))?;
    let mut existing = path;
    let real = loop {
        match fs::canonicalize(existing) {
            Ok(real) => break real,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => match existing.parent() {
                Some(parent) => existing = parent,
                None => return Ok(path.to_path_buf()),
            },
            Err(e) => return Err(format!("{}: {e}", existing.display())),
        }
    };
    if !real.starts_with(&base) {
        return Err(format!(
            "{}: a link that leaves the root ({}), refusing to write",
            existing.display(),
            real.display()
        ));
    }
    // An existing file is written where it really is, so an in-root link stays
    // a link; a missing one is created at `path` below the checked ancestor.
    if existing == path {
        Ok(real)
    } else {
        Ok(path.to_path_buf())
    }
}

/// `text` with its last `GENTOO_MIRRORS` assignment (a quoted value may run
/// over several lines) replaced by `line`, or `line` added at the end.
fn replace_assignment(text: &str, line: &str) -> String {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let mut spans: Vec<(usize, usize)> = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let t = lines[i].trim_start();
        let t = t.strip_prefix("export ").map_or(t, str::trim_start);
        if let Some(value) = t.strip_prefix("GENTOO_MIRRORS=") {
            let mut end = i;
            let quote = value.chars().next().filter(|c| *c == '"' || *c == '\'');
            if let Some(q) = quote {
                let mut open = value[1..].find(q).is_none();
                while open && end + 1 < lines.len() {
                    end += 1;
                    open = !lines[end].contains(q);
                }
            }
            spans.push((i, end));
            i = end + 1;
        } else {
            i += 1;
        }
    }
    let mut out = String::new();
    match spans.last() {
        Some(&(a, b)) => {
            lines[..a].iter().for_each(|l| out.push_str(l));
            out.push_str(line);
            out.push('\n');
            lines[b + 1..].iter().for_each(|l| out.push_str(l));
        }
        None => {
            out.push_str(text);
            if !text.is_empty() && !text.ends_with('\n') {
                out.push('\n');
            }
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// Replaces `path` with `text`: a new temporary file next to it with the same
/// permissions, then one rename, so a reader sees the old or the new file.
fn replace_file(path: &Path, text: &str) -> Result<(), String> {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".mirrorselect-tmp");
    let tmp = path.with_file_name(name);
    let _ = fs::remove_file(&tmp);
    let done = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)
        .and_then(|mut f| f.write_all(text.as_bytes()))
        .and_then(|()| match fs::metadata(path) {
            Ok(m) => fs::set_permissions(&tmp, m.permissions()),
            Err(_) => Ok(()),
        })
        .and_then(|()| fs::rename(&tmp, path));
    done.map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("{}: {e}", path.display())
    })?;
    crate::events::file_changed(path);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xml_and_plain_lists_parse() {
        let xml = r#"<mirrors><mirrorgroup region="Europe" country="DE" countryname="Germany">
            <mirror><name>a</name><uri protocol="http" ipv4="y">http://a.example/gentoo/</uri></mirror>
            </mirrorgroup></mirrors>"#;
        let m = parse_list(xml);
        assert_eq!(m.len(), 1);
        assert_eq!(
            (m[0].region.as_str(), m[0].country.as_str()),
            ("Europe", "Germany")
        );
        let plain = parse_list("# c\nhttp://x:8080/a\nhttp://x:8080/a\nbogus\n");
        assert_eq!(plain.len(), 1);
    }

    #[test]
    fn sync_uri_is_replaced_or_added() {
        let l = "sync-uri = rsync://n/gentoo/";
        assert_eq!(replace_sync_uri("", l), format!("[gentoo]\n{l}\n"));
        assert_eq!(
            replace_sync_uri("[gentoo]\nsync-type = rsync\n", l),
            format!("[gentoo]\nsync-type = rsync\n{l}\n")
        );
        assert_eq!(
            replace_sync_uri("[gentoo]\nsync-uri = rsync://old/\n# kept\n", l),
            format!("[gentoo]\n{l}\n# kept\n")
        );
        // Other sections stay, and the line goes before the next header.
        assert_eq!(
            replace_sync_uri("[gentoo]\n[other]\nsync-uri = rsync://x/\n", l),
            format!("[gentoo]\n{l}\n[other]\nsync-uri = rsync://x/\n")
        );
    }

    #[test]
    fn sync_uri_without_final_newline_or_with_a_commented_key() {
        let l = "sync-uri = rsync://n/gentoo/";
        // A header with no newline after it still gets the line on its own.
        assert_eq!(replace_sync_uri("[gentoo]", l), format!("[gentoo]\n{l}\n"));
        // Nothing to replace: the line goes after the last section line.
        assert_eq!(
            replace_sync_uri("[gentoo]\nsync-type = rsync", l),
            format!("[gentoo]\nsync-type = rsync\n{l}\n")
        );
        // A commented key is not a key, so the line is added and kept.
        assert_eq!(
            replace_sync_uri("[gentoo]\n# sync-uri = rsync://x/\n", l),
            format!("[gentoo]\n# sync-uri = rsync://x/\n{l}\n")
        );
        // Header and key match regardless of case; the header keeps its case.
        assert_eq!(
            replace_sync_uri("[Gentoo]\nSYNC-URI = rsync://old/\n", l),
            format!("[Gentoo]\n{l}\n")
        );
    }

    #[test]
    fn assignment_is_replaced_or_added() {
        let l = "GENTOO_MIRRORS=\"http://n\"";
        assert_eq!(replace_assignment("", l), format!("{l}\n"));
        assert_eq!(
            replace_assignment("A=1\nGENTOO_MIRRORS=\"x\n y\"\n# end\n", l),
            format!("A=1\n{l}\n# end\n")
        );
        assert_eq!(replace_assignment("A=1", l), format!("A=1\n{l}\n"));
    }
}
