//! Reading a Manifest of the full-tree scheme.

/// What an entry stands for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// A file of the tree (`DATA`, and the legacy `EBUILD`, `MISC`, `AUX`).
    Data,
    /// A nested Manifest.
    Manifest,
    /// A distfile: not a file of the tree.
    Dist,
    /// A path the tree may hold without an entry.
    Ignore,
}

/// One entry; `path` is relative to the directory of its Manifest.
#[derive(Clone, Debug)]
pub struct Entry {
    pub kind: Kind,
    pub path: String,
    pub size: u64,
    pub hashes: Vec<(String, String)>,
}

/// A read Manifest.
#[derive(Default)]
pub struct Parsed {
    pub entries: Vec<Entry>,
    /// The text is an OpenPGP cleartext-signed message.
    pub signed: bool,
    /// One message per line that is not valid.
    pub errors: Vec<String>,
}

enum State {
    Plain,
    Header,
    Body,
    Signature,
    After,
}

/// Reads Manifest text, signed or not. The signature itself is not checked.
pub fn parse(text: &str) -> Parsed {
    let mut p = Parsed::default();
    let mut state = State::Plain;
    let mut before = 0usize;
    for raw in text.lines() {
        let line = raw.trim_end();
        match state {
            State::Header => {
                if line.is_empty() {
                    state = State::Body;
                }
            }
            State::Signature => {
                if line == "-----END PGP SIGNATURE-----" {
                    state = State::After;
                }
            }
            State::After => {
                if !line.is_empty() {
                    p.errors.push("unsigned data after the signature".into());
                }
            }
            State::Plain | State::Body => {
                if line == "-----BEGIN PGP SIGNED MESSAGE-----" && matches!(state, State::Plain) {
                    if before > 0 {
                        p.errors
                            .push("unsigned data before the signed block".into());
                    }
                    p.signed = true;
                    state = State::Header;
                } else if line == "-----BEGIN PGP SIGNATURE-----" && matches!(state, State::Body) {
                    state = State::Signature;
                } else {
                    let in_body = matches!(state, State::Body);
                    let l = if in_body {
                        line.strip_prefix("- ").unwrap_or(line)
                    } else {
                        line
                    };
                    if l.is_empty() {
                        continue;
                    }
                    if !in_body {
                        before += 1;
                    }
                    match parse_line(l) {
                        Ok(Some(e)) => p.entries.push(e),
                        Ok(None) => {}
                        Err(m) => p.errors.push(format!("{m}: {l}")),
                    }
                }
            }
        }
    }
    p
}

/// One Manifest line: `Ok(None)` for a line that carries no entry.
fn parse_line(line: &str) -> Result<Option<Entry>, String> {
    let t: Vec<&str> = line.split_whitespace().collect();
    let tag = t[0];
    if tag.starts_with("-----") {
        return Err("stray OpenPGP marker".into());
    }
    match tag {
        "TIMESTAMP" => {
            if t.len() != 2 {
                return Err("TIMESTAMP needs one value".into());
            }
            // GLEP 74: a second-precision RFC 3339 UTC time.
            if chrono::NaiveDateTime::parse_from_str(t[1], "%Y-%m-%dT%H:%M:%SZ").is_err() {
                return Err("TIMESTAMP is not a valid %Y-%m-%dT%H:%M:%SZ time".into());
            }
            return Ok(None);
        }
        "IGNORE" => {
            if t.len() != 2 {
                return Err("IGNORE needs one path".into());
            }
            return Ok(Some(Entry {
                kind: Kind::Ignore,
                path: safe_path(t[1])?,
                size: 0,
                hashes: vec![],
            }));
        }
        "DATA" | "MANIFEST" | "DIST" | "EBUILD" | "MISC" | "AUX" => {}
        _ => return Err("unknown entry type".into()),
    }
    if t.len() < 3 {
        return Err("entry needs a path and a size".into());
    }
    let size: u64 = t[2].parse().map_err(|_| "bad size".to_string())?;
    if t.len().is_multiple_of(2) {
        return Err("hash name without a value".into());
    }
    let mut path = safe_path(t[1])?;
    if tag == "AUX" {
        path = format!("files/{path}");
    }
    // GLEP 74 "Modern Manifest tags": a DIST entry names a distfile, not a
    // path; gemato rejects a directory path here.
    if tag == "DIST" && path.contains('/') {
        return Err("DIST takes a file name, not a directory path".into());
    }
    let kind = match tag {
        "MANIFEST" => Kind::Manifest,
        "DIST" => Kind::Dist,
        _ => Kind::Data,
    };
    let hashes = t[3..]
        .chunks(2)
        .map(|c| (c[0].to_string(), c[1].to_string()))
        .collect();
    Ok(Some(Entry {
        kind,
        path,
        size,
        hashes,
    }))
}

