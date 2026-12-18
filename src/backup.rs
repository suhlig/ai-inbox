use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::{DateTime, Utc};
use rusqlite::{Connection, OpenFlags};
use serde::Serialize;

use crate::db::{integrity_check, open_read_only, schema_version, SCHEMA_VERSION};
use crate::error::{Error, Result};
use crate::model::format_ts;

#[derive(Debug, Clone, Serialize)]
pub struct BackupReport {
    pub path: String,
    pub bytes: u64,
    pub integrity_check: String,
    pub schema_version: i64,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct VerifyReport {
    pub path: String,
    pub integrity_check: String,
    pub schema_version: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct RestoreReport {
    pub from: String,
    pub to: String,
    pub integrity_check: String,
    pub schema_version: i64,
    pub restored_at: String,
}

/// Take a consistent SQLite snapshot with `VACUUM INTO`, write it
/// atomically, and verify the result.
pub fn backup(conn: &Connection, target: &Path, now: DateTime<Utc>) -> Result<BackupReport> {
    if target.exists() {
        return Err(Error::Backup(format!(
            "backup target already exists: {}",
            target.display()
        )));
    }
    if let Some(parent) = target.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    let file_name = target
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| Error::Backup("backup target has no valid file name".into()))?;
    let temp_name = format!(
        ".{file_name}.tmp-{}-{}",
        std::process::id(),
        now.timestamp_millis()
    );
    let temp_path = target.with_file_name(temp_name);
    if temp_path.exists() {
        let _ = fs::remove_file(&temp_path);
    }

    let temp_sql = temp_path
        .to_str()
        .ok_or_else(|| Error::Backup("backup target path is not valid UTF-8".into()))?
        .replace('\'', "''");
    if let Err(err) = conn.execute_batch(&format!("VACUUM INTO '{temp_sql}'")) {
        let _ = fs::remove_file(&temp_path);
        return Err(Error::Backup(format!("VACUUM INTO failed: {err}")));
    }
    if let Err(err) = fs::rename(&temp_path, target) {
        let _ = fs::remove_file(&temp_path);
        return Err(err.into());
    }

    let verify = match verify_file(target) {
        Ok(report) => report,
        Err(err) => {
            let _ = fs::remove_file(target);
            return Err(err);
        }
    };
    let bytes = fs::metadata(target)?.len();
    Ok(BackupReport {
        path: target.display().to_string(),
        bytes,
        integrity_check: verify.integrity_check,
        schema_version: verify.schema_version,
        created_at: format_ts(now),
    })
}

pub fn verify_file(path: &Path) -> Result<VerifyReport> {
    if !path.exists() {
        return Err(Error::Backup(format!(
            "backup file does not exist: {}",
            path.display()
        )));
    }
    let conn = open_read_only(path)?;
    let integrity = integrity_check(&conn)?;
    if integrity != "ok" {
        return Err(Error::Backup(format!(
            "integrity check failed for {}: {integrity}",
            path.display()
        )));
    }
    let version = schema_version(&conn)?;
    if version > SCHEMA_VERSION {
        return Err(Error::Backup(format!(
            "backup {} has schema version {version}, newer than supported {SCHEMA_VERSION}",
            path.display()
        )));
    }
    Ok(VerifyReport {
        path: path.display().to_string(),
        integrity_check: integrity,
        schema_version: version,
    })
}

/// Restore a backup into an explicit target path using SQLite's online backup
/// API, then verify the restored database.
pub fn restore(from: &Path, to: &Path, now: DateTime<Utc>) -> Result<RestoreReport> {
    let verify = verify_file(from)?;
    if from == to {
        return Err(Error::Backup(
            "restore source and target must be different files".into(),
        ));
    }
    if let Some(parent) = to.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }

    let src = open_read_only(from)?;
    let mut dst = Connection::open_with_flags(
        to,
        OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_CREATE
            | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    {
        let backup = rusqlite::backup::Backup::new(&src, &mut dst)
            .map_err(|err| Error::Backup(format!("cannot start restore: {err}")))?;
        backup
            .run_to_completion(100, Duration::from_millis(10), None)
            .map_err(|err| Error::Backup(format!("restore failed: {err}")))?;
    }
    let restored_integrity = integrity_check(&dst)?;
    if restored_integrity != "ok" {
        return Err(Error::Backup(format!(
            "restored database failed integrity check: {restored_integrity}"
        )));
    }
    let restored_version = schema_version(&dst)?;
    if restored_version != verify.schema_version {
        return Err(Error::Backup(format!(
            "restored schema version {restored_version} does not match source {}",
            verify.schema_version
        )));
    }
    drop(dst);

    Ok(RestoreReport {
        from: from.display().to_string(),
        to: to.display().to_string(),
        integrity_check: restored_integrity,
        schema_version: restored_version,
        restored_at: format_ts(now),
    })
}

pub fn default_backup_path(backups_dir: &Path, now: DateTime<Utc>) -> PathBuf {
    backups_dir.join(format!(
        "inbox-{}.sqlite",
        now.with_timezone(&chrono::Local).format("%Y%m%d-%H%M%S")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::open_and_migrate;
    use crate::model::{parse_date, parse_ts, Actor, NewItemInput};
    use crate::store::{find_item_by_source_key, insert_capture};
    use tempfile::TempDir;

    fn ts() -> DateTime<Utc> {
        parse_ts("2026-12-16T09:00:00Z").unwrap()
    }

    fn make_db(dir: &Path) -> Connection {
        let mut conn = open_and_migrate(&dir.join("live.sqlite")).unwrap();
        let input = NewItemInput {
            source_key: "k1".into(),
            source: "Consorsbank".into(),
            source_date: parse_date("2026-10-15").unwrap(),
            title: "AGB zustimmen".into(),
            category: Some("Finanzen".into()),
            due_date: Some(parse_date("2026-12-16").unwrap()),
            outcome: None,
            next_action: None,
            waiting_on: None,
            source_urls: Vec::new(),
        };
        insert_capture(
            &mut conn,
            &input,
            Actor::Agent,
            "captured",
            "calendar.ai_inbox",
            ts(),
        )
        .unwrap();
        conn
    }

    #[test]
    fn backup_verify_restore_roundtrip() {
        let dir = TempDir::new().unwrap();
        let conn = make_db(dir.path());
        let backup_path = dir.path().join("backup.sqlite");
        let report = backup(&conn, &backup_path, ts()).unwrap();
        assert_eq!(report.integrity_check, "ok");
        assert_eq!(report.schema_version, SCHEMA_VERSION);
        assert_eq!(report.bytes, fs::metadata(&backup_path).unwrap().len());

        let restored_path = dir.path().join("restored.sqlite");
        let restored = restore(&backup_path, &restored_path, ts()).unwrap();
        assert_eq!(restored.integrity_check, "ok");
        let restored_conn = open_and_migrate(&restored_path).unwrap();
        let item = find_item_by_source_key(&restored_conn, "k1")
            .unwrap()
            .unwrap();
        assert_eq!(item.title, "AGB zustimmen");
    }

    #[test]
    fn backup_refuses_to_overwrite_existing_target() {
        let dir = TempDir::new().unwrap();
        let conn = make_db(dir.path());
        let target = dir.path().join("backup.sqlite");
        fs::write(&target, b"existing").unwrap();
        assert!(backup(&conn, &target, ts()).is_err());
        assert_eq!(fs::read(&target).unwrap(), b"existing");
    }

    #[test]
    fn verify_rejects_non_database_file() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("broken.sqlite");
        fs::write(&path, b"not a database").unwrap();
        assert!(verify_file(&path).is_err());
    }
}
