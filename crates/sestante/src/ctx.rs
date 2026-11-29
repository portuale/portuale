//! The read-only view of the installed-package database that applets get.
//!
//! [`ReadDb`] wraps an [`InstalledDb`] and offers only reads. The write
//! methods of the trait (`begin_write` and the rest) are not reachable from
//! it, so no applet can change the database; the SQLite and redb backends
//! are also opened read-only.

use portage_vdb::{BackendKind, EntryKey, FilesDb, InstalledDb};

use crate::common::{Common, VdbSpec};

/// An installed-package database that can only be read.
pub struct ReadDb {
    db: Box<dyn InstalledDb>,
}

impl ReadDb {
    /// Opens the database `common` names, never creating or writing it.
    ///
    /// # Errors
    /// The path is missing or not a database, or this build lacks the backend.
    pub fn open(common: &Common) -> Result<ReadDb, String> {
        let db: Box<dyn InstalledDb> = match &common.vdb {
            VdbSpec::Files => Box::new(FilesDb::new(&common.root)),
            VdbSpec::Sqlite(p) => open_sqlite(p)?,
            VdbSpec::Redb(p) => open_redb(p)?,
        };
        Ok(ReadDb { db })
    }

    /// Wraps an already opened backend.
    pub fn from_backend(db: Box<dyn InstalledDb>) -> ReadDb {
        ReadDb { db }
    }

    /// Which backend this is.
    pub fn kind(&self) -> BackendKind {
        self.db.kind()
    }

    /// Every installed package, sorted by category then `pf`.
    ///
    /// # Errors
    /// The database cannot be read.
    pub fn entries(&self) -> Result<Vec<EntryKey>, String> {
        let mut v = self.db.entries().map_err(|e| e.to_string())?;
        v.sort_by(|a, b| (&a.category, &a.pf).cmp(&(&b.category, &b.pf)));
        Ok(v)
    }

    /// Entries a merge left half done, sorted.
    ///
    /// # Errors
    /// The database cannot be read.
    pub fn pending_entries(&self) -> Result<Vec<EntryKey>, String> {
        self.db.pending_entries().map_err(|e| e.to_string())
    }

    /// One metadata field of `key`; `""` when the field is empty or missing.
    ///
    /// # Errors
    /// The database cannot be read.
    pub fn field(&self, key: &EntryKey, name: &str) -> Result<String, String> {
        Ok(self
            .db
            .aux_get(key, name)
            .map_err(|e| e.to_string())?
            .unwrap_or_default())
    }

    /// Every `(path, package)` pair where a package's `CONTENTS` records one
    /// of `paths`.
    ///
    /// # Errors
    /// The database cannot be read.
    pub fn owners(&self, paths: &[&[u8]]) -> Result<Vec<(Vec<u8>, EntryKey)>, String> {
        self.db.owners(paths).map_err(|e| e.to_string())
    }

    /// The directory of `key` in a `files` database, `None` on the others.
    pub fn entry_dir(&self, key: &EntryKey) -> Option<std::path::PathBuf> {
        self.db.entry_path(key)
    }

    /// The file `name` of `key`'s entry; `None` when the entry has no such file.
    ///
    /// # Errors
    /// The database cannot be read.
    pub fn file(&self, key: &EntryKey, name: &str) -> Result<Option<Vec<u8>>, String> {
        self.db.read_file(key, name).map_err(|e| e.to_string())
    }

    /// The `CONTENTS` text of `key`, empty when the entry has none.
    ///
    /// # Errors
    /// The database cannot be read.
    pub fn contents(&self, key: &EntryKey) -> Result<String, String> {
        let bytes = self
            .db
            .read_file(key, "CONTENTS")
            .map_err(|e| e.to_string())?
            .unwrap_or_default();
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }
}

#[cfg(feature = "vdb-sqlite")]
fn open_sqlite(p: &std::path::Path) -> Result<Box<dyn InstalledDb>, String> {
    portage_vdb::SqliteDb::open_readonly(p)
        .map(|d| Box::new(d) as Box<dyn InstalledDb>)
        .map_err(|e| format!("{}: {e}", p.display()))
}

#[cfg(not(feature = "vdb-sqlite"))]
fn open_sqlite(_: &std::path::Path) -> Result<Box<dyn InstalledDb>, String> {
    Err("sqlite: this sestante was built without the vdb-sqlite feature".into())
}

#[cfg(feature = "vdb-redb")]
fn open_redb(p: &std::path::Path) -> Result<Box<dyn InstalledDb>, String> {
    portage_vdb::RedbDb::open_readonly(p)
        .map(|d| Box::new(d) as Box<dyn InstalledDb>)
        .map_err(|e| format!("{}: {e}", p.display()))
}

#[cfg(not(feature = "vdb-redb"))]
fn open_redb(_: &std::path::Path) -> Result<Box<dyn InstalledDb>, String> {
    Err("redb: this sestante was built without the vdb-redb feature".into())
}
