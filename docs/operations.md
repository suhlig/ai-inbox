# Operations and setup

Operational details for AI Inbox. The decisions are in the [ADRs](adr/README.md); the project overview is in the [README](../README.md). Historical context and superseded choices are in [ADR-0006](adr/0006-original-proposal-context.md).

## Projection surface direction (ADR-0008, proposed)

The owner's direction is to stage action-by items as **reminders with due dates** in an unshared iCloud Reminders list **AI Inbox**, and to use calendar entries only for confirmed events with a defined time and duration. [ADR-0008](adr/0008-reminder-bridge-and-projection-surface.md) records the proposed bridge and contract. The current implementation still projects to the AI Inbox calendar; the calendar layout and event contract below stay in force until the Reminders bridge is implemented, migrated, and reconciled.

## Calendar layout

| Calendar | Home | AI writes? | Shared? | Contents |
|---|---|---|---|---|
| Familie / Privat / Arbeit | iCloud | No | as today | curated, trusted view |
| External feeds | iCloud subscriptions | No | n/a | read-only |
| **AI Inbox** | iCloud | **Yes — only this** | No | discovered items awaiting triage |

Notes:

- Create **AI Inbox** in iCloud Calendar with a distinct colour and **do not share it**.
- Keep the existing human calendars unchanged.

- External feeds stay subscribed in iCloud. Never mirror them into a writable calendar.
- Deleting an inbox item is not a decision. Record `dismissed`, `deferred`, or `done` in the sync-point store before deleting.
- Optional: leave AI Inbox unchecked/hidden on iPhone/Mac between reviews so the trusted view stays pristine.

## Event contract

Every AI-created event must follow these rules.

- **Title:** `[AI][<Kategorie>] <Aktion> – <Quelle>`, for example `[AI][Finanzen] Consorsbank: AGB zustimmen`.
- **Date:** all-day on the **action-by** date, not the effective date. Set `end` to the next day because iCalendar treats the end date as exclusive. Use a timed event only when the source gives a real time.
- **Description:** source document/link, source date, deadline, exact action, and “Erstellt durch KI am … – bitte prüfen.”
- **Marker line:** every managed event description includes `Quelle-ID: <source_key>` as the stable identity for projection adoption and reconciliation (ADR-0005).
- **GTD clarification fields:** optional `outcome`, `next_action`, and `waiting_on` live in the sync-point store (ADR-0003). When a human confirms them, put the outcome and next physical action in the description and the action in the title; AI proposals remain marked “Erstellt durch KI – bitte prüfen” until triage (ADR-0001).
- **No attendees, no invitations, no recurring rules** unless explicitly confirmed by the owner.
- **Dedupe:** compute a stable `source_key`, then call the sync point's `check` (and rely on `add`'s idempotency, ADR-0004/ADR-0005) before creating. The sync point updates its one managed event instead of creating a duplicate.
- **Privacy:** do not put IBANs, account numbers, or amounts in titles. They appear on lock screens and widgets. Reference the source document instead.
- **Waiting items:** create an event only if there is a date to check, for example `[AI][Warten] Überweisung 330 EUR – nachfassen`. Undated waiting items are first-class in the sync-point store per ADR-0003 and are listed during review; a Reminders bridge is optional later.
- **Overdue items:** do not create events in the past. The sync point projects them on the current date and marks the title `[überfällig]`.

Example description for the Consorsbank item:

```
Quelle: Consorsbank, Schreiben 15.10.2026 (PDF-ID 638)
Quelle-ID: consorsbank:doc:638
Quelle-Datum: 15.10.2026
Frist: 16.12.2026 (AGB-/PLV-Änderung)
Aktion: Online-Banking → Benachrichtigungen → "Zu den AGB" → zustimmen → freigeben
Erstellt durch KI am 13.12.2026 – bitte prüfen.
```

## Reminders projection (proposed in ADR-0008)

Once the bridge is implemented, the unshared iCloud Reminders list **AI Inbox** replaces the AI Inbox calendar as the staging projection for dated action items (`created` with `due_date`, and `deferred` or `waiting` with `recheck_after`).

