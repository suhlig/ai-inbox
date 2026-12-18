# ADR-0001: Purpose, scope, and system characteristics

- **Status:** Accepted (2026-12-15; owner decisions: GTD accepted as a narrow major influence, inbox private to the owner, immediate calendar projection, no legal or retention constraints, decision history kept forever, undated waiting items are first-class)
- **Date:** 2026-12-14
- **Deciders:** Steffen (owner), next implementation agent
- **Related:** [README](../../README.md), [ADR-0002](0002-implementation-language-and-runtime.md), [ADR-0003](0003-persistence-and-data-model.md), [ADR-0004](0004-integration-surface-and-discovery.md), [ADR-0006](0006-original-proposal-context.md), [ADR-0008](0008-reminder-bridge-and-projection-surface.md)

## Context

Several separate workspaces produce time-bound findings: bank letters, invoices, insurance and authority correspondence, exchanges, family matters, and personal follow-ups. The owner does not want to merge those workspaces into one mega workspace. They do want one shared place where discovered reminders and follow-ups are staged, deduplicated, and remembered until a human decides what to do.

The owner's iPhone and Mac (iCloud Calendar, including shared family calendars and read-only external iCal feeds) are the single trusted calendar view. AI-discovered items must not be injected directly into shared family calendars. The AI proposes; the human promotes.

The original proposal (recorded in [ADR-0006](0006-original-proposal-context.md)) sketched an iCloud "AI Inbox" calendar bridged through Home Assistant (CalDAV) plus a decision ledger and a weekly triage. It also made provisional implementation choices (YAML ledger, Python-flavoured tooling) that are now being revisited. This ADR records the problem, boundaries, and system characteristics before language, persistence, and integration choices are accepted.

The owner has accepted Getting Things Done (GTD) as a major design influence (2026-12-15). The influence is deliberately narrow: GTD supplies vocabulary and the capture-clarify-organize-reflect loop for AI-discovered items; it is not a mandate to build a universal GTD tracker.

## Problem statement

We need a durable, shared, multi-workspace-capable system for AI-discovered reminders and follow-ups with the following behaviour:

- Any workspace can contribute an item using a stable source identity without exposing or merging the workspace's source documents.
- The system remembers that an item was already triaged, including "nothing to do" and "deferred" decisions, so a later scan does not resurrect it.
- A dated item can be projected into the AI Inbox calendar on iCloud so it appears in the owner's trusted view.
- A human can review items, promote the keepers into human calendars, defer or dismiss the rest, and keep the system lean.
- The system keeps working when agents run in different workspaces, when the calendar is temporarily unavailable, or when an agent is interrupted between database and calendar writes.
- Sensitive details remain in source workspaces; the inbox stores only the minimum needed to recognise, schedule, and justify an item.

## Goals

- One logical inbox for reminders and follow-ups across workspaces.
- No mega workspace: workspaces integrate through a shared contract and sync point, not by opening one another's files.
- Idempotent, source-keyed item creation and decision memory.
- Human authority over the trusted calendar; no AI writes to shared family calendars or external feeds.
- Durable state with audit history, concurrency safety, and backup/restore.
- Low operational burden on the owner's Mac (and optional Home Assistant installation).
- Discoverable by any agent (for example through a global skill) and enforceable by one program.
- Testable domain logic independent of iCloud and Home Assistant.
- Minimal privacy leakage; no credentials in workspaces, prompts, logs, or the repository.

## Non-goals

- Replacing iCloud Calendar, Apple Reminders, or Home Assistant as the user-facing tools.
- Becoming a document management system or a place to store all letters, mails, or exchanges.
- A full task manager, project planner, team collaboration tool, or universal GTD tracker: no human task capture, project/horizon hierarchy, GTD context/energy/priority taxonomies, or post-promotion completion tracking.
- Automatic promotion of AI items into shared family calendars.
- Writing to external iCal feeds or calendars the owner does not own.
- Multi-tenant or multi-family access in the first version.
- Solving calendar reminders/alarms beyond what iCloud or Home Assistant can display; per-event alarms are a separate integration concern.
- Replacing the existing finance analysis scripts or their language.

## Characterization

