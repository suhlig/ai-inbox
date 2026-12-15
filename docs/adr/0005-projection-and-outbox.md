# ADR-0005: Projection state, write ordering, and reconciliation

- **Status:** Accepted (2026-12-15; owner decisions: `reconcile` is report-only; the sync point removes the AI Inbox event only after the decision is safely stored; marker line `Quelle-ID: <source_key>` accepted)
- **Date:** 2026-12-15
- **Deciders:** Steffen (owner), next implementation agent
- **Related:** [ADR-0001](0001-purpose-scope-and-characteristics.md), [ADR-0003](0003-persistence-and-data-model.md), [ADR-0004](0004-integration-surface-and-discovery.md)

## Context

Creating an item in the SQLite store and creating an event in the AI Inbox calendar is a write across two systems; it cannot be one atomic transaction. The store is the source of truth for items and decisions, while the calendar is a projection that can lag, fail, or be changed by the owner in Calendar.app.

The design already requires: immediate projection on add (ADR-0001); idempotent creation by `source_key` (ADR-0003); `add` and `decide` behaviour that does not leave half-items or duplicates (ADR-0004); eventual consistency with safe reconciliation; and explicit failure rather than silent fallback. ADR-0003's schema sketch does not yet include projection or outbox state.

We need a write ordering that is safe when the calendar is unavailable, when a process crashes between the SQLite commit and the calendar call, when two CLI calls overlap, and when the owner has already moved or deleted an event in Calendar.app.

## Requirements

- Committing an item or decision must not depend on the calendar being reachable; the store may be ahead and report a pending projection explicitly.
- Retrying a failed or interrupted projection must never create a second event for the same item.
- The sync point must never delete or move an event in a human calendar; it manipulates only the configured AI Inbox calendar.
- Reconciliation must be safe to run repeatedly and must detect missing, duplicate, stale, and orphaned projections.
- Projection state must be inspectable through the CLI and must not corrupt the append-only decision audit trail.
- Changes from the owner in Calendar.app (moving a promoted event or deleting an event) must be distinguishable from a sync-point failure.

## Options considered

| Option | Pros | Cons |
|---|---|---|
| **Calendar first, then SQLite** | Event exists before the store claims success. | A crash between the calls loses the item or creates a duplicate on retry; calendar failure blocks capture; contradicts the store as source of truth. Rejected. |
| **Hold a SQLite transaction during the calendar call** | Simple ordering. | Network latency holds a database write lock; a crash or timeout cannot be rolled back across systems; other writers block. Rejected. |
| **Store first, search by title/date on retry** | No new schema needed. | Titles and dates are editable and not unique; matching can pick the wrong event or create duplicates. Rejected. |
| **Store first with a per-item projection state row, a stable event marker, and idempotent reconcile** | Durable pending state; crash-safe retry; offline capture; explicit status; reconciliation can report drift safely. | Requires a schema extension, a marker line in event descriptions, and careful matching. Recommended. |

## Decision (accepted 2026-12-15)

Use a **store-first desired-state projection**:

1. A single SQLite transaction writes the item, its decision, and the desired projection state. The store commit is the point of truth; the calendar is updated afterwards.
2. A projection pass runs after the commit in the same CLI invocation for `add` and `decide`. It lists the AI Inbox calendar for a matching marker, then creates, updates, or removes the one event controlled by that item. On success it records the observed state, event UID, and a content hash in SQLite. On failure it records the error and leaves the projection pending; the command returns the item with an explicit pending projection status.
3. Every managed event description includes a machine-readable marker line, `Quelle-ID: <source_key>`, alongside the human-readable source fields. The marker is the stable identity used for adoption and reconciliation; the event UID is stored after the first successful projection.
4. The owner's Calendar.app actions are observed by querying the AI Inbox calendar, not by deleting arbitrary UIDs globally. If a promoted event is no longer in AI Inbox, the projection is marked absent and the event in the human calendar is never touched.
5. A short claim/lease on the projection row serializes concurrent projection passes for the same item. The lease can expire after a crash; the marker search prevents a duplicate on retry.