/// Decodes the name and refuses an empty, absolute or climbing path.
fn safe_path(raw: &str) -> Result<String, String> {
    let p = unescape(raw)?;
    if p.is_empty() || p.starts_with('/') || p.split('/').any(|c| c == "..") {
        return Err("path is empty, absolute or leaves the tree".into());
    }
    Ok(p)
}

/// Undoes `\xNN`, `\uNNNN` and `\UNNNNNNNN`; any other `\` is an error.
fn unescape(s: &str) -> Result<String, String> {
    let mut out = String::new();
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        let n = match it.next() {
            Some('x') => 2,
            Some('u') => 4,
            Some('U') => 8,
            _ => return Err("bad backslash escape".into()),
        };
        let hex: String = it.by_ref().take(n).collect();
        let ch = (hex.len() == n)
            .then(|| u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32))
            .flatten()
            .ok_or("bad backslash escape")?;
        out.push(ch);
    }
    Ok(out)
}

/// A file name as a Manifest writes it.
pub fn escape(name: &str) -> String {
    let mut o = String::new();
    for c in name.chars() {
        let n = c as u32;
        if c.is_whitespace() || c.is_control() || c == '\\' {
            if n < 0x100 {
                o.push_str(&format!("\\x{n:02x}"));
            } else if n < 0x10000 {
                o.push_str(&format!("\\u{n:04x}"));
            } else {
                o.push_str(&format!("\\U{n:08x}"));
            }
        } else {
            o.push(c);
        }
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_tags_and_escapes() {
        let p = parse("AUX a.patch 1 SHA512 ab\nDATA a\\x20b 2 SHA512 cd\nIGNORE distfiles\n");
        assert!(p.errors.is_empty(), "{:?}", p.errors);
        assert_eq!(p.entries[0].path, "files/a.patch");
        assert_eq!(p.entries[1].path, "a b");
        assert_eq!(escape("a b"), "a\\x20b");
        assert_eq!(p.entries[2].kind, Kind::Ignore);
    }

    #[test]
    fn syntax_errors() {
        for bad in [
            "FOO x",
            "DATA a x SHA512 ab",
            "DATA a 1 SHA512",
            "DATA a\\q 1",
            "DATA /a 1",
            "DIST a/b 1 SHA512 ab",
            "DIST a\\x2fb 1 SHA512 ab",
            "TIMESTAMP not-a-time",
        ] {
            assert_eq!(parse(bad).errors.len(), 1, "{bad}");
        }
    }

    #[test]
    fn dist_must_name_a_file() {
        let p = parse("DIST a/b 1 SHA512 ab\n");
        assert_eq!(
            p.errors,
            ["DIST takes a file name, not a directory path: DIST a/b 1 SHA512 ab"]
        );
        assert!(p.entries.is_empty());
        let p = parse("DIST foo-1.tar.xz 1 SHA512 ab\n");
        assert!(p.errors.is_empty(), "{:?}", p.errors);
        assert_eq!(p.entries[0].kind, Kind::Dist);
    }

    #[test]
    fn a_file_entry_may_have_no_checksum() {
        let p = parse("DATA a 3\n");
        assert!(p.errors.is_empty(), "{:?}", p.errors);
        assert_eq!(p.entries[0].size, 3);
        assert!(p.entries[0].hashes.is_empty());
    }

    #[test]
    fn signed_form_and_unsigned_data() {
        let ok = "-----BEGIN PGP SIGNED MESSAGE-----\nHash: SHA512\n\nDATA a 1 SHA512 ab\n-----BEGIN PGP SIGNATURE-----\n\nxx\n-----END PGP SIGNATURE-----\n";
        let p = parse(ok);
        assert!(p.signed && p.errors.is_empty() && p.entries.len() == 1);
        let bad = format!("DATA z 1 SHA512 ab\n{ok}DATA y 1 SHA512 ab\n");
        assert_eq!(parse(&bad).errors.len(), 2);
    }
}
