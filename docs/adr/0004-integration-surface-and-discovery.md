# ADR-0004: Integration surface and agent discovery

- **Status:** Accepted (2026-12-15; owner decisions: global skill, CLI with JSON as the first interface, MCP adapter later, first-class read-only `review` command, sync point only on the Mac, other workspaces call the CLI, only humans triage while AI may suggest, name `ai-inbox`, ADRs move to the `ai-inbox` repository; GTD-inspired review view and clarification fields included)
- **Date:** 2026-12-14
- **Deciders:** Steffen (owner)
- **Related:** [ADR-0001](0001-purpose-scope-and-characteristics.md), [ADR-0002](0002-implementation-language-and-runtime.md), [ADR-0003](0003-persistence-and-data-model.md), [ADR-0008](0008-reminder-bridge-and-projection-surface.md)

## Context

Agents run in many separate workspaces. Each workspace may discover reminders or follow-ups in its own letters, exchanges, statements, or notes, but the owner does not want a mega workspace and does not want each workspace to hold calendar credentials or write directly to calendars. We need a way for agents to discover the convention and a single place through which they read and write items.

The earlier discussion framed this as "skill or program". Both are needed, for different reasons: a skill is instructions and discoverability; a program is enforcement, storage, and the single writer to the calendar. The system also needs to work when another workspace does not have the same MCP configuration as this one.

The owner has decided that the code will live in a dedicated `ai-inbox` repository, that the live database will live in a separate location and will not be a public interface, and that a CLI or MCP server will be the canonical access path.

ADR-0001 accepts Getting Things Done as a narrow design influence (2026-12-15). The interface therefore needs a read-only weekly review view and optional clarification fields proposed at capture and confirmed during triage. It remains explicitly not a universal GTD tracker.

Owner decisions (2026-12-15): global skill; CLI with JSON first; MCP adapter later; sync point only on the Mac; other workspaces call the CLI; only humans triage while AI may suggest; the name is `ai-inbox`; ADRs move to the `ai-inbox` repository.

## Components and responsibilities

- **Global skill (`ai-inbox`):** tells agents in any workspace that the shared inbox exists, when to use it, the exact commands or tools, source-key and privacy rules, the event contract, decision semantics, and failure behaviour. It states that the system is a narrow GTD-inspired inbox for AI-discovered items, not a general task or project tracker. It contains no credentials and no state.
- **Sync point (program):** the only writer to the item/decision store and to the AI Inbox calendar. It validates input, enforces idempotency and state rules, manages SQLite transactions, talks directly to iCloud CalDAV (Home Assistant is optional and read-only; ADR-0007), and emits structured results and errors.
- **Shared store:** the SQLite database from ADR-0003, living in a separate application data location. It is an implementation detail, not a public interface.
- **AI Inbox calendar:** unshared iCloud calendar written by the sync point through its direct CalDAV adapter (ADR-0007); Home Assistant's CalDAV integration is optional and only for read visibility or digests. [ADR-0008](0008-reminder-bridge-and-projection-surface.md) (Proposed) replaces this staging surface with an unshared iCloud Reminders list **AI Inbox** for action-by items and reserves the calendar for confirmed events with a defined time and duration.
- **Human triage:** the human reviews items, promotes keepers into human calendars, and records decisions. The sync point must never write to shared family calendars or external feeds.
- **Code repository:** a dedicated `ai-inbox` repository holds the program, schema, migrations, tests, documentation, and ADRs. Other workspaces consume the installed sync point and the global skill; they do not open the repository.

## Options considered

| Option | Pros | Cons |
|---|---|---|
| **Skill only** | Zero infrastructure; easy to write. | No enforcement; races, duplicates, inconsistent formats, credentials risk, direct calendar writes; cannot guarantee dedupe or decision memory. Rejected as the sole mechanism. |
- **CLI (single binary)** | Works from any workspace with a shell; easy to script and test; JSON output; no daemon; language-neutral; single binary in Go or Rust; can use SQLite directly. | Agents must know the path or command; command syntax must be documented in the skill; remote or container access needs a bridge; no typed schema introspection. |
| **MCP server** | Typed tool schemas; ergonomic for agents; one server process can own the store and calendar client; structured errors; good for harnesses that support MCP, as this environment already does. | Requires MCP configuration per client or workspace; stdio versus HTTP lifecycle; not every harness supports MCP; more moving parts to test and debug; multiple server instances need shared storage. |
| **Local HTTP service or daemon** | Language-agnostic; works for remote or containerized agents; central authentication and rate control; one long-lived writer. | Adds a service to install, secure, monitor, and start at login; port, listener, and security decisions; overkill for a single-user Mac in the first version. |
| **Direct database or calendar writes** | Least code. | No invariants; duplicate events; wrong-calendar risk; credentials in every workspace; no audit. Rejected, and the owner has explicitly ruled out the database as a public interface. |
| **Shared library imported by each workspace** | Strong typing where the language matches. | Every workspace must use the same language and runtime and install dependencies; no central enforcement; conflicts with "do not open a mega workspace". Rejected as the primary interface. |

