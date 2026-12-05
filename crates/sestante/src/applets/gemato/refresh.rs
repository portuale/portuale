//! The network options of the OpenPGP commands and the WKD URL.
//!
//! gemato 20.15 refreshes an imported `-K` keyring before it checks a
//! signature: WKD first, the keyserver only when WKD did not find every key
//! (`openpgp.py:806-813`).

use sha1::{Digest, Sha1};

use crate::applets::args;

/// The refresh settings of `verify`, `openpgp-verify*` and `gpg-wrap`.
#[derive(Debug, Default, Clone)]
pub struct Network {
    /// Refresh the imported keys before using them.
    pub refresh: bool,
    /// Try WKD before the keyserver.
    pub wkd: bool,
    /// A keyserver URL for `--keyserver`.
    pub keyserver: Option<String>,
    /// An HTTP proxy for WKD and gpg.
    pub proxy: Option<String>,
    /// The WKD request timeout, in seconds.
    pub timeout: Option<f64>,
}

/// Reads the refresh options of a verifying command. `keyfile_given` is
/// whether `-K` was passed: without it nothing is refreshed.
///
/// # Errors
/// `--timeout` is not a plain decimal number above zero.
pub fn network(p: &args::Parsed, keyfile_given: bool) -> Result<Network, String> {
    let timeout = p.value(&["timeout"]).map(timeout_arg).transpose()?;
    Ok(Network {
        refresh: keyfile_given && !p.has(&["R"]),
        wkd: !p.has(&["W"]),
        keyserver: p.value(&["keyserver"]).map(str::to_string),
        proxy: p.value(&["proxy"]).map(str::to_string),
        timeout,
    })
}

/// Parses `--timeout`: digits with at most one inner dot, and above zero.
///
/// gemato uses Python `float()`, which also takes `inf`, `nan`, `1e1`, `.5`,
/// `5.`, `+3` and `2_5`; the strict grammar is a decided difference, because
/// those either crash there or only fail later in `curl`.
///
/// # Errors
/// The text has any other shape or is not a finite number above zero.
pub fn timeout_arg(v: &str) -> Result<f64, String> {
    let bad = || format!("argument --timeout: invalid value: '{v}'");
    let (whole, frac) = match v.split_once('.') {
        Some((w, f)) if !f.contains('.') => (w, Some(f)),
        Some(_) => return Err(bad()),
        None => (v, None),
    };
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if !digits(whole) || frac.is_some_and(|f| !digits(f)) {
        return Err(bad());
    }
    let mut value = whole
        .bytes()
        .fold(0.0, |n, b| n * 10.0 + f64::from(b - b'0'));
    if let Some(f) = frac {
        let n = f.bytes().fold(0.0, |n, b| n * 10.0 + f64::from(b - b'0'));
        let scale = 10f64.powi(i32::try_from(f.len()).map_err(|_| bad())?);
        if !scale.is_finite() {
            return Err(bad());
        }
        value += n / scale;
    }
    if !value.is_finite() || value <= 0.0 {
        return Err(bad());
    }
    Ok(value)
}

/// The WKD URL of an email address, or `None` when it has no `@`.
pub fn wkd_url(email: &str) -> Option<String> {
    let (local, domain) = email.split_once('@')?;
    if local.is_empty() || domain.is_empty() {
        return None;
    }
    let hash = Sha1::digest(local.to_lowercase().as_bytes());
    let b32 = base32(&hash)
        .bytes()
        .map(|b| zb32(b) as char)
        .collect::<String>();
    Some(format!(
        "https://{}/.well-known/openpgpkey/hu/{}?l={}",
        domain.to_lowercase(),
        b32,
        quote(local)
    ))
}

/// RFC 4648 base32 without padding.
fn base32(data: &[u8]) -> String {
    const ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
    let mut out = String::new();
    let mut bits = 0u32;
    let mut count = 0;
    for &b in data {
        bits = (bits << 8) | u32::from(b);
        count += 8;
        while count >= 5 {
            count -= 5;
            out.push(ALPHABET[((bits >> count) & 0x1f) as usize] as char);
        }
    }
    if count > 0 {
        out.push(ALPHABET[((bits << (5 - count)) & 0x1f) as usize] as char);
    }
    out
}

