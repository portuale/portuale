//! Rewriting a libtool `.la` file's `dependency_libs` (Portage's `lafilefixer`).

use regex::bytes::Regex;
use std::sync::LazyLock;

static DEP_LIBS_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^dependency_libs='([^']*)'$").expect("static regex is valid"));
static INH_LINK_FLAGS_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^inherited_linker_flags='([^']*)'$").expect("static regex is valid")
});
static X11_LOCAL_SUB: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"X11R6/lib|local/lib").expect("static regex is valid"));
static PKGCONFIG_SUB1: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"usr/lib[^/]*/pkgconfig/\.\./\.\.").expect("static regex is valid")
});
static PKGCONFIG_SUB2: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?P<usrlib>usr/lib[^/]*)/pkgconfig/\.\.").expect("static regex is valid")
});
static FLAG_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:-mt|-mthreads|-kthread|-Kthread|-pthread|-pthreads|--thread-safe|-threads)")
        .expect("static regex is valid")
});

/// Rewrites `contents` the way `dev-util/lafilefixer` does: turns `.la`
/// entries into `-l`/`-L`, de-duplicates, moves thread flags into
/// `inherited_linker_flags` when present, and reorders `-R`/`-L`/`-l`.
/// Returns `None` when nothing needed to change.
// Portage: util/lafilefixer.py, rewrite_lafile
pub(crate) fn rewrite_lafile(contents: &[u8]) -> Result<Option<Vec<u8>>, String> {
    let LafileFields {
        dep_libs,
        inh_link_flags,
    } = parse_lafile_contents(contents)?;
    let dep_libs = dep_libs.ok_or_else(|| "missing or invalid dependency_libs".to_string())?;

    let mut new_dep_libs: Vec<Vec<u8>> = Vec::new();
    let mut new_inh: Vec<Vec<u8>> = inh_link_flags
        .map(|v| split_words(v).into_iter().map(<[u8]>::to_vec).collect())
        .unwrap_or_default();
    let mut librpath: Vec<Vec<u8>> = Vec::new();
    let mut libladir: Vec<Vec<u8>> = Vec::new();

    for entry in split_words(dep_libs) {
        if entry.starts_with(b"-l") {
            push_unique(&mut new_dep_libs, entry.to_vec());
        } else if entry.ends_with(b".la") {
            let (dirname, basename) = split_path(entry);
            if dirname.is_empty() || !basename.starts_with(b"lib") {
                push_unique(&mut new_dep_libs, entry.to_vec());
            } else {
                let mut lib = b"-l".to_vec();
                if basename.len() > 6 {
                    lib.extend_from_slice(&basename[3..basename.len() - 3]);
                }
                push_unique(&mut new_dep_libs, lib);
                let mut ladir = b"-L".to_vec();
                ladir.extend_from_slice(dirname);
                push_unique(&mut libladir, ladir);
            }
        } else if entry.starts_with(b"-L") {
            let mut ladir = entry.to_vec();
            ladir = X11_LOCAL_SUB.replace_all(&ladir, &b"lib"[..]).into_owned();
            ladir = PKGCONFIG_SUB1.replace_all(&ladir, &b"usr"[..]).into_owned();
            ladir = PKGCONFIG_SUB2
                .replace_all(&ladir, &b"${usrlib}"[..])
                .into_owned();
            push_unique(&mut libladir, ladir);
        } else if entry.starts_with(b"-R") {
            push_unique(&mut librpath, entry.to_vec());
        } else if FLAG_RE.is_match(entry) {
            if inh_link_flags.is_some() {
                push_unique(&mut new_inh, entry.to_vec());
            } else {
                push_unique(&mut new_dep_libs, entry.to_vec());
            }
        } else {
            return Err(format!(
                "Error: Unexpected entry '{}' in 'dependency_libs'",
                String::from_utf8_lossy(entry)
            ));
        }
    }

    let expected_dep_libs = join_sections(&[&librpath, &libladir, &new_dep_libs]);
    let expected_inh = join_sections(&[&new_inh]);

    let mut changed = false;
    let mut out = contents.to_vec();
    if dep_libs != expected_dep_libs.as_slice() {
        let old = [b"dependency_libs='".as_slice(), dep_libs, b"'"].concat();
        let new = [b"dependency_libs='".as_slice(), &expected_dep_libs, b"'"].concat();
        out = replace_bytes(&out, &old, &new);
        changed = true;
    }
    if let Some(inh) = inh_link_flags
        && inh != expected_inh.as_slice()
    {
        let old = [b"inherited_linker_flags='".as_slice(), inh, b"'"].concat();
        let new = [b"inherited_linker_flags='".as_slice(), &expected_inh, b"'"].concat();
        out = replace_bytes(&out, &old, &new);
        changed = true;
    }
    Ok(changed.then_some(out))
}

