use std::fmt;

use chrono::{DateTime, NaiveDate, Utc};
use clap::ValueEnum;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::{Error, Result};

pub const DATE_FMT: &str = "%Y-%m-%d";
pub const PROJECTION_TARGET_ID: &str = "reminders.ai_inbox";

pub fn today_local() -> NaiveDate {
    chrono::Local::now().date_naive()
}

pub fn now_utc() -> DateTime<Utc> {
    Utc::now()
}

pub fn parse_date(s: &str) -> Result<NaiveDate> {
    NaiveDate::parse_from_str(s.trim(), DATE_FMT).map_err(|err| {
        Error::Validation(format!("invalid date {s:?} (expected YYYY-MM-DD): {err}"))
    })
}

pub fn parse_ts(s: &str) -> Result<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(s)
        .map(|dt| dt.with_timezone(&Utc))
        .map_err(|err| Error::Parse(format!("invalid timestamp {s:?}: {err}")))
}

pub fn format_ts(ts: DateTime<Utc>) -> String {
    ts.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

pub fn format_ts_opt(ts: Option<DateTime<Utc>>) -> Option<String> {
    ts.map(format_ts)
}

pub fn format_date(date: NaiveDate) -> String {
    date.format(DATE_FMT).to_string()
}

pub fn format_date_opt(date: Option<NaiveDate>) -> Option<String> {
    date.map(format_date)
}

pub fn format_date_de(date: NaiveDate) -> String {
    date.format("%d.%m.%Y").to_string()
}

pub fn validate_source_key(value: &str) -> Result<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(Error::Validation("source_key must not be empty".into()));
    }
    if trimmed.len() > 256 {
        return Err(Error::Validation(
            "source_key must be at most 256 characters".into(),
        ));
    }
    if trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(Error::Validation(
            "source_key must not contain whitespace or control characters".into(),
        ));
    }
    Ok(trimmed.to_string())
}

pub fn validate_text(field: &str, value: &str, max_len: usize) -> Result<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(Error::Validation(format!("{field} must not be empty")));
    }
    if trimmed.len() > max_len {
        return Err(Error::Validation(format!(
            "{field} must be at most {max_len} characters"
        )));
    }
    if trimmed.chars().any(|c| c.is_control()) {
        return Err(Error::Validation(format!(
            "{field} must be a single line without control characters"
        )));
    }
    Ok(trimmed.to_string())
}

pub fn validate_opt_text(
    field: &str,
    value: Option<String>,
    max_len: usize,
) -> Result<Option<String>> {
    match value {
        None => Ok(None),
        Some(raw) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                Ok(None)
            } else {
                validate_text(field, trimmed, max_len).map(Some)
            }
        }
    }
}

pub fn validate_opt_url(value: Option<String>) -> Result<Option<String>> {
    match value {
        Some(raw) => Ok(Some(validate_url(&raw)?)),
        None => Ok(None),
    }
}

pub fn validate_url(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(Error::Validation("source URL must not be empty".into()));
    }
    if trimmed.len() > 2048 {
        return Err(Error::Validation(
            "source URL must be at most 2048 characters".into(),
        ));
    }
    if trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(Error::Validation(
            "source URL must not contain whitespace or control characters".into(),
        ));
    }
    let parsed = url::Url::parse(trimmed)
        .map_err(|err| Error::Validation(format!("source URL is not a valid URL: {err}")))?;
    if parsed.scheme().is_empty() {
        return Err(Error::Validation(
            "source URL must include a URL scheme".into(),
        ));
    }
    Ok(trimmed.to_string())
}

