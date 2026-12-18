# ADR-0009: Reminders lists as GTD projects

- **Status:** Proposed (2026-12-18; open for discussion)
- **Date:** 2026-12-18
- **Deciders:** Steffen (owner)
- **Related:** [ADR-0001](0001-purpose-scope-and-characteristics.md), [ADR-0003](0003-persistence-and-data-model.md), [ADR-0005](0005-projection-and-outbox.md), [ADR-0008](0008-reminder-bridge-and-projection-surface.md)

## Context

The AI Inbox was deliberately scoped as a staging area, not a task manager: one source-keyed item, one decision, a terminal `promoted` handoff, and no projects, no post-promotion tracking. The owner now sees the inbox alone as insufficient and wants to manage the lifecycle of issues extracted from documents, emails, and conversations with an AI agent as the front-end, with tracking in this project and reminders and calendar entries in Apple's apps. Apple's apps remain the only notification surface; no second notification system is wanted.

The current model conflates two things: the captured commitment (an `item`, one per `source_key` forever) and the executable step (the free-text `next_action` field). GTD needs one outcome with several concrete actions, cross-project state queues (waiting-for, someday/maybe), and a way to engage with the work. It also needs confirmed work to stay tracked: today a `promoted` item is terminal for the inbox, and the store stops tracking it.

A Reminders list is the natural Apple-native container the owner already lives in. This ADR proposes using a Reminders list as the visible container for a GTD project, while the store remains the system of record for provenance, structure, and decision history. It does not settle the full work model, and it deliberately stays behind a confirmation gate: AI proposes, the owner confirms.

## Requirements

- One outcome (project) can own multiple concrete actions; an action can be completed, deferred, delegated, or dropped independently.
- Project grouping is visible in Apple Reminders on iPhone and Mac without the owner opening the CLI.
- The owner can co-edit managed lists: complete, add, reschedule, or move reminders, and the store reads those edits back as first-class human input.
- No AI writes to the owner's own lists or calendars; ownership is per list and explicit, not inferred from names.
- A list has exactly one meaning. A list is either a project or a global state queue, never both, and never a context or an area.
- Source provenance, idempotency, and append-only decision history remain intact; `source_key` remains the capture identity, not the action identity.
- Confirmation still gates AI writes into active surfaces. Removing a staging boundary entirely is not proposed.
- The projection remains store-first, retry-safe, marker-based, and read-only reconcilable as in ADR-0005 and ADR-0008.
- EventKit capabilities and limits are verified on the owner's Mac before implementation, not assumed.

## Options considered

| Option | Pros | Cons |
|---|---|---|
| **Projects live only in the store; Reminders lists are only for states (status quo extended)** | Smallest change; no list sprawl; no new list lifecycle. | Projects are not visible as containers in Apple's apps; per-project glance and per-project co-editing are lost; the owner cannot work a project in Reminders. |
| **Lists are global state queues; project only appears in the reminder title or notes** | Fixed small set of lists; no lifecycle per project. | A project is not a container; adding, moving, or splitting an action requires editing titles; human navigation by project is poor. |
| **One list per project, all states inside the list** | Project fully self-contained in Apple's apps. | Waiting-for and someday are not visible across projects; EventKit does not reliably expose tags or sections, so states degrade into title prefixes or disappear; empty project timeline is hidden. |
| **One list per area, projects as title prefixes** | Fewer lists. | No project container and no clear list meaning; combines the worst of the previous two. |
| **Hybrid: one list per active project for next actions, plus a small fixed set of managed system lists (`AI Inbox`, `Next Actions`, `Waiting For`, `Someday / Maybe`)** | Projects are visible containers in Apple's apps; cross-project state queues stay visible; list membership maps unambiguously to project or state; natural co-editing and Siri capture; works with a registry-driven permission model. | Sidebar sprawl; list lifecycle (create, rename, archive) needs rules; EventKit constraints on ordering, nesting, and list creation need verification. Recommended. |