struct LafileFields<'a> {
    dep_libs: Option<&'a [u8]>,
    inh_link_flags: Option<&'a [u8]>,
}

fn parse_lafile_contents(contents: &[u8]) -> Result<LafileFields<'_>, String> {
    let mut dep_libs = None;
    let mut inh_link_flags = None;
    for line in contents.split(|b| *b == b'\n') {
        if let Some(caps) = DEP_LIBS_RE.captures(line) {
            if dep_libs.is_some() {
                return Err("duplicated dependency_libs entry".to_string());
            }
            dep_libs = caps.get(1).map(|m| m.as_bytes());
            continue;
        }
        if let Some(caps) = INH_LINK_FLAGS_RE.captures(line) {
            if inh_link_flags.is_some() {
                return Err("duplicated inherited_linker_flags entry".to_string());
            }
            inh_link_flags = caps.get(1).map(|m| m.as_bytes());
        }
    }
    Ok(LafileFields {
        dep_libs,
        inh_link_flags,
    })
}

/// ASCII-whitespace split, like Python `bytes.split()`.
fn split_words(bytes: &[u8]) -> Vec<&[u8]> {
    bytes
        .split(|b| b.is_ascii_whitespace())
        .filter(|w| !w.is_empty())
        .collect()
}

/// Python `os.path.split` on the last `/`: `(b"", name)` without one.
fn split_path(entry: &[u8]) -> (&[u8], &[u8]) {
    match entry.iter().rposition(|b| *b == b'/') {
        Some(0) => (b"/", &entry[1..]),
        Some(i) => (&entry[..i], &entry[i + 1..]),
        None => (b"", entry),
    }
}

fn push_unique(list: &mut Vec<Vec<u8>>, item: Vec<u8>) {
    if !list.contains(&item) {
        list.push(item);
    }
}

/// Joins the non-empty sections, each prefixed with one space.
fn join_sections(sections: &[&[Vec<u8>]]) -> Vec<u8> {
    let mut out = Vec::new();
    for section in sections {
        if section.is_empty() {
            continue;
        }
        out.push(b' ');
        for (i, item) in section.iter().enumerate() {
            if i > 0 {
                out.push(b' ');
            }
            out.extend_from_slice(item);
        }
    }
    out
}

