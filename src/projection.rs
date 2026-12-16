use std::collections::BTreeMap;

use chrono::{DateTime, Days, NaiveDate, Utc};
use rusqlite::{params, Connection};
use serde::Serialize;

use crate::calendar::{CalendarClient, RemoteEvent};
use crate::error::{Error, Result};
use crate::model::{
    build_event_spec, desired_action_date, desired_state_for, format_ts, Decision, DesiredState,
    EventSpec, Item, ItemView, ProjectedState, Projection,
};
use crate::store::{get_projection, load_view_by_id, update_projection, ProjectionUpdate};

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

fn list_window(center: NaiveDate, other: Option<NaiveDate>) -> (NaiveDate, NaiveDate) {
    let min = match other {
        Some(date) => center.min(date),
        None => center,
    };
    let max = match other {
        Some(date) => center.max(date),
        None => center,
    };
    (min - Days::new(7), max + Days::new(7))
}

fn event_matches_spec(event: &RemoteEvent, spec: &EventSpec) -> bool {
    event.summary == spec.summary
        && event.description.as_deref().unwrap_or("") == spec.description
        && event.start == spec.start_date
        && event.end == spec.end_date
}

fn choose_canonical(events: &[RemoteEvent], stored_uid: Option<&str>) -> Option<usize> {
    if let Some(uid) = stored_uid {
        if let Some(index) = events
            .iter()
            .position(|event| event.uid.as_deref() == Some(uid))
        {
            return Some(index);
        }
    }
    events
        .iter()
        .enumerate()
        .min_by_key(|(_, event)| (event.start, event.uid.clone().unwrap_or_default()))
        .map(|(index, _)| index)
}

fn apply_present(
    calendar: &dyn CalendarClient,
    item: &Item,
    projection: &Projection,
    spec: &EventSpec,
) -> Result<Applied> {
    let (window_start, window_end) = list_window(spec.start_date, projection.projected_start);
    let events = calendar.list_events(window_start, window_end)?;
    let matches: Vec<RemoteEvent> = events
        .into_iter()
        .filter(|event| event.marker().as_deref() == Some(item.source_key.as_str()))
        .collect();

    let canonical_index = choose_canonical(&matches, projection.event_uid.as_deref());
    let canonical = canonical_index.map(|index| matches[index].clone());

    // Remove managed duplicates, keeping the canonical event.
    for (index, event) in matches.iter().enumerate() {
        if Some(index) == canonical_index {
            continue;
        }
        let uid = event.uid.as_deref().ok_or_else(|| {
            Error::Calendar("duplicate managed event has no uid; cannot delete it".into())
        })?;
        calendar.delete_event(uid)?;
    }

    let (uid, needs_update) = match canonical {
        Some(event) => {
            let uid = event.uid.clone().ok_or_else(|| {
                Error::Calendar("managed event has no uid; cannot update it".into())
            })?;
            (uid, !event_matches_spec(&event, spec))
        }
        None => {
            calendar.create_event(spec)?;
            // Home Assistant's create command does not return the UID, so
            // re-list and adopt the event carrying our marker.
            let events = calendar.list_events(window_start, window_end)?;
            let matches: Vec<RemoteEvent> = events
                .into_iter()
                .filter(|event| event.marker().as_deref() == Some(item.source_key.as_str()))
                .collect();
            let index = choose_canonical(&matches, None).ok_or_else(|| {
                Error::Calendar(
                    "created event was not found by its Quelle-ID marker after re-listing".into(),
                )
            })?;
            for (other_index, event) in matches.iter().enumerate() {
                if other_index == index {
                    continue;
                }
                if let Some(other_uid) = event.uid.as_deref() {
                    calendar.delete_event(other_uid)?;
                }
            }
            let uid = matches[index].uid.clone().ok_or_else(|| {
                Error::Calendar("created event has no uid in the calendar response".into())
            })?;
            (uid, false)
        }
    };

    if needs_update {
        calendar.update_event(&uid, spec)?;
    }

    Ok(Applied {
        projected_state: ProjectedState::Present,
        event_uid: Some(uid),
        projected_start: Some(spec.start_date),
        projected_hash: Some(spec.content_hash()),
    })
}