/// The z-base-32 letter of a standard base32 letter (`openpgp.py:114-116`).
fn zb32(standard: u8) -> u8 {
    const STANDARD: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
    const ZBASE32: &[u8; 32] = b"ybndrfg8ejkmcpqxot1uwisza345h769";
    let i = STANDARD.iter().position(|&c| c == standard).unwrap_or(0);
    ZBASE32[i]
}

/// Percent-encodes everything but the unreserved characters.
fn quote(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// One key of a `gpg --with-colons --list-keys` listing.
pub struct Key {
    pub fpr: String,
    pub emails: Vec<String>,
}

/// Reads the primary fingerprints and user-id emails of a listing.
pub fn parse_keys(listing: &str) -> Vec<Key> {
    let mut keys: Vec<Key> = Vec::new();
    for line in listing.lines() {
        let f: Vec<&str> = line.split(':').collect();
        match f.first().copied() {
            Some("pub") => keys.push(Key {
                fpr: String::new(),
                emails: Vec::new(),
            }),
            Some("fpr") => {
                if let Some(k) = keys.last_mut()
                    && k.fpr.is_empty()
                    && let Some(v) = f.get(9)
                {
                    k.fpr = (*v).to_string();
                }
            }
            Some("uid") => {
                if let Some(k) = keys.last_mut()
                    && let Some(e) = f.get(9).and_then(|u| email_of(u))
                {
                    k.emails.push(e);
                }
            }
            _ => {}
        }
    }
    keys.retain(|k| !k.fpr.is_empty());
    keys
}

/// The email address in a user id, as `email.utils.parseaddr` returns it.
fn email_of(uid: &str) -> Option<String> {
    if let (Some(open), Some(close)) = (uid.find('<'), uid.rfind('>'))
        && open < close
    {
        let e = &uid[open + 1..close];
        if e.contains('@') {
            return Some(e.to_string());
        }
    }
    let t = uid.trim();
    if t.contains('@') {
        Some(t.to_string())
    } else {
        None
    }
}

/// The fingerprints of the `[GNUPG:] IMPORT_OK` status lines.
pub fn import_oks(stdout: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in stdout.lines() {
        let Some(rest) = line.strip_prefix("[GNUPG:] ") else {
            continue;
        };
        let f: Vec<&str> = rest.split_whitespace().collect();
        if f.first() == Some(&"IMPORT_OK")
            && let Some(fpr) = f.get(2)
        {
            out.push((*fpr).to_string());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// gemato 20.15 `get_wkd_url` (`openpgp.py:119-126`): the local part is
    /// lowercased before the SHA-1, the digest is base32-encoded with the
    /// standard alphabet and translated to z-base-32, the domain is
    /// lowercased, and the original local part goes into `?l=`.
    #[test]
    fn wkd_url_hashes_the_lowercased_local_part() {
        assert_eq!(
            wkd_url("Joe.Doe@Example.ORG").as_deref(),
            Some(
                "https://example.org/.well-known/openpgpkey/hu/\
                 iy9q119eutrkn8s1mk4r39qejnbu3n5q?l=Joe.Doe"
            )
        );
        assert_eq!(wkd_url("nodomain"), None);
    }

    #[test]
    fn key_listing_gives_fingerprints_and_emails() {
        let listing = "pub:u:::::::::\nfpr:::::::::AAAA:\n\
                       uid:u::::0::H::Joe <joe@example.org>::::::::::0:\n\
                       sub:u:::::::::\nfpr:::::::::BBBB:\n";
        let keys = parse_keys(listing);
        assert_eq!(keys.len(), 1);
        assert_eq!(keys[0].fpr, "AAAA");
        assert_eq!(keys[0].emails, ["joe@example.org"]);
        assert_eq!(import_oks("[GNUPG:] IMPORT_OK 0 FPR\n"), ["FPR"]);
    }
}
