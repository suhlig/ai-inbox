use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

pub const DEFAULT_CALENDAR_ENTITY: &str = "calendar.ai_inbox";

#[derive(Debug, Clone)]
pub struct Config {
    pub app_dir: PathBuf,
    pub config_path: PathBuf,
    pub token_path: PathBuf,
    pub db_path: PathBuf,
    pub ha_url: Option<String>,
    pub calendar_entity: String,
    pub caldav_url: Option<String>,
    pub caldav_username: Option<String>,
    pub caldav_calendar_name: String,
    pub caldav_password_path: PathBuf,
}

#[derive(Debug, Default, Deserialize)]
struct FileConfig {
    ha_url: Option<String>,
    calendar_entity: Option<String>,
    db_path: Option<PathBuf>,
    caldav_url: Option<String>,
    caldav_username: Option<String>,
    caldav_calendar_name: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct PermissionInfo {
    pub config: Option<String>,
    pub token: Option<String>,
    pub caldav_password: Option<String>,
    pub warnings: Vec<String>,
}

impl Config {
    pub fn load() -> Result<Self> {
        let app_dir = default_app_dir()?;

        let config_path =
            env_path("AI_INBOX_CONFIG").unwrap_or_else(|| app_dir.join("config.toml"));
        let file = if config_path.exists() {
            let raw = fs::read_to_string(&config_path).map_err(|err| {
                Error::Config(format!(
                    "cannot read config {}: {err}",
                    config_path.display()
                ))
            })?;
            toml::from_str::<FileConfig>(&raw).map_err(|err| {
                Error::Config(format!(
                    "cannot parse config {}: {err}",
                    config_path.display()
                ))
            })?
        } else {
            FileConfig::default()
        };

        let db_path = env_path("AI_INBOX_DB")
            .or_else(|| file.db_path.as_deref().map(expand_tilde))
            .unwrap_or_else(|| app_dir.join("inbox.sqlite"));

        let token_path =
            env_path("AI_INBOX_HA_TOKEN_FILE").unwrap_or_else(|| app_dir.join("ha-token"));
        let caldav_password_path = env_path("AI_INBOX_CALDAV_PASSWORD_FILE")
            .unwrap_or_else(|| app_dir.join("caldav-password"));

        let calendar_entity = file
            .calendar_entity
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| DEFAULT_CALENDAR_ENTITY.to_string());

        let ha_url = file
            .ha_url
            .map(|s| s.trim().trim_end_matches('/').to_string())
            .filter(|s| !s.is_empty());

        let caldav_username = file
            .caldav_username
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let caldav_url = file
            .caldav_url
            .map(|s| s.trim().trim_end_matches('/').to_string())
            .filter(|s| !s.is_empty())
            .or_else(|| {
                caldav_username
                    .as_ref()
                    .map(|_| "https://caldav.icloud.com".to_string())
            });
        let caldav_calendar_name = file
            .caldav_calendar_name
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "AI Inbox".to_string());

        Ok(Config {
            app_dir,
            config_path,
            token_path,
            db_path,
            ha_url,
            calendar_entity,
            caldav_url,
            caldav_username,
            caldav_calendar_name,
            caldav_password_path,
        })
    }

    pub fn read_token(&self) -> Result<Option<String>> {
        read_secret_file(&self.token_path, "Home Assistant token")
    }

    pub fn read_caldav_password(&self) -> Result<Option<String>> {
        read_secret_file(&self.caldav_password_path, "CalDAV password")
    }

    pub fn backups_dir(&self) -> PathBuf {
        self.app_dir.join("backups")
    }

    pub fn permission_info(&self) -> PermissionInfo {
        let mut warnings = Vec::new();
        let config = check_permissions(&self.config_path, "config", &mut warnings);
        let token = check_permissions(&self.token_path, "token", &mut warnings);
        let caldav_password =
            check_permissions(&self.caldav_password_path, "caldav password", &mut warnings);
        PermissionInfo {
            config,
            token,
            caldav_password,
            warnings,
        }
    }
}

fn read_secret_file(path: &Path, label: &str) -> Result<Option<String>> {
    match fs::read_to_string(path) {
        Ok(raw) => {
            let secret = raw.trim().to_string();
            Ok((!secret.is_empty()).then_some(secret))
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(Error::Config(format!(
            "cannot read {label} file {}: {err}",
            path.display()
        ))),
    }
}

fn default_app_dir() -> Result<PathBuf> {
    let home = env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .ok_or_else(|| {
            Error::Config(
                "HOME is not set; cannot locate ~/Library/Application Support/ai-inbox".into(),
            )
        })?;
    Ok(home
        .join("Library")
        .join("Application Support")
        .join("ai-inbox"))
}

fn env_path(name: &str) -> Option<PathBuf> {
    env::var_os(name)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .map(|p| expand_tilde(&p))
}

fn expand_tilde(path: &Path) -> PathBuf {
    let Some(raw) = path.to_str() else {
        return path.to_path_buf();
    };
    if raw == "~" {
        return env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| path.to_path_buf());
    }
    if let Some(rest) = raw.strip_prefix("~/") {
        if let Some(home) = env::var_os("HOME") {
            return PathBuf::from(home).join(rest);
        }
    }
    path.to_path_buf()
}

fn check_permissions(path: &Path, label: &str, warnings: &mut Vec<String>) -> Option<String> {
    let metadata = fs::metadata(path).ok()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = metadata.permissions().mode() & 0o777;
        let rendered = format!("{mode:04o}");
        if mode & 0o077 != 0 {
            warnings.push(format!(
                "{label} file {} has permissions {rendered}; tighten to 0600 with: chmod 600 {}",
                path.display(),
                path.display()
            ));
        }
        Some(rendered)
    }
    #[cfg(not(unix))]
    {
        let _ = (metadata, label, warnings);
        None
    }
}