fn apply_absent(
    calendar: &dyn CalendarClient,
    item: &Item,
    decision: &Decision,
    projection: &Projection,
    today: NaiveDate,
) -> Result<Applied> {
    let mut anchors = vec![today];
    if let Some(date) = projection.projected_start {
        anchors.push(date);
    }
    if let Some(date) = item.due_date {
        anchors.push(date);
    }
    if let Some(date) = desired_action_date(item, decision) {
        anchors.push(date);
    }
    if let Some(date) = decision.recheck_after {
        anchors.push(date);
    }
    let min = *anchors.iter().min().unwrap();
    let max = *anchors.iter().max().unwrap();
    let (window_start, window_end) = list_window(min, Some(max));

    let events = calendar.list_events(window_start, window_end)?;
    let mut targets: Vec<RemoteEvent> = Vec::new();
    for event in events {
        let matches_uid = projection
            .event_uid
            .as_deref()
            .map(|uid| event.uid.as_deref() == Some(uid))
            .unwrap_or(false);
        let matches_marker = event.marker().as_deref() == Some(item.source_key.as_str());
        if (matches_uid || matches_marker)
            && !targets
                .iter()
                .any(|existing| existing.uid == event.uid && event.uid.is_some())
        {
            targets.push(event);
        }
    }

    let mut last_deleted_uid = None;
    for target in &targets {
        let uid = target
            .uid
            .as_deref()
            .ok_or_else(|| Error::Calendar("managed event has no uid; cannot delete it".into()))?;
        calendar.delete_event(uid)?;
        last_deleted_uid = Some(uid.to_string());
    }

    Ok(Applied {
        projected_state: ProjectedState::Absent,
        event_uid: projection.event_uid.clone().or(last_deleted_uid),
        projected_start: projection.projected_start,
        projected_hash: projection.projected_hash.clone(),
    })
}

/// Run one projection pass for a single item. Store-first: the item and
/// decision are already committed. Calendar failures are recorded as a pending
/// projection with `last_error` instead of returning an error, so the caller
/// can report the explicit pending status.
pub fn project_item(
    conn: &mut Connection,
    calendar: Option<&dyn CalendarClient>,
    calendar_error: Option<&str>,
    item_id: i64,
    today: NaiveDate,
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

    let needs_calendar_for_absent = projection.event_uid.is_some()
        || projection.projected_hash.is_some()
        || projection.projected_start.is_some()
        || projection.projected_state == ProjectedState::Present;

    if desired == DesiredState::Absent && !needs_calendar_for_absent {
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
            now,
        )?;
        return Ok(ProjectOutcome::from_projection(Some(updated), None));
    }

    let Some(calendar) = calendar else {
        let message = calendar_error
            .unwrap_or("calendar is not configured")
            .to_string();
        let failed = record_failure(conn, item_id, &message, now)?;
        return Ok(ProjectOutcome::from_projection(Some(failed), Some(message)));
    };

    let attempt: Result<Applied> = match desired {
        DesiredState::Present => {
            let spec = match build_event_spec(&view.item, &view.current_decision, today) {
                Some(spec) => spec,
                None => {
                    let message = "item is desired present but has no action date".to_string();
                    let failed = record_failure(conn, item_id, &message, now)?;
                    return Ok(ProjectOutcome::from_projection(Some(failed), Some(message)));
                }
            };
            apply_present(calendar, &view.item, &projection, &spec)
        }
        DesiredState::Absent => apply_absent(
            calendar,
            &view.item,
            &view.current_decision,
            &projection,
            today,
        ),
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
    pub events_scanned: usize,
    pub items_checked: usize,
    pub missing: Vec<ReconcileFinding>,
    pub stale: Vec<ReconcileFinding>,
    pub duplicates: Vec<ReconcileFinding>,
    pub orphaned: Vec<ReconcileFinding>,
    pub unknown: Vec<ReconcileFinding>,
    pub counts: ReconcileCounts,
}