## Proposal

### Single meaning per list

A managed list is either a project list or a system state list. Project lists hold only next actions — the things the owner could do now. Waiting-for, someday/maybe, and unconfirmed items live in system lists, with the project name in the reminder title (for example `[Steuer] Warten auf Bescheid`) while the store keeps the real link. A project with no next action shows an empty list; that emptiness is a useful review signal, and the store's review reports "project without next action". Single-action projects do not get their own list; their action stays in `Next Actions` and the project exists only in the store. Coverage thresholds, and whether `Next Actions` and `Someday / Maybe` are real lists or store-only, are open owner questions.

### Confirmation gate and ownership tiers

There are three tiers, tracked in the store, never inferred from a name pattern:

- **AI Inbox** (exists): staging list for unconfirmed items. The agent may create, update, and remove here.
- **Managed lists**: project lists and the fixed system lists. Created by the agent or explicitly designated by the owner, unshared, registered in the store, and co-edited: both the agent and the owner may add, complete, reschedule, and move items. The agent writes only to lists in the registry.
- **Owner lists and calendars**: never written. Moving a reminder into one is a handoff: the store records it and stops projecting that action.

Work still enters through a source-keyed captured item. An action or project becomes eligible for managed active lists only after the owner confirms it (set `confirmed_at`). Unconfirmed actions remain only in `AI Inbox`. The existing `promoted` decision keeps its meaning — handed off to the owner's own tools — and is not reused for sign-off; the proposal does not make confirmation a new terminal state, because confirmed work stays tracked.

### Work model sketch (names and fields are open for discussion)

The captured `item` stays the provenance anchor. Projects and actions reference it; they are not keyed by `source_key`.

```sql
CREATE TABLE projects (
    id           INTEGER PRIMARY KEY,
    outcome      TEXT NOT NULL,
    status       TEXT NOT NULL CHECK (status IN ('active','paused','done','dropped')),
    area         TEXT,
    list_id      TEXT,                 -- EventKit calendarIdentifier of the managed project list
    created_at   TEXT NOT NULL,
    updated_at   TEXT NOT NULL
);

CREATE TABLE actions (
    id            INTEGER PRIMARY KEY,
    project_id    INTEGER REFERENCES projects(id),   -- NULL for single-action work
    item_id       INTEGER REFERENCES items(id),      -- optional provenance link
    title         TEXT NOT NULL,
    state         TEXT NOT NULL CHECK (state IN ('next','waiting','scheduled','someday','done','dropped')),
    context       TEXT,
    due_date      TEXT,
    defer_until   TEXT,
    waiting_on    TEXT,
    confirmed_at  TEXT,                              -- NULL until the owner confirms
    created_at    TEXT NOT NULL,
    updated_at    TEXT NOT NULL
);

CREATE TABLE managed_lists (
    list_id      TEXT PRIMARY KEY,                   -- EventKit calendarIdentifier
    title        TEXT NOT NULL,
    kind         TEXT NOT NULL CHECK (kind IN ('inbox','project','next','waiting','someday')),
    project_id   INTEGER REFERENCES projects(id),
    origin       TEXT NOT NULL CHECK (origin IN ('ai','owner')),
    status       TEXT NOT NULL CHECK (status IN ('active','missing','archived')),
    updated_at   TEXT NOT NULL
);
```

`projections` generalizes from `item_id` to an entity reference (item, action, or project-list) with the same desired/observed state, marker, hash, and lease semantics. Reminder markers derive from action identity rather than `source_key`; `Quelle-ID` stays for item provenance. Observed human edits are recorded as append-only decisions with `actor = human`.

### Co-editing and read-back rules

EventKit has no change feed, so read-back is a `sync` pass that diffs registered lists against the last projected snapshot. It runs at agent session start and during the weekly review; an optional LaunchAgent can poll.

