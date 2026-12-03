//! The content database of a content-hash mirror: digest to distfile name
//! and back, both directions kept in the same [`Db`].

use std::path::Path;

use super::db::Db;

/// A content database over one [`Db`].
pub(super) struct ContentDb {
    db: Db,
}

impl ContentDb {
    /// Opens the underlying database; a missing file is empty.
    pub(super) fn open(path: &Path, dry: bool) -> Result<ContentDb, String> {
        Ok(ContentDb {
            db: Db::open(path, dry)?,
        })
    }

    /// Records `digest` (`<ALGO>:<hex>`) for `name`, both ways.
    pub(super) fn add(&mut self, digest: &str, name: &str) {
        self.db.set(&format!("digest:{digest}"), name);
        self.db.set(&format!("filename:{name}"), digest);
    }

    /// The distfile name a content digest belongs to.
    pub(super) fn name_of(&self, digest: &str) -> Option<&str> {
        self.db.get(&format!("digest:{digest}"))
    }

    /// The content digest of a distfile name.
    pub(super) fn digest_of(&self, name: &str) -> Option<&str> {
        self.db.get(&format!("filename:{name}"))
    }

    /// Removes both directions of `name`'s entry.
    pub(super) fn remove(&mut self, name: &str) {
        if let Some(digest) = self.digest_of(name).map(str::to_string) {
            self.db.remove(&format!("digest:{digest}"));
        }
        self.db.remove(&format!("filename:{name}"));
    }

    pub(super) fn commit(&self) -> Result<(), String> {
        self.db.commit()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn both_directions_stay_in_sync() {
        let dir = std::env::temp_dir().join(format!("sestante-content-db-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("content.db");
        let mut db = ContentDb::open(&path, false).unwrap();
        db.add("SHA256:aa", "a.tar");
        db.add("SHA256:bb", "b.tar");
        db.commit().unwrap();
        assert_eq!(db.name_of("SHA256:aa"), Some("a.tar"));
        assert_eq!(db.digest_of("a.tar"), Some("SHA256:aa"));
        db.remove("a.tar");
        assert_eq!(db.name_of("SHA256:aa"), None);
        assert_eq!(db.digest_of("a.tar"), None);
        assert_eq!(db.digest_of("b.tar"), Some("SHA256:bb"));
        db.commit().unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(!text.contains("a.tar"), "{text}");
        assert!(text.contains("b.tar"), "{text}");
    }
}
