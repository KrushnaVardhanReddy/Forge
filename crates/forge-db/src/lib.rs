use std::path::Path;

use forge_config::DatabaseConfig;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum DbError {
    #[error("libsql error: {0}")]
    Libsql(#[from] libsql::Error),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("migration '{name}' failed: {source}")]
    Migration {
        name: String,
        #[source]
        source: libsql::Error,
    },
}

pub struct ForgeDb {
    db: libsql::Database,
}

impl ForgeDb {
    /// Open a local `libsql` database from `DatabaseConfig`.
    pub async fn open(config: &DatabaseConfig) -> Result<Self, DbError> {
        if config.path != ":memory:" {
            if let Some(parent) = Path::new(&config.path).parent() {
                if !parent.as_os_str().is_empty() {
                    std::fs::create_dir_all(parent)?;
                }
            }
        }

        let db = libsql::Builder::new_local(&config.path).build().await?;
        Ok(Self { db })
    }

    /// Obtain a new `libsql::Connection` to this database.
    pub fn conn(&self) -> Result<libsql::Connection, DbError> {
        Ok(self.db.connect()?)
    }

    /// Run all pending `*.sql` migrations in `dir` idempotently, tracking them in `_forge_migrations`.
    pub async fn migrate_dir(&self, dir: impl AsRef<Path>) -> Result<Vec<String>, DbError> {
        let conn = self.conn()?;
        conn.execute(
            "CREATE TABLE IF NOT EXISTS _forge_migrations (
                name TEXT PRIMARY KEY,
                applied_at TEXT NOT NULL DEFAULT (datetime('now'))
            )",
            (),
        )
        .await?;

        let dir = dir.as_ref();
        if !dir.exists() {
            return Ok(Vec::new());
        }

        let mut entries: Vec<(String, std::path::PathBuf)> = Vec::new();
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            let path = entry.path();
            if path.is_file() && path.extension().and_then(|s| s.to_str()) == Some("sql") {
                if let Some(name) = path.file_name().and_then(|s| s.to_str()) {
                    entries.push((name.to_string(), path));
                }
            }
        }
        entries.sort_by(|a, b| a.0.cmp(&b.0));

        let mut applied = Vec::new();
        for (name, path) in entries {
            let mut rows = conn
                .query(
                    "SELECT 1 FROM _forge_migrations WHERE name = ?1",
                    [name.as_str()],
                )
                .await?;
            if rows.next().await?.is_some() {
                continue;
            }

            let sql = std::fs::read_to_string(&path)?;
            let tx = conn.transaction().await?;
            tx.execute_batch(&sql)
                .await
                .map_err(|source| DbError::Migration {
                    name: name.clone(),
                    source,
                })?;
            tx.execute(
                "INSERT INTO _forge_migrations (name) VALUES (?1)",
                [name.as_str()],
            )
            .await?;
            tx.commit().await?;
            applied.push(name);
        }

        Ok(applied)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[tokio::test]
    async fn opens_in_memory_and_queries() {
        let cfg = DatabaseConfig {
            path: ":memory:".to_string(),
            sync_url: None,
        };
        let db = ForgeDb::open(&cfg).await.expect("open in-memory db");
        let conn = db.conn().expect("get connection");
        conn.execute("CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT NOT NULL)", ())
            .await
            .expect("create table");
        conn.execute("INSERT INTO items (name) VALUES (?1)", ["alpha"])
            .await
            .expect("insert row");

        let mut rows = conn
            .query("SELECT id, name FROM items", ())
            .await
            .expect("query rows");
        let row = rows.next().await.expect("next row").expect("some row");
        let id: i64 = row.get(0).expect("get id");
        let name: String = row.get(1).expect("get name");
        assert_eq!(id, 1);
        assert_eq!(name, "alpha");
        assert!(rows.next().await.expect("end").is_none());
    }

    #[tokio::test]
    async fn opens_file_backed_db_creating_parent_dir() {
        let tmp = TempDir::new().expect("tempdir");
        let db_path = tmp.path().join("nested").join("app.db");
        let cfg = DatabaseConfig {
            path: db_path.to_string_lossy().into_owned(),
            sync_url: None,
        };
        let db = ForgeDb::open(&cfg).await.expect("open file db");
        assert!(db_path.parent().expect("parent").exists());
        let conn = db.conn().expect("conn");
        conn.execute("CREATE TABLE IF NOT EXISTS _ping (id INTEGER)", ())
            .await
            .expect("create table");
        assert!(db_path.exists());
    }

    #[tokio::test]
    async fn migrate_dir_is_idempotent_and_tracks_migrations() {
        let tmp = TempDir::new().expect("tempdir");
        let mig_dir = tmp.path().join("migrations");
        std::fs::create_dir_all(&mig_dir).expect("create migrations dir");
        std::fs::write(
            mig_dir.join("001_init.sql"),
            "CREATE TABLE users (id INTEGER PRIMARY KEY, email TEXT NOT NULL);",
        )
        .expect("write 001");
        std::fs::write(
            mig_dir.join("002_posts.sql"),
            "CREATE TABLE posts (id INTEGER PRIMARY KEY, user_id INTEGER NOT NULL);",
        )
        .expect("write 002");

        let db_path = tmp.path().join("mig.db");
        let cfg = DatabaseConfig {
            path: db_path.to_string_lossy().into_owned(),
            sync_url: None,
        };
        let db = ForgeDb::open(&cfg).await.expect("open db");

        let applied = db.migrate_dir(&mig_dir).await.expect("first migrate");
        assert_eq!(applied, vec!["001_init.sql", "002_posts.sql"]);

        let applied_again = db.migrate_dir(&mig_dir).await.expect("second migrate");
        assert!(applied_again.is_empty());

        let conn = db.conn().expect("conn");
        let mut rows = conn
            .query("SELECT name FROM _forge_migrations ORDER BY name", ())
            .await
            .expect("query _forge_migrations");
        let mut recorded = Vec::new();
        while let Some(row) = rows.next().await.expect("next") {
            recorded.push(row.get::<String>(0).expect("name"));
        }
        assert_eq!(recorded, vec!["001_init.sql", "002_posts.sql"]);
    }
}