pub fn validate_source_urls(urls: Vec<String>) -> Result<Vec<String>> {
    let mut out: Vec<String> = Vec::new();
    for raw in urls {
        let url = validate_url(&raw)?;
        if !out.contains(&url) {
            out.push(url);
        }
    }
    Ok(out)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum DecisionKind {
    Created,
    Promoted,
    Dismissed,
    Deferred,
    Waiting,
    Done,
}

impl DecisionKind {
    pub fn as_str(self) -> &'static str {
        match self {
            DecisionKind::Created => "created",
            DecisionKind::Promoted => "promoted",
            DecisionKind::Dismissed => "dismissed",
            DecisionKind::Deferred => "deferred",
            DecisionKind::Waiting => "waiting",
            DecisionKind::Done => "done",
        }
    }

    pub fn parse(value: &str) -> Result<Self> {
        match value {
            "created" => Ok(DecisionKind::Created),
            "promoted" => Ok(DecisionKind::Promoted),
            "dismissed" => Ok(DecisionKind::Dismissed),
            "deferred" => Ok(DecisionKind::Deferred),
            "waiting" => Ok(DecisionKind::Waiting),
            "done" => Ok(DecisionKind::Done),
            other => Err(Error::Parse(format!("unknown decision {other:?}"))),
        }
    }

    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            DecisionKind::Promoted | DecisionKind::Dismissed | DecisionKind::Done
        )
    }

    pub fn is_open_recheck(self) -> bool {
        matches!(self, DecisionKind::Deferred | DecisionKind::Waiting)
    }
}

impl fmt::Display for DecisionKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Actor {
    Agent,
    Human,
    System,
}

impl Actor {
    pub fn as_str(self) -> &'static str {
        match self {
            Actor::Agent => "agent",
            Actor::Human => "human",
            Actor::System => "system",
        }
    }

    pub fn parse(value: &str) -> Result<Self> {
        match value {
            "agent" => Ok(Actor::Agent),
            "human" => Ok(Actor::Human),
            "system" => Ok(Actor::System),
            other => Err(Error::Parse(format!("unknown actor {other:?}"))),
        }
    }
}

impl fmt::Display for Actor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum DesiredState {
    Present,
    Absent,
}