## Decision (accepted 2026-12-15)

Adopt a **shared core plus CLI plus thin MCP adapter**, with **skill and program** as complementary layers. The owner accepted these choices on 2026-12-15:

- The **global skill** is the portable contract and discovery mechanism. It tells agents to use the sync point and never to write directly to the database or any calendar.
- The **CLI with JSON output** is the first sync point interface. It works in every workspace with a shell and can be used by tests and agents (`--dry-run`, `doctor`, `validate`).
- A **thin MCP adapter** comes later. It exposes the same core operations as typed tools for harnesses that support MCP. It must call the same core and storage and enforce the same rules; it is an adapter, not a second implementation.
- A **local HTTP service** is deferred; the first version runs the sync point only on the Mac and other workspaces call the CLI.
- **The database is not an access path.** Workspaces, scripts, and agents must not open the SQLite file directly. They use the CLI or MCP server so that invariants, migrations, concurrency, and audit stay enforceable.
- **The CLI is the canonical first access path**; the MCP adapter later exposes the same core and store with identical semantics.
- **Only humans triage; AI may suggest.** The owner makes the triage decisions; agents may propose outcomes, next actions, dates, and dispositions. The owner confirms conversationally and the agent records confirmed decisions through the sync point.
- **Sync point placement:** it runs only on the Mac in the first version; other workspaces call the CLI.
- No workspace gets iCloud or Home Assistant credentials; credentials live only at the sync point.
- The code and these ADRs live in the dedicated `ai-inbox` repository.

## Interface contract (draft, to be refined)

The command and tool interface is **agent-facing**, not a chore for the owner. The owner reviews and decides conversationally with an agent; the agent runs `review`, reads sources, presents the queues, and executes `decide`/`reconcile` calls after the owner confirms each decision. The owner is not expected to type CLI commands. Human confirmation is the trust gate; the tool call is just how the agent records it.

The exact command or tool names are open; the semantics should be stable:

- **Capture contract:** a workspace that discovers a time-bound item in its own sources must add it with a stable `source_key`; it must not silently omit it or capture human-authored tasks. Capture is minimal and does not require clarification; agents may propose `outcome`, `next_action`, and `due_date`, and the human confirms them at triage.
- **`check` / `inbox_check`:** given a `source_key`, return whether the item is known and what the caller should do (`create`, `exists`, `skip`, `wait`, `recheck`). Read-only.
- **`add` / `inbox_add`:** create an item if unknown, or handle a reached recheck, and project an all-day event into `calendar.ai_inbox` when a due date is supplied. Accepts minimal capture data (source key, source, source date, title, optional category, due date, and proposed clarification fields). Idempotent by `source_key`. Returns the item, decision, and event reference. Supports `dry_run`.
- **`list` / `inbox_list`:** query items and decisions by state, due or recheck window, category, source, or `waiting_on`, including undated waiting items and someday/maybe. Read-only.
- **`review` / `inbox_review`:** first-class read-only weekly review command that returns the queues: untriaged (`created`), due and overdue, waiting-for (including due/overdue rechecks), tickler due, someday/maybe (`deferred` with no recheck), and orphaned projections, with aging counts.
- **`decide` / `inbox_decide`:** append a decision (`promoted`, `dismissed`, `deferred`, `waiting`, `done`) with reason, actor, optional `recheck_after`, and optional clarification fields (`outcome`, `next_action`, `waiting_on`) for the item. Does not move events into human calendars.
- **`reconcile` / `inbox_reconcile`:** compare projected events in the AI Inbox with stored state; detect missing, duplicate, or orphaned events and report or repair according to policy. Needed because database and calendar writes are not one transaction.
- **`validate` / `doctor`:** check schema version, database integrity, configuration, and connectivity; support dry-run checks.

