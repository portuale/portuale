//! One `CONTENTS` list indexed by path, for ownership questions.

use crate::ebuild_merge::*;

/// The recorded paths of one installed package, and the recorded directories
/// by live inode, so a path spelled through a directory symlink still matches.
/// Portage: dbapi/vartree.py, dblink._match_contents
#[derive(Default)]
pub(crate) struct ContentsIndex {
    kinds: HashMap<String, &'static str>,
    parents: HashMap<(u64, u64), Vec<String>>,
}

impl ContentsIndex {
    pub(crate) fn new(root: &Path, text: &str) -> Self {
        let mut index = Self::default();
        let mut seen = HashSet::new();
        for entry in text.lines().filter_map(portage_vdb::parse_line) {
            let path = entry.path();
            index
                .kinds
                .entry(path.to_string())
                .or_insert_with(|| entry.kind());
            let (parent, _) = split_parent(path);
            if seen.insert(parent)
                && let Some(inode) = live_dir_inode(root, parent)
            {
                index
                    .parents
                    .entry(inode)
                    .or_default()
                    .push(parent.to_string());
            }
        }
        index
    }

    /// The index of the installed `category/pf`; empty when it has no `CONTENTS`.
    pub(crate) fn installed(root: &Path, category: &str, pf: &str) -> Self {
        read_contents_pf(root, category, pf)
            .map(|text| Self::new(root, &text))
            .unwrap_or_default()
    }

    /// The recorded path and kind behind `abs_path`: the path itself, or the
    /// same name under a recorded directory that is the same live directory.
    pub(crate) fn find(&self, root: &Path, abs_path: &str) -> Option<(&str, &'static str)> {
        let recorded = |path: &str| {
            self.kinds
                .get_key_value(path)
                .map(|(path, kind)| (path.as_str(), *kind))
        };
        recorded(abs_path).or_else(|| {
            let (parent, base) = split_parent(abs_path);
            self.parents
                .get(&live_dir_inode(root, parent)?)?
                .iter()
                .find_map(|dir| recorded(&format!("{dir}/{base}")))
        })
    }

    pub(crate) fn owns(&self, root: &Path, abs_path: &str) -> bool {
        self.find(root, abs_path).is_some()
    }
}

/// `/usr/bin/x` as (`/usr/bin`, `x`); the parent of a top-level path is empty.
pub(crate) fn split_parent(abs_path: &str) -> (&str, &str) {
    abs_path.rsplit_once('/').unwrap_or(("", abs_path))
}

/// `(dev, ino)` of the live directory `abs_dir` under `root`, links followed.
pub(crate) fn live_dir_inode(root: &Path, abs_dir: &str) -> Option<(u64, u64)> {
    let meta = std::fs::metadata(root.join(abs_dir.trim_start_matches('/'))).ok()?;
    Some((meta.dev(), meta.ino()))
}
