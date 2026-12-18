# AI Inbox

AI Inbox is a small, local macOS sync point for AI-discovered reminders and follow-ups. Agents in separate workspaces report time-bound findings through the `ai-inbox` CLI; the sync point stores them in SQLite, projects dated items into a dedicated iCloud **AI Inbox** calendar, and remembers triage decisions so later scans do not recreate items.

The core principle is **AI proposes, human promotes.** The AI Inbox is a staging area, not a second trusted calendar.

**Projection surface direction (proposed in [ADR-0008](docs/adr/0008-reminder-bridge-and-projection-surface.md)):** action-by items should become reminders with due dates in an unshared iCloud Reminders list **AI Inbox**, while the calendar is reserved for confirmed events with a defined time and duration. The current implementation still projects to the AI Inbox calendar until the Reminders bridge is built.

## How it works

1. A workspace discovers an item, computes a stable `source_key`, and calls the `ai-inbox` CLI with JSON output.
2. The sync point validates the item, stores it and its append-only decisions in SQLite, and immediately projects dated items into the unshared iCloud AI Inbox calendar.
3. The owner reviews conversationally with an agent during the weekly GTD-style review. The agent runs the review, verifies sources, suggests clarifications, and records the owner's confirmed decisions.
4. The owner moves promoted events from AI Inbox into `Familie`, `Privat`, or `Arbeit` in Calendar. The agent records `promoted` and never writes to human calendars.
5. Decision memory lives in the store, not the calendar; dismissed, deferred, and promoted items are not recreated on later scans.

```mermaid
flowchart LR
    Agents[Workspaces / agents] -->|CLI JSON| Sync[ai-inbox sync point · Rust · SQLite]
    Sync -->|project| Inbox[iCloud · AI Inbox]
    Inbox --> Calendar[iPhone / Mac Calendar]
    Owner[Owner] -->|weekly review| Agents
    Owner -->|promotes keepers| Trusted[Familie / Privat / Arbeit]
```

## Scope

AI Inbox is not a task manager, project planner, or universal GTD tracker. GTD is a narrow influence: capture, clarify, organize, and reflect for AI-discovered items only. No human-authored tasks, no project/horizon hierarchy, no context/energy/priority taxonomy, no completion tracking after promotion.

- **AI writes only to the AI Inbox calendar.** External iCal feeds stay read-only; human calendars are never AI-written.
- **Owner-private inbox.** The AI Inbox calendar is unshared and the store is private to the owner.
- **One inbox, categories in titles.** No per-topic AI calendars.

## Implementation snapshot

| Area | Choice |
|---|---|
| Language / runtime | Rust; macOS only for the first version |
| Store | SQLite in WAL mode; separate application data directory; one item per `source_key` forever; append-only decisions; no direct database access |
| Interface | Global `ai-inbox` skill plus CLI with JSON output first; thin MCP adapter later; sync point only on the Mac; other workspaces call the CLI |
| Calendar | Unshared iCloud **AI Inbox** calendar, written only by the sync point via direct iCloud CalDAV (ADR-0007) |
| Backup | Local `VACUUM INTO` snapshots via `ai-inbox backup` (verified, explicit-target restore) plus Time Machine; no application-level encryption or S3 upload |
| Review | Weekly GTD-style review; owner decides, agent records confirmed decisions |

## Implementation

The sync point is the Rust binary built from this repository:

- `cargo build --release` produces `target/release/ai-inbox`; `cargo test` runs unit tests and CLI integration tests with temporary databases and no calendars or network required.
- All commands emit JSON on stdout; failures emit `{"ok":false,"error":"..."}` on stderr and exit non-zero. Commands: `doctor` (alias `validate`), `check`, `add`, `list`, `review`, `decide`, `reconcile`, `backup`, `verify-backup`, `restore`, `version`.
- Core modules: `model.rs` (domain, state semantics, event contract), `db.rs` and `store.rs` (SQLite schema/migrations, append-only decisions, projections), `projection.rs` (store-first projection and read-only reconcile), `calendar.rs` (direct iCloud CalDAV adapter with discovery, REPORT, PUT, and DELETE), `backup.rs` (local snapshot/restore), `doctor.rs`, and `cli.rs`.
- Configuration lives in `~/Library/Application Support/ai-inbox/config.toml` with the iCloud app-specific password in the separate `caldav-password` file (`0600`). See `config.example.toml` and the [operations documentation](docs/operations.md).

## Installing

Build and install the CLI once on the Mac:

```sh
cargo install --path . --locked
ai-inbox doctor
```

Install the global skill for agents in every workspace:

```sh
npx skills add https://github.com/suhlig/ai-inbox --skill ai-inbox -g
```

The skill source lives in `skills/ai-inbox/SKILL.md`, using the same `skills/<name>/SKILL.md` layout as Moli, so `npx skills` discovers it directly. The skill carries no credentials and no state.

## Status

Initial implementation exists (2026-12-16): Rust CLI, SQLite store, direct iCloud CalDAV projection adapter, review/reconcile, local backup/restore, and the global `ai-inbox` skill source in `skills/ai-inbox/SKILL.md`. Calendar setup remains owner-gated by the [setup checklist](docs/operations.md#setup-checklist); until iCloud CalDAV is configured, dated items are stored with an explicit pending projection.

ADR-0008 (Proposed, 2026-12-18) records the owner's direction to project action-by items as reminders with due dates into an unshared iCloud Reminders list **AI Inbox** and to reserve the calendar for confirmed events with a defined time and duration. Until that bridge is implemented, the AI Inbox calendar remains the active projection surface; after migration it can be retired.

## Documentation

- [Architecture decision records](docs/adr/README.md)
- [Operations, setup, and event contract](docs/operations.md)
