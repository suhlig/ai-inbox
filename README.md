# AI Inbox

AI Inbox is a small, local macOS sync point for AI-discovered reminders and follow-ups. Agents in separate workspaces report time-bound findings through the `ai-inbox` CLI; the sync point stores them in SQLite, projects open items into an unshared iCloud Reminders list **AI Inbox**, and remembers triage decisions so later scans do not recreate items.

The core principle is **AI proposes, human promotes.** The AI Inbox Reminders list is a staging area, not a second trusted calendar.

## How it works

1. A workspace discovers an item, computes a stable `source_key`, and calls the `ai-inbox` CLI with JSON output.
2. The sync point validates the item, stores it and its append-only decisions in SQLite, and immediately projects open items into the unshared iCloud Reminders list **AI Inbox** through a Swift EventKit helper. Undated waiting and someday items appear there without a due date.
3. The owner reviews conversationally with an agent during the weekly GTD-style review. The agent runs the review, verifies sources, suggests clarifications, and records the owner's confirmed decisions.
4. The owner promotes a keeper by moving the reminder to a human Reminders list or creating a confirmed event in `Familie`, `Privat`, or `Arbeit` in Calendar. The agent records `promoted` and never writes to human lists or calendars.
5. Decision memory lives in the store, not the Reminders list; dismissed, deferred, and promoted items are not recreated on later scans.

```mermaid
flowchart LR
    Agents[Workspaces / agents] -->|CLI JSON| Sync[ai-inbox sync point · Rust · SQLite]
    Sync -->|EventKit| Inbox[iCloud Reminders · AI Inbox]
    Inbox --> Owner[Owner · weekly review]
    Owner -->|promotes keepers| Trusted[Familie / Privat / Arbeit]
```

## Scope

AI Inbox is not a task manager, project planner, or universal GTD tracker. GTD is a narrow influence: capture, clarify, organize, and reflect for AI-discovered items only. No human-authored tasks, no project/horizon hierarchy, no context/energy/priority taxonomy, no completion tracking after promotion.

- **AI writes only to the AI Inbox Reminders list.** Human Reminders lists, human calendars, and external iCal feeds are never AI-written.
- **Owner-private inbox.** The AI Inbox list is unshared and the store is private to the owner.
- **One inbox, categories in titles.** No per-topic AI lists.

## Implementation snapshot

| Area | Choice |
|---|---|
| Language / runtime | Rust; macOS only for the first version |
| Store | SQLite in WAL mode; separate application data directory; one item per `source_key` forever; append-only decisions; no direct database access |
| Interface | Global `ai-inbox` skill plus CLI with JSON output first; thin MCP adapter later; sync point only on the Mac; other workspaces call the CLI |
| Projection | Unshared iCloud Reminders list **AI Inbox**, written only by the sync point via an embedded Swift EventKit helper; all-day due dates, durable source links in the URL field and body, default Reminders notifications (ADR-0008) |
| Legacy calendar | The old **AI Inbox** calendar is migrated by `ai-inbox migrate` and retired after it is clean; direct iCloud CalDAV (ADR-0007) is retained only for that migration window |
| Backup | Local `VACUUM INTO` snapshots via `ai-inbox backup` (verified, explicit-target restore) plus Time Machine; no application-level encryption or S3 upload |
| Review | Weekly GTD-style review; owner decides, agent records confirmed decisions |

## Implementation

The sync point is the Rust binary built from this repository:

- `cargo build --release` produces `target/release/ai-inbox` (the build embeds the Swift EventKit helper); `cargo test` runs unit tests and CLI integration tests with temporary databases and a fake reminders helper, without calendars or network.
- All commands emit JSON on stdout; failures emit `{"ok":false,"error":"..."}` on stderr and exit non-zero. Commands: `doctor` (alias `validate`), `check`, `add`, `set-sources`, `list`, `review`, `decide`, `reconcile`, `migrate`, `backup`, `verify-backup`, `restore`, `version`.
- Core modules: `model.rs` (domain, state semantics, reminder contract), `db.rs` and `store.rs` (SQLite schema/migrations, append-only decisions, projections), `projection.rs` (store-first projection and read-only reconcile), `reminders.rs` and `swift/AIInboxReminders.swift` (EventKit Reminders adapter), `calendar.rs` (legacy CalDAV adapter for migration), `backup.rs` (local snapshot/restore), `doctor.rs`, and `cli.rs`.
- Configuration lives in `~/Library/Application Support/ai-inbox/config.toml` with `reminders_list_name` (default `AI Inbox`). Legacy `caldav_*` settings and the separate `caldav-password` file (`0600`) are used only during calendar migration and retirement. See `config.example.toml` and the [operations documentation](docs/operations.md).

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

ADR-0008 is implemented (2026-12-18): the sync point uses a Swift EventKit helper to project open items into the unshared iCloud Reminders list **AI Inbox**, keeps real past due dates as all-day due dates, stores durable `source_urls` (the first in the reminder URL field and all as `Quelle-Link:` lines in the body), and projects undated waiting/someday items without a due date. `ai-inbox migrate` moves existing open items from the legacy AI Inbox calendar to Reminders and removes migrated calendar events; the legacy calendar can be deleted once `reconcile` is clean. Schema version is 3 (adds `items.source_urls` as a JSON array and replaces `items.source_url`).

Setup and the first Reminders access prompt remain owner-gated by the [setup checklist](docs/operations.md#setup-checklist); until the Reminders list is reachable, items are stored with an explicit pending projection.

ADR-0010 (proposed, deferred by the owner on 2027-01-01) would replace the embedded Swift EventKit bridge with `remctl` and put only http(s) links in the reminder URL field. Until it is accepted, the EventKit helper stays in force and nothing in the code changes.

## Documentation

- [Architecture decision records](docs/adr/README.md)
- [Review runbook, setup, and what to expect](docs/operations.md)
