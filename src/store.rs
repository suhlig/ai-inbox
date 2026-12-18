use chrono::{DateTime, NaiveDate, Utc};
use rusqlite::{params, Connection, OptionalExtension, Row};

use crate::error::{Error, Result};
use crate::model::{
    desired_state_for, format_date, format_date_opt, format_ts, parse_date, parse_ts, Actor,
    Clarification, Decision, DecisionKind, DesiredState, Item, ItemView, NewItemInput,
    ProjectedState, Projection,
};

const ITEM_COLUMNS: &str = "id, source_key, source, source_date, title, category, due_date, outcome, next_action, waiting_on, created_at, updated_at, source_urls";
const DECISION_COLUMNS: &str =
    "id, item_id, decision, decided_at, actor, reason, recheck_after, event_uid, calendar_id";
const PROJECTION_COLUMNS: &str =
    "item_id, desired_state, projected_state, calendar_id, event_uid, projected_start, projected_hash, last_attempt_at, last_error, lease_until, updated_at";

fn item_from_row(row: &Row<'_>) -> Result<Item> {
    let source_date: String = row.get(3)?;
    let due_date: Option<String> = row.get(6)?;
    let created_at: String = row.get(10)?;
    let updated_at: String = row.get(11)?;
    let source_urls_raw: String = row.get(12)?;
    let source_urls: Vec<String> = serde_json::from_str(&source_urls_raw)?;
    Ok(Item {
        id: row.get(0)?,
        source_key: row.get(1)?,
        source: row.get(2)?,
        source_date: parse_date(&source_date)?,
        title: row.get(4)?,
        category: row.get(5)?,
        due_date: match due_date {
            Some(raw) => Some(parse_date(&raw)?),
            None => None,
        },
        outcome: row.get(7)?,
        next_action: row.get(8)?,
        waiting_on: row.get(9)?,
        source_urls,
        created_at: parse_ts(&created_at)?,
        updated_at: parse_ts(&updated_at)?,
    })
}

fn decision_from_row(row: &Row<'_>) -> Result<Decision> {
    let decision: String = row.get(2)?;
    let decided_at: String = row.get(3)?;
    let actor: String = row.get(4)?;
    let recheck_after: Option<String> = row.get(6)?;
    Ok(Decision {
        id: row.get(0)?,
        item_id: row.get(1)?,
        decision: DecisionKind::parse(&decision)?,
        decided_at: parse_ts(&decided_at)?,
        actor: Actor::parse(&actor)?,
        reason: row.get(5)?,
        recheck_after: match recheck_after {
            Some(raw) => Some(parse_date(&raw)?),
            None => None,
        },
        event_uid: row.get(7)?,
        calendar_id: row.get(8)?,
    })
}

fn projection_from_row(row: &Row<'_>) -> Result<Projection> {
    let desired: String = row.get(1)?;
    let projected: String = row.get(2)?;
    let projected_start: Option<String> = row.get(5)?;
    let last_attempt_at: Option<String> = row.get(7)?;
    let lease_until: Option<String> = row.get(9)?;
    let updated_at: String = row.get(10)?;
    Ok(Projection {
        item_id: row.get(0)?,
        desired_state: DesiredState::parse(&desired)?,
        projected_state: ProjectedState::parse(&projected)?,
        calendar_id: row.get(3)?,
        event_uid: row.get(4)?,
        projected_start: match projected_start {
            Some(raw) => Some(parse_date(&raw)?),
            None => None,
        },
        projected_hash: row.get(6)?,
        last_attempt_at: match last_attempt_at {
            Some(raw) => Some(parse_ts(&raw)?),
            None => None,
        },
        last_error: row.get(8)?,
        lease_until: match lease_until {
            Some(raw) => Some(parse_ts(&raw)?),
            None => None,
        },
        updated_at: parse_ts(&updated_at)?,
    })
}

pub fn find_item_by_source_key(conn: &Connection, source_key: &str) -> Result<Option<Item>> {
    let sql = format!("SELECT {ITEM_COLUMNS} FROM items WHERE source_key = ?1");
    let item = conn
        .query_row(&sql, params![source_key], |row| Ok(item_from_row(row)))
        .optional()?
        .transpose()?;
    Ok(item)
}

pub fn get_item(conn: &Connection, item_id: i64) -> Result<Option<Item>> {
    let sql = format!("SELECT {ITEM_COLUMNS} FROM items WHERE id = ?1");
    let item = conn
        .query_row(&sql, params![item_id], |row| Ok(item_from_row(row)))
        .optional()?
        .transpose()?;
    Ok(item)
}