The system is a small, durable **sync point** for AI-discovered reminders and follow-ups, surrounded by a **human-facing staging calendar**. It is not a calendar sync engine and not a general task manager. Its core is a source-keyed item store with an append-only decision history; a dated subset is projected into the AI Inbox calendar on iCloud, and a human triages and promotes items into the real calendars. In GTD terms, the system covers **capture, clarify, organize, and reflect** for AI-discovered items; **engage** happens in the human calendars, which remain the system of record for commitments.

The system boundaries are:

- **Other workspaces** discover items in their own sources and call the sync point through a shared contract; they do not open this repository, hold calendar credentials, or write directly to calendars or the store.
- **The sync point** validates input, enforces idempotency and state rules, owns the persistent store, and is the only writer to the AI Inbox calendar.
- **The AI Inbox calendar** is the staging area on iCloud, visible to the human on iPhone and Mac, with a distinct name and colour.
- **Human triage** is the trust gate: the human verifies sources, records decisions, and moves keepers into Familie, Privat, Arbeit, or another human calendar.
- **External feeds** remain read-only subscriptions in iCloud and are never a write target.

## GTD influence, vocabulary, and scope boundary

Getting Things Done is a major design influence for how AI-discovered items are captured, clarified, reviewed, and handed off. It is not a mandate to become a GTD application. The system implements a narrow part of the GTD loop for items discovered by agents; the owner's own tasks, projects, and daily action lists stay in the owner's trusted tools.

| GTD concept | Representation in this system |
|---|---|
| **Capture / inbox** | An item with a `created` decision and a stable `source_key`; it may be projected into the AI Inbox calendar, but only as a staging item. `created` means captured and not yet clarified. |
| **Clarify** | Human triage verifies the source and confirms the outcome and next physical action. Optional `outcome`, `next_action`, and `waiting_on` fields record the clarification; AI proposals are not commitments until the human confirms them. |
| **Organize: trusted calendar or next action** | `promoted` means the item was handed off to a human calendar or trusted list. It is terminal for the AI Inbox; the human calendar owns the action from then on. |
| **Organize: waiting for** | `waiting`, optionally with `waiting_on` and a follow-up date in `recheck_after`. Undated waiting items are first-class and are listed by the sync point during review. |
| **Organize: tickler** | `deferred` with a `recheck_after` date; it resurfaces on that date. |
| **Organize: someday/maybe** | `deferred` without a `recheck_after` date; it is surfaced in the weekly review, not projected as a dated calendar event. |
| **Organize: trash/reference** | `dismissed`; the reason records whether it was noise or reference material. |
| **Done** | `done` means completed during triage (including the GTD two-minute rule); completion of a promoted action is tracked in the human calendar, not here. |
| **Reflect** | A recurring AI Inbox weekly review: clear untriaged items, review due and overdue items, waiting-for, tickler-due, someday/maybe, and reconcile orphaned projections. |
| **Engage** | The human calendars and the owner's own review practice; outside this system. |

Scope guard: the system never captures human-authored tasks, never models GTD projects or horizons, never adds context/energy/priority taxonomies, and never tracks promoted items to completion. A partial tracker is trusted only within its declared scope: the AI Inbox is trusted for AI-discovered items until triage, and the human calendar is trusted afterwards.

## Glossary

- **Capture:** record a discovered item with its source identity without forcing a full clarification.
- **Clarify:** human triage that answers “what is the outcome and what is the next physical action?”
- **Next action:** the next concrete physical step for an item.
- **Outcome:** what “done” looks like for an item.
- **Waiting for:** an item waiting on another person or entity; optionally records `waiting_on`.
- **Tickler:** a deferred item with a date on which it should resurface (`recheck_after`).
- **Someday/maybe:** a deferred item without a resurface date, reviewed during the weekly review.
- **Trusted system:** the owner's iCloud calendars and personal lists; the AI Inbox is trusted only for items awaiting triage.

## System characteristics and invariants