The event contract is documented in [operations documentation](../operations.md): title `[AI][Category] Action – Source`, all-day on the action-by date with an exclusive end date, description with source, date, deadline, action, and provenance, no attendees, invitations, or recurrence rules, no sensitive identifiers in titles, and privacy-minimized descriptions. When confirmed clarification fields exist, the description includes the outcome and next action; AI proposals remain marked as unverified until triage.

## Write ordering and failure handling

Creating an item in SQLite and creating an event in the calendar is a two-system write and cannot be atomic. The design must pick a safe ordering and a reconciliation strategy:

- Use an explicit projection status or outbox: for example, the item and decision exist with `projection_state = pending`, then the event is created, then the event UID is stored and the item is marked projected. Alternatively, use a deterministic pre-check and reconcile step that finds an existing matching event before creating.
- On retry after a crash, never create a second event for the same source key; search and reconcile first.
- If iCloud CalDAV is unavailable, `add` should either queue a pending projection or fail clearly without creating a half-item. The chosen policy must be documented and tested.
- `reconcile` must be safe to run repeatedly.

## Discovery and installation

- Develop and release the sync point from the dedicated `ai-inbox` repository. Keep the CLI and MCP server as the canonical installed interfaces; the database path and credentials are configuration of the sync point, not of consumer workspaces.
- Install the sync point once on the owner's Mac and make it callable from every workspace. Keep a stable absolute path or PATH entry and a version command.
- Install the global skill via `npx skills add https://github.com/suhlig/ai-inbox --skill ai-inbox -g` (source in `skills/ai-inbox/SKILL.md`, installed to `~/.agents/skills/ai-inbox/SKILL.md` or the equivalent shared skill location). It should state the current status (not live until the iCloud AI Inbox calendar and CalDAV credentials are configured), the command or tool names, and point to the ADRs and contract in the `ai-inbox` repository.
- Do not copy the full contract into every workspace; one global skill plus the sync point's own help and doctor commands is enough. If a harness does not load global skills, add a one-line pointer in that workspace's `AGENTS.md` to the skill, not a second copy.
- Configuration for the iCloud CalDAV URL, username, and calendar name, the separate app-specific password file, the database path, and the optional Home Assistant URL, entity ID, and token lives in one restricted config (Keychain, 0600 file, or environment), owned by the sync point; workspaces never see the secrets.
- For remote or containerized workspaces: deferred. The first version runs the sync point only on the Mac and other workspaces call the CLI. Do not copy the database or credentials into each workspace.

## Security and privacy

- Only the sync point talks to iCloud CalDAV (and, if configured, Home Assistant) and to the SQLite database; workspaces call the sync point.
- The sync point refuses to write to any calendar except the configured AI Inbox, and only the user-owned AI Inbox; never shared family calendars or external feeds.
- The global skill contains no secrets and no personal data.
- Logs and errors include source keys and IDs, not document bodies or account numbers; tokens are never printed.
- The human triage remains the trust gate; AI cannot promote into family calendars.
- The database is a private implementation detail; direct access is neither a supported interface nor a supported integration path.

## Remaining questions

Resolved 2026-12-15: global skill; CLI with JSON first; MCP adapter later; first-class read-only `review` command; sync point only on the Mac; other workspaces call the CLI; only humans triage while AI may suggest; the owner moves promoted events into human calendars and the agent records `promoted`; the name is `ai-inbox` and the ADRs move to the `ai-inbox` repository.

- Resolved in direction (2026-12-18): undated items stay in the store until dated; action-by items project into Apple Reminders through the narrow bridge proposed in [ADR-0008](0008-reminder-bridge-and-projection-surface.md), while the calendar is reserved for confirmed time-bound events.

## Consequences

- Other workspaces need only the skill and access to the sync point; they never open the code repository, the database, or any calendar directly.
- The sync point is a piece of real software with an API, tests, migrations, and reconciliation, not an ad-hoc script.
- A CLI is the most portable first interface; an MCP adapter can be added without changing the core contract.
- The skill must be kept in sync with the actual interface; the version and doctor commands should make mismatches visible.
- The database is an internal implementation detail; changing its location or schema is a sync-point concern, not an interface break for consumer workspaces, provided the CLI or MCP contract remains stable.
- The review view and GTD vocabulary are part of the interface contract but stay scoped to AI-discovered items; the sync point remains not a general task tracker.
