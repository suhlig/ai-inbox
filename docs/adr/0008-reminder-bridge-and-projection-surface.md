# ADR-0008: Reminders bridge and projection surface

- **Status:** Accepted (2026-12-18; owner decisions: EventKit/Swift bridge; retire the AI Inbox calendar after migrating open items; show undated waiting/someday items in the AI Inbox list; put a durable source link in the reminder URL field; keep the real past due date; all-day due date and let iOS/Reminders defaults handle notifications; custom URL handler deferred). Amended (2026-12-18): an item may carry multiple durable source links; the reminder URL field holds the first and all links appear in the body as `Quelle-Link:` lines. Proposed change (2027-01-01, not in force): [ADR-0010](0010-remctl-as-the-reminders-bridge.md) would replace the EventKit helper with remctl and put only http(s) links in the URL field.
- **Date:** 2026-12-18
- **Deciders:** Steffen (owner)
- **Related:** [ADR-0001](0001-purpose-scope-and-characteristics.md), [ADR-0003](0003-persistence-and-data-model.md), [ADR-0004](0004-integration-surface-and-discovery.md), [ADR-0005](0005-projection-and-outbox.md), [ADR-0007](0007-calendar-adapter-and-home-assistant-role.md), [ADR-0010](0010-remctl-as-the-reminders-bridge.md) (proposed)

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

## Decision (accepted 2026-12-18)

1. **Reminders is the default projection surface for all open items.** The sync point projects `created`, `deferred`, and `waiting` items into an unshared iCloud Reminders list **AI Inbox**, with the reminder due date set to `due_date` or `recheck_after` when present. Undated waiting and someday items are shown in the AI Inbox list without a due date rather than staying store-only; undated `created` items follow the same rule.
2. **Calendar is only for confirmed events with a defined time and duration.** The sync point does not create staging events in the AI Inbox calendar for action-by items. Timed events are owner-promoted, or a later decision if the sync point should project a truly timed item. The AI Inbox calendar is retired after open items are migrated to Reminders and the calendar is clean; until then it stays read-only for reconciliation.
3. **Store-first projection, marker, and decisions are unchanged (ADR-0005).** Only the adapter and projection fields change. `promoted`, `dismissed`, and `done` mean absent; the sync point removes a managed reminder only after the decision is safely stored; `promoted` means the owner moved the reminder to a human list or created a calendar event, and the sync point never touches human lists.
4. **Reminder contract:**
   - **Name:** `[AI][<Kategorie>] <Aktion> – <Quelle>` (same as the current event title).
   - **Body/notes:** source, `Quelle-ID: <source_key>`, source date, deadline, action, optional confirmed `outcome`, `next_action`, and `waiting_on`, and "Erstellt durch KI am … – bitte prüfen."
   - **Due date:** the real action-by date, or `recheck_after` for a tickler or follow-up, even when it is in the past; reminders show overdue naturally, so there is no `[überfällig]` rewrite or move to today. Use an all-day due date and let iOS/Reminders defaults handle notifications; no custom reminder-time alarms.
   - **URL and body links:** put the first durable source link in the reminder URL field when one exists (for example `file://`, `message://`, or `https://`) and list every source link in the body as `Quelle-Link: <url>`; no custom `ai-inbox://` link yet.
   - **List:** the unshared iCloud list **AI Inbox** (config key `reminders_list_name`, default `AI Inbox`); never write to human lists.
   - **Privacy:** no IBANs, account numbers, or amounts in names; they appear on lock screens and widgets.
5. **Bridge: narrow macOS EventKit helper in Swift.** An EventKit helper compiled with the sync point binary and invoked as a short-lived process using JSON on stdin/stdout replaces the AppleScript-first idea, because AppleScript does not expose a reminder URL while EventKit provides `EKReminder.url`. Requirements:
   - Search the configured list by reminder name or `Quelle-ID` marker in the reminder body before create or update, so retries stay idempotent.
   - Create, update, and delete only reminders in the configured **AI Inbox** list; never other lists.
   - `doctor` checks that the configured list exists and that the bridge can enumerate it; `reconcile` remains report-only.
   - The owner grants macOS full Reminders access for the sync point the first time the helper runs.
6. **Source links and URL handler:** the owner chose one or more durable source links; the first goes in the reminder URL field and all are listed in the body; a custom `ai-inbox://` scheme handler is deferred. Source links work with existing OS handlers (`file://`, `message://`, `https://`); a future handler would likely be a small Swift app bundle registering the scheme (possibly combined with the EventKit helper), a local read-only view, or a `shortcuts://run-shortcut` indirection. On iPhone, a custom scheme requires an installed iOS handler; the store lives on the Mac.

## Deferred questions

- Custom `ai-inbox://item/<percent-encoded source_key>` URL handler: deferred; no handler for now, and no custom-scheme links in reminder URLs.
- Should the sync point ever project a truly timed event into a calendar, or is that always owner-promoted? Deferred; the current answer is owner-promoted.

## Consequences

- Implementation adds a Swift EventKit helper and a Reminders adapter, changes projection mapping and hash, adds a durable `source_urls` item list (schema v3, replacing `source_url`), updates `doctor`, `reconcile`, tests, config example, operations documentation, and the global skill, and adds an explicit calendar-to-Reminders migration path.
- Existing pending or current AI Inbox calendar projections are migrated to Reminders; no calendar event may be deleted by hand without a stored decision (ADR-0005). The calendar adapter and CalDAV configuration stay only through the migration window and can be retired after the AI Inbox calendar is deleted.
- Once implemented, the skill must forbid direct Reminders writes outside the sync point, just as it forbids direct calendar writes now.
- Home Assistant support is removed from the project (ADR-0007 amendment), so the AI Inbox calendar no longer has an optional HA read-only consumer.