/// Strictly read-only comparison of stored items with the AI Inbox calendar.
pub fn scan(
    calendar: &dyn CalendarClient,
    views: &[ItemView],
    today: NaiveDate,
) -> Result<ReconcileReport> {
    let mut dates = vec![today];
    for view in views {
        if let Some(date) = view.item.due_date {
            dates.push(date);
        }
        if let Some(date) = view.current_decision.recheck_after {
            dates.push(date);
        }
        if let Some(projection) = &view.projection {
            if let Some(date) = projection.projected_start {
                dates.push(date);
            }
        }
    }
    let min_date = *dates.iter().min().unwrap();
    let max_date = *dates.iter().max().unwrap();
    let window_start = min_date - Days::new(365);
    let window_end = max_date + Days::new(365);
    let events = calendar.list_events(window_start, window_end)?;

    let mut managed: BTreeMap<String, Vec<RemoteEvent>> = BTreeMap::new();
    let mut unknown = Vec::new();
    for event in &events {
        match event.marker() {
            Some(marker) => managed.entry(marker).or_default().push(event.clone()),
            None => unknown.push(ReconcileFinding {
                source_key: None,
                item_id: None,
                uid: event.uid.clone(),
                summary: Some(event.summary.clone()),
                start: Some(event.start),
                reason: Some("event in AI Inbox has no Quelle-ID marker".into()),
                canonical_uid: None,
            }),
        }
    }

    let mut missing = Vec::new();
    let mut stale = Vec::new();
    let mut duplicates = Vec::new();
    let mut orphaned = Vec::new();

    for view in views {
        let marker_events = managed.remove(&view.item.source_key).unwrap_or_default();
        let desired = desired_state_for(&view.item, &view.current_decision);
        match desired {
            DesiredState::Present => {
                if marker_events.is_empty() {
                    missing.push(ReconcileFinding {
                        source_key: Some(view.item.source_key.clone()),
                        item_id: Some(view.item.id),
                        uid: None,
                        summary: None,
                        start: desired_action_date(&view.item, &view.current_decision),
                        reason: Some("desired present, but no managed event found".into()),
                        canonical_uid: None,
                    });
                    continue;
                }
                let stored_uid = view
                    .projection
                    .as_ref()
                    .and_then(|p| p.event_uid.as_deref());
                let canonical_index = choose_canonical(&marker_events, stored_uid).unwrap();
                let canonical = &marker_events[canonical_index];
                if marker_events.len() > 1 {
                    duplicates.push(ReconcileFinding {
                        source_key: Some(view.item.source_key.clone()),
                        item_id: Some(view.item.id),
                        uid: canonical.uid.clone(),
                        summary: Some(canonical.summary.clone()),
                        start: Some(canonical.start),
                        reason: Some(format!(
                            "{} events carry this Quelle-ID marker",
                            marker_events.len()
                        )),
                        canonical_uid: canonical.uid.clone(),
                    });
                }
                if let Some(spec) = build_event_spec(&view.item, &view.current_decision, today) {
                    if !event_matches_spec(canonical, &spec) {
                        stale.push(ReconcileFinding {
                            source_key: Some(view.item.source_key.clone()),
                            item_id: Some(view.item.id),
                            uid: canonical.uid.clone(),
                            summary: Some(canonical.summary.clone()),
                            start: Some(canonical.start),
                            reason: Some(
                                "event summary, description, or date differs from desired state"
                                    .into(),
                            ),
                            canonical_uid: None,
                        });
                    }
                }
            }
            DesiredState::Absent => {
                for event in &marker_events {
                    orphaned.push(ReconcileFinding {
                        source_key: Some(view.item.source_key.clone()),
                        item_id: Some(view.item.id),
                        uid: event.uid.clone(),
                        summary: Some(event.summary.clone()),
                        start: Some(event.start),
                        reason: Some(
                            "managed event exists for an item whose desired state is absent".into(),
                        ),
                        canonical_uid: None,
                    });
                }
            }
        }
    }

    for (source_key, events) in managed {
        for event in events {
            orphaned.push(ReconcileFinding {
                source_key: Some(source_key.clone()),
                item_id: None,
                uid: event.uid.clone(),
                summary: Some(event.summary.clone()),
                start: Some(event.start),
                reason: Some("managed event has no matching item".into()),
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
        events_scanned: events.len(),
        items_checked: views.len(),
        missing,
        stale,
        duplicates,
        orphaned,
        unknown,
        counts,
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

    struct FakeCalendar {
        events: RefCell<Vec<RemoteEvent>>,
        next_uid: Cell<u64>,
        fail_create: Cell<bool>,
        deletes: Cell<usize>,
    }

    impl FakeCalendar {
        fn new() -> Self {
            FakeCalendar {
                events: RefCell::new(Vec::new()),
                next_uid: Cell::new(1),
                fail_create: Cell::new(false),
                deletes: Cell::new(0),
            }
        }

        fn seed(&self, source_key: &str, start: &str) -> String {
            let uid = format!("uid-{}", self.next_uid.get());
            self.next_uid.set(self.next_uid.get() + 1);
            self.events.borrow_mut().push(RemoteEvent {
                uid: Some(uid.clone()),
                summary: "[AI] seeded – source".to_string(),
                description: Some(format!("Quelle-ID: {source_key}")),
                location: None,
                start: parse_date(start).unwrap(),
                end: parse_date(start).unwrap() + Days::new(1),
            });
            uid
        }

        fn count(&self) -> usize {
            self.events.borrow().len()
        }
    }

    impl CalendarClient for FakeCalendar {
        fn list_events(&self, start: NaiveDate, end: NaiveDate) -> Result<Vec<RemoteEvent>> {
            Ok(self
                .events
                .borrow()
                .iter()
                .filter(|e| e.start >= start && e.start <= end)
                .cloned()
                .collect())
        }

        fn create_event(&self, spec: &EventSpec) -> Result<()> {
            if self.fail_create.get() {
                return Err(Error::Calendar("simulated create failure".into()));
            }
            let uid = format!("uid-{}", self.next_uid.get());
            self.next_uid.set(self.next_uid.get() + 1);
            self.events.borrow_mut().push(RemoteEvent {
                uid: Some(uid),
                summary: spec.summary.clone(),
                description: Some(spec.description.clone()),
                location: None,
                start: spec.start_date,
                end: spec.end_date,
            });
            Ok(())
        }

        fn update_event(&self, uid: &str, spec: &EventSpec) -> Result<()> {
            let mut events = self.events.borrow_mut();
            let event = events
                .iter_mut()
                .find(|e| e.uid.as_deref() == Some(uid))
                .ok_or_else(|| Error::Calendar("update target missing".into()))?;
            event.summary = spec.summary.clone();
            event.description = Some(spec.description.clone());
            event.start = spec.start_date;
            event.end = spec.end_date;
            Ok(())
        }

        fn delete_event(&self, uid: &str) -> Result<()> {
            self.deletes.set(self.deletes.get() + 1);
            self.events
                .borrow_mut()
                .retain(|e| e.uid.as_deref() != Some(uid));
            Ok(())
        }
    }

    fn setup() -> (TempDir, Connection, FakeCalendar) {
        let dir = TempDir::new().unwrap();
        let conn = open_and_migrate(&dir.path().join("inbox.sqlite")).unwrap();
        (dir, conn, FakeCalendar::new())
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
            "calendar.ai_inbox",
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
        let uid = projection.event_uid.clone().unwrap();
        assert!(projection.projected_hash.is_some());

        // A second pass adopts the same event instead of duplicating it.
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
    fn decision_updates_existing_event_and_removal_deletes_it() {
        let (_dir, mut conn, fake) = setup();
        let out = insert_capture(
            &mut conn,
            &input("k1", Some("2026-12-18")),
            Actor::Agent,
            "captured",
            "calendar.ai_inbox",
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
            "calendar.ai_inbox",
            now(),
        )
        .unwrap();
        let result =
            project_item(&mut conn, Some(&fake), None, out.item_id, today(), now()).unwrap();
        assert_eq!(result.status, "present");
        assert_eq!(fake.count(), 1);
        let event = fake.events.borrow()[0].clone();
        assert_eq!(event.uid.as_deref(), Some(uid.as_str()));
        assert_eq!(event.start, parse_date("2026-12-30").unwrap());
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
            "calendar.ai_inbox",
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
    fn promoted_owner_moved_event_marks_absent_without_delete() {
        let (_dir, mut conn, fake) = setup();
        let out = insert_capture(
            &mut conn,
            &input("k1", Some("2026-12-18")),
            Actor::Agent,
            "captured",
            "calendar.ai_inbox",
            now(),
        )
        .unwrap();
        project_item(&mut conn, Some(&fake), None, out.item_id, today(), now()).unwrap();
        // Owner moves the event out of AI Inbox.
        fake.events.borrow_mut().clear();
        append_decision(
            &mut conn,
            out.item_id,
            &crate::store::DecideInput {
                decision: DecisionKind::Promoted,
                actor: Actor::Human,
                reason: "moved to Privat".into(),
                recheck_after: None,
                clarification: Clarification::default(),
            },
            None,
            "calendar.ai_inbox",
            now(),
        )
        .unwrap();
        let result =
            project_item(&mut conn, Some(&fake), None, out.item_id, today(), now()).unwrap();
        assert_eq!(result.status, "absent");
        assert_eq!(fake.deletes.get(), 0);
    }

    #[test]
    fn calendar_failure_records_pending_and_retries() {
        let (_dir, mut conn, fake) = setup();
        let out = insert_capture(
            &mut conn,
            &input("k1", Some("2026-12-18")),
            Actor::Agent,
            "captured",
            "calendar.ai_inbox",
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
    fn duplicates_adopt_canonical_event() {
        let (_dir, mut conn, fake) = setup();
        let out = insert_capture(
            &mut conn,
            &input("k1", Some("2026-12-18")),
            Actor::Agent,
            "captured",
            "calendar.ai_inbox",
            now(),
        )
        .unwrap();
        let first = fake.seed("k1", "2026-12-18");
        let _second = fake.seed("k1", "2026-12-19");
        let result =
            project_item(&mut conn, Some(&fake), None, out.item_id, today(), now()).unwrap();
        assert_eq!(result.status, "present");
        assert_eq!(fake.count(), 1);
        assert_eq!(fake.deletes.get(), 1);
        assert_eq!(fake.events.borrow()[0].uid.as_deref(), Some(first.as_str()));
    }

    #[test]
    fn reconcile_reports_all_categories_read_only() {
        let (_dir, mut conn, fake) = setup();
        let present = insert_capture(
            &mut conn,
            &input("present", Some("2026-12-18")),
            Actor::Agent,
            "captured",
            "calendar.ai_inbox",
            now(),
        )
        .unwrap();
        let _missing = insert_capture(
            &mut conn,
            &input("missing", Some("2026-12-18")),
            Actor::Agent,
            "captured",
            "calendar.ai_inbox",
            now(),
        )
        .unwrap();
        let stale = insert_capture(
            &mut conn,
            &input("stale", Some("2026-12-18")),
            Actor::Agent,
            "captured",
            "calendar.ai_inbox",
            now(),
        )
        .unwrap();
        let duplicate = insert_capture(
            &mut conn,
            &input("dup", Some("2026-12-18")),
            Actor::Agent,
            "captured",
            "calendar.ai_inbox",
            now(),
        )
        .unwrap();
        for item_id in [present.item_id, stale.item_id, duplicate.item_id] {
            project_item(&mut conn, Some(&fake), None, item_id, today(), now()).unwrap();
        }
        // Make "stale" differ.
        {
            let mut events = fake.events.borrow_mut();
            for event in events.iter_mut() {
                if event.marker().as_deref() == Some("stale") {
                    event.summary = "wrong".into();
                }
            }
        }
        fake.seed("dup", "2026-12-18");
        fake.seed("orphan", "2026-12-18");
        fake.events.borrow_mut().push(RemoteEvent {
            uid: Some("unknown-uid".into()),
            summary: "unmarked".into(),
            description: None,
            location: None,
            start: parse_date("2026-12-18").unwrap(),
            end: parse_date("2026-12-19").unwrap(),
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
}
