# ADR-0003: Persistence and data model

- **Status:** Accepted (2026-12-15; owner decisions: SQLite WAL store, one item per `source_key` forever, decisions strictly append-only, no text snapshot export, no additional encryption at rest beyond FileVault and Time Machine, GTD clarification fields and tickler/someday semantics included, database/config paths and separate `0600` CalDAV password file recorded below, optional `0600` Home Assistant token file, projection schema from ADR-0005 included)
- **Date:** 2026-12-14
- **Deciders:** Steffen (owner)
- **Related:** [ADR-0001](0001-purpose-scope-and-characteristics.md), [ADR-0002](0002-implementation-language-and-runtime.md), [ADR-0004](0004-integration-surface-and-discovery.md)
- **Supersedes:** the YAML ledger `ai-calendar-ledger.yaml` as the operational store in the original proposal.

## Context

The original proposal used a YAML file (`ai-calendar-ledger.yaml`) with one record per source. That was enough for a sketch, but the record shape is growing: source identity, event metadata, decision history, recheck dates, event UIDs, reasons, and actors. Multiple workspaces and agents will read and write concurrently. The owner has suggested SQLite, the environment has `sqlite3` available, and every serious language option has mature SQLite support.

The owner has decided that the software will live in a dedicated `ai-inbox` repository, that the live database will live in a separate location, and that the database will not be a public interface; the CLI or MCP server is the canonical access path. The owner has also decided that undated waiting items are first-class items.

ADR-0001 accepts Getting Things Done as a narrow design influence (2026-12-15). The store therefore keeps optional clarification fields (`outcome`, `next_action`, `waiting_on`) and treats `deferred` with a recheck date as a tickler and without one as someday/maybe; it does not add GTD projects, contexts, or human task capture.

We need a durable, queryable, concurrency-safe store with an audit trail, while keeping the design understandable and the data portable. We also need a clean answer to where the live data lives, because the earlier proposal put a ledger file in the finance repository.

## Requirements

- Atomic multi-writer updates; no lost updates or corrupted files.
- Uniqueness and idempotency by stable source key.
- Append-only decision history with reasons, actor, timestamps, recheck dates, and event UIDs.
- Queries by state, due date, recheck date, category, source, and waiting party, including undated waiting items and someday/maybe items.
- Optional clarification fields (outcome, next physical action, waiting party) that agents may propose and humans confirm, without requiring full classification at capture.
- Schema migrations and a clear backup and restore story.
- Operational data separated from source documents; minimal sensitive metadata.
- A dedicated code repository, a separate live database location, and no public database interface.

## Options considered

| Option | Pros | Cons |
|---|---|---|
| **YAML/JSON file** | Human-readable; git-friendly; simple to inspect. | Poor concurrent-write safety; hand-rolled validation; merge conflicts; awkward queries and history; rewriting loses comments unless a round-trip library is used. Not suitable as the system of record once records and writers grow. |
| **SQLite** | ACID transactions; WAL concurrency; constraints and unique keys; SQL queries; indexes; single file; mature backup (`sqlite3 .backup`, `VACUUM INTO`); migrations via `PRAGMA user_version` or a migration table; excellent language support. | Binary file; not human-readable; the live DB should not be committed to Git; schema evolution needs discipline. |
| **SQLite plus text snapshot export** | SQLite for operations; periodic read-only JSON, YAML, or Markdown snapshot for review, diffing, or Git history. | The snapshot is derived and can be stale; export and restore policy needed. |
| **Append-only JSONL event log** | Text, append-friendly, strong audit trail, can be committed to Git. | Current-state reconstruction requires code; file growth and compaction; concurrent appends need care; less convenient than SQL. |
| **DuckDB** | Great analytical queries. | Not the right tool for transactional multi-writer operational state; heavier; overkill. |
| **Server database (PostgreSQL and similar)** | Strong concurrency and multi-host access. | Operational overhead for a single-user local inbox; unnecessary for the first version. |

## Decision (accepted 2026-12-15)

Use **SQLite in WAL mode** as the operational store. Track schema migrations in code and apply them automatically on startup or through an explicit migrate command. Keep one item per `source_key` forever, without versioned items or a `supersedes_item_id`. Keep an append-only `decisions` table and an `items` table, deriving current state from the latest decision; do not maintain a denormalized current-state column.

