//! One reader for the binary package directory: the `Packages` index and the
//! files beside it, with the package directory resolved from the config.

use std::path::{Path, PathBuf};

use crate::common::Common;

/// One binary package of `$PKGDIR`.
pub struct Bin {
    pub category: String,
    pub pf: String,
    pub slot: String,
    /// The repository named by the index entry (`""` when absent).
    pub repo: String,
    /// The build id named by the index entry (`""` when absent).
    pub build_id: String,
    /// `None` when the index names no file for the entry.
    pub path: Option<PathBuf>,
    pub bytes: u64,
}

impl Bin {
    /// `category/pf`.
    pub fn cpv(&self) -> String {
        format!("{}/{}", self.category, self.pf)
    }
}

/// `$PKGDIR`: `override_dir` (`-P`), else the configured one, below the
/// root of `common`.
pub fn pkgdir(common: &Common, override_dir: Option<&str>) -> PathBuf {
    if let Some(v) = override_dir {
        return PathBuf::from(v);
    }
    let cfg = crate::applets::useflags::profile_config(&common.root);
    let dir = if cfg.pkgdir.is_empty() {
        "/var/cache/binpkgs"
    } else {
        cfg.pkgdir.as_str()
    };
    common.root.join(dir.trim_start_matches('/'))
}

/// The packages of `dir`, from its `Packages` index and the files in it,
/// sorted by category, `pf` and path.
///
/// # Errors
/// The index or a package file cannot be read.
pub fn read(dir: &Path) -> Result<Vec<Bin>, String> {
    let entries = portage_binpkg::populate_local_pkgdir(dir, true, false)?;
    let mut v: Vec<Bin> = entries
        .iter()
        .filter_map(|e| {
            let cpv = e.get("CPV")?;
            let (category, pf) = cpv.split_once('/')?;
            let path = e.get("PATH").filter(|p| !p.is_empty()).map(|p| dir.join(p));
            let bytes = path
                .as_ref()
                .and_then(|p| std::fs::symlink_metadata(p).ok())
                .map(|m| m.len())
                .or_else(|| e.get("SIZE").and_then(|s| s.parse().ok()))
                .unwrap_or(0);
            Some(Bin {
                category: category.to_string(),
                pf: pf.to_string(),
                slot: e.get("SLOT").cloned().unwrap_or_else(|| "0".to_string()),
                repo: e.get("REPO").cloned().unwrap_or_default(),
                build_id: e.get("BUILD_ID").cloned().unwrap_or_default(),
                path,
                bytes,
            })
        })
        .collect();
    v.sort_by(|a, b| (&a.category, &a.pf, &a.path).cmp(&(&b.category, &b.pf, &b.path)));
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_returns_indexed_and_stray_files_sorted() {
        let fixtures =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/pkgdir");
        let dir = portage_util::TempDir::new("sestante-binpkgs-read");
        std::fs::create_dir_all(dir.join("dev-util")).unwrap();
        // Two real binary packages: one in the index, one stray beside it.
        std::fs::copy(
            fixtures.join("dev-util/f459-top-1.tbz2"),
            dir.join("dev-util/f459-top-1.tbz2"),
        )
        .unwrap();
        std::fs::copy(
            fixtures.join("dev-util/f459-good-1.tbz2"),
            dir.join("dev-util/f459-good-1.tbz2"),
        )
        .unwrap();
        std::fs::write(
            dir.join("Packages"),
            "TIMESTAMP: 0\nVERSION: 0\nPACKAGES: 1\n\nBUILD_ID: 1\nCPV: dev-util/f459-top-1\n\
             SLOT: 0\nPATH: dev-util/f459-top-1.tbz2\nSIZE: 1\n",
        )
        .unwrap();
        let bins = read(&dir).unwrap();
        let cpvs: Vec<String> = bins.iter().map(Bin::cpv).collect();
        assert_eq!(cpvs, vec!["dev-util/f459-good-1", "dev-util/f459-top-1"]);
        assert!(bins.iter().all(|b| b.bytes > 1));
        assert!(bins.iter().all(|b| b.path.is_some()));
    }
}
