//! How `eix` writes a package: version tags, flag lists and the version lines.
//! Colour is only the leading status mark in bold, and only when the caller
//! says the output wants it; `--json`, `--format` and `--only-names` stay plain.

use std::collections::BTreeMap;

use super::eixdb::{Package, Version};

/// Wraps `s` in bold when `colour` is on, else returns it unchanged.
pub(crate) fn paint(colour: bool, s: &str) -> String {
    if colour {
        format!("\x1b[1m{s}\x1b[0m")
    } else {
        s.to_string()
    }
}

/// What the host system looks like to the tags: the architecture and the
/// `USE_EXPAND` variables.
pub struct Setting {
    pub arch: String,
    pub expand: Vec<String>,
}

/// The tag for the keywords of a version: nothing when stable, `~` when
/// testing, `-`, `-*`, `**`, `*` or `~*` otherwise.
pub fn stability(keywords: &str, arch: &str) -> &'static str {
    let words: Vec<&str> = keywords.split_whitespace().collect();
    let has = |w: &str| words.contains(&w);
    if has(arch) {
        ""
    } else if has(&format!("~{arch}")) {
        "~"
    } else if words.iter().any(|w| !w.starts_with(['~', '-'])) {
        "*"
    } else if words.iter().any(|w| w.starts_with('~')) {
        "~*"
    } else if has(&format!("-{arch}")) {
        "-"
    } else if has("-*") {
        "-*"
    } else {
        "**"
    }
}

/// `[M]`, `[P]` and the stability tag in front of a version.
pub fn tag(v: &Version, arch: &str) -> String {
    let mask = if v.mask & 1 != 0 {
        "[M]"
    } else if v.mask & 2 != 0 {
        "[P]"
    } else {
        ""
    };
    format!("{mask}{}", stability(&v.keywords, arch))
}

/// Whether a version could be picked by default: not masked and stable.
pub fn is_stable_visible(v: &Version, arch: &str) -> bool {
    v.mask & 3 == 0 && stability(&v.keywords, arch).is_empty()
}

/// The suffix naming a version's slot: nothing for slot `0`.
pub fn slot_suffix(slot: &str) -> String {
    if slot == "0" {
        String::new()
    } else {
        format!("({slot})")
    }
}

/// The marks for the `PROPERTIES` and `RESTRICT` words of an installed package.
pub fn marks_of_words(properties: &str, restrict: &str) -> String {
    let has = |text: &str, w: &str| text.split_whitespace().any(|x| x == w);
    let mut v = Version::default();
    for (i, w) in ["interactive", "live"].iter().enumerate() {
        if has(properties, w) {
            v.properties |= 1 << i;
        }
    }
    let words = [
        ("fetch", 0x20u64),
        ("mirror", 0x40),
        ("primaryuri", 0x80),
        ("binchecks", 0x01),
        ("strip", 0x02),
        ("test", 0x04),
        ("userpriv", 0x08),
        ("installsources", 0x10),
        ("bindist", 0x100),
        ("parallel", 0x200),
    ];
    for (w, bit) in words {
        if has(restrict, w) {
            v.restrict |= bit;
        }
    }
    marks(&v)
}

/// `*` and letters for the properties, `^` and letters for the restrictions.
pub fn marks(v: &Version) -> String {
    let mut s = String::new();
    let props: String = [(1u8, 'i'), (2, 'l')]
        .iter()
        .filter(|(b, _)| v.properties & b != 0)
        .map(|(_, c)| *c)
        .collect();
    if !props.is_empty() {
        s.push('*');
        s.push_str(&props);
    }
    let restrict: String = [
        (0x20u64, 'f'),
        (0x40, 'm'),
        (0x80, 'p'),
        (0x01, 'b'),
        (0x02, 's'),
        (0x04, 't'),
        (0x08, 'u'),
        (0x10, 'i'),
        (0x100, 'd'),
        (0x200, 'P'),
    ]
    .iter()
    .filter(|(b, _)| v.restrict & b != 0)
    .map(|(_, c)| *c)
    .collect();
    if !restrict.is_empty() {
        s.push('^');
        s.push_str(&restrict);
    }
    s
}

/// Flags split into plain ones and `USE_EXPAND` groups, each sorted by name.
/// `items` are `(flag, marker)`; the marker is `+`, `-` or empty.
pub fn flag_list(items: &[(String, &str)], expand: &[String]) -> String {
    list(items, expand, true)
}

/// Like [`flag_list`] but keeps the order of `items` inside each group.
pub fn flag_list_keep_order(items: &[(String, &str)], expand: &[String]) -> String {
    list(items, expand, false)
}