The code, schema, migrations, tests, and these ADRs live in the dedicated **`ai-inbox` repository**. `finanzanalyse` remains the home of the finance data and the superseded interim YAML ledger.

The live SQLite database lives at `~/Library/Application Support/ai-inbox/inbox.sqlite` (overridable by `AI_INBOX_DB`), not in either Git repository. The database is an implementation detail and is **not a public interface**: workspaces and other programs must access the inbox only through the CLI or MCP server, never by opening the SQLite file directly. This is what makes migrations, invariants, and the single-writer rule enforceable.

### Sketch schema (names and fields are open for discussion)

```sql
PRAGMA journal_mode = WAL;
PRAGMA foreign_keys = ON;
PRAGMA busy_timeout = 5000;

CREATE TABLE items (
    id             INTEGER PRIMARY KEY,
    source_key     TEXT NOT NULL UNIQUE,
    source         TEXT NOT NULL,
    source_date    TEXT NOT NULL,          -- YYYY-MM-DD
    title          TEXT NOT NULL,
    category       TEXT,
    due_date       TEXT,                   -- YYYY-MM-DD; NULL for undated waiting items
    outcome        TEXT,                   -- optional; human-confirmed at triage
    next_action    TEXT,                   -- optional; next physical action
    waiting_on     TEXT,                   -- optional; person/entity awaited
    created_at     TEXT NOT NULL,          -- UTC ISO 8601
    updated_at     TEXT NOT NULL           -- UTC ISO 8601
);

CREATE TABLE decisions (
    id             INTEGER PRIMARY KEY,
    item_id        INTEGER NOT NULL REFERENCES items(id),
    decision       TEXT NOT NULL CHECK (decision IN
                       ('created','promoted','dismissed','deferred','waiting','done')),
    decided_at     TEXT NOT NULL,          -- UTC ISO 8601
    actor          TEXT NOT NULL CHECK (actor IN ('agent','human','system')),
    reason         TEXT NOT NULL,
    recheck_after  TEXT,                   -- YYYY-MM-DD, nullable
    event_uid      TEXT,                   -- calendar event UID, nullable
    calendar_id    TEXT                    -- e.g. calendar.ai_inbox, nullable
);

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

CREATE INDEX decisions_item_decided ON decisions(item_id, decided_at);
CREATE INDEX decisions_recheck ON decisions(recheck_after);
```

The current state is the latest decision for an item. A view or a transactional `current_decision_id` column can expose it. This gives a natural audit trail and supports future state-machine rules without losing history. Dates without times (`due_date`, `recheck_after`, `source_date`) are local calendar dates; audit timestamps are UTC.

**Clarification fields and GTD semantics.** `outcome`, `next_action`, and `waiting_on` are optional mutable fields on the item; the human confirmation is recorded in the decision's `reason` and `actor`, and an AI proposal is not a commitment until triage. `created` means captured, not clarified. `deferred` with `recheck_after` is a tickler and resurfaces on that date; `deferred` with `recheck_after IS NULL` is someday/maybe and is surfaced in the weekly review rather than projected as a dated event. `promoted` is terminal for the inbox and hands ownership to a human calendar or trusted list. `due_date` is the deadline or action-by date; `recheck_after` is when the item should resurface, and the two must not be conflated.

**Undated waiting items are first-class.** They are represented as items with `due_date IS NULL` and a `waiting` (or later) decision. They are surfaced by the sync point's `list` or query operation through the CLI or MCP server, and they get a calendar projection only if a relevant date is supplied. A separate Apple Reminders bridge can be considered later; it is not required for first-class storage.

The `projections` table comes from ADR-0005 and records the desired and observed state of the two-system write between SQLite and the calendar; the append-only `decisions` table remains the audit trail.

### Data location decision

- **A. Live DB inside a Git repository, tracked by Git:** rejected. Binary diffs, merge conflicts, branch and worktree divergence, risk of committing personal reminders, and lock files.
- **B. Live DB inside `finanzanalyse`, ignored by Git:** considered but rejected. The repository would still be a fragile home for the live operational data, with risk from `git clean`, worktrees, and accidental deletion.
- **C. Live DB in a dedicated application data directory, code in `finanzanalyse`:** considered; the data location is good, but the owner has chosen a dedicated code repository.
- **D. Code in a dedicated `ai-inbox` repository, live DB in a separate application data directory, access only through CLI or MCP:** **chosen by the owner (2026-12-14).** The code repository is the source of truth for code, schema, migrations, tests, documentation, and ADRs; the live database is the operational source of truth for item and decision state; neither is a public interface to other workspaces beyond the CLI or MCP server.

