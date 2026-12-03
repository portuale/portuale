//! The client side of the `v2` pipe: an [`InstalledDb`] that forwards
//! the read methods the nine installed-DB `portageq` commands reach.
//!
//! Every other method, all writes included, fails locally with
//! [`Error::Invalid`] naming the method: no write request is ever sent,
//! so the merge's database cannot change through this handle.

use std::path::{Path, PathBuf};

use portage_vdb::{
    BackendKind, ConfigMemory, Counter, DepClass, DepRecord, EntryImage, EntryKey, Error, FileMeta,
    InstalledDb, PreservedLibs, PreservedLibsEntry, Result, Snapshot, World, WorldSets, WriteTxn,
};

/// An [`InstalledDb`] over the socket named in `PORTUALE_VDB_IPC`,
/// registered for the root the server serves.
pub(crate) struct IpcDb {
    socket: PathBuf,
    eroot: PathBuf,
}

impl IpcDb {
    pub(crate) fn new(socket: PathBuf, eroot: &Path) -> Self {
        IpcDb {
            socket,
            eroot: eroot.to_path_buf(),
        }
    }

    fn cpv(key: &EntryKey) -> String {
        format!("{}/{}", key.category, key.pf)
    }

    /// A query failure as a database error: an old server or a foreign
    /// key stays [`Error::Invalid`], anything else (refused root, lost
    /// server) is [`Error::Backend`].
    fn failure(&self, method: &str, e: String) -> Error {
        if crate::vdb_ipc::is_old_server_error(&e) || e.contains(crate::vdb_ipc::INVALID) {
            Error::Invalid(format!("{method} over PORTUALE_VDB_IPC: {e}"))
        } else {
            Error::Backend(format!("{method} over PORTUALE_VDB_IPC: {e}"))
        }
    }

    /// The refusal for a method the pipe does not serve.
    fn unserved(method: &str) -> Error {
        Error::Invalid(format!("{method} is not served over PORTUALE_VDB_IPC"))
    }
}

impl InstalledDb for IpcDb {
    fn kind(&self) -> BackendKind {
        BackendKind::Redb
    }

    fn vdb_dir(&self) -> Option<PathBuf> {
        None
    }

    fn generation(&self) -> Result<u64> {
        crate::vdb_ipc::query_generation(&self.socket, &self.eroot)
            .map_err(|e| self.failure("generation", e))
    }

    fn category_generation(&self, category: &str) -> Result<u64> {
        crate::vdb_ipc::query_category_generation(&self.socket, &self.eroot, category)
            .map_err(|e| self.failure("category_generation", e))
    }

    fn entries(&self) -> Result<Vec<EntryKey>> {
        Err(Self::unserved("entries"))
    }

    fn categories(&self) -> Result<Vec<String>> {
        crate::vdb_ipc::query_all_categories(&self.socket, &self.eroot)
            .map_err(|e| self.failure("categories", e))
    }

    fn category_entries(&self, category: &str) -> Result<Vec<String>> {
        crate::vdb_ipc::query_category_entries(&self.socket, &self.eroot, category)
            .map_err(|e| self.failure("category_entries", e))
    }

    fn has_entry(&self, key: &EntryKey) -> Result<bool> {
        crate::vdb_ipc::query_has_entry(&self.socket, &self.eroot, &Self::cpv(key))
            .map_err(|e| self.failure("has_entry", e))
    }

    fn aux_get(&self, key: &EntryKey, field: &str) -> Result<Option<String>> {
        crate::vdb_ipc::query_aux_get(&self.socket, &self.eroot, &Self::cpv(key), &[field])
            .map_err(|e| self.failure("aux_get", e))
            .map(|values| values.and_then(|v| v.into_iter().next()))
    }

    fn snapshot(&self) -> Result<std::sync::Arc<Snapshot>> {
        Err(Self::unserved("snapshot"))
    }

    fn list_files(&self, key: &EntryKey) -> Result<Option<Vec<FileMeta>>> {
        let _ = key;
        Err(Self::unserved("list_files"))
    }

    fn file_meta(&self, key: &EntryKey, name: &str) -> Result<Option<FileMeta>> {
        let _ = (key, name);
        Err(Self::unserved("file_meta"))
    }

    fn read_file(&self, key: &EntryKey, name: &str) -> Result<Option<Vec<u8>>> {
        crate::vdb_ipc::query_read_file(&self.socket, &self.eroot, &Self::cpv(key), name)
            .map_err(|e| self.failure("read_file", e))
    }

