# AI Inbox

AI Inbox is a small, local macOS sync point for AI-discovered reminders and follow-ups. Agents in separate workspaces report time-bound findings through the `ai-inbox` CLI; the sync point stores them in SQLite, projects dated items into a dedicated iCloud **AI Inbox** calendar, and remembers triage decisions so later scans do not recreate items.

The core principle is **AI proposes, human promotes.** The AI Inbox calendar is a staging area, not a second trusted calendar.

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

- **AI writes only to the AI Inbox calendar.** External iCal feeds stay read-only; HA-local calendars stay HA-local; human calendars are never AI-written.
- **Owner-private inbox.** The AI Inbox calendar is unshared and the store is private to the owner.
- **One inbox, categories in titles.** No per-topic AI calendars.

## Implementation snapshot

| Area | Choice |
|---|---|
| Language / runtime | Rust; macOS only for the first version |
| Store | SQLite in WAL mode; separate application data directory; one item per `source_key` forever; append-only decisions; no direct database access |
| Interface | Global `ai-inbox` skill plus CLI with JSON output first; thin MCP adapter later; sync point only on the Mac; other workspaces call the CLI |
| Calendar | Unshared iCloud **AI Inbox** calendar, written only by the sync point; Home Assistant/CalDAV is the current adapter assumption |
| Review | Weekly GTD-style review; owner decides, agent records confirmed decisions |

## Status

Design accepted in the ADRs (2026-12-15); implementation has not started.

## Documentation

- [Architecture decision records](docs/adr/README.md)
- [Operations, setup, and event contract](docs/operations.md)