### Configuration and secrets

- **Config:** `~/Library/Application Support/ai-inbox/config.toml`, file mode `0600`, overridable by `AI_INBOX_CONFIG`. It holds the CalDAV URL, CalDAV username, AI Inbox calendar name, and optionally the database path; optional Home Assistant base URL and calendar entity ID enable the read-only HA connectivity check in `doctor`.
- **CalDAV password:** the iCloud app-specific password lives in a separate file at `~/Library/Application Support/ai-inbox/caldav-password`, file mode `0600`, overridable by `AI_INBOX_CALDAV_PASSWORD_FILE`. The secret is not stored in the config file, README, operations docs, or `AGENTS.md`.
- **Home Assistant token (optional):** a separate token file at `~/Library/Application Support/ai-inbox/ha-token`, file mode `0600`, overridable by `AI_INBOX_HA_TOKEN_FILE`, is used only when the optional HA connectivity check is configured. The secret is not stored in the config file, README, operations docs, or `AGENTS.md`.
- **Doctor:** prints the effective database path, config path, CalDAV login and calendar discovery, optional Home Assistant connectivity and calendar entity, and local backup summary without showing secrets; it warns if the config, password, or token file permissions are too open.

## State transitions (to be formalized)

- Initial item: `created` means captured and awaiting triage; an event may or may not be projected into the AI Inbox.
- Human triage clarifies the item (optional `outcome`, `next_action`, `waiting_on`) and records `promoted`, `dismissed`, `deferred`, `waiting`, or `done`.
- `promoted` is terminal for the AI Inbox: it hands the item to a human calendar or trusted list; completion after promotion is tracked there, not in this store.
- `deferred` with `recheck_after` is a tickler; `deferred` with no `recheck_after` is someday/maybe and is surfaced in the weekly review. `waiting` may have a `recheck_after` follow-up date and an optional `waiting_on`; undated waiting items are listed by the sync point.
- Promoting or moving an event into a human calendar is a human action. The sync point records the decision but does not gain write access to shared family calendars.
- Only humans triage; AI may suggest. The owner decides conversationally, and the agent records confirmed decisions through the sync point (ADR-0004). Agents may propose clarification fields at capture, but a human confirms them at triage. The trusted calendar move remains human.

## Backup, migration, and integrity

- **Migrations:** numbered SQL files or embedded migrations tracked in the `ai-inbox` repository; apply in a transaction; record the applied version with `PRAGMA user_version` or a migrations table.
- **Backup:** `sqlite3 inbox.sqlite .backup inbox-YYYYMMDD.sqlite` or `VACUUM INTO`; periodic Time Machine backup; test restore.
- **Integrity:** `PRAGMA integrity_check` in a doctor command; validate schema version and reject unknown decision values.
- **Text snapshot export:** not required (owner decision 2026-12-15); SQLite plus Time Machine backup is enough.
- **Privacy:** store minimal metadata; no full document bodies and no credentials; source keys and references only. No additional application-level encryption at rest is required beyond FileVault and Time Machine (owner decision 2026-12-15).

## Remaining questions

Resolved 2026-12-15: one item per `source_key` forever; decisions strictly append-only with current state derived from the latest decision; no text snapshot export; no additional encryption at rest beyond FileVault and Time Machine; database path `~/Library/Application Support/ai-inbox/inbox.sqlite` with `AI_INBOX_DB` override; config path `~/Library/Application Support/ai-inbox/config.toml` with `AI_INBOX_CONFIG` override; separate `0600` Home Assistant token file; doctor output defined above; projection state in `projections` per ADR-0005; these ADRs live in the `ai-inbox` repository. Resolved 2026-12-16: the direct iCloud CalDAV adapter reads the app-specific password from a separate `0600` `caldav-password` file (`AI_INBOX_CALDAV_PASSWORD_FILE`); the Home Assistant token file is optional (ADR-0007).

- Should clarification fields live only on the mutable item, or also be snapshotted on each decision for stricter audit? The sketch keeps them on the item and records the human confirmation in the decision.