pub fn latest_decision(conn: &Connection, item_id: i64) -> Result<Option<Decision>> {
    let sql = format!(
        "SELECT {DECISION_COLUMNS} FROM decisions WHERE item_id = ?1 ORDER BY decided_at DESC, id DESC LIMIT 1"
    );
    let decision = conn
        .query_row(&sql, params![item_id], |row| Ok(decision_from_row(row)))
        .optional()?
        .transpose()?;
    Ok(decision)
}

pub fn decisions_for_item(conn: &Connection, item_id: i64) -> Result<Vec<Decision>> {
    let sql = format!(
        "SELECT {DECISION_COLUMNS} FROM decisions WHERE item_id = ?1 ORDER BY decided_at ASC, id ASC"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params![item_id], |row| Ok(decision_from_row(row)))?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row??);
    }
    Ok(out)
}

pub fn get_projection(conn: &Connection, item_id: i64) -> Result<Option<Projection>> {
    let sql = format!("SELECT {PROJECTION_COLUMNS} FROM projections WHERE item_id = ?1");
    let projection = conn
        .query_row(&sql, params![item_id], |row| Ok(projection_from_row(row)))
        .optional()?
        .transpose()?;
    Ok(projection)
}

pub fn view_from_item(conn: &Connection, item: Item) -> Result<ItemView> {
    let decision =
        latest_decision(conn, item.id)?.ok_or_else(|| Error::Db(rusqlite::Error::InvalidQuery))?;
    let projection = get_projection(conn, item.id)?;
    Ok(ItemView {
        state: decision.decision,
        item,
        current_decision: decision,
        projection,
    })
}

pub fn load_view_by_source_key(conn: &Connection, source_key: &str) -> Result<Option<ItemView>> {
    let Some(item) = find_item_by_source_key(conn, source_key)? else {
        return Ok(None);
    };
    Ok(Some(view_from_item(conn, item)?))
}

pub fn load_view_by_id(conn: &Connection, item_id: i64) -> Result<Option<ItemView>> {
    let Some(item) = get_item(conn, item_id)? else {
        return Ok(None);
    };
    Ok(Some(view_from_item(conn, item)?))
}

pub fn list_views(conn: &Connection) -> Result<Vec<ItemView>> {
    let sql = format!("SELECT {ITEM_COLUMNS} FROM items ORDER BY id ASC");
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([], |row| Ok(item_from_row(row)))?;
    let mut items = Vec::new();
    for row in rows {
        items.push(row??);
    }
    let mut views = Vec::with_capacity(items.len());
    for item in items {
        views.push(view_from_item(conn, item)?);
    }
    Ok(views)
}

pub struct CaptureOutcome {
    pub item_id: i64,
}

/// Insert a new item, its initial `created` decision, and its projection row.
pub fn insert_capture(
    conn: &mut Connection,
    input: &NewItemInput,
    actor: Actor,
    reason: &str,
    calendar_id: &str,
    now: DateTime<Utc>,
) -> Result<CaptureOutcome> {
    let tx = conn.transaction()?;
    let now_s = format_ts(now);
    let source_urls = serde_json::to_string(&input.source_urls)?;
    tx.execute(
        "INSERT INTO items (source_key, source, source_date, title, category, due_date, outcome, next_action, waiting_on, created_at, updated_at, source_urls)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
        params![
            input.source_key,
            input.source,
            format_date(input.source_date),
            input.title,
            input.category,
            format_date_opt(input.due_date),
            input.outcome,
            input.next_action,
            input.waiting_on,
            now_s,
            now_s,
            source_urls,
        ],
    )?;
    let item_id = tx.last_insert_rowid();
    tx.execute(
        "INSERT INTO decisions (item_id, decision, decided_at, actor, reason, recheck_after, event_uid, calendar_id)
         VALUES (?1, 'created', ?2, ?3, ?4, NULL, NULL, NULL)",
        params![item_id, now_s, actor.as_str(), reason],
    )?;

    let item = Item {
        id: item_id,
        source_key: input.source_key.clone(),
        source: input.source.clone(),
        source_date: input.source_date,
        title: input.title.clone(),
        category: input.category.clone(),
        due_date: input.due_date,
        outcome: input.outcome.clone(),
        next_action: input.next_action.clone(),
        waiting_on: input.waiting_on.clone(),
        source_urls: input.source_urls.clone(),
        created_at: now,
        updated_at: now,
    };
    let decision = Decision {
        id: tx.last_insert_rowid(),
        item_id,
        decision: DecisionKind::Created,
        decided_at: now,
        actor,
        reason: reason.to_string(),
        recheck_after: None,
        event_uid: None,
        calendar_id: None,
    };
    let desired = desired_state_for(&item, &decision);
    let projected = match desired {
        DesiredState::Present => ProjectedState::Pending,
        DesiredState::Absent => ProjectedState::Absent,
    };
    tx.execute(
        "INSERT INTO projections (item_id, desired_state, projected_state, calendar_id, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            item_id,
            desired.as_str(),
            projected.as_str(),
            calendar_id,
            now_s
        ],
    )?;
    tx.commit()?;
    Ok(CaptureOutcome { item_id })
}