- **Completion in a managed list** → observed `done` with `actor = human`; un-completing reopens the action.
- **Deletion of a reminder** → not completion; flag it for the review ("done, dropped, or moved?") and never silently record a decision.
- **Title or due-date edit** → adopted if the store has not changed since the last projection; if both sides changed, report a conflict to the owner and never overwrite silently.
- **Move between managed lists** → project or state reassignment; the list membership is the interpretation.
- **Move to an owner list** → handoff; stop projecting that action.
- **Owner-added reminder in a managed project list** → captured as human input with a key such as `human:reminders:<id>` (open question: whether this is in scope; it intentionally relaxes "AI-discovered only").
- **List renamed by the owner** → follow the identifier; offer to update the registry title.
- **List deleted by the owner** → mark the registry entry `missing`, surface it in review, and never recreate automatically.
- **Unknown or unregistered lists** → ignored; never touched, never scanned beyond what is already permitted.
- **Archive** → completed or dropped projects do not delete their list automatically; deletion removes reminders on every device and needs owner confirmation, while the store keeps the history.

### EventKit constraints to verify first

The current helper lists and edits reminders in one named list and has no list lifecycle operations. Before implementation, run small experiments on the owner's Mac:

- Can the iCloud Reminders source create, rename, and remove lists through EventKit (`allowsContentModifications`), and do changes appear on iPhone?
- How is a reminder moved between lists — by setting its calendar, or by creating in the destination and removing the source?
- Are list identifiers (`calendarIdentifier`) stable across rename, iCloud sync, and device edits?
- Are sections, tags, subtasks, and manual sort order exposed or writable at all? If not, they stay store-only and are not part of the projection.
- What happens when the same list title exists on two sources, and how should lookup prefer the registered identifier?

## Open owner questions

- Is a Reminders list per active project actually wanted after seeing the list count? Is there a cap or a candidate threshold?
- Should `Next Actions` and `Someday / Maybe` be real managed lists, or should only project lists and `Waiting For` be projected?
- Should the owner be able to designate an existing Reminders list as a managed project list, or should managed lists always be agent-created?
- Should reminders the owner adds directly to a managed project list be captured and tracked, or only observed for completion?
- How should completed project lists be archived: emptied, renamed, removed with confirmation, or left untouched?
- Is the confirmation gate per action or per project, and can confirming a project confirm its initial next action?
- Does accepting this ADR amend the narrow GTD scope guard in ADR-0001 (no project hierarchy, no post-promotion completion tracking) and the Reminders boundary in ADR-0008 ("never other lists")? This ADR assumes yes for both, limited to registered managed lists.

## Consequences

- If accepted, this ADR amends ADR-0001's scope guard and supersedes ADR-0003's "no GTD projects, contexts, or human task capture" for confirmed work, and ADR-0008's single-list boundary becomes "the configured AI Inbox plus registered managed lists".
- Schema v4 adds `projects`, `actions`, and the managed list registry, and generalizes `projections`; existing items and `AI Inbox` projections remain valid, and `next_action` migrates into an initial action.
- The Swift EventKit helper gains list discovery, create/rename/archive, cross-list reads, completion/modification read-back, and reminder movement between managed lists; `sync` is a new command and part of review.
- The CLI and skill gain project/action commands and new review queues: projects without next actions, stale waiting-for, missing managed lists, unregistered/manage-list drift, human-added reminders, and conflicts.
- Two-way co-editing means conflict handling, polling latency, and human deletion are part of the design; non-auto-recreation and no-silent-clobber are invariants.
- Sidebar sprawl and list naming are real user-facing costs; project names appear on lock screens and widgets, so the existing privacy rule (no IBANs, account numbers, or amounts) extends to list titles.
- This ADR does not change the calendar rule: Calendar remains for confirmed events with a defined time and duration (ADR-0008).
- No implementation begins until the owner accepts, amends, or rejects this ADR and the EventKit experiments above have results.
