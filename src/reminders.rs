use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::config::Config;
use crate::error::{Error, Result};
use crate::model::{parse_marker, ReminderSpec};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RemoteReminder {
    pub id: Option<String>,
    pub name: String,
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub due_date: Option<NaiveDate>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub completed: bool,
    #[serde(default)]
    pub created_at: Option<f64>,
}

impl RemoteReminder {
    pub fn marker(&self) -> Option<String> {
        self.body.as_deref().and_then(parse_marker)
    }
}

pub trait RemindersClient {
    fn list_reminders(&self) -> Result<Vec<RemoteReminder>>;
    fn create_reminder(&self, spec: &ReminderSpec) -> Result<()>;
    fn update_reminder(&self, id: &str, spec: &ReminderSpec) -> Result<()>;
    fn delete_reminder(&self, id: &str) -> Result<()>;
}

#[cfg(target_os = "macos")]
const EMBEDDED_HELPER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/ai-inbox-reminders"));

pub struct EventKitReminders {
    helper_path: PathBuf,
    list_name: String,
}

impl EventKitReminders {
    pub fn from_config(config: &Config) -> std::result::Result<Self, String> {
        let helper_path = helper_path(config).map_err(|err| err.to_string())?;
        Ok(EventKitReminders {
            helper_path,
            list_name: config.reminders_list_name.clone(),
        })
    }

    fn run_helper(
        &self,
        action: &str,
        id: Option<&str>,
        spec: Option<&ReminderSpec>,
    ) -> Result<Value> {
        let mut command = Command::new(&self.helper_path);
        command.arg(action).arg(&self.list_name);
        if let Some(id) = id {
            command.arg(id);
        }
        command
            .stdin(if spec.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command.spawn().map_err(|err| {
            Error::Reminders(format!(
                "cannot run Reminders helper {}: {err}",
                self.helper_path.display()
            ))
        })?;
        if let Some(spec) = spec {
            if let Some(mut stdin) = child.stdin.take() {
                serde_json::to_writer(&mut stdin, spec)?;
            }
        }
        let output = child.wait_with_output()?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            if let Ok(value) = serde_json::from_str::<Value>(&stderr) {
                return Err(helper_error(&value, &stderr));
            }
            let detail = if stderr.is_empty() {
                "no error output".to_string()
            } else {
                stderr
            };
            return Err(Error::Reminders(format!(
                "Reminders helper failed ({}): {detail}",
                output.status
            )));
        }
        if output.stdout.is_empty() {
            return Err(Error::Reminders(
                "Reminders helper returned no output".into(),
            ));
        }
        let value: Value = serde_json::from_slice(&output.stdout)?;
        if value.get("ok").and_then(Value::as_bool) != Some(true) {
            return Err(helper_error(&value, "Reminders helper reported failure"));
        }
        Ok(value)
    }
}

fn helper_error(value: &Value, fallback: &str) -> Error {
    let code = value
        .get("code")
        .and_then(Value::as_str)
        .unwrap_or("helper_error");
    let message = value
        .get("error")
        .and_then(Value::as_str)
        .unwrap_or(fallback);
    Error::Reminders(format!("{code}: {message}"))
}

impl RemindersClient for EventKitReminders {
    fn list_reminders(&self) -> Result<Vec<RemoteReminder>> {
        let value = self.run_helper("list", None, None)?;
        let reminders = value.get("reminders").cloned().unwrap_or(Value::Null);
        serde_json::from_value(reminders).map_err(Error::from)
    }

    fn create_reminder(&self, spec: &ReminderSpec) -> Result<()> {
        self.run_helper("create", None, Some(spec))?;
        Ok(())
    }

    fn update_reminder(&self, id: &str, spec: &ReminderSpec) -> Result<()> {
        self.run_helper("update", Some(id), Some(spec))?;
        Ok(())
    }

    fn delete_reminder(&self, id: &str) -> Result<()> {
        self.run_helper("delete", Some(id), None)?;
        Ok(())
    }
}

fn helper_path(config: &Config) -> Result<PathBuf> {
    if let Some(path) =
        std::env::var_os("AI_INBOX_REMINDERS_HELPER").filter(|value| !value.is_empty())
    {
        return Ok(PathBuf::from(path));
    }
    #[cfg(target_os = "macos")]
    {
        let dir = config.app_dir.join("bin");
        fs::create_dir_all(&dir)?;
        let path = dir.join("ai-inbox-reminders");
        let needs_write = fs::read(&path)
            .map(|bytes| bytes != EMBEDDED_HELPER)
            .unwrap_or(true);
        if needs_write {
            let tmp = dir.join(format!(".ai-inbox-reminders.{}.tmp", std::process::id()));
            fs::write(&tmp, EMBEDDED_HELPER)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mut permissions = fs::metadata(&tmp)?.permissions();
                permissions.set_mode(0o700);
                fs::set_permissions(&tmp, permissions)?;
            }
            fs::rename(&tmp, &path)?;
        }
        Ok(path)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = config;
        Err(Error::Reminders(
            "the Reminders bridge is only supported on macOS".into(),
        ))
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct RemindersProbe {
    pub list_name: String,
    pub configured: bool,
    pub reachable: bool,
    pub list_found: bool,
    pub error: Option<String>,
}

/// Read-only EventKit check for `doctor`: access and list discovery/enumeration.
pub fn probe_reminders(config: &Config) -> RemindersProbe {
    match EventKitReminders::from_config(config) {
        Err(err) => RemindersProbe {
            list_name: config.reminders_list_name.clone(),
            configured: false,
            reachable: false,
            list_found: false,
            error: Some(err),
        },
        Ok(client) => match client.list_reminders() {
            Ok(_) => RemindersProbe {
                list_name: config.reminders_list_name.clone(),
                configured: true,
                reachable: true,
                list_found: true,
                error: None,
            },
            Err(err) => {
                let message = err.to_string();
                let list_not_found = message.contains("list_not_found");
                RemindersProbe {
                    list_name: config.reminders_list_name.clone(),
                    configured: true,
                    reachable: list_not_found,
                    list_found: false,
                    error: Some(message),
                }
            }
        },
    }
}
