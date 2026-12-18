# ADR-0008: Reminders bridge and projection surface

- **Status:** Proposed (2026-12-18; owner direction: reminders with due dates for action-by items, calendar only for confirmed events with a defined time and duration)
- **Date:** 2026-12-18
- **Deciders:** Steffen (owner)
- **Related:** [ADR-0001](0001-purpose-scope-and-characteristics.md), [ADR-0003](0003-persistence-and-data-model.md), [ADR-0004](0004-integration-surface-and-discovery.md), [ADR-0005](0005-projection-and-outbox.md), [ADR-0007](0007-calendar-adapter-and-home-assistant-role.md)

## Context

ADR-0001, ADR-0005, and ADR-0007 project every dated AI-discovered item as an all-day event in the unshared iCloud **AI Inbox** calendar. That gives immediate visibility in the trusted calendar view, but it conflates two different things: an action with an action-by date, and a calendar event that occupies a block of time.

The owner observed (2026-12-18) that reminders are easy to postpone and that calendar entries should be reserved for confirmed events with a defined time and duration. Most AI-discovered items are actions or deadlines — a bank reply, an invoice, a tickler, a waiting-for follow-up — not appointments. An all-day calendar event for them clutters the day/week view and free/busy, and rescheduling means editing or moving the event rather than snoozing a reminder. ADR-0001 and ADR-0004 already left open whether undated or scheduled actions should project into Apple Reminders through a narrow bridge.

The SQLite store remains the source of truth (ADR-0003, ADR-0005). This ADR changes only the projection surface and its adapter; decision semantics, source-keyed idempotency, marker-based adoption, and report-only reconciliation stay as accepted.

## Options considered

| Option | Pros | Cons |
|---|---|---|
| **Keep calendar-only projection (status quo)** | Already implemented and configured; visible in Calendar week view; cross-device through iCloud | Semantically wrong for action-by deadlines; no snooze; rescheduling is editing an event; all-day events pollute free/busy; conflicts with the owner's stated split |
| **Reminders for action-by items, calendar only for confirmed events (recommended)** | A reminder due date matches an action-by date; postponing is natural; Today view, widgets, and notifications fit; calendar stays for real time commitments | New bridge and macOS permission; Reminders is not CalDAV; projection contract and docs change; the two surfaces must have clear ownership |
| **Reminders only, no calendar anywhere** | One staging surface | The owner still uses the calendar for confirmed time-blocked events; promoting a timed item to a calendar event becomes manual creation |

## Decision (proposed)

1. **Reminders is the default projection surface for action-by items.** The sync point projects dated action items — `created` with `due_date`, and `deferred` or `waiting` with `recheck_after` — into an unshared iCloud Reminders list **AI Inbox**, with the reminder due date set to that date.
2. **Calendar is only for confirmed events with a defined time and duration.** The sync point does not create staging events in the AI Inbox calendar for ordinary action-by items. Timed events are owner-promoted, or a later decision if the sync point should project a truly timed item. The AI Inbox calendar becomes dormant or retired after migration and stays read-only for reconciliation until no projected events remain.
3. **Store-first projection, marker, and decisions are unchanged (ADR-0005).** Only the adapter and projection fields change. Undated items have no projection (ADR-0003); `promoted`, `dismissed`, and `done` mean absent; the sync point removes a managed reminder only after the decision is safely stored; `promoted` means the owner moved the reminder to a human list or created a calendar event, and the sync point never touches human lists.
4. **Reminder contract (proposed):**
   - **Name:** `[AI][<Kategorie>] <Aktion> – <Quelle>` (same as the current event title).
   - **Body/notes:** source, `Quelle-ID: <source_key>`, source date, deadline, action, optional confirmed `outcome`, `next_action`, and `waiting_on`, and "Erstellt durch KI am … – bitte prüfen."
   - **Due date:** the action-by date, or `recheck_after` for a tickler or follow-up. Prefer the all-day due date so the item does not create a timed commitment; use a due time only when the source gives a real time.
   - **List:** the unshared iCloud list **AI Inbox** (configurable name, default `AI Inbox`); never write to human lists.
   - **Privacy:** no IBANs, account numbers, or amounts in names; they appear on lock screens and widgets.
5. **Bridge: narrow macOS Reminders adapter via AppleScript/JXA `osascript` first**, behind a Rust module analogous to `calendar.rs`; an EventKit/Swift helper is a later hardening option (ADR-0002 notes Swift as the natural EventKit adapter). Requirements:
   - One short `osascript` invocation per operation with a timeout; do not batch long compound scripts (a compound probe hung once on 2026-12-18, while individual operations succeeded).
   - Search the configured list by reminder name or `Quelle-ID` marker in the reminder body before create or update, so retries stay idempotent.
   - Create, update, and delete only reminders in the configured **AI Inbox** list; never other lists.
   - `doctor` checks that the configured list exists and that the bridge can enumerate it; `reconcile` remains report-only.
6. **Probe evidence (2026-12-18, cleaned up afterwards):** AppleScript on the owner's Mac can enumerate lists, create a list, create a reminder with name, body, and due date, filter reminders in a list by a body containing `Quelle-ID: ai-inbox:probe:1`, and delete the reminder and list. Setting a due date also populated `remind me date`; all-day handling (`allday due date`) must be pinned down during implementation. The probe list and reminder were removed.

## Open questions

- Should the AI Inbox calendar be retired completely, or kept only for rare items with a real time and duration? Proposed: retire it from the write path and keep existing events until migrated or reconciled.
- Should undated waiting or someday items appear in the Reminders list, or stay store-only until dated? Proposed: stay store-only (ADR-0003 unchanged), keeping the list limited to dated open loops.
- Is `osascript` durable enough for the bridge, or should implementation go straight to an EventKit helper? AppleScript works today and needs Automation permission; EventKit needs a signed helper and TCC Reminders access.
- What should the config key and CLI naming for the reminders list be (for example `reminders_list_name`, default `AI Inbox`)?

## Consequences

- Implementation changes the projection adapter (`calendar.rs` to a reminders adapter or a trait with calendar and reminders implementations), projection mapping and hash, `doctor`, `reconcile`, tests, config example, operations documentation, and the global skill.
- Existing pending or current AI Inbox calendar projections need an explicit migration path; no calendar event may be deleted by hand without a stored decision (ADR-0005).
- Once implemented, the skill must forbid direct Reminders writes outside the sync point, just as it forbids direct calendar writes now.
- Home Assistant support is removed from the project (ADR-0007 amendment), so the AI Inbox calendar no longer has an optional HA read-only consumer.