### Sketch schema extension

```sql
CREATE TABLE projections (
    item_id          INTEGER PRIMARY KEY REFERENCES items(id),
    desired_state    TEXT NOT NULL CHECK (desired_state IN ('present','absent')),
    projected_state  TEXT NOT NULL CHECK (projected_state IN ('pending','present','absent')),
    calendar_id      TEXT NOT NULL,          -- e.g. calendar.ai_inbox
    event_uid        TEXT,                   -- last known UID in the AI Inbox calendar
    projected_start  TEXT,                   -- YYYY-MM-DD of the applied event
    projected_hash   TEXT,                   -- hash of summary, description, start, end
    last_attempt_at  TEXT,                   -- UTC ISO 8601
    last_error       TEXT,
    lease_until      TEXT,                   -- UTC ISO 8601, short claim for the projection pass
    updated_at       TEXT NOT NULL           -- UTC ISO 8601
);
```

`projections` holds current operational state only; the append-only `decisions` table remains the audit trail. When a decision is recorded before an event exists, its `event_uid` may be null; the projection row carries the current event UID.

### Desired projection state

The desired state is derived from the current item and latest decision:

- `created` with `due_date` → present on `due_date`; without a date → absent.
- `deferred` or `waiting` with `recheck_after` → present on `recheck_after` as the tickler/follow-up event; without a date → absent.
- `promoted`, `dismissed`, or `done` → absent.

There is at most one current AI Inbox event per item. A change to the date, title, clarification fields, or decision updates the existing event rather than creating another. A `dismissed` or `done` decision removes the AI Inbox event only after the decision is safely stored; a `promoted` decision expects the owner to have moved the event out of AI Inbox.

### Projection pass

For each claimed pending projection:

1. If `event_uid` is known, look for that event in the configured AI Inbox calendar around its stored `projected_start`; otherwise search around the desired date for an event carrying the item's `Quelle-ID` marker.
2. Apply the desired state:
   - **present:** create the event if absent; update it if the hash differs; if duplicate markers exist, adopt a canonical event (prefer the stored UID, otherwise the oldest) and remove the other managed duplicates.
   - **absent:** if the event is still in AI Inbox, remove it; if it is gone (including because the owner moved it), mark the projection absent without touching any human calendar.
3. In a transaction, store the observed state, event UID, applied start date, hash, and clear `last_error`; on failure, keep the pending state, record `last_error` and attempt time, and return an explicit pending status.

### Reconciliation

`reconcile` is strictly read-only: it reports missing, stale, duplicate, and orphaned projections and never modifies the store or any calendar. No repair mode is part of `reconcile`.

- **Missing event** for an item whose desired state is present → report.
- **Stale event** whose content or date differs from the desired snapshot → report.
- **Duplicate events** carrying the same marker in AI Inbox → report; identify the canonical event (prefer the stored UID, otherwise the oldest).
- **Orphaned managed event** with a marker but no item, or an item whose desired state is absent → report.
- **Unknown/unmarked event** in AI Inbox → report.
- `reconcile` must be safe to run repeatedly.

## Owner decisions

Recorded 2026-12-15:

- `reconcile` is report-only and never repairs.
- The sync point removes the AI Inbox event only after the `dismissed` or `done` decision is safely stored. For `promoted`, the owner moves the event; the sync point never touches human calendars.
- The marker line `Quelle-ID: <source_key>` is accepted in event descriptions.

## Consequences

- ADR-0003's schema includes the `projections` table, and the operations documentation includes the marker line in the event contract.
- The sync point can commit capture without the calendar being available, while reporting an explicit pending projection rather than silently succeeding or failing.
- Crash recovery and retry are deterministic: the stable marker prevents duplicate events and the owner's calendar actions are never overwritten.
- Implementation needs tests for failure points between SQLite commit, calendar create, calendar update, calendar delete, and projection-state update, plus concurrent calls for the same item and repeated reconcile runs.
- This ADR does not move events into human calendars; promotion remains the owner's Calendar.app action recorded by the agent.
