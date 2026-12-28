//! The small line-oriented database `emirrordist` keeps beside its logs.
//!
//! One format for the deletion, recycle, distfiles and content maps:
//! a header line, then one `key<TAB>value` row per line, keys sorted.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// The first line of every database this module writes.
const HEADER: &str = "# sestante emirrordist db 1";

/// One database file, loaded in memory and written back atomically.
pub(super) struct Db {
    path: PathBuf,
    rows: BTreeMap<String, String>,
    dry: bool,
}

impl Db {
    /// Opens `path`; a missing file is an empty map.
    ///
    /// # Errors
    /// The file exists but is not this format: it is never read as empty and
    /// never overwritten.
    pub(super) fn open(path: &Path, dry: bool) -> Result<Db, String> {
        let text = match fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Db {
                    path: path.to_path_buf(),
                    rows: BTreeMap::new(),
                    dry,
                });
            }
            Err(e) => return Err(format!("{}: {e}", path.display())),
        };
        let mut lines = text.lines();
        if lines.next() != Some(HEADER) {
            return Err(format!(
                "{}: not a sestante emirrordist database (expected {:?}), refused",
                path.display(),
                HEADER
            ));
        }
        let mut rows = BTreeMap::new();
        for line in lines {
            let Some((k, v)) = line.split_once('\t') else {
                return Err(format!(
                    "{}: malformed row {line:?} in sestante emirrordist database, refused",
                    path.display()
                ));
            };
            rows.insert(k.to_string(), v.to_string());
        }
        Ok(Db {
            path: path.to_path_buf(),
            rows,
            dry,
        })
    }

    pub(super) fn get(&self, key: &str) -> Option<&str> {
        self.rows.get(key).map(String::as_str)
    }

    pub(super) fn set(&mut self, key: &str, value: &str) {
        self.rows.insert(key.to_string(), value.to_string());
    }

    pub(super) fn remove(&mut self, key: &str) {
        self.rows.remove(key);
    }

    /// The keys, sorted.
    pub(super) fn keys(&self) -> impl Iterator<Item = &String> {
        self.rows.keys()
    }

    /// Writes the file: a temporary file beside it, then a rename. A dry run
    /// never writes.
    ///
    /// # Errors
    /// A key or value contains a tab or a newline, or the write fails.
    pub(super) fn commit(&self) -> Result<(), String> {
        if self.dry {
            return Ok(());
        }
        for (k, v) in &self.rows {
            if [k, v].iter().any(|s| s.contains(['\t', '\n'])) {
                return Err(format!(
                    "{}: a database key or value contains a tab or a newline, refused",
                    self.path.display()
                ));
            }
        }
        let mut text = String::from(HEADER);
        text.push('\n');
        for (k, v) in &self.rows {
            text.push_str(k);
            text.push('\t');
            text.push_str(v);
            text.push('\n');
        }
        let mut tmp = self.path.as_os_str().to_os_string();
        tmp.push(".emirrordist-tmp");
        let tmp = PathBuf::from(tmp);
        fs::write(&tmp, text)
            .and_then(|()| fs::rename(&tmp, &self.path))
            .map_err(|e| {
                let _ = fs::remove_file(&tmp);
                format!("{}: {e}", self.path.display())
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> portage_util::TempDir {
        portage_util::TempDir::new(&format!("sestante-db-{name}"))
    }

    #[test]
    fn round_trips_sorted_and_atomic() {
        let dir = scratch("round-trip");
        let path = dir.join("db");
        let mut db = Db::open(&path, false).unwrap();
        db.set("b", "2");
        db.set("a", "1");
        db.commit().unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            format!("{HEADER}\na\t1\nb\t2\n")
        );
        assert!(!path.with_extension("db.emirrordist-tmp").exists());
        let db = Db::open(&path, false).unwrap();
        assert_eq!(db.get("a"), Some("1"));
        let mut db = db;
        db.remove("a");
        db.commit().unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            format!("{HEADER}\nb\t2\n")
        );
    }

    #[test]
    fn refuses_tabs_and_newlines() {
        let dir = scratch("tabs");
        let path = dir.join("db");
        let mut db = Db::open(&path, false).unwrap();
        db.set("a\tb", "1");
        assert!(db.commit().is_err());
        assert!(!path.exists());
        let mut db = Db::open(&path, false).unwrap();
        db.set("a", "1\n2");
        assert!(db.commit().is_err());
    }

    #[test]
    fn dry_run_never_writes() {
        let dir = scratch("dry");
        let path = dir.join("db");
        let mut db = Db::open(&path, true).unwrap();
        db.set("a", "1");
        db.commit().unwrap();
        assert!(!path.exists());
    }

    #[test]
    fn refuses_a_foreign_file() {
        let dir = scratch("foreign");
        let path = dir.join("db");
        fs::write(&path, b"\x00\x01other\n").unwrap();
        let err = Db::open(&path, false).err().unwrap();
        assert!(err.contains("not a sestante emirrordist database"), "{err}");
        assert_eq!(fs::read(&path).unwrap(), b"\x00\x01other\n");
    }
}
