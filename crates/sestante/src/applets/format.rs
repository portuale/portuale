//! The `-F` format strings of the q* applets: `%{X}` prints a part of an
//! atom or `<unset>`, `%[X]` prints the part or nothing.

use super::atom_split::Split;

/// The value of one placeholder; `None` when the atom has no such part.
fn value(name: &str, s: &Split, brace: bool) -> Option<String> {
    let nonempty = |x: &str| (!x.is_empty()).then(|| x.to_string());
    let name_ver = |sep: Option<String>| match sep {
        Some(v) => format!("{}-{v}", s.pn),
        None => s.pn.clone(),
    };
    match name {
        // The bracket form is for building `cat/name`: it carries the slash.
        "" | "CATEGORY" | "CAT" if !brace => s.category.as_ref().map(|c| format!("{c}/")),
        "" | "CATEGORY" | "CAT" => s.category.clone(),
        "PN" => Some(s.pn.clone()),
        "PV" => s.pv.clone(),
        // PMS: PR is `r0` when the version has no revision; `%[PR]` shows only a written one.
        "PR" if brace => {
            s.pv.as_ref()
                .map(|_| s.pr.clone().unwrap_or_else(|| "r0".into()))
        }
        "PR" => s.pr.clone(),
        "PVR" => s.pvr(),
        "PF" => Some(name_ver(s.pvr())),
        "P" => Some(name_ver(s.pv.clone())),
        "SLOT" => s.slot.clone(),
        "SUBSLOT" => s.subslot.clone(),
        "REPO" => s.repo.clone(),
        "pfx" => nonempty(&s.pfx),
        "sfx" => nonempty(&s.sfx),
        // The split model carries no use dependencies, so `%{USE}` is unset.
        "USE" => None,
        other => Some(format!("<BAD:{other}>")),
    }
}

/// `%{X}` is replaced by the part, or `<unset>`; `%[X]` by the part, or
/// nothing. An unknown field prints `<BAD:X>`, and a `%` that starts no
/// placeholder is dropped. An unterminated opener is dropped with it, and the
/// rest stays literal.
pub fn expand(format: &str, s: &Split) -> String {
    let mut o = String::new();
    let mut rest = format;
    while let Some(i) = rest.find('%') {
        o.push_str(&rest[..i]);
        let tail = &rest[i + 1..];
        let (close, unset, brace) = match tail.chars().next() {
            Some('{') => ('}', "<unset>", true),
            Some('[') => (']', "", false),
            _ => {
                rest = tail;
                continue;
            }
        };
        let Some(end) = tail.find(close) else {
            o.push_str(&tail[1..]);
            return o;
        };
        o.push_str(&value(&tail[1..end], s, brace).unwrap_or_else(|| unset.to_string()));
        rest = &tail[end + 1..];
    }
    o.push_str(rest);
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fmt(f: &str, atom: &str) -> String {
        expand(f, &Split::parse(atom).unwrap())
    }

    #[test]
    fn default_format_matches_the_documented_columns() {
        assert_eq!(
            fmt(
                "%{CATEGORY} %{PN} %{PV} %[PR] %[SLOT] %[pfx] %[sfx]",
                "sys-apps/portage-3.0.83-r1"
            ),
            "sys-apps portage 3.0.83 r1   "
        );
        assert_eq!(
            fmt(
                "%{CATEGORY} %{PN} %{PV} %[PR] %[SLOT] %[pfx] %[sfx]",
                ">=dev-lang/python-3.12.1:3.12"
            ),
            "dev-lang python 3.12.1  3.12 >= "
        );
        assert_eq!(
            fmt(
                "%{CATEGORY} %{PN} %{PV} %[PR] %[SLOT] %[pfx] %[sfx]",
                "app-shells/bash"
            ),
            "app-shells bash <unset>    "
        );
    }

    #[test]
    fn braces_print_unset_and_brackets_print_nothing() {
        assert_eq!(fmt("%{PR}|%[PR]|%{SLOT}|%[SLOT]", "a/b-1"), "r0||<unset>|");
        assert_eq!(
            fmt("%{PVR}|%{PF}|%{P}", "a/b-1.2-r3"),
            "1.2-r3|b-1.2-r3|b-1.2"
        );
    }

    #[test]
    fn a_bracket_category_ends_in_a_slash_and_a_brace_one_does_not() {
        let s = Split::parse("sys-apps/sed-4.10-r1").unwrap();
        assert_eq!(expand("%[CATEGORY]%[PN]", &s), "sys-apps/sed");
        assert_eq!(expand("%{CATEGORY}|%{PN}", &s), "sys-apps|sed");
        let bare = Split::parse("sed").unwrap();
        assert_eq!(expand("%[CATEGORY]%[PN]", &bare), "sed");
    }

    #[test]
    fn unknown_variables_print_bad_inline() {
        let s = Split::parse("a/b").unwrap();
        assert_eq!(expand("%{NOPE}", &s), "<BAD:NOPE>");
        assert_eq!(expand("%[NOPE]", &s), "<BAD:NOPE>");
        assert_eq!(expand("x%{NOPE}y", &s), "x<BAD:NOPE>y");
    }

    #[test]
    fn a_lone_percent_is_dropped() {
        let s = Split::parse("a/b").unwrap();
        assert_eq!(expand("a%b", &s), "ab");
        assert_eq!(expand("abc%", &s), "abc");
        assert_eq!(expand("%%", &s), "");
        assert_eq!(expand("%", &s), "");
    }

    #[test]
    fn an_unterminated_placeholder_loses_its_opener() {
        let s = Split::parse("a/b-1").unwrap();
        assert_eq!(expand("%{PN", &s), "PN");
        assert_eq!(expand("%[PN", &s), "PN");
        assert_eq!(expand("x%{PN", &s), "xPN");
        assert_eq!(expand("%{", &s), "");
    }

    #[test]
    fn an_empty_name_is_the_category() {
        let s = Split::parse("sys-apps/sed-4.10-r1").unwrap();
        assert_eq!(expand("%{}", &s), "sys-apps");
        assert_eq!(expand("%{USE}", &s), "<unset>");
        assert_eq!(expand("%[USE]", &s), "");
    }
}