fn replace_bytes(haystack: &[u8], needle: &[u8], replacement: &[u8]) -> Vec<u8> {
    if needle.is_empty() {
        return haystack.to_vec();
    }
    let mut out = Vec::with_capacity(haystack.len());
    let mut i = 0;
    while i < haystack.len() {
        if haystack[i..].starts_with(needle) {
            out.extend_from_slice(replacement);
            i += needle.len();
        } else {
            out.push(haystack[i]);
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_lafiles_are_not_changed() {
        for clean in [
            b"dlname='libfoo.so.1'\nlibrary_names='libfoo.so.1.0.2 libfoo.so.1 libfoo.so'\n\
              old_library='libpdf.a'\ndependency_libs=' -lm'\ncurrent=6\nage=0\n\
              revision=2\ninstalled=yes\ndlopen=''\ndlpreopen=''\nlibdir='/usr/lib64'\n"
                .as_slice(),
            b"dependency_libs=' liba.la /usr/lib64/bar.la -lc'\n".as_slice(),
        ] {
            assert_eq!(rewrite_lafile(clean), Ok(None));
        }
    }

    #[test]
    fn la_entries_become_l_and_big_l_and_duplicates_are_removed() {
        let original =
            b"dlname='libfoo.so.1'\nlibrary_names='libfoo.so.1.0.2 libfoo.so.1 libfoo.so'\n\
            old_library='libpdf.a'\ndependency_libs=' /usr/lib64/liba.la /usr/lib64/libb.la -lc'\n";
        let expected =
            b"dlname='libfoo.so.1'\nlibrary_names='libfoo.so.1.0.2 libfoo.so.1 libfoo.so'\n\
            old_library='libpdf.a'\ndependency_libs=' -L/usr/lib64 -la -lb -lc'\n";
        assert_eq!(rewrite_lafile(original), Ok(Some(expected.to_vec())));
    }

    #[test]
    fn thread_flags_move_to_inherited_linker_flags_when_present() {
        let original = b"dependency_libs=' /usr/lib64/liba.la -pthread /usr/lib64/libb.la -lc'\n\
            inherited_linker_flags=''\n";
        let expected = b"dependency_libs=' -L/usr/lib64 -la -lb -lc'\n\
            inherited_linker_flags=' -pthread'\n";
        assert_eq!(rewrite_lafile(original), Ok(Some(expected.to_vec())));
    }

    #[test]
    fn rpaths_precede_big_l_and_duplicates_are_removed() {
        let original =
            b"dependency_libs=' /usr/lib64/liba.la -R/usr/lib64 /usr/lib64/libb.la -lc'\n";
        let expected = b"dependency_libs=' -R/usr/lib64 -L/usr/lib64 -la -lb -lc'\n";
        assert_eq!(rewrite_lafile(original), Ok(Some(expected.to_vec())));

        let original = b"dependency_libs=' /usr/lib64/liba.la /usr/lib64/libc.la -pthread -mt -L/usr/lib -R/usr/lib64 -lc /usr/lib64/libb.la -lc'\n\
            inherited_linker_flags=' -pthread -pthread'\n";
        let expected = b"dependency_libs=' -R/usr/lib64 -L/usr/lib64 -L/usr/lib -la -lc -lb'\n\
            inherited_linker_flags=' -pthread -pthread -mt'\n";
        assert_eq!(rewrite_lafile(original), Ok(Some(expected.to_vec())));
    }

    #[test]
    fn big_l_rewrites_pkgconfig_and_x11_paths() {
        for (original, expected) in [
            (
                b"dependency_libs=' -L/usr/X11R6/lib'\n".as_slice(),
                b"dependency_libs=' -L/usr/lib'\n".as_slice(),
            ),
            (
                b"dependency_libs=' -L/usr/local/lib'\n".as_slice(),
                b"dependency_libs=' -L/usr/lib'\n".as_slice(),
            ),
            (
                b"dependency_libs=' -L/usr/lib64/pkgconfig/../..'\n".as_slice(),
                b"dependency_libs=' -L/usr'\n".as_slice(),
            ),
            (
                b"dependency_libs=' -L/usr/lib/pkgconfig/..'\n".as_slice(),
                b"dependency_libs=' -L/usr/lib'\n".as_slice(),
            ),
            (
                b"dependency_libs=' -L/usr/lib/pkgconfig/../.. -L/usr/lib/pkgconfig/..'\n"
                    .as_slice(),
                b"dependency_libs=' -L/usr -L/usr/lib'\n".as_slice(),
            ),
        ] {
            assert_eq!(rewrite_lafile(original), Ok(Some(expected.to_vec())));
        }
    }

    #[test]
    fn broken_lafiles_are_errors() {
        for broken in [
            b"".as_slice(),
            b"dlname='libfoo.so.1'\ncurrent=6\nage=0\nrevision=2\n".as_slice(),
            b"dependency_libs=' /usr/lib64/liba.la -lc' \n".as_slice(),
            b"dependency_libs=' /usr/lib64/liba.la -lc\n".as_slice(),
            b"dependency_libs=' /usr/lib64/liba.la -lc /-lstdc++'\n".as_slice(),
            b"dependency_libs=' /usr/lib64/liba.la'\ndependency_libs=' /usr/lib64/liba.la'\n"
                .as_slice(),
            b"inherited_linker_flags=''\ninherited_linker_flags=''\ndependency_libs=' -lm'\n"
                .as_slice(),
        ] {
            assert!(rewrite_lafile(broken).is_err(), "{broken:?}");
        }
    }
}
