# AI Inbox architecture decision records

These ADRs discuss the fundamental decisions for the shared AI Inbox: one cross-workspace place for AI-discovered reminders and follow-ups, with the owner's iPhone and Mac iCloud calendar as the trusted view. The project overview is [`README.md`](../../README.md); operational details are in [`docs/operations.md`](../operations.md); the original proposal's context and superseded choices are preserved in [ADR-0006](0006-original-proposal-context.md). The YAML ledger `ai-calendar-ledger.yaml` remains in the `finanzanalyse` repository as an interim artifact superseded by ADR-0003.

Status legend: **Proposed** means open for discussion; **Accepted** means the decision is approved; **Rejected** and **Superseded** record decisions that are no longer in force.

| ADR | Decision | Status |
|---|---|---|
| [0001](0001-purpose-scope-and-characteristics.md) | Purpose, scope, and system characteristics | Accepted (2026-12-15) — private inbox, immediate projection, no legal/retention constraints, decisions kept forever, GTD narrow influence, undated waiting items first-class |
| [0002](0002-implementation-language-and-runtime.md) | Implementation language and runtime | Accepted (2026-12-15) — Rust, macOS-only first version, CLI with JSON first, MCP adapter later |
| [0003](0003-persistence-and-data-model.md) | Persistence and data model (SQLite direction) | Accepted (2026-12-15) — SQLite WAL, one item per `source_key` forever, append-only decisions, no text snapshot export, no extra encryption at rest |
| [0004](0004-integration-surface-and-discovery.md) | Integration surface and agent discovery (skill plus sync point) | Accepted (2026-12-15) — global skill, CLI with JSON, MCP adapter later, sync point only on the Mac, other workspaces call the CLI, only humans triage (AI may suggest), first-class review view |
| [0005](0005-projection-and-outbox.md) | Projection state, write ordering, and reconciliation | Accepted (2026-12-15) — store-first projection, `projections` table, `Quelle-ID` marker, report-only reconcile, removal only after decision stored |
| [0006](0006-original-proposal-context.md) | Original proposal context and superseded choices | Historical record (2026-12-15) — current behavior is in README, operations, and ADR-0001–0005 and 0007 |
| [0007](0007-calendar-adapter-and-home-assistant-role.md) | Calendar adapter and Home Assistant role | Accepted (2026-12-16) — direct iCloud CalDAV adapter with app-specific password; amended 2026-12-18: Home Assistant support removed from the codebase |
| [0008](0008-reminder-bridge-and-projection-surface.md) | Reminders bridge and projection surface | Accepted (2026-12-18) — EventKit/Swift bridge; reminders list **AI Inbox** for all open items (undated included); durable source link in URL field; real past due dates, all-day; retire calendar after migrating open items; URL handler deferred |

## Owner decisions recorded on 2026-12-14

- **Language:** narrowed to **Rust or Go** on 2026-12-14; the final choice of **Rust** was made on 2026-12-15. ADR-0002 assesses whether libraries available only in other languages would change the choice; no decisive gap was found for the planned Home Assistant HTTP/SQLite architecture.
- **Code location:** this dedicated **`ai-inbox` repository** for the software, schema, migrations, tests, documentation, and ADRs. The project README, operations documentation, and these ADRs live here; `finanzanalyse` remains the home of the finance data and the superseded interim YAML ledger.
- **Database:** a **separate application data location**, not inside Git and **not a public interface**. Only the CLI or MCP server accesses it. The repository is the source of truth for code and schema; the database is the operational source of truth for items and decisions.
- **Undated waiting items:** **first-class items** in the store, with `due_date` allowed to be null. They are surfaced through the sync point's list/query operation and only get a calendar projection when a relevant date exists.

## Owner decisions recorded on 2026-12-15