fn list(items: &[(String, &str)], expand: &[String], sort: bool) -> String {
    let mut vars: Vec<&String> = expand.iter().collect();
    vars.sort_by_key(|v| std::cmp::Reverse(v.len()));
    let mut plain: Vec<String> = Vec::new();
    let mut groups: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (flag, marker) in items {
        let owner = vars.iter().find(|v| {
            flag.strip_prefix(&format!("{}_", v.to_lowercase()))
                .is_some_and(|rest| !rest.is_empty())
        });
        match owner {
            Some(v) => {
                let value = &flag[v.len() + 1..];
                groups
                    .entry((*v).clone())
                    .or_default()
                    .push(format!("{marker}{value}"));
            }
            None => plain.push(format!("{marker}{flag}")),
        }
    }
    let by_name = |a: &String, b: &String| natural(&bare(a), &bare(b));
    if sort {
        plain.sort_by(by_name);
    }
    let mut out = plain;
    for (var, mut vals) in groups {
        if sort {
            vals.sort_by(by_name);
        }
        out.push(format!("{var}=\"{}\"", vals.join(" ")));
    }
    out.join(" ")
}

/// A flag without its `+`, `-` or `(+)` marker.
fn bare(s: &str) -> String {
    s.trim_start_matches("(+)")
        .trim_start_matches(['+', '-'])
        .to_string()
}

/// Compares names so that digit runs count by value (`d3d8` before `d3d10`);
/// everything else compares by character.
pub fn natural(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let (x, y) = (a.as_bytes(), b.as_bytes());
    let run =
        |s: &[u8], from: usize| from + s[from..].iter().take_while(|c| c.is_ascii_digit()).count();
    let (mut i, mut j) = (0, 0);
    loop {
        match (i == x.len(), j == y.len()) {
            (true, true) => return Ordering::Equal,
            (true, false) => return Ordering::Less,
            (false, true) => return Ordering::Greater,
            _ => {}
        }
        if x[i].is_ascii_digit() && y[j].is_ascii_digit() {
            let (ei, ej) = (run(x, i), run(y, j));
            let xt = a[i..ei].trim_start_matches('0');
            let yt = b[j..ej].trim_start_matches('0');
            let by_value = xt.len().cmp(&yt.len()).then_with(|| xt.cmp(yt));
            if by_value.is_ne() {
                // A name that goes on after equally long numbers is later than one
                // that ends there, whatever the numbers say.
                if xt.len() == yt.len() && (ei == x.len()) != (ej == y.len()) {
                    return (ej == y.len()).cmp(&(ei == x.len()));
                }
                return by_value;
            }
            (i, j) = (ei, ej);
        } else if x[i] != y[j] {
            return x[i].cmp(&y[j]);
        } else {
            i += 1;
            j += 1;
        }
    }
}

/// The flags of `versions` together, `+` for a default-on one and `(+)` when
/// only some of the occurrences are.
fn iuse_items(versions: &[&Version]) -> Vec<(String, &'static str)> {
    // For each flag: how often it is default-on and how often it occurs.
    let mut all: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    for v in versions {
        for w in v.iuse.split_whitespace() {
            let e = all
                .entry(w.trim_start_matches(['+', '-']).to_string())
                .or_default();
            e.0 += usize::from(w.starts_with('+'));
            e.1 += 1;
        }
    }
    all.into_iter()
        .map(|(n, (on, seen))| {
            let marker = match on {
                0 => "",
                _ if on == seen => "+",
                _ => "(+)",
            };
            (n, marker)
        })
        .collect()
}

/// The flags of all versions together.
pub fn collected_iuse(p: &Package, expand: &[String]) -> String {
    let all: Vec<&Version> = p.versions.iter().collect();
    flag_list(&iuse_items(&all), expand)
}

/// One version as it appears in a version list.
fn token(v: &Version, s: &Setting, suffix: bool) -> String {
    let sub = if suffix && v.slot.contains('/') {
        format!("({})", v.slot)
    } else {
        String::new()
    };
    format!("{}{}{sub}{}", tag(v, &s.arch), v.string(), marks(v))
}

/// The "Available versions" text after the title, possibly over several lines.
pub fn available(p: &Package, s: &Setting) -> String {
    let slot_name = |v: &Version| v.slot.split('/').next().unwrap_or("").to_string();
    let iuse = collected_iuse(p, &s.expand);
    if p.versions.iter().all(|v| slot_name(v) == "0") {
        let mut t: Vec<String> = p.versions.iter().map(|v| token(v, s, true)).collect();
        if !iuse.is_empty() {
            t.push(format!("{{{iuse}}}"));
        }
        return t.join(" ");
    }
    // Slots in order of their newest version.
    let mut groups: Vec<(String, Vec<&Version>)> = Vec::new();
    for v in &p.versions {
        let name = slot_name(v);
        match groups.iter_mut().find(|(n, _)| *n == name) {
            Some((_, vs)) => vs.push(v),
            None => groups.push((name, vec![v])),
        }
    }
    let lines: Vec<String> = groups
        .iter()
        .map(|(name, vs)| {
            let head = format!("({name})");
            let pad = if groups.len() == 1 {
                " ".to_string()
            } else {
                " ".repeat(7usize.saturating_sub(head.len()).max(1))
            };
            let toks: Vec<String> = vs.iter().map(|v| token(v, s, true)).collect();
            format!("{head}{pad}{}", toks.join(" "))
        })
        .collect();
    let mut out = if lines.len() == 1 {
        lines[0].clone()
    } else {
        format!("\n     {}", lines.join("\n     "))
    };
    if !iuse.is_empty() {
        out.push_str(&format!("\n       {{{iuse}}}"));
    }
    out
}

