//! The `metadata.xml` maintainer reader shared by the tree applets.
//!
//! The e-mail lists (`treekw`, `qkeyword --maintainer`, `imlate
//! --maintainer`), the `equery meta` maintainer lines, and the `portageq
//! pquery --maintainer-email` filter all read the same `<maintainer>`
//! blocks; the orphaned check is just "no blocks". (`epkginfo`'s upstream
//! view keeps its own block parser until a follow-up teaches it the
//! upstream extractor.)
// Portage: bin/portageq, pquery (`MaintainerEmailMatcher` matches `<maintainer>` e-mails only).

/// One `<maintainer>` entry: the contact e-mail plus the optional display
/// name and description, entities resolved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Maintainer {
    /// The `<email>` text, trimmed (`""` when the block has none).
    pub email: String,
    /// The `<name>` text, when present and non-empty.
    pub name: Option<String>,
    /// The `<description>` text, when present and non-empty.
    pub description: Option<String>,
}

impl Maintainer {
    /// The `equery meta` line for this entry: `email`, or `email (name) -
    /// description` when `long`, skipping parts that are absent.
    pub fn line(&self, long: bool) -> String {
        let mut line = self.email.clone();
        if long {
            if let Some(name) = &self.name {
                line.push_str(&format!(" ({name})"));
            }
            if let Some(description) = &self.description {
                line.push_str(&format!(" - {description}"));
            }
        }
        line
    }
}

/// Every `<maintainer>` block of `xml` in document order, `<upstream>`
/// entries included. Pair with [`without_upstream`] for the package's own
/// maintainers.
pub fn maintainers(xml: &str) -> Vec<Maintainer> {
    raw_block(xml, "maintainer")
        .into_iter()
        .map(|body| Maintainer {
            email: tag_body(&body, "email")
                .map(|s| s.trim().to_string())
                .unwrap_or_default(),
            name: tag_body(&body, "name")
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
            description: tag_body(&body, "description")
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
        })
        .collect()
}

/// The e-mail addresses of [`maintainers`], dropping blocks without one:
/// what the tree applets list and match `--maintainer` against.
pub fn maintainer_emails(xml: &str) -> Vec<String> {
    maintainers(xml)
        .into_iter()
        .map(|m| m.email)
        .filter(|e| !e.is_empty())
        .collect()
}

/// The `<herd>` names of `xml` in document order. Portage's query matcher
/// reads `<maintainer>` e-mails only; herds ride along for completeness.
pub fn herds(xml: &str) -> Vec<String> {
    blocks(xml, "herd")
        .into_iter()
        .map(|(_, text)| text.trim().to_string())
        .filter(|h| !h.is_empty())
        .collect()
}

/// `xml` with its `<upstream>...</upstream>` blocks removed, for the
/// package-maintainer view (`equery meta` keeps upstream entries separate).
pub fn without_upstream(xml: &str) -> String {
    let mut out = String::new();
    let mut rest = xml;
    while let Some(i) = rest.find("<upstream") {
        out.push_str(&rest[..i]);
        match rest[i..].find("</upstream>") {
            Some(e) => rest = &rest[i + e + "</upstream>".len()..],
            None => return out,
        }
    }
    out.push_str(rest);
    out
}

/// The raw inside of every `<tag>...</tag>` block in `s`, inner tags kept.
fn raw_block(s: &str, tag: &str) -> Vec<String> {
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    let mut out = Vec::new();
    let mut rest = s;
    while let Some(i) = rest.find(&open) {
        let after = &rest[i + open.len()..];
        let Some(gt) = after.find('>') else {
            break;
        };
        let body = &after[gt + 1..];
        let Some(end) = body.find(&close) else {
            break;
        };
        out.push(body[..end].to_string());
        rest = &body[end + close.len()..];
    }
    out
}

/// The `(attributes, text)` of every `<tag ...>text</tag>` in `s`.
fn blocks(s: &str, tag: &str) -> Vec<(String, String)> {
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    let mut out = Vec::new();
    let mut rest = s;
    while let Some(i) = rest.find(&open) {
        let after = &rest[i + open.len()..];
        if !after.starts_with([' ', '>', '\t', '\n', '/']) {
            rest = after;
            continue;
        }
        let Some(gt) = after.find('>') else {
            break;
        };
        let attrs = &after[..gt];
        if attrs.ends_with('/') {
            rest = &after[gt + 1..];
            continue;
        }
        let body = &after[gt + 1..];
        let Some(end) = body.find(&close) else {
            break;
        };
        out.push((attrs.to_string(), strip_tags(&body[..end])));
        rest = &body[end + close.len()..];
    }
    out
}

/// The text of the first `<tag>...</tag>` in `s`, with entities resolved and
/// inner tags removed.
fn tag_body(s: &str, tag: &str) -> Option<String> {
    blocks(s, tag).into_iter().next().map(|(_, b)| b)
}

/// `text` without tags, entities resolved.
fn strip_tags(text: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for c in text.chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maintainers_reads_name_email_and_herd() {
        let xml = "<pkgmetadata><herd>testherd</herd>\
            <maintainer type=\"person\"><email>alice@example.com</email>\
            <name>Alice</name><description>Lead</description></maintainer>\
            <upstream><maintainer><email>u@v</email></maintainer></upstream>\
            </pkgmetadata>";
        let all = maintainers(xml);
        assert_eq!(all.len(), 2);
        assert_eq!(
            all[0],
            Maintainer {
                email: "alice@example.com".to_string(),
                name: Some("Alice".to_string()),
                description: Some("Lead".to_string()),
            }
        );
        assert_eq!(all[0].line(true), "alice@example.com (Alice) - Lead");
        assert_eq!(all[0].line(false), "alice@example.com");
        assert_eq!(maintainer_emails(xml), ["alice@example.com", "u@v"]);
        assert_eq!(herds(xml), ["testherd"]);
        let pkg = maintainers(&without_upstream(xml));
        assert_eq!(pkg, [all[0].clone()]);
    }

    #[test]
    fn maintainer_emails_skips_blocks_without_an_address() {
        let xml = "<pkgmetadata><maintainer type=\"person\"><name>No mail</name></maintainer>\
            <maintainer><email>  a@b  </email></maintainer></pkgmetadata>";
        assert_eq!(maintainer_emails(xml), ["a@b"]);
        assert_eq!(maintainers(xml).len(), 2);
    }
}