- **GTD influence:** Getting Things Done is accepted as a major design influence, narrowly scoped to AI-discovered items. GTD supplies the capture-clarify-organize-reflect vocabulary and the weekly review; it does not turn the AI Inbox into a universal tracker. No human task capture, project/horizon hierarchy, context/energy/priority taxonomy, or post-promotion completion tracking.
- **Clarification fields:** optional `outcome`, `next_action`, and `waiting_on` on items; AI may propose them, and a human confirms them at triage. `created` means captured, not clarified.
- **State mapping:** `promoted` is terminal for the inbox and hands ownership to a human calendar or trusted list; `deferred` with a recheck date is a tickler and without one is someday/maybe; `waiting` is waiting-for; `dismissed` is trash/reference; `done` is completed during triage.
- **Review view:** add a read-only weekly review view exposing untriaged, due/overdue, waiting-for, tickler-due, someday/maybe, and orphaned-projection items.
- **Interaction:** the CLI/MCP interface is agent-facing; the owner decides conversationally and the agent runs the review and records decisions on confirmation. The owner is not expected to type CLI commands. Agents may record decisions during triage on the owner's instruction and do not decide unilaterally.
- **Promotion:** the owner moves promoted events from the AI Inbox into `Familie`, `Privat`, or `Arbeit` in Calendar.app or on the iPhone. The agent records the `promoted` decision and never writes to human calendars.
- **ADR acceptance (2026-12-15):** ADR-0001 through ADR-0005 accepted. ADR-0001: inbox private to the owner, immediate calendar projection, no legal or retention constraints, decision history kept forever. ADR-0002: Rust, macOS only for the first version, CLI with JSON first, MCP adapter later, bundled SQLite via `rusqlite`. ADR-0003: one item per `source_key` forever, decisions strictly append-only, no text snapshot export, no additional encryption at rest beyond FileVault and Time Machine. ADR-0004: global skill, CLI with JSON, MCP adapter later, sync point only on the Mac, other workspaces call the CLI, only humans triage while AI may suggest, first-class review view. ADR-0005: store-first projection, `projections` table, `Quelle-ID: <source_key>` marker, report-only `reconcile`, AI Inbox event removed only after decision safely stored. ADR-0006 preserves the original proposal context and superseded choices.
- **Storage and config (2026-12-15):** database `~/Library/Application Support/ai-inbox/inbox.sqlite` (`AI_INBOX_DB`), config `~/Library/Application Support/ai-inbox/config.toml` (`AI_INBOX_CONFIG`, `0600`), separate `0600` HA token file (optional after ADR-0007; the CalDAV password has its own `0600` file), and doctor output as defined in ADR-0003.
- **Name (2026-12-15):** the new repository, tool, CLI, and global skill are named `ai-inbox`.
- **Calendar adapter and skill packaging (2026-12-16):** ADR-0007 records the implemented direct iCloud CalDAV adapter and treats Home Assistant as optional read-only visibility; the global skill source lives in `skills/ai-inbox/SKILL.md` and installs with `npx skills add https://github.com/suhlig/ai-inbox --skill ai-inbox -g`.
- **Projection surface (2026-12-18):** the owner's direction is reminders with due dates for action-by items and calendar entries for confirmed events with a defined time and duration. ADR-0008 is accepted: project all open items (including undated waiting/someday items) into the unshared iCloud Reminders list **AI Inbox**, put a durable source link in the reminder URL field, keep real past due dates as all-day due dates with iOS/Reminders default notifications, and retire the AI Inbox calendar after migrating open items. The bridge uses a Swift EventKit helper; the custom URL handler is deferred. The bridge is implemented (2026-12-18); running `ai-inbox migrate` and retiring the legacy AI Inbox calendar remain owner steps.
- **Home Assistant removed (2026-12-18):** the owner no longer uses Home Assistant in this project. HA config fields (`ha_url`, `calendar_entity`), the `ha-token` file, the `probe_ha` connectivity check and its `doctor` output, `permissions.token`, and the HA test fixture were removed; see the ADR-0007 amendment. Mentions of HA in earlier ADRs are historical.

## How we will decide

Each ADR starts as Proposed with options and a tentative recommendation. The owner reviews and comments, then the ADR is marked Accepted, Revised, or Rejected with a date and any conditions. Implementation begins only from accepted ADRs. ADR-0001 through ADR-0005 were accepted on 2026-12-15; ADR-0006 records the original proposal history; ADR-0007 records the implemented calendar adapter and the optional Home Assistant role on 2026-12-16; ADR-0008 proposes the Reminders bridge and projection surface on 2026-12-18. The remaining follow-up detail is the clarification-field audit detail (ADR-0003). Further ADRs may follow for state-machine rules and backup and restore drills.

## Context

- The owner has multiple workspaces and does not want a mega workspace.
- The iPhone and Mac iCloud calendars remain the single trusted calendar view; shared family calendars are curated by humans; external iCal feeds remain read-only.
- AI-discovered items are staged in a separate AI Inbox surface (the calendar currently; the Reminders list proposed in ADR-0008) and promoted by a human during the weekly review (GTD-style triage).
- The sync point is the only writer to the shared store and the AI Inbox calendar; a global skill makes the convention discoverable to agents in other workspaces.
- A premature Python prototype was removed; ADR-0001 through ADR-0005 are accepted (2026-12-15), and implementation begins in the `ai-inbox` repository.