impl DesiredState {
    pub fn as_str(self) -> &'static str {
        match self {
            DesiredState::Present => "present",
            DesiredState::Absent => "absent",
        }
    }

    pub fn parse(value: &str) -> Result<Self> {
        match value {
            "present" => Ok(DesiredState::Present),
            "absent" => Ok(DesiredState::Absent),
            other => Err(Error::Parse(format!("unknown desired_state {other:?}"))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum ProjectedState {
    Pending,
    Present,
    Absent,
}

impl ProjectedState {
    pub fn as_str(self) -> &'static str {
        match self {
            ProjectedState::Pending => "pending",
            ProjectedState::Present => "present",
            ProjectedState::Absent => "absent",
        }
    }

    pub fn parse(value: &str) -> Result<Self> {
        match value {
            "pending" => Ok(ProjectedState::Pending),
            "present" => Ok(ProjectedState::Present),
            "absent" => Ok(ProjectedState::Absent),
            other => Err(Error::Parse(format!("unknown projected_state {other:?}"))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    pub id: i64,
    pub source_key: String,
    pub source: String,
    pub source_date: NaiveDate,
    pub title: String,
    pub category: Option<String>,
    pub due_date: Option<NaiveDate>,
    pub outcome: Option<String>,
    pub next_action: Option<String>,
    pub waiting_on: Option<String>,
    pub source_urls: Vec<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Decision {
    pub id: i64,
    pub item_id: i64,
    pub decision: DecisionKind,
    pub decided_at: DateTime<Utc>,
    pub actor: Actor,
    pub reason: String,
    pub recheck_after: Option<NaiveDate>,
    pub event_uid: Option<String>,
    pub calendar_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Projection {
    pub item_id: i64,
    pub desired_state: DesiredState,
    pub projected_state: ProjectedState,
    pub calendar_id: String,
    pub event_uid: Option<String>,
    pub projected_start: Option<NaiveDate>,
    pub projected_hash: Option<String>,
    pub last_attempt_at: Option<DateTime<Utc>>,
    pub last_error: Option<String>,
    pub lease_until: Option<DateTime<Utc>>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ItemView {
    #[serde(flatten)]
    pub item: Item,
    pub state: DecisionKind,
    pub current_decision: Decision,
    pub projection: Option<Projection>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Clarification {
    pub outcome: Option<String>,
    pub next_action: Option<String>,
    pub waiting_on: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct NewItemInput {
    pub source_key: String,
    pub source: String,
    pub source_date: NaiveDate,
    pub title: String,
    pub category: Option<String>,
    pub due_date: Option<NaiveDate>,
    pub outcome: Option<String>,
    pub next_action: Option<String>,
    pub waiting_on: Option<String>,
    pub source_urls: Vec<String>,
}

impl NewItemInput {
    pub fn validate(self) -> Result<NewItemInput> {
        Ok(NewItemInput {
            source_key: validate_source_key(&self.source_key)?,
            source: validate_text("source", &self.source, 200)?,
            source_date: self.source_date,
            title: validate_text("title", &self.title, 500)?,
            category: validate_opt_text("category", self.category, 100)?,
            due_date: self.due_date,
            outcome: validate_opt_text("outcome", self.outcome, 2000)?,
            next_action: validate_opt_text("next_action", self.next_action, 2000)?,
            waiting_on: validate_opt_text("waiting_on", self.waiting_on, 200)?,
            source_urls: validate_source_urls(self.source_urls)?,
        })
    }
}

/// Desired projection presence derived from the current item and decision (ADR-0008).
pub fn desired_state_for(_item: &Item, decision: &Decision) -> DesiredState {
    match decision.decision {
        DecisionKind::Created | DecisionKind::Deferred | DecisionKind::Waiting => {
            DesiredState::Present
        }
        DecisionKind::Promoted | DecisionKind::Dismissed | DecisionKind::Done => {
            DesiredState::Absent
        }
    }
}

/// The date the item wants to be shown on when it is present.
pub fn desired_action_date(item: &Item, decision: &Decision) -> Option<NaiveDate> {
    match desired_state_for(item, decision) {
        DesiredState::Present => match decision.decision {
            DecisionKind::Created => item.due_date,
            DecisionKind::Deferred | DecisionKind::Waiting => decision.recheck_after,
            _ => None,
        },
        DesiredState::Absent => None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReminderSpec {
    pub name: String,
    pub body: String,
    pub due_date: Option<NaiveDate>,
    pub url: Option<String>,
}

impl ReminderSpec {
    pub fn content_hash(&self) -> String {
        let mut hasher = Sha256::new();
        hasher.update(self.name.as_bytes());
        hasher.update([0]);
        hasher.update(self.body.as_bytes());
        hasher.update([0]);
        hasher.update(
            format_date_opt(self.due_date)
                .unwrap_or_default()
                .as_bytes(),
        );
        hasher.update([0]);
        hasher.update(self.url.as_deref().unwrap_or("").as_bytes());
        hex(&hasher.finalize())
    }
}

/// Build the managed reminder for an open item (ADR-0008). The real past due
/// date is kept; Reminders shows overdue naturally and uses an all-day due date.
pub fn build_reminder_spec(item: &Item, decision: &Decision) -> Option<ReminderSpec> {
    if desired_state_for(item, decision) != DesiredState::Present {
        return None;
    }
    let action_date = desired_action_date(item, decision);
    let name = match item.category.as_deref() {
        Some(category) if !category.is_empty() => {
            format!("[AI][{category}] {} – {}", item.title, item.source)
        }
        _ => format!("[AI] {} – {}", item.title, item.source),
    };

    let mut lines = vec![
        format!("Quelle: {}", item.source),
        format!("Quelle-ID: {}", item.source_key),
        format!("Quelle-Datum: {}", format_date_de(item.source_date)),
    ];
    for url in &item.source_urls {
        lines.push(format!("Quelle-Link: {url}"));
    }
    if let Some(date) = action_date {
        lines.push(format!("Frist: {}", format_date_de(date)));
    }
    lines.push(format!("Aktion: {}", item.title));
    if let Some(outcome) = &item.outcome {
        lines.push(format!("Ergebnis: {outcome}"));
    }
    if let Some(next_action) = &item.next_action {
        lines.push(format!("Nächster Schritt: {next_action}"));
    }
    if let Some(waiting_on) = &item.waiting_on {
        lines.push(format!("Warten auf: {waiting_on}"));
    }
    lines.push(format!(
        "Entscheidung: {} am {} – {}",
        decision.decision,
        format_date_de(decision.decided_at.date_naive()),
        decision.reason
    ));
    lines.push(format!(
        "Erstellt durch KI am {}{}",
        format_date_de(item.created_at.date_naive()),
        if decision.decision == DecisionKind::Created {
            " – bitte prüfen"
        } else {
            ""
        }
    ));

    Some(ReminderSpec {
        name,
        body: lines.join("\n"),
        due_date: action_date,
        url: item.source_urls.first().cloned(),
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventSpec {
    pub summary: String,
    pub description: String,
    pub start_date: NaiveDate,
    pub end_date: NaiveDate,
}

impl EventSpec {
    pub fn content_hash(&self) -> String {
        let mut hasher = Sha256::new();
        hasher.update(self.summary.as_bytes());
        hasher.update([0]);
        hasher.update(self.description.as_bytes());
        hasher.update([0]);
        hasher.update(format_date(self.start_date).as_bytes());
        hasher.update([0]);
        hasher.update(format_date(self.end_date).as_bytes());
        hex(&hasher.finalize())
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Build the managed calendar event for a present item. Overdue dates are
/// moved to `today` and the title marked `[überfällig]` so no event is created
/// in the past (operations.md).
pub fn build_event_spec(item: &Item, decision: &Decision, today: NaiveDate) -> Option<EventSpec> {
    let action_date = desired_action_date(item, decision)?;
    let overdue = action_date < today;
    let start_date = if overdue { today } else { action_date };
    let end_date = start_date + chrono::Days::new(1);

    let mut summary = match item.category.as_deref() {
        Some(category) if !category.is_empty() => {
            format!("[AI][{category}] {} – {}", item.title, item.source)
        }
        _ => format!("[AI] {} – {}", item.title, item.source),
    };
    if overdue {
        summary = format!("[überfällig] {summary}");
    }

    let mut lines = vec![
        format!("Quelle: {}", item.source),
        format!("Quelle-ID: {}", item.source_key),
        format!("Quelle-Datum: {}", format_date_de(item.source_date)),
    ];
    for url in &item.source_urls {
        lines.push(format!("Quelle-Link: {url}"));
    }
    lines.push(format!(
        "Frist: {}{}",
        format_date_de(action_date),
        if overdue { " (überfällig)" } else { "" }
    ));
    lines.push(format!("Aktion: {}", item.title));
    if let Some(outcome) = &item.outcome {
        lines.push(format!("Ergebnis: {outcome}"));
    }
    if let Some(next_action) = &item.next_action {
        lines.push(format!("Nächster Schritt: {next_action}"));
    }
    if let Some(waiting_on) = &item.waiting_on {
        lines.push(format!("Warten auf: {waiting_on}"));
    }
    lines.push(format!(
        "Entscheidung: {} am {} – {}",
        decision.decision,
        format_date_de(decision.decided_at.date_naive()),
        decision.reason
    ));
    lines.push(format!(
        "Erstellt durch KI am {}{}",
        format_date_de(item.created_at.date_naive()),
        if decision.decision == DecisionKind::Created {
            " – bitte prüfen"
        } else {
            ""
        }
    ));

    Some(EventSpec {
        summary,
        description: lines.join("\n"),
        start_date,
        end_date,
    })
}

/// Extract `Quelle-ID: <source_key>` from a managed event description.
pub fn parse_marker(description: &str) -> Option<String> {
    for line in description.lines() {
        if let Some(rest) = line.strip_prefix("Quelle-ID:") {
            let value = rest.trim();
            if !value.is_empty() {
                return Some(value.to_string());
            }
        }
    }
    None
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CheckAction {
    Create,
    Exists,
    Skip,
    Wait,
    Recheck,
}

impl CheckAction {
    pub fn as_str(self) -> &'static str {
        match self {
            CheckAction::Create => "create",
            CheckAction::Exists => "exists",
            CheckAction::Skip => "skip",
            CheckAction::Wait => "wait",
            CheckAction::Recheck => "recheck",
        }
    }
}

pub fn check_action(
    state: DecisionKind,
    recheck_after: Option<NaiveDate>,
    today: NaiveDate,
) -> CheckAction {
    match state {
        DecisionKind::Created => CheckAction::Exists,
        DecisionKind::Promoted | DecisionKind::Dismissed | DecisionKind::Done => CheckAction::Skip,
        DecisionKind::Deferred | DecisionKind::Waiting => match recheck_after {
            Some(date) if date <= today => CheckAction::Recheck,
            _ => CheckAction::Wait,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(s: &str) -> NaiveDate {
        parse_date(s).unwrap()
    }

    fn ts(s: &str) -> DateTime<Utc> {
        parse_ts(s).unwrap()
    }

    fn sample_item() -> Item {
        Item {
            id: 1,
            source_key: "consorsbank:doc:638".into(),
            source: "Consorsbank".into(),
            source_date: date("2026-10-15"),
            title: "AGB zustimmen".into(),
            category: Some("Finanzen".into()),
            due_date: Some(date("2026-12-16")),
            outcome: None,
            next_action: None,
            waiting_on: None,
            source_urls: vec![
                "file:///tmp/statement.pdf".into(),
                "https://example.com/context".into(),
            ],
            created_at: ts("2026-12-13T10:00:00Z"),
            updated_at: ts("2026-12-13T10:00:00Z"),
        }
    }

    fn sample_decision(kind: DecisionKind, recheck: Option<NaiveDate>) -> Decision {
        Decision {
            id: 1,
            item_id: 1,
            decision: kind,
            decided_at: ts("2026-12-13T10:00:00Z"),
            actor: Actor::Agent,
            reason: "captured".into(),
            recheck_after: recheck,
            event_uid: None,
            calendar_id: None,
        }
    }

    #[test]
    fn desired_state_follows_adr_0008() {
        let mut item = sample_item();
        let decision = sample_decision(DecisionKind::Created, None);
        assert_eq!(desired_state_for(&item, &decision), DesiredState::Present);

        item.due_date = None;
        assert_eq!(desired_state_for(&item, &decision), DesiredState::Present);

        let waiting = sample_decision(DecisionKind::Waiting, Some(date("2027-01-02")));
        assert_eq!(desired_state_for(&item, &waiting), DesiredState::Present);

        let someday = sample_decision(DecisionKind::Deferred, None);
        assert_eq!(desired_state_for(&item, &someday), DesiredState::Present);

        for terminal in [
            DecisionKind::Promoted,
            DecisionKind::Dismissed,
            DecisionKind::Done,
        ] {
            let decision = sample_decision(terminal, None);
            assert_eq!(desired_state_for(&item, &decision), DesiredState::Absent);
        }
    }

    #[test]
    fn reminder_spec_has_contract_title_body_marker_due_date_and_url() {
        let item = sample_item();
        let decision = sample_decision(DecisionKind::Created, None);
        let spec = build_reminder_spec(&item, &decision).unwrap();
        assert_eq!(spec.name, "[AI][Finanzen] AGB zustimmen – Consorsbank");
        assert_eq!(spec.due_date, Some(date("2026-12-16")));
        assert_eq!(spec.url.as_deref(), Some("file:///tmp/statement.pdf"));
        assert!(spec.body.contains("Quelle-ID: consorsbank:doc:638"));
        assert!(spec.body.contains("Quelle-Link: file:///tmp/statement.pdf"));
        assert!(spec
            .body
            .contains("Quelle-Link: https://example.com/context"));
        assert!(spec.body.contains("bitte prüfen"));
        assert!(spec.body.contains("Quelle-Datum: 15.10.2026"));
        assert_eq!(
            parse_marker(&spec.body).as_deref(),
            Some("consorsbank:doc:638")
        );
    }

    #[test]
    fn reminder_spec_keeps_real_past_due_date_and_allows_undated_items() {
        let item = sample_item();
        let decision = sample_decision(DecisionKind::Created, None);
        let spec = build_reminder_spec(&item, &decision).unwrap();
        assert_eq!(spec.due_date, Some(date("2026-12-16")));
        assert!(!spec.name.starts_with("[überfällig]"));

        let mut undated = item;
        undated.due_date = None;
        let someday = sample_decision(DecisionKind::Deferred, None);
        let spec = build_reminder_spec(&undated, &someday).unwrap();
        assert_eq!(spec.due_date, None);
        assert!(!spec.body.contains("Frist:"));
    }

    #[test]
    fn event_spec_has_contract_title_description_and_marker() {
        let item = sample_item();
        let decision = sample_decision(DecisionKind::Created, None);
        let spec = build_event_spec(&item, &decision, date("2026-12-13")).unwrap();
        assert_eq!(spec.summary, "[AI][Finanzen] AGB zustimmen – Consorsbank");
        assert_eq!(spec.start_date, date("2026-12-16"));
        assert_eq!(spec.end_date, date("2026-12-17"));
        assert!(spec.description.contains("Quelle-ID: consorsbank:doc:638"));
        assert!(spec
            .description
            .contains("Quelle-Link: file:///tmp/statement.pdf"));
        assert!(spec.description.contains("bitte prüfen"));
        assert!(spec.description.contains("Quelle-Datum: 15.10.2026"));
        assert_eq!(
            parse_marker(&spec.description).as_deref(),
            Some("consorsbank:doc:638")
        );
    }

    #[test]
    fn overdue_event_is_moved_to_today_and_marked() {
        let item = sample_item();
        let decision = sample_decision(DecisionKind::Created, None);
        let spec = build_event_spec(&item, &decision, date("2026-12-20")).unwrap();
        assert_eq!(spec.start_date, date("2026-12-20"));
        assert!(spec.summary.starts_with("[überfällig] "));
        assert!(spec.description.contains("(überfällig)"));
    }

    #[test]
    fn check_action_distinguishes_open_rechecks() {
        let today = date("2026-12-16");
        assert_eq!(
            check_action(DecisionKind::Created, None, today),
            CheckAction::Exists
        );
        assert_eq!(
            check_action(DecisionKind::Promoted, None, today),
            CheckAction::Skip
        );
        assert_eq!(
            check_action(DecisionKind::Deferred, Some(date("2027-01-01")), today),
            CheckAction::Wait
        );
        assert_eq!(
            check_action(DecisionKind::Deferred, Some(date("2026-12-16")), today),
            CheckAction::Recheck
        );
        assert_eq!(
            check_action(DecisionKind::Waiting, None, today),
            CheckAction::Wait
        );
    }

    #[test]
    fn validation_rejects_bad_inputs() {
        assert!(validate_source_key("").is_err());
        assert!(validate_source_key("two words").is_err());
        assert!(validate_text("title", "line\nbreak", 10).is_err());
        assert!(parse_date("16.12.2026").is_err());
        assert!(validate_opt_url(Some("not a url".into())).is_err());
        assert!(validate_opt_url(Some("/relative".into())).is_err());
        assert!(validate_opt_url(Some("file:///tmp/x.pdf".into())).is_ok());
        let urls = validate_source_urls(vec![
            "file:///tmp/x.pdf".into(),
            "file:///tmp/x.pdf".into(),
            "https://example.com/y".into(),
        ])
        .unwrap();
        assert_eq!(urls, vec!["file:///tmp/x.pdf", "https://example.com/y"]);
        assert!(validate_source_urls(vec!["not a url".into()]).is_err());
    }
}
