// SPDX-FileCopyrightText: 2026 Pijonier contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The server's state: one SQLite file.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use rusqlite::{Connection, ErrorCode, params};

/// The schema, one entry per version; the file's `user_version` says how many are applied.
const MIGRATIONS: &[&str] = &["CREATE TABLE projects (
        name TEXT PRIMARY KEY,
        folder TEXT NOT NULL UNIQUE
    ) STRICT;"];

/// A declared project, as stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Declared {
    pub name: String,
    pub folder: PathBuf,
}

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("a project is already declared with this name or this folder")]
    Duplicate,
    #[error("the server's state file: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("the state file was written by a newer version of the server (schema {0})")]
    TooNew(usize),
    #[error("the server's state directory: {0}")]
    Io(#[from] std::io::Error),
}

/// The state file, shared by the requests.
#[derive(Clone)]
pub struct Store {
    connection: Arc<Mutex<Connection>>,
}

/// The default path of the state file: `$XDG_STATE_HOME/pijonier/state.sqlite`, or
/// `~/.local/state/pijonier/state.sqlite`.
pub fn default_path() -> Option<PathBuf> {
    let state_home = std::env::var_os("XDG_STATE_HOME")
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| Path::new(&home).join(".local/state")))?;
    Some(state_home.join("pijonier").join("state.sqlite"))
}

impl Store {
    /// Opens the state file, creating it and its directory when missing.
    pub fn open(path: &Path) -> Result<Self, StoreError> {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }
        Self::migrate(Connection::open(path)?)
    }

    /// A store that lives in memory only, for tests.
    pub fn in_memory() -> Result<Self, StoreError> {
        Self::migrate(Connection::open_in_memory()?)
    }

    fn migrate(mut connection: Connection) -> Result<Self, StoreError> {
        let applied: i64 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
        let applied = usize::try_from(applied).unwrap_or(0);
        if applied > MIGRATIONS.len() {
            return Err(StoreError::TooNew(applied));
        }
        let transaction = connection.transaction()?;
        for migration in MIGRATIONS.iter().skip(applied) {
            transaction.execute_batch(migration)?;
        }
        transaction.pragma_update(None, "user_version", MIGRATIONS.len() as i64)?;
        transaction.commit()?;
        Ok(Self {
            connection: Arc::new(Mutex::new(connection)),
        })
    }

    /// The declared projects, sorted by name.
    pub fn projects(&self) -> Result<Vec<Declared>, StoreError> {
        let connection = self.connection.lock().expect("store lock");
        let mut statement =
            connection.prepare("SELECT name, folder FROM projects ORDER BY name")?;
        let rows = statement.query_map([], |row| {
            Ok(Declared {
                name: row.get(0)?,
                folder: PathBuf::from(row.get::<_, String>(1)?),
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Declares a project.
    pub fn add(&self, project: &Declared) -> Result<(), StoreError> {
        let connection = self.connection.lock().expect("store lock");
        connection
            .execute(
                "INSERT INTO projects (name, folder) VALUES (?1, ?2)",
                params![project.name, project.folder.to_string_lossy()],
            )
            .map_err(|error| match error.sqlite_error_code() {
                Some(ErrorCode::ConstraintViolation) => StoreError::Duplicate,
                _ => StoreError::Sqlite(error),
            })?;
        Ok(())
    }

    /// Forgets a project; `false` when none has this name.
    pub fn remove(&self, name: &str) -> Result<bool, StoreError> {
        let connection = self.connection.lock().expect("store lock");
        Ok(connection.execute("DELETE FROM projects WHERE name = ?1", [name])? > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn declared(name: &str, folder: &str) -> Declared {
        Declared {
            name: name.to_owned(),
            folder: PathBuf::from(folder),
        }
    }

    #[test]
    fn projects_are_kept_sorted_by_name() {
        let store = Store::in_memory().unwrap();
        store.add(&declared("zeta", "/src/zeta")).unwrap();
        store.add(&declared("alpha", "/src/alpha")).unwrap();

        let names: Vec<_> = store
            .projects()
            .unwrap()
            .into_iter()
            .map(|p| p.name)
            .collect();

        assert_eq!(names, ["alpha", "zeta"]);
    }

    #[test]
    fn a_name_or_a_folder_is_declared_once() {
        let store = Store::in_memory().unwrap();
        store.add(&declared("acme", "/src/acme")).unwrap();

        let same_name = store.add(&declared("acme", "/src/other"));
        let same_folder = store.add(&declared("other", "/src/acme"));

        assert!(matches!(same_name, Err(StoreError::Duplicate)));
        assert!(matches!(same_folder, Err(StoreError::Duplicate)));
    }

    #[test]
    fn a_removed_project_is_gone() {
        let store = Store::in_memory().unwrap();
        store.add(&declared("acme", "/src/acme")).unwrap();

        assert!(store.remove("acme").unwrap());
        assert!(!store.remove("acme").unwrap());
        assert!(store.projects().unwrap().is_empty());
    }

    #[test]
    fn a_state_file_from_a_newer_server_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.sqlite");
        Connection::open(&path)
            .unwrap()
            .pragma_update(None, "user_version", 99)
            .unwrap();

        assert!(matches!(Store::open(&path), Err(StoreError::TooNew(99))));
    }

    #[test]
    fn the_state_survives_a_reopening() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state").join("state.sqlite");
        Store::open(&path)
            .unwrap()
            .add(&declared("acme", "/src/acme"))
            .unwrap();

        let projects = Store::open(&path).unwrap().projects().unwrap();

        assert_eq!(projects, [declared("acme", "/src/acme")]);
    }
}