- **List setup:** the owner creates an unshared iCloud list named **AI Inbox** (configurable name, default `AI Inbox`). The sync point writes only to that list and never to human lists; the owner promotes keepers by moving them to a human list or creating a calendar event, and the agent records `promoted`.
- **Reminder contract:** name `[AI][<Kategorie>] <Aktion> – <Quelle>`; body carries source, `Quelle-ID: <source_key>`, source date, deadline, action, optional confirmed `outcome`/`next_action`/`waiting_on`, and “Erstellt durch KI am … – bitte prüfen.”; due date is the action-by date or `recheck_after`, preferably as an all-day due date unless the source gives a real time.
- **Bridge:** narrow macOS adapter via AppleScript/JXA `osascript` first (EventKit helper later if needed), using short bounded invocations, marker search in the reminder body for idempotency, and owner-granted Automation permission on first use. Undated items stay store-only until dated.
- **Calendar sunset:** keep the AI Inbox calendar until the bridge is implemented and migrated. Before deleting it, project open items to Reminders, record decisions for obsolete events, run report-only `reconcile` until no managed events remain, and update `doctor`, config, and the skill. The owner deletes the calendar in iCloud once no sync-point projection references it; an optional short dormant/hidden period is fine.

## Decision memory and weekly behaviour

Deleting an inbox event destroys the AI's only evidence that the item was already triaged. Without separate memory, the next scan of the same statement will recreate it. The calendar is a notification surface, not a reliable decision log.

Use two things together:

1. **A stable `source_key`** derived from the source, not from the event title. Examples: `consorsbank:doc:638`, `norisbank:statement:2026-11-30`, `moneymoney:transaction:32156`, `invoice:wackenhut:8130006`, `feed:<event-uid>`. A revised or new document gets a new key and may legitimately be raised again.
2. **An append-only decision history** in the sync point's store (ADR-0003/0004), which is the source of truth. The agent reads it through `check`/`list` before creating an event and records decisions after every review. Workspaces call the sync point; they never fork or edit a ledger file.

Decision semantics:

- `created` — captured and awaiting triage (GTD inbox capture); an event may exist in the AI Inbox.
- `promoted` — handed off to a human calendar or trusted list; terminal for the AI Inbox. Keep the event UID for audit; do not recreate.
- `dismissed` — trash or reference; no action ever; skip this source key unless the source changes.
- `deferred` — nothing to do now; with `recheck_after` it is a tickler and resurfaces on that date; without `recheck_after` it is someday/maybe and appears in the weekly review, not as a dated calendar event.
- `waiting` — waiting for another person or entity (optional `waiting_on`); keep exactly one follow-up event if there is a date, with `recheck_after` as the follow-up date; undated waiting items are listed by the sync point (ADR-0003).
- `done` — completed during triage, including the GTD two-minute rule; actions completed after promotion are tracked in the human calendar, not here.

The sync point removes the AI Inbox event only after a `dismissed` or `done` decision is safely stored. For `promoted`, the owner moves the event and the sync point never touches human calendars.

Weekly behaviour:

1. Compute the source key.
2. Look it up in the sync-point store.
3. If the decision is `dismissed`, `done`, or `promoted`, skip. If `deferred` or `waiting` and `recheck_after` is in the future, skip. If the recheck date has arrived, create or update exactly one recheck event. A `deferred` record without `recheck_after` is someday/maybe: include it in the weekly review list, but do not create a dated event.
4. If no record exists, create the event and record `created`.
5. During triage, clarify the outcome and next action and update the record to `promoted`, `dismissed`, `deferred`, `waiting`, or `done` with the reason and date.

The rule that makes this work: **never delete or move an inbox event without recording the decision first.** If the owner deletes directly in iCloud, the store goes stale and the AI may recreate the item. Prefer triage through the agent; if manual deletion happens, update the store in the same session or reconcile orphaned `created` records during the next review.

If a human-visible audit trail is wanted, add an optional **AI Archive** calendar and move dismissed/promoted events there instead of deleting them. The sync-point store remains the machine-readable source of truth; the archive is only for browsing.

## Setup checklist