    fn read_file_at(
        &self,
        key: &EntryKey,
        name: &str,
        off: u64,
        len: usize,
    ) -> Result<Option<Vec<u8>>> {
        let _ = (key, name, off, len);
        Err(Self::unserved("read_file_at"))
    }

    fn read_pending_file(&self, key: &EntryKey, name: &str) -> Result<Option<Vec<u8>>> {
        let _ = (key, name);
        Err(Self::unserved("read_pending_file"))
    }

    fn read_file_all(&self, name: &str) -> Result<crate::vdb_ipc::FileAllEntries> {
        crate::vdb_ipc::query_read_file_all(&self.socket, &self.eroot, name)
            .map_err(|e| self.failure("read_file_all", e))
    }

    fn entry_image(&self, key: &EntryKey) -> Result<Option<EntryImage>> {
        let _ = key;
        Err(Self::unserved("entry_image"))
    }

    fn reverse_dependents(&self, cp: &str, classes: &[DepClass]) -> Result<Vec<DepRecord>> {
        let _ = (cp, classes);
        Err(Self::unserved("reverse_dependents"))
    }

    /// The server answers absolute install paths grouped by package; the
    /// trait pairs each claiming install-relative path with its entry.
    /// The command layer prefixes the root back on, so both spellings
    /// print the same absolute paths.
    fn owners(&self, paths: &[&[u8]]) -> Result<Vec<(Vec<u8>, EntryKey)>> {
        let prefix = self
            .eroot
            .to_string_lossy()
            .trim_end_matches('/')
            .to_string();
        let queries: Vec<String> = paths
            .iter()
            .map(|p| {
                let rel = String::from_utf8_lossy(p);
                format!("{prefix}/{}", rel.strip_prefix('/').unwrap_or(&rel))
            })
            .collect();
        let refs: Vec<&str> = queries.iter().map(String::as_str).collect();
        let groups = crate::vdb_ipc::query_owners(&self.socket, &self.eroot, &refs)
            .map_err(|e| self.failure("owners", e))?;
        let mut out = Vec::new();
        for (cpv, files) in groups {
            let Some((category, pf)) = cpv.split_once('/') else {
                return Err(Error::Backend(format!(
                    "owners over PORTUALE_VDB_IPC: malformed cpv {cpv:?}"
                )));
            };
            let key = EntryKey::new(category, pf);
            for file in files {
                let rel = file.strip_prefix(&prefix).unwrap_or(&file);
                out.push((rel.as_bytes().to_vec(), key.clone()));
            }
        }
        Ok(out)
    }

    fn world(&self) -> Result<World> {
        Err(Self::unserved("world"))
    }

    fn world_sets(&self) -> Result<WorldSets> {
        Err(Self::unserved("world_sets"))
    }

    /// The pipe carries the registry's packages and paths, not the
    /// counters the merge ticks; the nine commands only print packages
    /// and paths, so both maps share what the server sent.
    fn preserved_libs(&self) -> Result<PreservedLibs> {
        let groups = crate::vdb_ipc::query_preserved_libs(&self.socket, &self.eroot)
            .map_err(|e| self.failure("preserved_libs", e))?;
        let mut entries = std::collections::BTreeMap::new();
        for (cpv, paths) in groups {
            entries.insert(
                cpv.clone(),
                PreservedLibsEntry {
                    cpv,
                    counter: String::new(),
                    paths,
                },
            );
        }
        Ok(PreservedLibs {
            loaded: entries.clone(),
            entries,
        })
    }

    fn config_memory(&self) -> Result<ConfigMemory> {
        Err(Self::unserved("config_memory"))
    }

    fn counter(&self) -> Result<Option<Counter>> {
        Err(Self::unserved("counter"))
    }

    fn begin_write(&self) -> Result<Box<dyn WriteTxn + '_>> {
        Err(Self::unserved("begin_write"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `failure` matches only the one [`crate::vdb_ipc::INVALID`] token:
    /// a path that merely contains `invalid` stays a backend error, while
    /// the token (and the old-server reply) maps to `Invalid`.
    #[test]
    fn failure_matches_the_token_only() {
        let db = IpcDb::new(PathBuf::from("/nonexistent"), Path::new("/"));
        assert!(matches!(
            db.failure("m", "cannot reach /tmp/invalid/x: No such file".into()),
            Error::Backend(_)
        ));
        assert!(matches!(
            db.failure("m", format!("{}aux_get key \"X\"", crate::vdb_ipc::INVALID)),
            Error::Invalid(_)
        ));
        assert!(matches!(
            db.failure("m", "unknown request \"v2\"".into()),
            Error::Invalid(_)
        ));
    }
}