pub struct DecideInput {
    pub decision: DecisionKind,
    pub actor: Actor,
    pub reason: String,
    pub recheck_after: Option<NaiveDate>,
    pub clarification: Clarification,
}

/// Append a decision, update clarification fields, and mark the projection
/// desired state for the next projection pass.
pub fn append_decision(
    conn: &mut Connection,
    item_id: i64,
    input: &DecideInput,
    new_due_date: Option<NaiveDate>,
    calendar_id: &str,
    now: DateTime<Utc>,
) -> Result<Decision> {
    let tx = conn.transaction()?;
    let now_s = format_ts(now);

    tx.execute(
        "UPDATE items SET
            outcome = COALESCE(?1, outcome),
            next_action = COALESCE(?2, next_action),
            waiting_on = COALESCE(?3, waiting_on),
            due_date = COALESCE(?4, due_date),
            updated_at = ?5
         WHERE id = ?6",
        params![
            input.clarification.outcome,
            input.clarification.next_action,
            input.clarification.waiting_on,
            format_date_opt(new_due_date),
            now_s,
            item_id
        ],
    )?;

    tx.execute(
        "INSERT INTO decisions (item_id, decision, decided_at, actor, reason, recheck_after, event_uid, calendar_id)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL, NULL)",
        params![
            item_id,
            input.decision.as_str(),
            now_s,
            input.actor.as_str(),
            input.reason,
            format_date_opt(input.recheck_after),
        ],
    )?;
    let decision_id = tx.last_insert_rowid();

    let sql = format!("SELECT {ITEM_COLUMNS} FROM items WHERE id = ?1");
    let item = tx
        .query_row(&sql, params![item_id], |row| Ok(item_from_row(row)))
        .optional()?
        .ok_or_else(|| Error::NotFound(format!("item {item_id} not found")))??;
    let decision = Decision {
        id: decision_id,
        item_id,
        decision: input.decision,
        decided_at: now,
        actor: input.actor,
        reason: input.reason.clone(),
        recheck_after: input.recheck_after,
        event_uid: None,
        calendar_id: None,
    };
    let desired = desired_state_for(&item, &decision);

    let changed = tx.execute(
        "UPDATE projections SET desired_state = ?1, projected_state = 'pending', updated_at = ?2 WHERE item_id = ?3",
        params![desired.as_str(), now_s, item_id],
    )?;
    if changed == 0 {
        tx.execute(
            "INSERT INTO projections (item_id, desired_state, projected_state, calendar_id, updated_at)
             VALUES (?1, ?2, 'pending', ?3, ?4)",
            params![item_id, desired.as_str(), calendar_id, now_s],
        )?;
    }
    tx.commit()?;
    Ok(decision)
}

pub struct ProjectionUpdate {
    pub projected_state: ProjectedState,
    pub event_uid: Option<String>,
    pub projected_start: Option<NaiveDate>,
    pub projected_hash: Option<String>,
    pub last_error: Option<String>,
}

pub fn update_projection(
    conn: &Connection,
    item_id: i64,
    update: &ProjectionUpdate,
    target_id: &str,
    now: DateTime<Utc>,
) -> Result<Projection> {
    let now_s = format_ts(now);
    conn.execute(
        "UPDATE projections SET
            projected_state = ?1,
            event_uid = ?2,
            projected_start = ?3,
            projected_hash = ?4,
            last_attempt_at = ?5,
            last_error = ?6,
            lease_until = NULL,
            updated_at = ?5,
            calendar_id = ?8
         WHERE item_id = ?7",
        params![
            update.projected_state.as_str(),
            update.event_uid,
            format_date_opt(update.projected_start),
            update.projected_hash,
            now_s,
            update.last_error,
            item_id,
            target_id
        ],
    )?;
    get_projection(conn, item_id)?
        .ok_or_else(|| Error::NotFound(format!("projection for item {item_id} not found")))
}

pub fn clear_lease(conn: &Connection, item_id: i64, now: DateTime<Utc>) -> Result<()> {
    conn.execute(
        "UPDATE projections SET lease_until = NULL, updated_at = ?1 WHERE item_id = ?2",
        params![format_ts(now), item_id],
    )?;
    Ok(())
}

