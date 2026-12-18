use std::collections::BTreeMap;

use chrono::{DateTime, NaiveDate, Utc};
use rusqlite::{params, Connection};
use serde::Serialize;

use crate::calendar::{CalendarClient, RemoteEvent};
use crate::error::{Error, Result};
use crate::model::{
    build_reminder_spec, desired_action_date, desired_state_for, format_ts, DesiredState, Item,
    ItemView, ProjectedState, Projection, ReminderSpec, PROJECTION_TARGET_ID,
};
use crate::reminders::{RemindersClient, RemoteReminder};
use crate::store::{
    get_projection, list_views, load_view_by_id, update_projection, ProjectionUpdate,
};

#[derive(Debug, Clone, Serialize)]
pub struct ProjectOutcome {
    pub status: String,
    pub error: Option<String>,
    pub projection: Option<Projection>,
}

impl ProjectOutcome {
    pub fn from_projection(projection: Option<Projection>, error: Option<String>) -> Self {
        let status = match projection.as_ref() {
            Some(_) if error.is_some() => "pending".to_string(),
            Some(p) => p.projected_state.as_str().to_string(),
            None => "pending".to_string(),
        };
        ProjectOutcome {
            status,
            error,
            projection,
        }
    }
}

pub fn needs_projection(projection: Option<&Projection>, desired: DesiredState) -> bool {
    let Some(p) = projection else {
        return true;
    };
    if p.calendar_id != PROJECTION_TARGET_ID {
        return true;
    }
    if p.last_error.is_some() {
        return true;
    }
    if p.desired_state != desired {
        return true;
    }
    !matches!(
        (desired, p.projected_state),
        (DesiredState::Present, ProjectedState::Present)
            | (DesiredState::Absent, ProjectedState::Absent)
    )
}

struct Applied {
    projected_state: ProjectedState,
    event_uid: Option<String>,
    projected_start: Option<NaiveDate>,
    projected_hash: Option<String>,
}

fn record_failure(
    conn: &Connection,
    item_id: i64,
    error: &str,
    now: DateTime<Utc>,
) -> Result<Projection> {
    let now_s = format_ts(now);
    conn.execute(
        "UPDATE projections SET
            projected_state = 'pending',
            last_attempt_at = ?1,
            last_error = ?2,
            lease_until = NULL,
            updated_at = ?1
         WHERE item_id = ?3",
        params![now_s, error, item_id],
    )?;
    get_projection(conn, item_id)?
        .ok_or_else(|| Error::NotFound(format!("projection for item {item_id} not found")))
}

fn claim_lease(conn: &Connection, item_id: i64, now: DateTime<Utc>) -> Result<bool> {
    let now_s = format_ts(now);
    let lease_s = format_ts(now + chrono::Duration::minutes(2));
    let changed = conn.execute(
        "UPDATE projections SET lease_until = ?1, updated_at = ?2
         WHERE item_id = ?3 AND (lease_until IS NULL OR lease_until < ?2)",
        params![lease_s, now_s, item_id],
    )?;
    Ok(changed == 1)
}

fn release_lease(conn: &Connection, item_id: i64, now: DateTime<Utc>) -> Result<()> {
    conn.execute(
        "UPDATE projections SET lease_until = NULL, updated_at = ?1 WHERE item_id = ?2",
        params![format_ts(now), item_id],
    )?;
    Ok(())
}

fn normalize_url(value: Option<&str>) -> Option<&str> {
    match value {
        Some(value) if !value.is_empty() => Some(value),
        _ => None,
    }
}

fn reminder_matches_spec(reminder: &RemoteReminder, spec: &ReminderSpec) -> bool {
    reminder.name == spec.name
        && reminder.body.as_deref().unwrap_or("") == spec.body
        && reminder.due_date == spec.due_date
        && normalize_url(reminder.url.as_deref()) == normalize_url(spec.url.as_deref())
}

fn choose_canonical(reminders: &[RemoteReminder], stored_id: Option<&str>) -> Option<usize> {
    if let Some(id) = stored_id {
        if let Some(index) = reminders
            .iter()
            .position(|reminder| reminder.id.as_deref() == Some(id))
        {
            return Some(index);
        }
    }
    let far_future = NaiveDate::from_ymd_opt(9999, 12, 31).unwrap();
    reminders
        .iter()
        .enumerate()
        .min_by_key(|(_, reminder)| {
            (
                reminder.due_date.unwrap_or(far_future),
                reminder
                    .created_at
                    .map(|value| (value * 1000.0) as i64)
                    .unwrap_or(i64::MAX),
                reminder.id.clone().unwrap_or_default(),
            )
        })
        .map(|(index, _)| index)
}