Do not create the iCloud calendar unilaterally. The owner must own the Apple-side setup and enter the secret. The agent guides and verifies.

1. **Owner:** in iCloud Calendar, create **AI Inbox**, choose a distinct colour, and do not share it.
2. **Owner:** create an app-specific password at `appleid.apple.com` → Sign-In and Security → App-Specific Passwords. Do not use the main Apple ID password.
3. **Owner/Agent:** build/install the `ai-inbox` sync point from this repository (`cargo install --path . --locked`), configure `~/Library/Application Support/ai-inbox/config.toml` (see `config.example.toml`) with `caldav_url`, `caldav_username`, and `caldav_calendar_name`, write the iCloud app-specific password directly to the separate `0600` `caldav-password` file, and run `ai-inbox doctor`. The sync point writes directly to iCloud CalDAV. The sync point from ADR-0003/ADR-0004 is the operational store, and the earlier YAML ledger step is superseded.
4. **Agent:** install the global skill with `npx skills add https://github.com/suhlig/ai-inbox --skill ai-inbox -g` and add the policy in [Agent policy](#agent-policy) to `AGENTS.md`.
5. **Owner/Agent:** create a recurring 15-minute **“AI-Inbox weekly review”** event in the Privat calendar, once a week. The agent may create it after confirmation.
6. **Agent:** record the final calendar name in the repository documentation.

### Important security note

Never ask the owner to paste the app-specific password into chat. Have them write it directly to the local `0600` `caldav-password` file themselves. Do not store secrets in the README, operations docs, or `AGENTS.md`.

## Agent policy

Suggested policy for `AGENTS.md`:

```text
Calendar policy
- Use the `ai-inbox` skill and CLI for all AI-discovered reminders and follow-ups; never create, update, or delete calendar events directly.
- The only calendar the sync point may write is the unshared iCloud "AI Inbox" (`calendar_id` defaults to `calendar.ai_inbox`). Never write to `Familie`, `Privat`, `Arbeit`, or external feeds.
- Create events only in the future. For overdue items, the sync point projects them on the current date and marks them `[überfällig]`.
- Title: `[AI][<Kategorie>] <Aktion> – <Quelle>`, built by the sync point from `--category`, `--title`, and `--source`.
- The event description includes source, source date, deadline, action, and "Erstellt durch KI – bitte prüfen"; the sync point owns the format.
- All-day events for deadlines (end = day after). Timed events only when the source gives a time.
- No attendees, no invitations, no recurring rules unless explicitly confirmed.
- Compute a stable `source_key` from the source (document ID, statement date + ID, transaction ID, invoice number, feed UID), not from the event title.
- Call `ai-inbox check` before `ai-inbox add`; `add` is idempotent and updates the one managed event instead of duplicating.
- Skip a source key recorded as `dismissed`, `done`, or `promoted`; skip `deferred` or `waiting` until `recheck_after`.
- Only a human decides. Record `ai-inbox decide` only after the owner confirms conversationally; include reason, `recheck_after`, and optional clarification fields.
- Never delete or move an AI Inbox event by hand without recording the decision in the sync point first.
- Capture only AI-discovered items with a stable source key; do not capture human-authored tasks or build a GTD project/context tracker.
- Optional clarification fields `outcome`, `next_action`, and `waiting_on` are proposals until a human confirms them at triage.
- No IBANs, account numbers, or amounts in titles.
- Ask before creating more than 3 events in one run.
```

## CLI command surface

All commands emit JSON on stdout; failures emit `{"ok":false,"error":"..."}` on stderr and exit non-zero. `doctor` returns its full report on stdout and exits non-zero when `ok` is false.

| Command | Purpose |
|---|---|
| `ai-inbox check --source-key <key>` | Read-only status lookup; returns `create`, `exists`, `skip`, `wait`, or `recheck`. |
| `ai-inbox add --source-key <key> --source <name> --source-date YYYY-MM-DD --title <text> [--category <c>] [--due-date YYYY-MM-DD] [--outcome ...] [--next-action ...] [--waiting-on ...] [--dry-run]` | Capture an item idempotently by `source_key`, then run the projection pass; the item and decision commit even if the calendar is unavailable, with an explicit pending projection. |
| `ai-inbox list [--state ...] [--category ...] [--source ...] [--waiting-on ...] [--due-from ...] [--due-to ...] [--recheck-from ...] [--recheck-to ...] [--undated] [--history]` | Read-only query of current items and optional decision history. |
| `ai-inbox review` | Read-only weekly queues: untriaged, due/overdue, waiting-for, tickler-due, someday/maybe, orphaned projections, plus aging counts and projection issues. |
| `ai-inbox decide --source-key <key> --decision promoted|dismissed|deferred|waiting|done --reason <text> [--actor agent|human] [--recheck-after YYYY-MM-DD] [--outcome ...] [--next-action ...] [--waiting-on ...] [--dry-run]` | Append a confirmed decision, update clarification fields, and run the projection pass; `promoted` is terminal for the AI Inbox. |
| `ai-inbox reconcile` | Read-only comparison with the calendar: reports missing, stale, duplicate, orphaned, and unknown events; never repairs. |
| `ai-inbox doctor` (alias `validate`) | Checks schema version, `PRAGMA integrity_check`, config and CalDAV password permissions, CalDAV login and calendar discovery, and local backups. |
| `ai-inbox backup [--to <path>]` | Takes a verified local `VACUUM INTO` snapshot; refuses to overwrite an existing file. |
| `ai-inbox verify-backup --file <path>` | Checks a backup file's integrity and schema version. |
| `ai-inbox restore --from <path> --to <path>` | Restores into an explicit target database path and verifies the result. |
| `ai-inbox version` | Prints the binary version as JSON. |

## Weekly review

A recurring 15-minute event in the human Privat calendar, ideally Sunday evening. This is the GTD “reflect” step for the AI Inbox only; the owner's own projects and action lists remain in the owner's trusted tools. The owner runs this conversationally with an agent; the agent executes the review and decision calls after the owner confirms each decision. The owner is not expected to type CLI commands.

During review:

1. Open the AI Inbox calendar and the sync point's review view (unprocessed, due/overdue, waiting-for, tickler due, someday/maybe, orphaned projections).
2. For each untriaged (`created`) item, verify the source (statement, letter, transaction), clarify the outcome and next physical action, and correct the date if the action-by date differs from the effective date.
3. Apply the two-minute rule: if the action takes less than two minutes, do it now and record `done` with the reason.
4. Record the decision in the sync-point store (`promoted`, `dismissed`, `deferred`, `waiting`, or `done`) with the reason, optional `outcome`/`next_action`/`waiting_on`, and `recheck_after`.
5. Move keepers to Familie, Privat, or Arbeit yourself in Calendar; the agent records `promoted` and treats it as terminal for the inbox. For undated next actions, use the owner's own list or Reminders; the inbox does not become a general task list.
6. Review waiting-for items (including `waiting_on` and follow-up dates), tickler-due items, and someday/maybe (`deferred` with no `recheck_after`).
7. Run the report-only `reconcile` and resolve any orphaned or duplicate projections; hide the AI Inbox again if the owner prefers a pristine trusted view.

Moving or deleting an inbox event is visible to the sync point on the next reconcile, but the sync-point store, not the calendar, is what prevents recreation. If an event is moved or deleted without a decision record, the AI may recreate it next week.

## Optional hardening

- **Hard permission boundary:** create a second Apple ID for the agent. Share only **AI Inbox** with it read-write. Use that account's app-specific password for the sync point's CalDAV adapter. The sync point then physically cannot write to family calendars. This is the cleanest guardrail if the owner wants one.
- **Dedupe and conflict awareness:** share the other calendars with the agent account **read-only**, so it can search for existing events before creating. Without this, expect occasional duplicates after promotion.
- **Hide the inbox between reviews:** leave it unchecked on iPhone/Mac. The weekly review event reminds the owner to show it.

- **iOS default alert:** set the global default alert for all-day events to 09:00 on the day. This affects all calendars, so decide with the owner.


## Backup and restore

ADR-0003 keeps backups local: verified SQLite snapshots plus Time Machine, with no application-level encryption or S3 upload.

- **Live database:** `~/Library/Application Support/ai-inbox/inbox.sqlite` (overridable by `AI_INBOX_DB`).
- **Take a backup:** run `ai-inbox backup` to write a verified snapshot to `~/Library/Application Support/ai-inbox/backups/inbox-YYYYMMDD-HHMMSS.sqlite`, or use `ai-inbox backup --to /path/backup.sqlite` for a specific target. The command uses `VACUUM INTO`, writes atomically through a temporary file, refuses to overwrite an existing target, and runs `PRAGMA integrity_check` on the snapshot.
- **Verify a backup file:** `ai-inbox verify-backup --file /path/backup.sqlite` checks integrity and schema version without modifying the file.
- **Restore drill or recovery:** run `ai-inbox restore --from /path/backup.sqlite --to /path/restored.sqlite`, then `AI_INBOX_DB=/path/restored.sqlite ai-inbox doctor` and `AI_INBOX_DB=/path/restored.sqlite ai-inbox list`. Restore always requires an explicit target so a drill cannot overwrite the live database by accident; for real recovery, make sure no other `ai-inbox` command is running, restore to the live database path (or restore to a new path and switch `AI_INBOX_DB`), then run `ai-inbox doctor`.
- **Time Machine:** the live database and backups live under `~/Library/Application Support/ai-inbox/`, which Time Machine covers by default; verify that folder is not excluded from Time Machine backups.
- **Schedule:** run `ai-inbox backup` after the weekly review or from a `launchd` job; keep snapshots local and let Time Machine copy the folder off-machine.
- **Restore drills:** periodically restore the newest backup to a temporary path, run `doctor` and `list` against it, then delete the temporary copy. Record the date of the last successful drill in the weekly review notes.
- **Hygiene:** keep the live database and backup artifacts out of Git; they are private owner data.

## Anti-patterns

- Do not create a separate AI calendar per topic (Finanzen, Schule, Versicherung …). One inbox, categories in titles.
- Do not let the AI write into shared family calendars.
- Do not let the AI write into subscribed iCal feeds.
- Do not use a read-only ICS subscription as the write path: no editing, sync lag, duplicates.
- Do not put the main Apple ID password in config or chat. Use an app-specific password.
- Do not create events in the past or silently rewrite human-created events.
- Do not put sensitive financial identifiers in event titles.
- Do not turn the AI Inbox into a universal GTD tracker or task manager: no human-authored tasks, project/horizon hierarchy, GTD context/energy/priority taxonomy, or completion tracking after promotion.
- Do not treat the AI Inbox calendar as the trusted GTD action calendar; it is a staging projection, not a commitment calendar.
- Do not let AI clarification pass as final; outcome and next action are proposals until a human confirms them at triage.

## Tool notes

- **Source data:** MoneyMoney/Moneypenny tools (`list_statements`, `read_statement`, `search_transactions`, `list_payments`) are the source for financial items. Re-verify dates and amounts before creating events.
- **Create/update:** the sync point's direct CalDAV adapter (`src/calendar.rs`) creates, updates, and deletes the one managed event; never call calendar APIs directly.
- **All-day events:** the end date is exclusive. For a one-day event, `end = start + 1 day`.

## Definition of done

- AI Inbox exists in iCloud, is unshared, and syncs to iPhone and Mac.
- The sync point writes directly to iCloud CalDAV and only to AI Inbox.
- Create, edit, and delete work through the direct CalDAV adapter and sync to iPhone and Mac.
- The global `ai-inbox` skill is installed and the `AGENTS.md` policy is in place.
- The weekly review event exists.
- The sync-point store from ADR-0003/0004 exists and has a record for every triaged source; the YAML ledger is not used operationally.
- Re-running the same source does not recreate an item recorded as `dismissed`, `deferred`, `waiting`, `promoted`, or `done`.
- The weekly review view exposes untriaged, waiting-for, tickler-due, someday/maybe, and overdue items.
- At least one real item has been created, verified, clarified if needed, and then promoted, deferred, dismissed, or completed with a decision record in the sync-point store.
- The final calendar name is recorded in the repository documentation.
