use std::path::PathBuf;
use std::process::ExitCode;

use chrono::{NaiveDate, Utc};
use clap::{Parser, Subcommand, ValueEnum};
use rusqlite::Connection;
use serde_json::{json, Value};

use crate::backup::{self, default_backup_path, verify_file};
use crate::calendar::CalDavCalendar;
use crate::config::Config;
use crate::db::{open_and_migrate, schema_version};
use crate::error::{Error, Result};
use crate::model::{
    check_action, desired_action_date, desired_state_for, parse_date, today_local,
    validate_opt_text, validate_source_urls, validate_text, Actor, CheckAction, Clarification,
    DecisionKind, ItemView, NewItemInput, ProjectedState, PROJECTION_TARGET_ID,
};
use crate::projection::{self, ProjectOutcome};
use crate::reminders::EventKitReminders;
use crate::store::{
    append_decision, decisions_for_item, insert_capture, list_views, load_view_by_id,
    load_view_by_source_key, update_source_urls, DecideInput,
};

#[derive(Debug, Parser)]
#[command(
    name = "ai-inbox",
    version,
    about = "Local sync point for AI-discovered reminders and follow-ups"
)]
pub struct Cli {
    /// Override today's local date (YYYY-MM-DD); intended for tests.
    #[arg(long, global = true, hide = true)]
    today: Option<String>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Print the version as JSON.
    Version,
    /// Check paths, schema, integrity, permissions, and backups.
    #[command(visible_alias = "validate")]
    Doctor,
    /// Check whether a source key is known and what the caller should do.
    Check {
        #[arg(long)]
        source_key: String,
    },
    /// Capture a new item (idempotent by source_key) and project it when dated.
    Add {
        #[arg(long)]
        source_key: String,
        #[arg(long)]
        source: String,
        #[arg(long)]
        source_date: String,
        #[arg(long)]
        title: String,
        #[arg(long)]
        category: Option<String>,
        #[arg(long)]
        due_date: Option<String>,
        #[arg(long)]
        outcome: Option<String>,
        #[arg(long)]
        next_action: Option<String>,
        #[arg(long)]
        waiting_on: Option<String>,
        /// Durable source link; repeat for multiple links.
        #[arg(long = "source-url", value_name = "URL")]
        source_urls: Vec<String>,
        #[arg(long)]
        dry_run: bool,
    },
    /// Replace an item's durable source links (allowed for promoted items too).
    SetSources {
        #[arg(long)]
        source_key: String,
        /// Durable source link; repeat for multiple links.
        #[arg(long = "source-url", value_name = "URL")]
        source_urls: Vec<String>,
        /// Remove all source links from the item.
        #[arg(long)]
        clear: bool,
        #[arg(long)]
        dry_run: bool,
    },
    /// List current items with optional filters.
    List {
        #[arg(long, value_enum)]
        state: Option<DecisionKind>,
        #[arg(long)]
        category: Option<String>,
        #[arg(long)]
        source: Option<String>,
        #[arg(long)]
        waiting_on: Option<String>,
        #[arg(long)]
        due_from: Option<String>,
        #[arg(long)]
        due_to: Option<String>,
        #[arg(long)]
        recheck_from: Option<String>,
        #[arg(long)]
        recheck_to: Option<String>,
        #[arg(long)]
        undated: bool,
        #[arg(long)]
        history: bool,
    },
    /// Read-only weekly review queues and aging counts.
    Review,
    /// Append a confirmed triage decision and update the projection.
    Decide {
        #[arg(long)]
        source_key: String,
        #[arg(long, value_enum)]
        decision: DecideAction,
        #[arg(long)]
        reason: String,
        #[arg(long, value_enum, default_value = "agent")]
        actor: ActorArg,
        #[arg(long)]
        recheck_after: Option<String>,
        #[arg(long)]
        outcome: Option<String>,
        #[arg(long)]
        next_action: Option<String>,
        #[arg(long)]
        waiting_on: Option<String>,
        #[arg(long)]
        dry_run: bool,
    },
    /// Report missing, stale, duplicate, orphaned, and unknown projections (read-only).
    Reconcile,
    /// Migrate items from the AI Inbox calendar to Reminders and remove migrated events.
    Migrate,
    /// Take a verified local SQLite backup with VACUUM INTO.
    Backup {
        #[arg(long)]
        to: Option<PathBuf>,
    },
    /// Verify a backup file's integrity and schema version.
    VerifyBackup {
        #[arg(long)]
        file: PathBuf,
    },
    /// Restore a backup into an explicit target database path.
    Restore {
        #[arg(long)]
        from: PathBuf,
        #[arg(long)]
        to: PathBuf,
    },
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum DecideAction {
    Promoted,
    Dismissed,
    Deferred,
    Waiting,
    Done,
}

impl From<DecideAction> for DecisionKind {
    fn from(value: DecideAction) -> Self {
        match value {
            DecideAction::Promoted => DecisionKind::Promoted,
            DecideAction::Dismissed => DecisionKind::Dismissed,
            DecideAction::Deferred => DecisionKind::Deferred,
            DecideAction::Waiting => DecisionKind::Waiting,
            DecideAction::Done => DecisionKind::Done,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum ActorArg {
    Agent,
    Human,
}

impl From<ActorArg> for Actor {
    fn from(value: ActorArg) -> Self {
        match value {
            ActorArg::Agent => Actor::Agent,
            ActorArg::Human => Actor::Human,
        }
    }
}

pub fn run() -> ExitCode {
    let cli = Cli::parse();
    match execute(cli) {
        Ok((value, ok)) => {
            match serde_json::to_string_pretty(&value) {
                Ok(text) => println!("{text}"),
                Err(err) => {
                    eprintln!("{}", json!({"ok": false, "error": err.to_string()}));
                    return ExitCode::FAILURE;
                }
            }
            if ok {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Err(err) => {
            eprintln!(
                "{}",
                serde_json::to_string_pretty(&json!({"ok": false, "error": err.to_string()}))
                    .unwrap_or_else(|_| "{\"ok\":false,\"error\":\"unknown error\"}".to_string())
            );
            ExitCode::FAILURE
        }
    }
}

fn execute(cli: Cli) -> Result<(Value, bool)> {
    let today = match cli.today.as_deref() {
        Some(raw) => parse_date(raw)?,
        None => today_local(),
    };
    let config = Config::load()?;
    let now = Utc::now();

    match cli.command {
        Command::Version => Ok((
            json!({
                "name": "ai-inbox",
                "version": env!("CARGO_PKG_VERSION"),
            }),
            true,
        )),
        Command::Doctor => crate::doctor::run(&config),
        Command::Check { source_key } => {
            let key = crate::model::validate_source_key(&source_key)?;
            let conn = open_and_migrate(&config.db_path)?;
            Ok((cmd_check(&conn, &key, today)?, true))
        }
        Command::Add {
            source_key,
            source,
            source_date,
            title,
            category,
            due_date,
            outcome,
            next_action,
            waiting_on,
            source_urls,
            dry_run,
        } => {
            let input = NewItemInput {
                source_key,
                source,
                source_date: parse_date(&source_date)?,
                title,
                category,
                due_date: due_date.as_deref().map(parse_date).transpose()?,
                outcome,
                next_action,
                waiting_on,
                source_urls,
            }
            .validate()?;
            let mut conn = open_and_migrate(&config.db_path)?;
            Ok((
                cmd_add(&mut conn, &config, input, today, now, dry_run)?,
                true,
            ))
        }
        Command::SetSources {
            source_key,
            source_urls,
            clear,
            dry_run,
        } => {
            let key = crate::model::validate_source_key(&source_key)?;
            if clear && !source_urls.is_empty() {
                return Err(Error::Validation(
                    "--clear cannot be combined with --source-url".into(),
                ));
            }
            if !clear && source_urls.is_empty() {
                return Err(Error::Validation(
                    "provide at least one --source-url or use --clear".into(),
                ));
            }
            let urls = if clear {
                Vec::new()
            } else {
                validate_source_urls(source_urls)?
            };
            let mut conn = open_and_migrate(&config.db_path)?;
            Ok((
                cmd_set_sources(&mut conn, &config, &key, &urls, today, now, dry_run)?,
                true,
            ))
        }
        Command::List {
            state,
            category,
            source,
            waiting_on,
            due_from,
            due_to,
            recheck_from,
            recheck_to,
            undated,
            history,
        } => {
            let conn = open_and_migrate(&config.db_path)?;
            let filters = ListFilters {
                state,
                category,
                source,
                waiting_on,
                due_from: due_from.as_deref().map(parse_date).transpose()?,
                due_to: due_to.as_deref().map(parse_date).transpose()?,
                recheck_from: recheck_from.as_deref().map(parse_date).transpose()?,
                recheck_to: recheck_to.as_deref().map(parse_date).transpose()?,
                undated,
                history,
            };
            Ok((cmd_list(&conn, &filters)?, true))
        }
        Command::Review => {
            let conn = open_and_migrate(&config.db_path)?;
            Ok((cmd_review(&conn, &config, today)?, true))
        }
        Command::Decide {
            source_key,
            decision,
            reason,
            actor,
            recheck_after,
            outcome,
            next_action,
            waiting_on,
            dry_run,
        } => {
            let key = crate::model::validate_source_key(&source_key)?;
            let kind: DecisionKind = decision.into();
            let reason = validate_text("reason", &reason, 2000)?;
            let recheck = recheck_after.as_deref().map(parse_date).transpose()?;
            if recheck.is_some() && !kind.is_open_recheck() {
                return Err(Error::Validation(format!(
                    "recheck_after is only valid for deferred or waiting decisions, not {kind}"
                )));
            }
            let clarification = build_clarification(outcome, next_action, waiting_on)?;
            let input = DecideInput {
                decision: kind,
                actor: actor.into(),
                reason,
                recheck_after: recheck,
                clarification,
            };
            let mut conn = open_and_migrate(&config.db_path)?;
            Ok((
                cmd_decide(&mut conn, &config, &key, &input, today, now, dry_run)?,
                true,
            ))
        }
        Command::Reconcile => {
            let conn = open_and_migrate(&config.db_path)?;
            Ok((cmd_reconcile(&conn, &config, today)?, true))
        }
        Command::Migrate => {
            let mut conn = open_and_migrate(&config.db_path)?;
            Ok((cmd_migrate(&mut conn, &config, today, now)?, true))
        }
        Command::Backup { to } => {
            let conn = open_and_migrate(&config.db_path)?;
            let target = to.unwrap_or_else(|| default_backup_path(&config.backups_dir(), now));
            let report = backup::backup(&conn, &target, now)?;
            Ok((serde_json::to_value(report)?, true))
        }
        Command::VerifyBackup { file } => {
            let report = verify_file(&file)?;
            Ok((serde_json::to_value(report)?, true))
        }
        Command::Restore { from, to } => {
            let report = backup::restore(&from, &to, now)?;
            let mut value = serde_json::to_value(report)?;
            if let Some(object) = value.as_object_mut() {
                if to.exists() {
                    let conn = open_and_migrate(&to)?;
                    let source_key_count: i64 =
                        conn.query_row("SELECT COUNT(*) FROM items", [], |row| row.get(0))?;
                    let decision_count: i64 =
                        conn.query_row("SELECT COUNT(*) FROM decisions", [], |row| row.get(0))?;
                    let _ = schema_version(&conn)?;
                    object.insert("items".into(), json!(source_key_count));
                    object.insert("decisions".into(), json!(decision_count));
                }
            }
            Ok((value, true))
        }
    }
}

fn build_clarification(
    outcome: Option<String>,
    next_action: Option<String>,
    waiting_on: Option<String>,
) -> Result<Clarification> {
    Ok(Clarification {
        outcome: validate_opt_text("outcome", outcome, 2000)?,
        next_action: validate_opt_text("next_action", next_action, 2000)?,
        waiting_on: validate_opt_text("waiting_on", waiting_on, 200)?,
    })
}

fn cmd_check(conn: &Connection, source_key: &str, today: NaiveDate) -> Result<Value> {
    match load_view_by_source_key(conn, source_key)? {
        Some(view) => {
            let action = check_action(view.state, view.current_decision.recheck_after, today);
            Ok(json!({
                "source_key": source_key,
                "known": true,
                "action": action.as_str(),
                "today": today,
                "recheck_after": view.current_decision.recheck_after,
                "item": view,
            }))
        }
        None => Ok(json!({
            "source_key": source_key,
            "known": false,
            "action": CheckAction::Create.as_str(),
            "today": today,
            "recheck_after": null,
            "item": null,
        })),
    }
}

fn run_projection(
    conn: &mut Connection,
    config: &Config,
    item_id: i64,
    today: NaiveDate,
    now: chrono::DateTime<Utc>,
) -> Result<ProjectOutcome> {
    match EventKitReminders::from_config(config) {
        Ok(reminders) => {
            projection::project_item(conn, Some(&reminders), None, item_id, today, now)
        }
        Err(setup_error) => {
            projection::project_item(conn, None, Some(&setup_error), item_id, today, now)
        }
    }
}

fn projection_status(
    view: &ItemView,
    outcome: Option<&ProjectOutcome>,
) -> (String, Option<String>) {
    match outcome {
        Some(outcome) => (outcome.status.clone(), outcome.error.clone()),
        None => {
            let status = view
                .projection
                .as_ref()
                .map(|p| p.projected_state.as_str().to_string())
                .unwrap_or_else(|| "pending".to_string());
            let error = view.projection.as_ref().and_then(|p| p.last_error.clone());
            (status, error)
        }
    }
}

fn cmd_add(
    conn: &mut Connection,
    config: &Config,
    input: NewItemInput,
    today: NaiveDate,
    now: chrono::DateTime<Utc>,
    dry_run: bool,
) -> Result<Value> {
    if let Some(existing) = load_view_by_source_key(conn, &input.source_key)? {
        let action = check_action(
            existing.state,
            existing.current_decision.recheck_after,
            today,
        );
        if dry_run {
            return Ok(json!({
                "dry_run": true,
                "action": action.as_str(),
                "known": true,
                "item": existing,
            }));
        }
        match existing.state {
            DecisionKind::Created => {
                let desired = desired_state_for(&existing.item, &existing.current_decision);
                let mut view = existing;
                let outcome = if projection::needs_projection(view.projection.as_ref(), desired) {
                    let outcome = run_projection(conn, config, view.item.id, today, now)?;
                    view = load_view_by_id(conn, view.item.id)?.unwrap();
                    Some(outcome)
                } else {
                    None
                };
                let (status, error) = projection_status(&view, outcome.as_ref());
                return Ok(json!({
                    "dry_run": false,
                    "action": "exists",
                    "created": false,
                    "item": view,
                    "projection_status": status,
                    "projection_error": error,
                }));
            }
            DecisionKind::Promoted | DecisionKind::Dismissed | DecisionKind::Done => {
                return Ok(json!({
                    "dry_run": false,
                    "action": "skip",
                    "created": false,
                    "item": existing,
                }));
            }
            DecisionKind::Deferred | DecisionKind::Waiting => {
                if action == CheckAction::Recheck {
                    let recheck_date =
                        existing.current_decision.recheck_after.ok_or_else(|| {
                            Error::Conflict("recheck state has no recheck date".into())
                        })?;
                    let new_due = input.due_date.or(Some(recheck_date));
                    let decision_input = DecideInput {
                        decision: DecisionKind::Created,
                        actor: Actor::Agent,
                        reason: "recheck due; resurfaced by add".into(),
                        recheck_after: None,
                        clarification: Clarification {
                            outcome: input.outcome,
                            next_action: input.next_action,
                            waiting_on: input.waiting_on,
                        },
                    };
                    append_decision(
                        conn,
                        existing.item.id,
                        &decision_input,
                        new_due,
                        PROJECTION_TARGET_ID,
                        now,
                    )?;
                    let outcome = run_projection(conn, config, existing.item.id, today, now)?;
                    let view = load_view_by_id(conn, existing.item.id)?.unwrap();
                    return Ok(json!({
                        "dry_run": false,
                        "action": "recheck",
                        "created": false,
                        "resurfaced": true,
                        "item": view,
                        "projection_status": outcome.status,
                        "projection_error": outcome.error,
                    }));
                }
                return Ok(json!({
                    "dry_run": false,
                    "action": "wait",
                    "created": false,
                    "item": existing,
                }));
            }
        }
    }

    if dry_run {
        return Ok(json!({
            "dry_run": true,
            "action": "create",
            "known": false,
            "item": null,
            "input": input,
        }));
    }

    let captured = insert_capture(
        conn,
        &input,
        Actor::Agent,
        "captured via add",
        PROJECTION_TARGET_ID,
        now,
    )?;
    let outcome = run_projection(conn, config, captured.item_id, today, now)?;
    let view = load_view_by_id(conn, captured.item_id)?.unwrap();
    Ok(json!({
        "dry_run": false,
        "action": "created",
        "created": true,
        "item": view,
        "projection_status": outcome.status,
        "projection_error": outcome.error,
    }))
}

fn cmd_set_sources(
    conn: &mut Connection,
    config: &Config,
    source_key: &str,
    source_urls: &[String],
    today: NaiveDate,
    now: chrono::DateTime<Utc>,
    dry_run: bool,
) -> Result<Value> {
    let view = load_view_by_source_key(conn, source_key)?
        .ok_or_else(|| Error::NotFound(format!("no item for source_key {source_key:?}")))?;
    if dry_run {
        let mut planned_item = view.item.clone();
        planned_item.source_urls = source_urls.to_vec();
        return Ok(json!({
            "dry_run": true,
            "action": "set-sources",
            "item": planned_item,
            "source_urls": source_urls,
        }));
    }
    update_source_urls(conn, view.item.id, source_urls, now)?;
    let desired = desired_state_for(&view.item, &view.current_decision);
    let outcome = if desired == crate::model::DesiredState::Present {
        Some(run_projection(conn, config, view.item.id, today, now)?)
    } else {
        None
    };
    let updated = load_view_by_id(conn, view.item.id)?.unwrap();
    let (status, error) = projection_status(&updated, outcome.as_ref());
    Ok(json!({
        "dry_run": false,
        "action": "sources_updated",
        "item": updated,
        "source_urls": source_urls,
        "projection_status": status,
        "projection_error": error,
    }))
}

fn cmd_decide(
    conn: &mut Connection,
    config: &Config,
    source_key: &str,
    input: &DecideInput,
    today: NaiveDate,
    now: chrono::DateTime<Utc>,
    dry_run: bool,
) -> Result<Value> {
    let view = load_view_by_source_key(conn, source_key)?
        .ok_or_else(|| Error::NotFound(format!("no item for source_key {source_key:?}")))?;
    if view.state == DecisionKind::Promoted {
        return Err(Error::Conflict(format!(
            "item {source_key:?} is already promoted; promoted is terminal for the AI Inbox"
        )));
    }
    if dry_run {
        let mut planned_item = view.item.clone();
        if let Some(value) = &input.clarification.outcome {
            planned_item.outcome = Some(value.clone());
        }
        if let Some(value) = &input.clarification.next_action {
            planned_item.next_action = Some(value.clone());
        }
        if let Some(value) = &input.clarification.waiting_on {
            planned_item.waiting_on = Some(value.clone());
        }
        let planned_decision = crate::model::Decision {
            id: view.current_decision.id + 1,
            item_id: planned_item.id,
            decision: input.decision,
            decided_at: now,
            actor: input.actor,
            reason: input.reason.clone(),
            recheck_after: input.recheck_after,
            event_uid: None,
            calendar_id: None,
        };
        let desired = desired_state_for(&planned_item, &planned_decision);
        return Ok(json!({
            "dry_run": true,
            "action": "decide",
            "item": view,
            "planned_decision": planned_decision,
            "desired_state": desired.as_str(),
        }));
    }
    append_decision(conn, view.item.id, input, None, PROJECTION_TARGET_ID, now)?;
    let outcome = run_projection(conn, config, view.item.id, today, now)?;
    let updated = load_view_by_id(conn, view.item.id)?.unwrap();
    Ok(json!({
        "dry_run": false,
        "action": "decided",
        "item": updated,
        "desired_state": updated.projection.as_ref().map(|p| p.desired_state.as_str()),
        "projection_status": outcome.status,
        "projection_error": outcome.error,
    }))
}

struct ListFilters {
    state: Option<DecisionKind>,
    category: Option<String>,
    source: Option<String>,
    waiting_on: Option<String>,
    due_from: Option<NaiveDate>,
    due_to: Option<NaiveDate>,
    recheck_from: Option<NaiveDate>,
    recheck_to: Option<NaiveDate>,
    undated: bool,
    history: bool,
}

fn cmd_list(conn: &Connection, filters: &ListFilters) -> Result<Value> {
    let views = list_views(conn)?;
    let waiting_needle = filters.waiting_on.as_ref().map(|s| s.to_lowercase());
    let mut filtered: Vec<ItemView> = views
        .into_iter()
        .filter(|view| {
            if let Some(state) = filters.state {
                if view.state != state {
                    return false;
                }
            }
            if let Some(category) = &filters.category {
                if view.item.category.as_deref() != Some(category.as_str()) {
                    return false;
                }
            }
            if let Some(source) = &filters.source {
                if !view.item.source.eq_ignore_ascii_case(source) {
                    return false;
                }
            }
            if let Some(needle) = &waiting_needle {
                let found = view
                    .item
                    .waiting_on
                    .as_deref()
                    .map(|value| value.to_lowercase().contains(needle))
                    .unwrap_or(false);
                if !found {
                    return false;
                }
            }
            if let Some(from) = filters.due_from {
                match view.item.due_date {
                    Some(date) if date >= from => {}
                    _ => return false,
                }
            }
            if let Some(to) = filters.due_to {
                match view.item.due_date {
                    Some(date) if date <= to => {}
                    _ => return false,
                }
            }
            if let Some(from) = filters.recheck_from {
                match view.current_decision.recheck_after {
                    Some(date) if date >= from => {}
                    _ => return false,
                }
            }
            if let Some(to) = filters.recheck_to {
                match view.current_decision.recheck_after {
                    Some(date) if date <= to => {}
                    _ => return false,
                }
            }
            !(filters.undated && view.item.due_date.is_some())
        })
        .collect();

    let far_future = NaiveDate::from_ymd_opt(9999, 12, 31).unwrap();
    filtered.sort_by_key(|view| {
        let date = desired_action_date(&view.item, &view.current_decision)
            .or(view.item.due_date)
            .or(view.current_decision.recheck_after)
            .unwrap_or(far_future);
        (date, view.item.id)
    });

    let mut items = Vec::with_capacity(filtered.len());
    for view in filtered {
        let mut value = serde_json::to_value(&view)?;
        if filters.history {
            let decisions = decisions_for_item(conn, view.item.id)?;
            if let Some(object) = value.as_object_mut() {
                object.insert("decisions".into(), serde_json::to_value(decisions)?);
            }
        }
        items.push(value);
    }
    Ok(json!({
        "count": items.len(),
        "items": items,
    }))
}

fn review_entry(view: &ItemView, today: NaiveDate) -> Result<Value> {
    let action_date = desired_action_date(&view.item, &view.current_decision);
    let overdue = action_date.map(|date| date < today).unwrap_or(false);
    let age_days = (today - view.item.created_at.date_naive())
        .num_days()
        .max(0);
    let undated = view.item.due_date.is_none() && view.current_decision.recheck_after.is_none();
    let mut value = serde_json::to_value(view)?;
    if let Some(object) = value.as_object_mut() {
        object.insert("action_date".into(), serde_json::to_value(action_date)?);
        object.insert("overdue".into(), json!(overdue));
        object.insert("age_days".into(), json!(age_days));
        object.insert("undated".into(), json!(undated));
    }
    Ok(value)
}

fn aging_buckets(entries: &[Value]) -> Value {
    let mut fresh = 0usize;
    let mut medium = 0usize;
    let mut old = 0usize;
    for entry in entries {
        let age = entry.get("age_days").and_then(Value::as_i64).unwrap_or(0);
        if age <= 7 {
            fresh += 1;
        } else if age <= 30 {
            medium += 1;
        } else {
            old += 1;
        }
    }
    json!({"0_7": fresh, "8_30": medium, "31_plus": old})
}

fn cmd_review(conn: &Connection, config: &Config, today: NaiveDate) -> Result<Value> {
    let views = list_views(conn)?;
    let mut untriaged = Vec::new();
    let mut due_and_overdue = Vec::new();
    let mut waiting_for = Vec::new();
    let mut tickler_due = Vec::new();
    let mut someday_maybe = Vec::new();
    let mut projection_issues = Vec::new();

    for view in &views {
        let entry = review_entry(view, today)?;
        match view.state {
            DecisionKind::Created => {
                untriaged.push(entry.clone());
                if let Some(due) = view.item.due_date {
                    if due <= today {
                        due_and_overdue.push(entry);
                    }
                }
            }
            DecisionKind::Waiting => {
                waiting_for.push(entry);
            }
            DecisionKind::Deferred => match view.current_decision.recheck_after {
                Some(date) if date <= today => tickler_due.push(entry),
                Some(_) => {}
                None => someday_maybe.push(entry),
            },
            DecisionKind::Promoted | DecisionKind::Dismissed | DecisionKind::Done => {}
        }
        if let Some(projection) = &view.projection {
            if projection.projected_state == ProjectedState::Pending
                || projection.last_error.is_some()
            {
                projection_issues.push(json!({
                    "source_key": view.item.source_key,
                    "item_id": view.item.id,
                    "state": view.state,
                    "desired_state": projection.desired_state,
                    "projected_state": projection.projected_state,
                    "last_error": projection.last_error,
                    "last_attempt_at": projection.last_attempt_at,
                }));
            }
        }
    }

    let (reminders_checked, reminders_error, orphaned) =
        match EventKitReminders::from_config(config) {
            Ok(reminders) => match projection::scan(&reminders, &views, today) {
                Ok(report) => (true, None, serde_json::to_value(report.orphaned)?),
                Err(err) => (false, Some(err.to_string()), json!([])),
            },
            Err(err) => (false, Some(err), json!([])),
        };

    let orphaned_len = orphaned.as_array().map(|a| a.len()).unwrap_or(0);
    let counts = json!({
        "untriaged": untriaged.len(),
        "due_and_overdue": due_and_overdue.len(),
        "waiting_for": waiting_for.len(),
        "tickler_due": tickler_due.len(),
        "someday_maybe": someday_maybe.len(),
        "orphaned_projections": orphaned_len,
    });
    let aging = json!({
        "untriaged": aging_buckets(&untriaged),
        "due_and_overdue": aging_buckets(&due_and_overdue),
        "waiting_for": aging_buckets(&waiting_for),
        "tickler_due": aging_buckets(&tickler_due),
        "someday_maybe": aging_buckets(&someday_maybe),
    });

    Ok(json!({
        "date": today,
        "queues": {
            "untriaged": untriaged,
            "due_and_overdue": due_and_overdue,
            "waiting_for": waiting_for,
            "tickler_due": tickler_due,
            "someday_maybe": someday_maybe,
            "orphaned_projections": orphaned,
        },
        "counts": counts,
        "aging": aging,
        "projection_issues": projection_issues,
        "reminders_checked": reminders_checked,
        "reminders_error": reminders_error,
    }))
}

fn cmd_migrate(
    conn: &mut Connection,
    config: &Config,
    today: NaiveDate,
    now: chrono::DateTime<Utc>,
) -> Result<Value> {
    let reminders = EventKitReminders::from_config(config).map_err(Error::Reminders)?;
    let calendar = CalDavCalendar::from_config(config).map_err(Error::Calendar)?;
    let outcome = projection::migrate_from_calendar(conn, &reminders, &calendar, today, now)?;
    Ok(serde_json::to_value(outcome)?)
}

fn cmd_reconcile(conn: &Connection, config: &Config, today: NaiveDate) -> Result<Value> {
    let reminders = EventKitReminders::from_config(config).map_err(Error::Reminders)?;
    let views = list_views(conn)?;
    let report = projection::scan(&reminders, &views, today)?;
    let mut value = serde_json::to_value(report)?;
    if let Some(object) = value.as_object_mut() {
        object.insert("reminders_list".into(), json!(config.reminders_list_name));
        object.insert("target_id".into(), json!(PROJECTION_TARGET_ID));
        object.insert("date".into(), json!(today));
    }
    Ok(value)
}
