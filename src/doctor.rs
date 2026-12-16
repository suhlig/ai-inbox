use std::fs;
use std::path::Path;

use serde_json::{json, Value};

use crate::calendar::{probe_caldav, probe_ha};
use crate::config::Config;
use crate::db::{integrity_check, open_and_migrate, schema_version};
use crate::error::Result;

pub fn run(config: &Config) -> Result<(Value, bool)> {
    let config_exists = config.config_path.exists();
    let db_exists_before = config.db_path.exists();
    let permissions = config.permission_info();
    let mut warnings = permissions.warnings.clone();

    let conn = open_and_migrate(&config.db_path)?;
    let version = schema_version(&conn)?;
    let integrity = integrity_check(&conn)?;
    if integrity != "ok" {
        warnings.push(format!("database integrity check failed: {integrity}"));
    }

    let ha = probe_ha(config);
    if !ha.url.is_empty() && (!ha.configured || !ha.reachable || !ha.calendar_found) {
        if let Some(err) = &ha.error {
            warnings.push(format!("Home Assistant: {err}"));
        }
    }

    let caldav = probe_caldav(config);
    if !caldav.url.is_empty() && (!caldav.configured || !caldav.reachable || !caldav.calendar_found)
    {
        if let Some(err) = &caldav.error {
            warnings.push(format!("CalDAV: {err}"));
        }
    }

    let backups = backup_summary(&config.backups_dir());

    let ha_ok = ha.url.is_empty() || (ha.configured && ha.reachable && ha.calendar_found);
    let caldav_ok =
        caldav.url.is_empty() || (caldav.configured && caldav.reachable && caldav.calendar_found);
    let ok = integrity == "ok" && ha_ok && caldav_ok;

    let report = json!({
        "ok": ok,
        "version": env!("CARGO_PKG_VERSION"),
        "config_path": config.config_path.display().to_string(),
        "config_exists": config_exists,
        "db_path": config.db_path.display().to_string(),
        "db_exists_before_check": db_exists_before,
        "schema_version": version,
        "integrity_check": integrity,
        "permissions": permissions,
        "ha": ha,
        "caldav": caldav,
        "backups": backups,
        "warnings": warnings,
    });
    Ok((report, ok))
}

fn backup_summary(dir: &Path) -> Value {
    let mut names: Vec<String> = Vec::new();
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with("inbox-") && name.ends_with(".sqlite") {
                names.push(name);
            }
        }
    }
    names.sort();
    let latest = names.last().cloned();
    json!({
        "dir": dir.display().to_string(),
        "count": names.len(),
        "latest": latest,
    })
}