fn apply_present(
    reminders: &dyn RemindersClient,
    item: &Item,
    projection: &Projection,
    spec: &ReminderSpec,
) -> Result<Applied> {
    let remote = reminders.list_reminders()?;
    let matches: Vec<RemoteReminder> = remote
        .into_iter()
        .filter(|reminder| reminder.marker().as_deref() == Some(item.source_key.as_str()))
        .collect();

    let canonical_index = choose_canonical(&matches, projection.event_uid.as_deref());
    let canonical = canonical_index.map(|index| matches[index].clone());

    // Remove managed duplicates, keeping the canonical reminder.
    for (index, reminder) in matches.iter().enumerate() {
        if Some(index) == canonical_index {
            continue;
        }
        let id = reminder.id.as_deref().ok_or_else(|| {
            Error::Reminders("duplicate managed reminder has no id; cannot delete it".into())
        })?;
        reminders.delete_reminder(id)?;
    }

    let (id, needs_update) = match canonical {
        Some(reminder) => {
            let id = reminder.id.clone().ok_or_else(|| {
                Error::Reminders("managed reminder has no id; cannot update it".into())
            })?;
            (id, !reminder_matches_spec(&reminder, spec))
        }
        None => {
            reminders.create_reminder(spec)?;
            // Re-list and adopt the reminder carrying our marker.
            let remote = reminders.list_reminders()?;
            let matches: Vec<RemoteReminder> = remote
                .into_iter()
                .filter(|reminder| reminder.marker().as_deref() == Some(item.source_key.as_str()))
                .collect();
            let index = choose_canonical(&matches, None).ok_or_else(|| {
                Error::Reminders(
                    "created reminder was not found by its Quelle-ID marker after re-listing"
                        .into(),
                )
            })?;
            for (other_index, reminder) in matches.iter().enumerate() {
                if other_index == index {
                    continue;
                }
                if let Some(other_id) = reminder.id.as_deref() {
                    reminders.delete_reminder(other_id)?;
                }
            }
            let id = matches[index].id.clone().ok_or_else(|| {
                Error::Reminders("created reminder has no id in the helper response".into())
            })?;
            (id, false)
        }
    };

    if needs_update {
        reminders.update_reminder(&id, spec)?;
    }

    Ok(Applied {
        projected_state: ProjectedState::Present,
        event_uid: Some(id),
        projected_start: spec.due_date,
        projected_hash: Some(spec.content_hash()),
    })
}

fn apply_absent(
    reminders: &dyn RemindersClient,
    item: &Item,
    projection: &Projection,
) -> Result<Applied> {
    let remote = reminders.list_reminders()?;
    let mut targets: Vec<RemoteReminder> = Vec::new();
    for reminder in remote {
        let matches_id = projection
            .event_uid
            .as_deref()
            .map(|id| reminder.id.as_deref() == Some(id))
            .unwrap_or(false);
        let matches_marker = reminder.marker().as_deref() == Some(item.source_key.as_str());
        if (matches_id || matches_marker)
            && !targets
                .iter()
                .any(|existing| existing.id == reminder.id && reminder.id.is_some())
        {
            targets.push(reminder);
        }
    }

    let mut last_deleted_id = None;
    for target in &targets {
        let id = target.id.as_deref().ok_or_else(|| {
            Error::Reminders("managed reminder has no id; cannot delete it".into())
        })?;
        reminders.delete_reminder(id)?;
        last_deleted_id = Some(id.to_string());
    }

    Ok(Applied {
        projected_state: ProjectedState::Absent,
        event_uid: projection.event_uid.clone().or(last_deleted_id),
        projected_start: projection.projected_start,
        projected_hash: projection.projected_hash.clone(),
    })
}

