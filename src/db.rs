use std::fs;
use std::path::Path;

use rusqlite::Connection;

use crate::error::{Error, Result};

pub const SCHEMA_VERSION: i64 = 3;

const MIGRATION_V2: &str = "ALTER TABLE items ADD COLUMN source_url TEXT;";

const SCHEMA_V1: &str = r#"
CREATE TABLE items (
    id             INTEGER PRIMARY KEY,
    source_key     TEXT NOT NULL UNIQUE,
    source         TEXT NOT NULL,
    source_date    TEXT NOT NULL,
    title          TEXT NOT NULL,
    category       TEXT,
    due_date       TEXT,
    outcome        TEXT,
    next_action    TEXT,
    waiting_on     TEXT,
    created_at     TEXT NOT NULL,
    updated_at     TEXT NOT NULL
);

CREATE TABLE decisions (
    id             INTEGER PRIMARY KEY,
    item_id        INTEGER NOT NULL REFERENCES items(id),
    decision       TEXT NOT NULL CHECK (decision IN
                       ('created','promoted','dismissed','deferred','waiting','done')),
    decided_at     TEXT NOT NULL,
    actor          TEXT NOT NULL CHECK (actor IN ('agent','human','system')),
    reason         TEXT NOT NULL,
    recheck_after  TEXT,
    event_uid      TEXT,
    calendar_id    TEXT
);

CREATE TABLE projections (
    item_id          INTEGER PRIMARY KEY REFERENCES items(id),
    desired_state    TEXT NOT NULL CHECK (desired_state IN ('present','absent')),
    projected_state  TEXT NOT NULL CHECK (projected_state IN ('pending','present','absent')),
    calendar_id      TEXT NOT NULL,
    event_uid        TEXT,
    projected_start  TEXT,
    projected_hash   TEXT,
    last_attempt_at  TEXT,
    last_error       TEXT,
    lease_until      TEXT,
    updated_at       TEXT NOT NULL
);

CREATE INDEX decisions_item_decided ON decisions(item_id, decided_at);
CREATE INDEX decisions_recheck ON decisions(recheck_after);

CREATE TRIGGER decisions_no_update
BEFORE UPDATE ON decisions
BEGIN
    SELECT RAISE(ABORT, 'decisions are append-only');
END;

CREATE TRIGGER decisions_no_delete
BEFORE DELETE ON decisions
BEGIN
    SELECT RAISE(ABORT, 'decisions are append-only');
END;

CREATE TRIGGER items_source_key_immutable
BEFORE UPDATE OF source_key ON items
WHEN NEW.source_key <> OLD.source_key
BEGIN
    SELECT RAISE(ABORT, 'items.source_key is immutable');
END;
"#;

pub fn open_and_migrate(path: &Path) -> Result<Connection> {
    let existed_before = path.exists();
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    let conn = Connection::open(path)?;
    configure(&conn)?;
    migrate(&conn)?;
    if !existed_before {
        restrict_to_owner(path);
    }
    Ok(conn)
}

pub fn open_read_only(path: &Path) -> Result<Connection> {
    let conn = Connection::open_with_flags(
        path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.execute_batch("PRAGMA busy_timeout = 5000;")?;
    Ok(conn)
}

pub fn configure(conn: &Connection) -> Result<()> {
    conn.execute_batch("PRAGMA busy_timeout = 5000; PRAGMA foreign_keys = ON;")?;
    let _: String = conn.query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))?;
    Ok(())
}

fn migrate(conn: &Connection) -> Result<()> {
    let version: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    if version == SCHEMA_VERSION {
        return Ok(());
    }
    if version > SCHEMA_VERSION {
        return Err(Error::Config(format!(
            "database schema version {version} is newer than this binary supports ({SCHEMA_VERSION})"
        )));
    }
    if version == 0 || version == 1 || version == 2 {
        let tx = conn.unchecked_transaction()?;
        if version == 0 {
            tx.execute_batch(SCHEMA_V1)?;
        }
        if version < 2 {
            tx.execute_batch(MIGRATION_V2)?;
        }
        if version < 3 {
            migrate_v3(&tx)?;
        }
        tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
        tx.commit()?;
        return Ok(());
    }
    Err(Error::Config(format!(
        "unsupported database schema version {version}"
    )))
}

fn migrate_v3(tx: &rusqlite::Transaction<'_>) -> Result<()> {
    tx.execute_batch("ALTER TABLE items ADD COLUMN source_urls TEXT NOT NULL DEFAULT '[]';")?;
    let legacy: Vec<(i64, Option<String>)> = {
        let mut stmt = tx.prepare("SELECT id, source_url FROM items")?;
        let rows = stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        let mut legacy = Vec::new();
        for row in rows {
            legacy.push(row?);
        }
        legacy
    };
    for (id, source_url) in legacy {
        let Some(source_url) = source_url else {
            continue;
        };
        let source_url = source_url.trim();
        if source_url.is_empty() {
            continue;
        }
        let encoded = serde_json::to_string(&vec![source_url])?;
        tx.execute(
            "UPDATE items SET source_urls = ?1 WHERE id = ?2",
            rusqlite::params![encoded, id],
        )?;
    }
    tx.execute_batch("ALTER TABLE items DROP COLUMN source_url;")?;
    Ok(())
}

pub fn schema_version(conn: &Connection) -> Result<i64> {
    Ok(conn.query_row("PRAGMA user_version", [], |row| row.get(0))?)
}

pub fn integrity_check(conn: &Connection) -> Result<String> {
    Ok(conn.query_row("PRAGMA integrity_check", [], |row| row.get(0))?)
}

#[cfg(unix)]
fn restrict_to_owner(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    if let Ok(metadata) = fs::metadata(path) {
        let mut permissions = metadata.permissions();
        permissions.set_mode(0o600);
        let _ = fs::set_permissions(path, permissions);
    }
}

#[cfg(not(unix))]
fn restrict_to_owner(_path: &Path) {}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::params;
    use tempfile::TempDir;

    #[test]
    fn migrates_v2_source_url_to_source_urls() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("inbox.sqlite");
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(SCHEMA_V1).unwrap();
            conn.execute_batch(MIGRATION_V2).unwrap();
            conn.execute(
                "INSERT INTO items (source_key, source, source_date, title, created_at, updated_at, source_url)
                 VALUES ('k', 'S', '2026-12-16', 'T', '2026-12-16T09:00:00Z', '2026-12-16T09:00:00Z', 'file:///tmp/x.pdf')",
                params![],
            )
            .unwrap();
            conn.pragma_update(None, "user_version", 2).unwrap();
        }
        let conn = open_and_migrate(&path).unwrap();
        assert_eq!(schema_version(&conn).unwrap(), 3);
        let urls: String = conn
            .query_row("SELECT source_urls FROM items WHERE id = 1", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(urls, "[\"file:///tmp/x.pdf\"]");
        let legacy_columns: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM pragma_table_info('items') WHERE name = 'source_url'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(legacy_columns, 0);
    }
}