- **One writer per concern:** the sync point is the only writer to its persistent store and to the AI Inbox calendar; workspaces never edit the store or calendar directly.
- **Stable source identity:** every item is keyed by a stable source identifier, not by its title or date; a revised or new document gets a new source identity.
- **Idempotency:** adding the same source twice must yield the same item, never a duplicate calendar event.
- **Decision memory:** deleting or moving a calendar event is not a decision; the decision history lives in the system's own store and survives event deletion.
- **Human authority:** only a human triage promotes an item into a human calendar; AI may create in the AI Inbox and record decisions, but not alter shared calendars.
- **Owner-private inbox:** the AI Inbox calendar is unshared and the store is private to the owner; family members do not see or contribute in the first version.
- **Immediate projection:** a dated item is projected into the AI Inbox calendar on add, not batched until triage.
- **Capture is not clarification:** `created` means captured and untriaged; AI-proposed titles, dates, outcomes, and next actions are proposals until a human confirms them during triage.
- **Scoped trust and handoff:** the AI Inbox is trusted only for AI-discovered items awaiting triage; `promoted` is terminal for the inbox, and the human calendar is the system of record from then on.
- **Review surfaces open loops:** the weekly review must expose untriaged, waiting-for, tickler-due, someday/maybe, overdue, and orphaned-projection items.
- **Eventual consistency:** the store and AI Inbox calendar may be out of sync briefly (crash, network, iCloud lag); reconciliation must detect and repair without duplicating events.
- **Auditability:** every state change records who did it (`agent`, `human`, or `system`), when, why, and any recheck date; decision history is kept forever, with no legal or retention constraints.
- **Concurrency safety:** multiple workspaces may read and write at the same time; storage must use transactions and constraints, not ad-hoc file locking.
- **Privacy by default:** only action-level metadata and source references enter the system; no IBANs, account numbers, or full document bodies in titles or shared logs.
- **Portability and decoupling:** the implementation should not require every workspace to open this repository; the repository is the home of the design and possibly the code, but the runtime interface is the sync point.
- **Operability:** backups, schema migrations, health checks, and a clear failure mode are part of the product, not afterthoughts.
- **No silent fallbacks:** if the calendar or store is unavailable, the sync point fails loudly or queues safely; it never writes to another calendar as a fallback.

## Domain sketch (for discussion)

- **Item:** a discovered reminder, deadline, opportunity, or follow-up. It has a source reference, a title, an optional action-by date, an optional follow-up/recheck date, and a category. Optional clarification fields `outcome`, `next_action`, and `waiting_on` may be proposed by AI and confirmed by a human during triage.
- **Decision:** an append-only state transition for an item, using a vocabulary such as `created`, `promoted`, `dismissed`, `deferred`, `waiting`, and `done`; the exact names and transitions belong in ADR-0003 and a later state-machine ADR. `deferred` without a recheck date means someday/maybe; `promoted` is terminal for the inbox.
- **Projection:** the AI Inbox calendar event corresponding to an item. It can be absent (undated or dismissed), present, moved, or deleted.
- **Triage:** the human weekly review that verifies sources, records decisions, and promotes keepers.
- **Two workflow shapes:** dated actions (a deadline or action-by date) and waiting/follow-up items (awaiting a reply or a later recheck). Owner decision (2026-12-14): undated waiting items are first-class items in the store; they are surfaced through the sync point (CLI or MCP) and only get a calendar projection when they have a relevant date. A future Reminders bridge can be considered separately.

## Remaining questions

Owner decisions recorded 2026-12-15: the inbox is private to the owner; calendar projection is immediate on add; there are no legal or retention constraints; decision history is kept forever. Completion of promoted items remains outside this system (see scope guard).

- Resolved in direction (2026-12-18): the owner prefers reminders with due dates for action-by items and calendar entries only for confirmed events with a defined time and duration. [ADR-0008](0008-reminder-bridge-and-projection-surface.md) (Proposed) records the Reminders bridge and projection surface; undated items remain store-only until dated.

## Consequences

- The system is more than a calendar hack: it needs its own durable store, schema, migrations, and backup.
- A single sync point adds a component to operate, but removes credentials and write logic from every workspace.
- The skill plus program split is necessary: the skill makes the convention discoverable; the program enforces invariants.
- The ADRs are accepted (2026-12-15); implementation may begin in this repository. The existing YAML ledger is superseded by ADR-0003, and the earlier Python prototype was removed.
- The calendar adapter is recorded in ADR-0007; the Reminders bridge and projection surface are proposed in ADR-0008; further ADRs may follow for state-machine details, backup/restore drills, and encryption.
- GTD is a vocabulary and workflow influence, not an architecture or feature mandate; the non-goals and narrow scope remain in force.