/// Run one projection pass for a single item. Store-first: the item and
/// decision are already committed. Reminders failures are recorded as a pending
/// projection with `last_error` instead of returning an error, so the caller
/// can report the explicit pending status.
pub fn project_item(
    conn: &mut Connection,
    reminders: Option<&dyn RemindersClient>,
    reminders_error: Option<&str>,
    item_id: i64,
    _today: NaiveDate,
    now: DateTime<Utc>,
) -> Result<ProjectOutcome> {
    if !claim_lease(conn, item_id, now)? {
        return Ok(ProjectOutcome::from_projection(
            get_projection(conn, item_id)?,
            Some("another projection pass currently holds this item's lease".into()),
        ));
    }

    let view = match load_view_by_id(conn, item_id)? {
        Some(view) => view,
        None => {
            release_lease(conn, item_id, now)?;
            return Err(Error::NotFound(format!("item {item_id} not found")));
        }
    };
    let projection = view
        .projection
        .clone()
        .ok_or_else(|| Error::NotFound(format!("projection for item {item_id} not found")))?;
    let desired = desired_state_for(&view.item, &view.current_decision);

    let needs_remote_for_absent = projection.event_uid.is_some()
        || projection.projected_hash.is_some()
        || projection.projected_start.is_some()
        || projection.projected_state == ProjectedState::Present;

    if desired == DesiredState::Absent && !needs_remote_for_absent {
        let applied = Applied {
            projected_state: ProjectedState::Absent,
            event_uid: projection.event_uid.clone(),
            projected_start: projection.projected_start,
            projected_hash: projection.projected_hash.clone(),
        };
        let updated = update_projection(
            conn,
            item_id,
            &ProjectionUpdate {
                projected_state: applied.projected_state,
                event_uid: applied.event_uid,
                projected_start: applied.projected_start,
                projected_hash: applied.projected_hash,
                last_error: None,
            },
            PROJECTION_TARGET_ID,
            now,
        )?;
        return Ok(ProjectOutcome::from_projection(Some(updated), None));
    }

    let Some(reminders) = reminders else {
        let message = reminders_error
            .unwrap_or("Reminders bridge is not configured")
            .to_string();
        let failed = record_failure(conn, item_id, &message, now)?;
        return Ok(ProjectOutcome::from_projection(Some(failed), Some(message)));
    };

    let attempt: Result<Applied> = match desired {
        DesiredState::Present => {
            let spec = match build_reminder_spec(&view.item, &view.current_decision) {
                Some(spec) => spec,
                None => {
                    let message = "item is desired present but has no reminder spec".to_string();
                    let failed = record_failure(conn, item_id, &message, now)?;
                    return Ok(ProjectOutcome::from_projection(Some(failed), Some(message)));
                }
            };
            apply_present(reminders, &view.item, &projection, &spec)
        }
        DesiredState::Absent => apply_absent(reminders, &view.item, &projection),
    };

    match attempt {
        Ok(applied) => {
            let updated = update_projection(
                conn,
                item_id,
                &ProjectionUpdate {
                    projected_state: applied.projected_state,
                    event_uid: applied.event_uid,
                    projected_start: applied.projected_start,
                    projected_hash: applied.projected_hash,
                    last_error: None,
                },
                PROJECTION_TARGET_ID,
                now,
            )?;
            Ok(ProjectOutcome::from_projection(Some(updated), None))
        }
        Err(err) => {
            let message = err.to_string();
            let failed = record_failure(conn, item_id, &message, now)?;
            Ok(ProjectOutcome::from_projection(Some(failed), Some(message)))
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ReconcileFinding {
    pub source_key: Option<String>,
    pub item_id: Option<i64>,
    pub uid: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start: Option<NaiveDate>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub canonical_uid: Option<String>,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct ReconcileCounts {
    pub missing: usize,
    pub stale: usize,
    pub duplicates: usize,
    pub orphaned: usize,
    pub unknown: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct ReconcileReport {
    pub reminders_scanned: usize,
    pub items_checked: usize,
    pub missing: Vec<ReconcileFinding>,
    pub stale: Vec<ReconcileFinding>,
    pub duplicates: Vec<ReconcileFinding>,
    pub orphaned: Vec<ReconcileFinding>,
    pub unknown: Vec<ReconcileFinding>,
    pub counts: ReconcileCounts,
}

/// Strictly read-only comparison of stored items with the AI Inbox Reminders list.
pub fn scan(
    reminders: &dyn RemindersClient,
    views: &[ItemView],
    _today: NaiveDate,
) -> Result<ReconcileReport> {
    let remote = reminders.list_reminders()?;

    let mut managed: BTreeMap<String, Vec<RemoteReminder>> = BTreeMap::new();
    let mut unknown = Vec::new();
    for reminder in &remote {
        match reminder.marker() {
            Some(marker) => managed.entry(marker).or_default().push(reminder.clone()),
            None => unknown.push(ReconcileFinding {
                source_key: None,
                item_id: None,
                uid: reminder.id.clone(),
                summary: Some(reminder.name.clone()),
                start: reminder.due_date,
                reason: Some("reminder in AI Inbox has no Quelle-ID marker".into()),
                canonical_uid: None,
            }),
        }
    }

    let mut missing = Vec::new();
    let mut stale = Vec::new();
    let mut duplicates = Vec::new();
    let mut orphaned = Vec::new();

    for view in views {
        let marker_reminders = managed.remove(&view.item.source_key).unwrap_or_default();
        let desired = desired_state_for(&view.item, &view.current_decision);
        match desired {
            DesiredState::Present => {
                if marker_reminders.is_empty() {
                    missing.push(ReconcileFinding {
                        source_key: Some(view.item.source_key.clone()),
                        item_id: Some(view.item.id),
                        uid: None,
                        summary: None,
                        start: desired_action_date(&view.item, &view.current_decision),
                        reason: Some("desired present, but no managed reminder found".into()),
                        canonical_uid: None,
                    });
                    continue;
                }
                let stored_id = view
                    .projection
                    .as_ref()
                    .and_then(|projection| projection.event_uid.as_deref());
                let canonical_index = choose_canonical(&marker_reminders, stored_id).unwrap();
                let canonical = &marker_reminders[canonical_index];
                if marker_reminders.len() > 1 {
                    duplicates.push(ReconcileFinding {
                        source_key: Some(view.item.source_key.clone()),
                        item_id: Some(view.item.id),
                        uid: canonical.id.clone(),
                        summary: Some(canonical.name.clone()),
                        start: canonical.due_date,
                        reason: Some(format!(
                            "{} reminders carry this Quelle-ID marker",
                            marker_reminders.len()
                        )),
                        canonical_uid: canonical.id.clone(),
                    });
                }
                if let Some(spec) = build_reminder_spec(&view.item, &view.current_decision) {
                    if !reminder_matches_spec(canonical, &spec) {
                        stale.push(ReconcileFinding {
                            source_key: Some(view.item.source_key.clone()),
                            item_id: Some(view.item.id),
                            uid: canonical.id.clone(),
                            summary: Some(canonical.name.clone()),
                            start: canonical.due_date,
                            reason: Some(
                                "reminder name, body, due date, or URL differs from desired state"
                                    .into(),
                            ),
                            canonical_uid: None,
                        });
                    }
                }
            }
            DesiredState::Absent => {
                for reminder in &marker_reminders {
                    orphaned.push(ReconcileFinding {
                        source_key: Some(view.item.source_key.clone()),
                        item_id: Some(view.item.id),
                        uid: reminder.id.clone(),
                        summary: Some(reminder.name.clone()),
                        start: reminder.due_date,
                        reason: Some(
                            "managed reminder exists for an item whose desired state is absent"
                                .into(),
                        ),
                        canonical_uid: None,
                    });
                }
            }
        }
    }

    for (source_key, reminders) in managed {
        for reminder in reminders {
            orphaned.push(ReconcileFinding {
                source_key: Some(source_key.clone()),
                item_id: None,
                uid: reminder.id.clone(),
                summary: Some(reminder.name.clone()),
                start: reminder.due_date,
                reason: Some("managed reminder has no matching item".into()),
                canonical_uid: None,
            });
        }
    }

    let counts = ReconcileCounts {
        missing: missing.len(),
        stale: stale.len(),
        duplicates: duplicates.len(),
        orphaned: orphaned.len(),
        unknown: unknown.len(),
    };

    Ok(ReconcileReport {
        reminders_scanned: remote.len(),
        items_checked: views.len(),
        missing,
        stale,
        duplicates,
        orphaned,
        unknown,
        counts,
    })
}

#[derive(Debug, Clone, Serialize)]
pub struct MigrationOutcome {
    pub items_processed: usize,
    pub items_migrated: usize,
    pub reminder_errors: usize,
    pub calendar_events_deleted: usize,
    pub calendar_events_kept: usize,
    pub unknown_calendar_events: usize,
    pub errors: Vec<String>,
}

/// Migrate every store item to the Reminders projection and remove old AI Inbox
/// calendar events only for items whose reminder projection is safely stored.
/// Unknown calendar events and events for items with pending projections are kept.
pub fn migrate_from_calendar(
    conn: &mut Connection,
    reminders: &dyn RemindersClient,
    calendar: &dyn CalendarClient,
    today: NaiveDate,
    now: DateTime<Utc>,
) -> Result<MigrationOutcome> {
    let views = list_views(conn)?;
    let mut migrated: BTreeMap<i64, bool> = BTreeMap::new();
    let mut errors = Vec::new();
    let mut items_migrated = 0usize;
    let mut reminder_errors = 0usize;

    for view in &views {
        let desired = desired_state_for(&view.item, &view.current_decision);
        let result = project_item(conn, Some(reminders), None, view.item.id, today, now)?;
        if result.status == desired.as_str() {
            migrated.insert(view.item.id, true);
            items_migrated += 1;
        } else {
            migrated.insert(view.item.id, false);
            reminder_errors += 1;
            let detail = result
                .error
                .unwrap_or_else(|| "projection is still pending".to_string());
            errors.push(format!("{}: {detail}", view.item.source_key));
        }
    }

    let views = list_views(conn)?;
    let mut safe_markers = BTreeMap::new();
    for view in &views {
        let safe = migrated.get(&view.item.id).copied().unwrap_or(false);
        safe_markers.insert(view.item.source_key.clone(), safe);
    }

    let start = NaiveDate::from_ymd_opt(1970, 1, 1).unwrap();
    let end = NaiveDate::from_ymd_opt(2999, 12, 31).unwrap();
    let events: Vec<RemoteEvent> = calendar.list_events(start, end)?;
    let mut calendar_events_deleted = 0usize;
    let mut calendar_events_kept = 0usize;
    let mut unknown_calendar_events = 0usize;

    for event in &events {
        match event.marker() {
            Some(marker) => {
                if safe_markers.get(&marker).copied().unwrap_or(false) {
                    if let Some(uid) = event.uid.as_deref() {
                        calendar.delete_event(uid)?;
                        calendar_events_deleted += 1;
                    } else {
                        calendar_events_kept += 1;
                    }
                } else {
                    calendar_events_kept += 1;
                }
            }
            None => unknown_calendar_events += 1,
        }
    }

    calendar_events_kept += unknown_calendar_events;

    Ok(MigrationOutcome {
        items_processed: views.len(),
        items_migrated,
        reminder_errors,
        calendar_events_deleted,
        calendar_events_kept,
        unknown_calendar_events,
        errors,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calendar::RemoteEvent;
    use crate::db::open_and_migrate;
    use crate::model::{parse_date, parse_ts, Actor, Clarification, DecisionKind, NewItemInput};
    use crate::store::{append_decision, insert_capture, load_view_by_id};
    use std::cell::{Cell, RefCell};
    use tempfile::TempDir;

    struct FakeReminders {
        reminders: RefCell<Vec<RemoteReminder>>,
        next_id: Cell<u64>,
        fail_create: Cell<bool>,
        deletes: Cell<usize>,
    }

    impl FakeReminders {
        fn new() -> Self {
            FakeReminders {
                reminders: RefCell::new(Vec::new()),
                next_id: Cell::new(1),
                fail_create: Cell::new(false),
                deletes: Cell::new(0),
            }
        }

        fn seed(&self, source_key: &str, due: Option<&str>) -> String {
            let id = format!("reminder-{}", self.next_id.get());
            let created = self.next_id.get() as f64;
            self.next_id.set(self.next_id.get() + 1);
            self.reminders.borrow_mut().push(RemoteReminder {
                id: Some(id.clone()),
                name: "[AI] seeded – source".to_string(),
                body: Some(format!("Quelle-ID: {source_key}")),
                due_date: due.map(|value| parse_date(value).unwrap()),
                url: None,
                completed: false,
                created_at: Some(created),
            });
            id
        }

        fn count(&self) -> usize {
            self.reminders.borrow().len()
        }
    }

    impl RemindersClient for FakeReminders {
        fn list_reminders(&self) -> Result<Vec<RemoteReminder>> {
            Ok(self.reminders.borrow().clone())
        }

        fn create_reminder(&self, spec: &ReminderSpec) -> Result<()> {
            if self.fail_create.get() {
                return Err(Error::Reminders("simulated create failure".into()));
            }
            let id = format!("reminder-{}", self.next_id.get());
            let created = self.next_id.get() as f64;
            self.next_id.set(self.next_id.get() + 1);
            self.reminders.borrow_mut().push(RemoteReminder {
                id: Some(id),
                name: spec.name.clone(),
                body: Some(spec.body.clone()),
                due_date: spec.due_date,
                url: spec.url.clone(),
                completed: false,
                created_at: Some(created),
            });
            Ok(())
        }

        fn update_reminder(&self, id: &str, spec: &ReminderSpec) -> Result<()> {
            let mut reminders = self.reminders.borrow_mut();
            let reminder = reminders
                .iter_mut()
                .find(|reminder| reminder.id.as_deref() == Some(id))
                .ok_or_else(|| Error::Reminders("update target missing".into()))?;
            reminder.name = spec.name.clone();
            reminder.body = Some(spec.body.clone());
            reminder.due_date = spec.due_date;
            reminder.url = spec.url.clone();
            Ok(())
        }

        fn delete_reminder(&self, id: &str) -> Result<()> {
            self.deletes.set(self.deletes.get() + 1);
            self.reminders
                .borrow_mut()
                .retain(|reminder| reminder.id.as_deref() != Some(id));
            Ok(())
        }
    }

    fn setup() -> (TempDir, Connection, FakeReminders) {
        let dir = TempDir::new().unwrap();
        let conn = open_and_migrate(&dir.path().join("inbox.sqlite")).unwrap();
        (dir, conn, FakeReminders::new())
    }

    fn input(key: &str, due: Option<&str>) -> NewItemInput {
        NewItemInput {
            source_key: key.into(),
            source: "Consorsbank".into(),
            source_date: parse_date("2026-10-15").unwrap(),
            title: "AGB zustimmen".into(),
            category: Some("Finanzen".into()),
            due_date: due.map(|d| parse_date(d).unwrap()),
            outcome: None,
            next_action: None,
            waiting_on: None,
            source_urls: Vec::new(),
        }
    }

    fn now() -> DateTime<Utc> {
        parse_ts("2026-12-16T09:00:00Z").unwrap()
    }

    fn today() -> NaiveDate {
        parse_date("2026-12-16").unwrap()
    }

    #[test]
    fn present_creates_adopts_and_is_idempotent() {
        let (_dir, mut conn, fake) = setup();
        let out = insert_capture(
            &mut conn,
            &input("k1", Some("2026-12-18")),
            Actor::Agent,
            "captured",
            PROJECTION_TARGET_ID,
            now(),
        )
        .unwrap();
        let result =
            project_item(&mut conn, Some(&fake), None, out.item_id, today(), now()).unwrap();
        assert_eq!(result.status, "present");
        assert_eq!(fake.count(), 1);
        let view = load_view_by_id(&conn, out.item_id).unwrap().unwrap();
        let projection = view.projection.unwrap();
        assert_eq!(projection.projected_state, ProjectedState::Present);
        assert_eq!(projection.calendar_id, PROJECTION_TARGET_ID);
        let uid = projection.event_uid.clone().unwrap();
        assert!(projection.projected_hash.is_some());
        assert_eq!(
            projection.projected_start,
            Some(parse_date("2026-12-18").unwrap())
        );

        // A second pass adopts the same reminder instead of duplicating it.
        let second =
            project_item(&mut conn, Some(&fake), None, out.item_id, today(), now()).unwrap();
        assert_eq!(second.status, "present");
        assert_eq!(fake.count(), 1);
        assert_eq!(
            load_view_by_id(&conn, out.item_id)
                .unwrap()
                .unwrap()
                .projection
                .unwrap()
                .event_uid,
            Some(uid)
        );
    }

    #[test]
    fn undated_open_item_projects_without_due_date() {
        let (_dir, mut conn, fake) = setup();
        let out = insert_capture(
            &mut conn,
            &input("undated", None),
            Actor::Agent,
            "captured",
            PROJECTION_TARGET_ID,
            now(),
        )
        .unwrap();
        let view = load_view_by_id(&conn, out.item_id).unwrap().unwrap();
        assert_eq!(
            view.projection.as_ref().unwrap().desired_state,
            DesiredState::Present
        );
        let result =
            project_item(&mut conn, Some(&fake), None, out.item_id, today(), now()).unwrap();
        assert_eq!(result.status, "present");
        let reminders = fake.reminders.borrow();
        assert_eq!(reminders.len(), 1);
        assert_eq!(reminders[0].due_date, None);
    }

    #[test]
    fn decision_updates_existing_reminder_and_removal_deletes_it() {
        let (_dir, mut conn, fake) = setup();
        let out = insert_capture(
            &mut conn,
            &input("k1", Some("2026-12-18")),
            Actor::Agent,
            "captured",
            PROJECTION_TARGET_ID,
            now(),
        )
        .unwrap();
        project_item(&mut conn, Some(&fake), None, out.item_id, today(), now()).unwrap();
        let uid = load_view_by_id(&conn, out.item_id)
            .unwrap()
            .unwrap()
            .projection
            .unwrap()
            .event_uid
            .unwrap();

        append_decision(
            &mut conn,
            out.item_id,
            &crate::store::DecideInput {
                decision: DecisionKind::Waiting,
                actor: Actor::Agent,
                reason: "waiting".into(),
                recheck_after: Some(parse_date("2026-12-30").unwrap()),
                clarification: Clarification::default(),
            },
            None,
            PROJECTION_TARGET_ID,
            now(),
        )
        .unwrap();
        let result =
            project_item(&mut conn, Some(&fake), None, out.item_id, today(), now()).unwrap();
        assert_eq!(result.status, "present");
        assert_eq!(fake.count(), 1);
        let reminder = fake.reminders.borrow()[0].clone();
        assert_eq!(reminder.id.as_deref(), Some(uid.as_str()));
        assert_eq!(reminder.due_date, Some(parse_date("2026-12-30").unwrap()));
        let projection = load_view_by_id(&conn, out.item_id)
            .unwrap()
            .unwrap()
            .projection
            .unwrap();
        assert_eq!(projection.desired_state, DesiredState::Present);

        append_decision(
            &mut conn,
            out.item_id,
            &crate::store::DecideInput {
                decision: DecisionKind::Dismissed,
                actor: Actor::Human,
                reason: "noise".into(),
                recheck_after: None,
                clarification: Clarification::default(),
            },
            None,
            PROJECTION_TARGET_ID,
            now(),
        )
        .unwrap();
        let result =
            project_item(&mut conn, Some(&fake), None, out.item_id, today(), now()).unwrap();
        assert_eq!(result.status, "absent");
        assert_eq!(fake.count(), 0);
        assert_eq!(fake.deletes.get(), 1);
    }

    #[test]
    fn promoted_owner_moved_reminder_marks_absent_without_delete() {
        let (_dir, mut conn, fake) = setup();
        let out = insert_capture(
            &mut conn,
            &input("k1", Some("2026-12-18")),
            Actor::Agent,
            "captured",
            PROJECTION_TARGET_ID,
            now(),
        )
        .unwrap();
        project_item(&mut conn, Some(&fake), None, out.item_id, today(), now()).unwrap();
        // Owner moves the reminder out of the AI Inbox list.
        fake.reminders.borrow_mut().clear();
        append_decision(
            &mut conn,
            out.item_id,
            &crate::store::DecideInput {
                decision: DecisionKind::Promoted,
                actor: Actor::Human,
                reason: "moved to human list".into(),
                recheck_after: None,
                clarification: Clarification::default(),
            },
            None,
            PROJECTION_TARGET_ID,
            now(),
        )
        .unwrap();
        let result =
            project_item(&mut conn, Some(&fake), None, out.item_id, today(), now()).unwrap();
        assert_eq!(result.status, "absent");
        assert_eq!(fake.deletes.get(), 0);
    }

    #[test]
    fn reminders_failure_records_pending_and_retries() {
        let (_dir, mut conn, fake) = setup();
        let out = insert_capture(
            &mut conn,
            &input("k1", Some("2026-12-18")),
            Actor::Agent,
            "captured",
            PROJECTION_TARGET_ID,
            now(),
        )
        .unwrap();
        fake.fail_create.set(true);
        let result =
            project_item(&mut conn, Some(&fake), None, out.item_id, today(), now()).unwrap();
        assert_eq!(result.status, "pending");
        assert!(result.error.as_deref().unwrap().contains("simulated"));
        let projection = load_view_by_id(&conn, out.item_id)
            .unwrap()
            .unwrap()
            .projection
            .unwrap();
        assert_eq!(projection.projected_state, ProjectedState::Pending);
        assert!(projection.last_error.is_some());
        assert!(projection.lease_until.is_none());

        fake.fail_create.set(false);
        let result =
            project_item(&mut conn, Some(&fake), None, out.item_id, today(), now()).unwrap();
        assert_eq!(result.status, "present");
        assert_eq!(fake.count(), 1);
    }

    #[test]
    fn duplicates_adopt_canonical_reminder() {
        let (_dir, mut conn, fake) = setup();
        let out = insert_capture(
            &mut conn,
            &input("k1", Some("2026-12-18")),
            Actor::Agent,
            "captured",
            PROJECTION_TARGET_ID,
            now(),
        )
        .unwrap();
        let first = fake.seed("k1", Some("2026-12-18"));
        let _second = fake.seed("k1", Some("2026-12-19"));
        let result =
            project_item(&mut conn, Some(&fake), None, out.item_id, today(), now()).unwrap();
        assert_eq!(result.status, "present");
        assert_eq!(fake.count(), 1);
        assert_eq!(fake.deletes.get(), 1);
        assert_eq!(
            fake.reminders.borrow()[0].id.as_deref(),
            Some(first.as_str())
        );
    }

    #[test]
    fn reconcile_reports_all_categories_read_only() {
        let (_dir, mut conn, fake) = setup();
        let present = insert_capture(
            &mut conn,
            &input("present", Some("2026-12-18")),
            Actor::Agent,
            "captured",
            PROJECTION_TARGET_ID,
            now(),
        )
        .unwrap();
        let _missing = insert_capture(
            &mut conn,
            &input("missing", Some("2026-12-18")),
            Actor::Agent,
            "captured",
            PROJECTION_TARGET_ID,
            now(),
        )
        .unwrap();
        let stale = insert_capture(
            &mut conn,
            &input("stale", Some("2026-12-18")),
            Actor::Agent,
            "captured",
            PROJECTION_TARGET_ID,
            now(),
        )
        .unwrap();
        let duplicate = insert_capture(
            &mut conn,
            &input("dup", Some("2026-12-18")),
            Actor::Agent,
            "captured",
            PROJECTION_TARGET_ID,
            now(),
        )
        .unwrap();
        for item_id in [present.item_id, stale.item_id, duplicate.item_id] {
            project_item(&mut conn, Some(&fake), None, item_id, today(), now()).unwrap();
        }
        // Make "stale" differ.
        {
            let mut reminders = fake.reminders.borrow_mut();
            for reminder in reminders.iter_mut() {
                if reminder.marker().as_deref() == Some("stale") {
                    reminder.name = "wrong".into();
                }
            }
        }
        fake.seed("dup", Some("2026-12-18"));
        fake.seed("orphan", Some("2026-12-18"));
        fake.reminders.borrow_mut().push(RemoteReminder {
            id: Some("unknown-id".into()),
            name: "unmarked".into(),
            body: None,
            due_date: Some(parse_date("2026-12-18").unwrap()),
            url: None,
            completed: false,
            created_at: None,
        });

        let views = crate::store::list_views(&conn).unwrap();
        let report = scan(&fake, &views, today()).unwrap();
        assert_eq!(report.counts.missing, 1);
        assert_eq!(report.counts.stale, 1);
        assert_eq!(report.counts.duplicates, 1);
        assert_eq!(report.counts.orphaned, 1);
        assert_eq!(report.counts.unknown, 1);
        assert_eq!(report.items_checked, 4);
    }

    struct FakeCalendar {
        events: RefCell<Vec<RemoteEvent>>,
        deletes: Cell<usize>,
    }

    impl FakeCalendar {
        fn new() -> Self {
            FakeCalendar {
                events: RefCell::new(Vec::new()),
                deletes: Cell::new(0),
            }
        }

        fn seed(&self, uid: &str, marker: Option<&str>) {
            self.events.borrow_mut().push(RemoteEvent {
                uid: Some(uid.to_string()),
                summary: "[AI] seeded".into(),
                description: marker.map(|marker| format!("Quelle-ID: {marker}")),
                location: None,
                start: parse_date("2026-12-18").unwrap(),
                end: parse_date("2026-12-19").unwrap(),
            });
        }
    }

    impl CalendarClient for FakeCalendar {
        fn list_events(&self, start: NaiveDate, end: NaiveDate) -> Result<Vec<RemoteEvent>> {
            Ok(self
                .events
                .borrow()
                .iter()
                .filter(|event| event.start <= end && event.end >= start)
                .cloned()
                .collect())
        }

        fn create_event(&self, _spec: &crate::model::EventSpec) -> Result<()> {
            Ok(())
        }

        fn update_event(&self, _uid: &str, _spec: &crate::model::EventSpec) -> Result<()> {
            Ok(())
        }

        fn delete_event(&self, uid: &str) -> Result<()> {
            self.deletes.set(self.deletes.get() + 1);
            self.events
                .borrow_mut()
                .retain(|event| event.uid.as_deref() != Some(uid));
            Ok(())
        }
    }

    #[test]
    fn migration_projects_reminders_and_removes_matching_calendar_events() {
        let (_dir, mut conn, reminders) = setup();
        insert_capture(
            &mut conn,
            &input("k1", Some("2026-12-18")),
            Actor::Agent,
            "captured",
            "calendar.ai_inbox",
            now(),
        )
        .unwrap();
        let calendar = FakeCalendar::new();
        calendar.seed("old-uid", Some("k1"));
        calendar.seed("unknown-uid", None);

        let outcome =
            migrate_from_calendar(&mut conn, &reminders, &calendar, today(), now()).unwrap();
        assert_eq!(outcome.items_processed, 1);
        assert_eq!(outcome.items_migrated, 1);
        assert_eq!(outcome.reminder_errors, 0);
        assert_eq!(outcome.calendar_events_deleted, 1);
        assert_eq!(outcome.unknown_calendar_events, 1);
        assert_eq!(calendar.deletes.get(), 1);
        assert_eq!(calendar.events.borrow().len(), 1);
        assert_eq!(reminders.count(), 1);

        let views = list_views(&conn).unwrap();
        let projection = views[0].projection.as_ref().unwrap();
        assert_eq!(projection.calendar_id, PROJECTION_TARGET_ID);
        assert_eq!(projection.projected_state, ProjectedState::Present);
    }

    #[test]
    fn migration_keeps_calendar_event_when_reminder_projection_fails() {
        let (_dir, mut conn, reminders) = setup();
        insert_capture(
            &mut conn,
            &input("k1", Some("2026-12-18")),
            Actor::Agent,
            "captured",
            "calendar.ai_inbox",
            now(),
        )
        .unwrap();
        reminders.fail_create.set(true);
        let calendar = FakeCalendar::new();
        calendar.seed("old-uid", Some("k1"));

        let outcome =
            migrate_from_calendar(&mut conn, &reminders, &calendar, today(), now()).unwrap();
        assert_eq!(outcome.items_migrated, 0);
        assert_eq!(outcome.reminder_errors, 1);
        assert_eq!(outcome.calendar_events_deleted, 0);
        assert_eq!(calendar.events.borrow().len(), 1);
        assert_eq!(calendar.deletes.get(), 0);
    }
}