/// The best version for the compact form: the newest stable unmasked one,
/// else the newest testing unmasked one; `None` when there is none.
pub fn best<'a>(vs: &[&'a Version], s: &Setting) -> Option<&'a Version> {
    vs.iter()
        .rev()
        .find(|v| is_stable_visible(v, &s.arch))
        .or_else(|| {
            vs.iter()
                .rev()
                .find(|v| v.mask & 3 == 0 && stability(&v.keywords, &s.arch) == "~")
        })
        .copied()
}

/// A version with its tag and slot, as the compact form shows it.
pub fn compact_token(v: &Version, s: &Setting) -> String {
    format!("{}{}{}", tag(v, &s.arch), v.string(), slot_suffix(&v.slot))
}

/// The `-l` line of one version.
fn version_line(
    v: &Version,
    s: &Setting,
    subslot: bool,
    reasons: &dyn Fn(&Version) -> Vec<String>,
) -> String {
    let t = tag(v, &s.arch);
    let mut line = format!("       {t:<w$}{}", v.string(), w = (t.len() + 1).max(5));
    let slot = if subslot {
        slot_suffix_if_sub(v)
    } else {
        String::new()
    };
    let appendix = format!("{slot}{}", marks(v));
    if !appendix.is_empty() {
        // The appendix starts at column 22, or one space after a long version.
        let pad = 22usize.saturating_sub(line.len()).max(1);
        line.push_str(&" ".repeat(pad));
        line.push_str(&appendix);
    }
    let iuse = flag_list(&iuse_items(&[v]), &s.expand);
    if !iuse.is_empty() {
        line.push_str(&format!("\t[{iuse}]"));
    }
    if !v.required_use.is_empty() {
        line.push_str(&format!("\t[\"{}\"]", v.required_use));
    }
    for r in reasons(v) {
        line.push('\n');
        line.push_str(&r);
    }
    line
}

/// One line per version, for `-l`; `reasons` gives the mask comment of a version.
pub fn version_lines(
    p: &Package,
    s: &Setting,
    reasons: &dyn Fn(&Version) -> Vec<String>,
) -> String {
    let slot_name = |v: &Version| v.slot.split('/').next().unwrap_or("").to_string();
    let mut out = String::new();
    if p.versions.iter().all(|v| slot_name(v) == "0") {
        for v in &p.versions {
            out.push('\n');
            out.push_str(&version_line(v, s, true, reasons));
        }
        return out;
    }
    let mut groups: Vec<(String, Vec<&Version>)> = Vec::new();
    for v in &p.versions {
        let name = slot_name(v);
        match groups.iter_mut().find(|(n, _)| *n == name) {
            Some((_, vs)) => vs.push(v),
            None => groups.push((name, vec![v])),
        }
    }
    for (name, vs) in groups {
        out.push_str(&format!("\n     ({name})"));
        for v in vs {
            out.push('\n');
            out.push_str(&version_line(v, s, true, reasons));
        }
    }
    out
}

fn slot_suffix_if_sub(v: &Version) -> String {
    if v.slot.contains('/') {
        format!("({})", v.slot)
    } else {
        String::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keywords_give_tags() {
        assert_eq!(stability("amd64 x86", "amd64"), "");
        assert_eq!(stability("~amd64 x86", "amd64"), "~");
        assert_eq!(stability("x86", "amd64"), "*");
        assert_eq!(stability("~x86", "amd64"), "~*");
        assert_eq!(stability("", "amd64"), "**");
        assert_eq!(stability("-*", "amd64"), "-*");
    }

    #[test]
    fn flags_group_by_use_expand() {
        let items = vec![
            ("net".to_string(), "+"),
            ("abi_x86_64".to_string(), ""),
            ("abi_x86_32".to_string(), "+"),
            ("doc".to_string(), ""),
        ];
        assert_eq!(
            flag_list(&items, &["ABI_X86".to_string()]),
            "doc +net ABI_X86=\"+32 64\""
        );
    }

    #[test]
    fn natural_order_counts_numbers_by_value() {
        use std::cmp::Ordering::Less;
        assert_eq!(natural("d3d8", "d3d10"), Less);
        assert_eq!(natural("gfx90a", "gfx900"), Less);
        assert_eq!(natural("http-proxy", "http2"), Less);
        assert_eq!(natural("python3_15", "python3_14t"), Less);
    }
}