/// Replace an item's durable source links. Open items are marked pending so the
/// next projection pass refreshes the reminder body and URL field; terminal
/// items keep their store metadata without re-projecting.
pub fn update_source_urls(
    conn: &mut Connection,
    item_id: i64,
    source_urls: &[String],
    now: DateTime<Utc>,
) -> Result<Item> {
    let tx = conn.transaction()?;
    let now_s = format_ts(now);
    let encoded = serde_json::to_string(source_urls)?;
    let changed = tx.execute(
        "UPDATE items SET source_urls = ?1, updated_at = ?2 WHERE id = ?3",
        params![encoded, now_s, item_id],
    )?;
    if changed == 0 {
        return Err(Error::NotFound(format!("item {item_id} not found")));
    }
    tx.execute(
        "UPDATE projections SET projected_state = 'pending', updated_at = ?1
         WHERE item_id = ?2 AND desired_state = 'present'",
        params![now_s, item_id],
    )?;
    let sql = format!("SELECT {ITEM_COLUMNS} FROM items WHERE id = ?1");
    let item = tx
        .query_row(&sql, params![item_id], |row| Ok(item_from_row(row)))
        .optional()?
        .ok_or_else(|| Error::NotFound(format!("item {item_id} not found")))??;
    tx.commit()?;
    Ok(item)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::open_and_migrate;
    use crate::model::{check_action, CheckAction, Clarification};
    use tempfile::TempDir;

    fn db() -> (TempDir, Connection) {
        let dir = TempDir::new().unwrap();
        let conn = open_and_migrate(&dir.path().join("inbox.sqlite")).unwrap();
        (dir, conn)
    }

    fn now() -> DateTime<Utc> {
        parse_ts("2026-12-16T09:00:00Z").unwrap()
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

    #[test]
    fn capture_is_unique_and_projection_desired_state_is_derived() {
        let (_dir, mut conn) = db();
        let out = insert_capture(
            &mut conn,
            &input("consorsbank:doc:638", Some("2026-12-16")),
            Actor::Agent,
            "captured",
            "calendar.ai_inbox",
            now(),
        )
        .unwrap();
        assert!(out.item_id > 0);
        let view = load_view_by_source_key(&conn, "consorsbank:doc:638")
            .unwrap()
            .unwrap();
        assert_eq!(view.state, DecisionKind::Created);
        assert_eq!(
            view.projection.as_ref().unwrap().desired_state,
            DesiredState::Present
        );
        assert_eq!(
            view.projection.as_ref().unwrap().projected_state,
            ProjectedState::Pending
        );
        let duplicate = insert_capture(
            &mut conn,
            &input("consorsbank:doc:638", Some("2026-12-16")),
            Actor::Agent,
            "captured",
            "calendar.ai_inbox",
            now(),
        );
        assert!(duplicate.is_err());
    }

    #[test]
    fn decisions_are_append_only_and_derive_state() {
        let (_dir, mut conn) = db();
        let out = insert_capture(
            &mut conn,
            &input("k", Some("2026-12-16")),
            Actor::Agent,
            "captured",
            "calendar.ai_inbox",
            now(),
        )
        .unwrap();
        let decision = append_decision(
            &mut conn,
            out.item_id,
            &DecideInput {
                decision: DecisionKind::Waiting,
                actor: Actor::Agent,
                reason: "waiting for reply".into(),
                recheck_after: Some(parse_date("2027-01-05").unwrap()),
                clarification: Clarification {
                    outcome: Some("answer".into()),
                    next_action: None,
                    waiting_on: Some("Consorsbank".into()),
                },
            },
            None,
            "calendar.ai_inbox",
            now(),
        )
        .unwrap();
        assert_eq!(decision.decision, DecisionKind::Waiting);
        let view = load_view_by_id(&conn, out.item_id).unwrap().unwrap();
        assert_eq!(view.state, DecisionKind::Waiting);
        assert_eq!(
            view.projection.as_ref().unwrap().desired_state,
            DesiredState::Present
        );
        assert_eq!(view.item.waiting_on.as_deref(), Some("Consorsbank"));

        let update = conn.execute(
            "UPDATE decisions SET reason = 'x' WHERE item_id = ?1",
            params![out.item_id],
        );
        assert!(update.is_err());
        let delete = conn.execute(
            "DELETE FROM decisions WHERE item_id = ?1",
            params![out.item_id],
        );
        assert!(delete.is_err());
        assert_eq!(
            check_action(
                view.state,
                view.current_decision.recheck_after,
                parse_date("2026-12-16").unwrap()
            ),
            CheckAction::Wait
        );
    }

    #[test]
    fn schema_has_expected_version_and_integrity() {
        let (_dir, conn) = db();
        assert_eq!(crate::db::schema_version(&conn).unwrap(), 3);
        assert_eq!(crate::db::integrity_check(&conn).unwrap(), "ok");
    }
}
