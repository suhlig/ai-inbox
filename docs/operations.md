# Operations and setup

Operational details for AI Inbox. The decisions are in the [ADRs](adr/README.md); the project overview is in the [README](../README.md). Historical context and superseded choices are in [ADR-0006](adr/0006-original-proposal-context.md).

## Projection surface (ADR-0008)

The sync point projects all open items (`created`, `deferred`, and `waiting`) into an unshared iCloud Reminders list **AI Inbox** through a Swift EventKit helper compiled into the binary. The calendar is reserved for confirmed events with a defined time and duration, created by the owner; the sync point never writes human lists or calendars.

- **Due date:** the real action-by date or `recheck_after`, even when it is in the past; Reminders shows overdue naturally. Use an all-day due date and let iOS/Reminders defaults handle notifications. No `[überfällig]` rewrite and no move to today.
- **Undated items:** waiting and someday items, and created items without a date, appear in the AI Inbox list without a due date.
- **URL:** put the durable source link (`--source-url`, for example `file://`, `message://`, or `https://`) in the reminder URL field when present. No custom `ai-inbox://` links yet.
- **Legacy calendar:** the old **AI Inbox** calendar is migrated and retired. `ai-inbox migrate` projects every store item to Reminders, removes matching AI Inbox calendar events only when the item's reminder projection is safely stored, and keeps unknown events or events whose reminder projection failed. CalDAV settings and `caldav-password` are needed only during this migration window.

## Projection layout

| Surface | Home | AI writes? | Shared? | Contents |
|---|---|---|---|---|
| **AI Inbox** Reminders list | iCloud Reminders | **Yes — only this** | No | open discovered items awaiting triage |
| Familie / Privat / Arbeit | iCloud Calendar | No | as today | curated, trusted events |
| External feeds | iCloud subscriptions | No | n/a | read-only |
| AI Inbox calendar (legacy) | iCloud Calendar | **Migration only** | No | old staging events, to be retired after migration |

Notes:

- Keep the **AI Inbox** Reminders list unshared. Configure its name with `reminders_list_name` (default `AI Inbox`).
- Grant full Reminders access to the sync point when macOS first prompts; `ai-inbox doctor` verifies access and list discovery.
- Keep human calendars and Reminders lists unchanged. External feeds stay subscribed in iCloud and are never mirrored into a writable surface.
- Moving or deleting an AI Inbox reminder is not a decision. Record `dismissed`, `deferred`, `done`, or `promoted` in the sync-point store first.
- Delete the legacy AI Inbox calendar in iCloud only after `ai-inbox migrate` and `ai-inbox reconcile` are clean; then remove legacy `caldav_*` settings and `caldav-password` if no longer needed.

## Reminder contract

Every AI-created reminder in the **AI Inbox** list follows these rules.

- **Name:** `[AI][<Kategorie>] <Aktion> – <Quelle>`, for example `[AI][Finanzen] Consorsbank: AGB zustimmen`.
- **Body/notes:** source document/link, `Quelle-ID: <source_key>`, source date, deadline (when the item has one), exact action, optional confirmed `outcome`, `next_action`, and `waiting_on`, and “Erstellt durch KI am … – bitte prüfen.”
- **Marker line:** every managed reminder body includes `Quelle-ID: <source_key>` as the stable identity for projection adoption and reconciliation (ADR-0005).
- **Due date:** the real action-by date or follow-up date as an all-day due date; omit for undated items. Do not create custom reminder-time alarms.
- **URL field:** durable source link from `--source-url` if available; never an `ai-inbox://` link yet.
- **GTD clarification fields:** optional `outcome`, `next_action`, and `waiting_on` live in the sync-point store (ADR-0003). When a human confirms them, put the outcome and next physical action in the body and the action in the name; AI proposals remain marked “Erstellt durch KI – bitte prüfen” until triage (ADR-0001).
- **Dedupe:** compute a stable `source_key`, then call the sync point's `check` (and rely on `add`'s idempotency, ADR-0004/ADR-0005) before creating. The sync point updates its one managed reminder instead of creating a duplicate.
- **Privacy:** do not put IBANs, account numbers, or amounts in names or bodies; names appear on lock screens and widgets. Reference the source document instead.
- **Waiting items:** undated waiting items are first-class and appear in the AI Inbox list without a due date; with a follow-up date, the reminder uses `recheck_after`.
- **Overdue items:** keep the real past due date; Reminders shows the item as overdue.

Example body for the Consorsbank item:

```
Quelle: Consorsbank, Schreiben 15.10.2026 (PDF-ID 638)
Quelle-ID: consorsbank:doc:638
Quelle-Datum: 15.10.2026
Frist: 16.12.2026 (AGB-/PLV-Änderung)
Aktion: Online-Banking → Benachrichtigungen → "Zu den AGB" → zustimmen → freigeben
Erstellt durch KI am 13.12.2026 – bitte prüfen.
```

## Decision memory and weekly behaviour

Deleting an inbox reminder destroys the AI's only evidence that the item was already triaged. Without separate memory, the next scan of the same statement will recreate it. The Reminders list is a notification surface, not a reliable decision log.

Use two things together:

1. **A stable `source_key`** derived from the source, not from the reminder name. Examples: `consorsbank:doc:638`, `norisbank:statement:2026-11-30`, `moneymoney:transaction:32156`, `invoice:wackenhut:8130006`, `feed:<event-uid>`. A revised or new document gets a new key and may legitimately be raised again.
2. **An append-only decision history** in the sync point's store (ADR-0003/0004), which is the source of truth. The agent reads it through `check`/`list` before creating a reminder and records decisions after every review. Workspaces call the sync point; they never fork or edit a ledger file.

Decision semantics:

- `created` — captured and awaiting triage (GTD inbox capture); a reminder exists in the AI Inbox list.
- `promoted` — handed off to a human Reminders list or a confirmed calendar event; terminal for the AI Inbox. The owner moves the reminder or creates the event; keep the reminder ID for audit; do not recreate.
- `dismissed` — trash or reference; no action ever; skip this source key unless the source changes.
- `deferred` — nothing to do now; with `recheck_after` it is a tickler; without `recheck_after` it is someday/maybe and stays in the AI Inbox list without a due date and appears in the weekly review.
- `waiting` — waiting for another person or entity (optional `waiting_on`); keep exactly one follow-up reminder with `recheck_after` as the follow-up date; undated waiting items stay in the list without a due date.
- `done` — completed during triage, including the GTD two-minute rule; actions completed after promotion are tracked in the owner's trusted tools, not here.

The sync point removes the AI Inbox reminder only after a `dismissed` or `done` decision is safely stored. For `promoted`, the owner moves or deletes the reminder and the sync point never touches human lists or calendars.

Weekly behaviour:

1. Compute the source key.
2. Look it up in the sync-point store.
3. If the decision is `dismissed`, `done`, or `promoted`, skip. If `deferred` or `waiting` and `recheck_after` is in the future, skip. If the recheck date has arrived, create or update exactly one reminder with that date. Undated waiting and someday items remain as undated reminders in the AI Inbox list.
4. If no record exists, create the reminder and record `created`.
5. During triage, clarify the outcome and next action and update the record to `promoted`, `dismissed`, `deferred`, `waiting`, or `done` with the reason and date.

The rule that makes this work: **never delete or move an inbox reminder without recording the decision first.** If the owner deletes directly in Reminders, the store goes stale and the AI may recreate the item. Prefer triage through the agent; if manual deletion happens, update the store in the same session or reconcile orphaned `created` records during the next review.

## Setup checklist

Do not create or share the Reminders list or grant permissions unilaterally. The owner must own the Apple-side setup and enter any secret. The agent guides and verifies.

1. **Owner:** ensure an unshared iCloud Reminders list **AI Inbox** exists; do not share it.
2. **Owner/Agent:** build/install the `ai-inbox` sync point from this repository (`cargo install --path . --locked`), configure `~/Library/Application Support/ai-inbox/config.toml` (see `config.example.toml`) with `reminders_list_name = "AI Inbox"`, and run `ai-inbox doctor`. The first helper run may prompt for full Reminders access; grant it. Legacy `caldav_url`, `caldav_username`, `caldav_calendar_name`, and the separate `0600` `caldav-password` file are needed only for migrating and retiring the old AI Inbox calendar.
3. **Agent:** install the global skill with `npx skills add https://github.com/suhlig/ai-inbox --skill ai-inbox -g` and add the policy in [Agent policy](#agent-policy) to `AGENTS.md`.
4. **Owner/Agent:** create a recurring 15-minute **“AI-Inbox weekly review”** event in the Privat calendar, once a week. The agent may create it after confirmation.
5. **Owner/Agent migration:** run `ai-inbox backup`, then `ai-inbox migrate`; inspect the migration output (`reminder_errors` should be 0 and kept/unknown calendar events should be 0 or deliberately reviewed), run `ai-inbox reconcile` until clean, then delete the legacy AI Inbox calendar in iCloud and remove legacy CalDAV settings and `caldav-password` if no longer needed.
6. **Agent:** record the final Reminders list name in the repository documentation.

### Important security note

Never ask the owner to paste the app-specific password into chat. Have them write it directly to the local `0600` `caldav-password` file themselves for the legacy calendar migration window. Do not store secrets in the README, operations docs, or `AGENTS.md`.

## Agent policy

Suggested policy for `AGENTS.md`:

```text
Calendar and Reminders policy
- Use the `ai-inbox` skill and CLI for all AI-discovered reminders and follow-ups; never create, update, or delete calendar events or reminders directly.
- The only surface the sync point may write is the unshared iCloud Reminders list "AI Inbox" (`reminders_list_name` defaults to "AI Inbox"). Never write to human Reminders lists, `Familie`, `Privat`, `Arbeit`, external feeds, or the legacy AI Inbox calendar; only `ai-inbox migrate` may clean migrated legacy calendar events.
- Name: `[AI][<Kategorie>] <Aktion> – <Quelle>`, built by the sync point from `--category`, `--title`, and `--source`.
- The reminder body includes source, `Quelle-ID`, source date, deadline when present, action, and "Erstellt durch KI – bitte prüfen"; the sync point owns the format.
- Due date is the real action-by or recheck date as an all-day due date, even when past; Reminders shows overdue. No custom reminder-time alarms.
- URL field carries a durable source link from `--source-url`; no custom `ai-inbox://` links yet.
- Compute a stable `source_key` from the source (document ID, statement date + ID, transaction ID, invoice number, feed UID), not from the reminder name.
- Call `ai-inbox check` before `ai-inbox add`; `add` is idempotent and updates the one managed reminder instead of duplicating.
- Skip a source key recorded as `dismissed`, `done`, or `promoted`; skip `deferred` or `waiting` until `recheck_after`; undated waiting/someday items remain visible in the AI Inbox list.
- Only a human decides. Record `ai-inbox decide` only after the owner confirms conversationally; include reason, `recheck_after`, and optional clarification fields.
- Never delete or move an AI Inbox reminder by hand without recording the decision in the sync point first.
- Capture only AI-discovered items with a stable source key; do not capture human-authored tasks or build a GTD project/context tracker.
- Optional clarification fields `outcome`, `next_action`, and `waiting_on` are proposals until a human confirms them at triage.
- No IBANs, account numbers, or amounts in names or bodies.
- Ask before creating more than 3 reminders in one run.
```

## CLI command surface

All commands emit JSON on stdout; failures emit `{"ok":false,"error":"..."}` on stderr and exit non-zero. `doctor` returns its full report on stdout and exits non-zero when `ok` is false.

| Command | Purpose |
|---|---|
| `ai-inbox check --source-key <key>` | Read-only status lookup; returns `create`, `exists`, `skip`, `wait`, or `recheck`. |
| `ai-inbox add --source-key <key> --source <name> --source-date YYYY-MM-DD --title <text> [--category <c>] [--due-date YYYY-MM-DD] [--source-url <url>] [--outcome ...] [--next-action ...] [--waiting-on ...] [--dry-run]` | Capture an item idempotently by `source_key`, then run the projection pass; the item and decision commit even if Reminders is unavailable, with an explicit pending projection and `projection_error`. |
| `ai-inbox list [--state ...] [--category ...] [--source ...] [--waiting-on ...] [--due-from ...] [--due-to ...] [--recheck-from ...] [--recheck-to ...] [--undated] [--history]` | Read-only query of current items and optional decision history. |
| `ai-inbox review` | Read-only weekly queues: untriaged, due/overdue, waiting-for, tickler-due, someday/maybe, orphaned projections, plus aging counts, `reminders_checked`, `reminders_error`, and projection issues. |
| `ai-inbox decide --source-key <key> --decision promoted|dismissed|deferred|waiting|done --reason <text> [--actor agent|human] [--recheck-after YYYY-MM-DD] [--outcome ...] [--next-action ...] [--waiting-on ...] [--dry-run]` | Append a confirmed decision, update clarification fields, and run the projection pass; `promoted` is terminal for the AI Inbox. |
| `ai-inbox reconcile` | Read-only comparison with the AI Inbox Reminders list: reports missing, stale, duplicate, orphaned, and unknown reminders (`reminders_scanned`, `reminders_list`, `target_id`); never repairs. |
| `ai-inbox migrate` | Projects every store item to Reminders and removes matching legacy AI Inbox calendar events only when the reminder projection is safe; keeps unknown events and reports counters and errors. |
| `ai-inbox doctor` (alias `validate`) | Checks schema version, `PRAGMA integrity_check`, config and legacy CalDAV password permissions, Reminders helper access/list discovery, optional legacy CalDAV discovery, and local backups. |
| `ai-inbox backup [--to <path>]` | Takes a verified local `VACUUM INTO` snapshot; refuses to overwrite an existing file. |
| `ai-inbox verify-backup --file <path>` | Checks a backup file's integrity and schema version. |
| `ai-inbox restore --from <path> --to <path>` | Restores into an explicit target database path and verifies the result. |
| `ai-inbox version` | Prints the binary version as JSON. |

## Weekly review

A recurring 15-minute event in the human Privat calendar, ideally Sunday evening. This is the GTD “reflect” step for the AI Inbox only; the owner's own projects and action lists remain in the owner's trusted tools. The owner runs this conversationally with an agent; the agent executes the review and decision calls after the owner confirms each decision. The owner is not expected to type CLI commands.

During review:

1. Open the AI Inbox Reminders list and the sync point's review view (unprocessed, due/overdue, waiting-for, tickler due, someday/maybe, orphaned projections).
2. For each untriaged (`created`) item, verify the source (statement, letter, transaction), clarify the outcome and next physical action, and correct the date if the action-by date differs from the effective date.
3. Apply the two-minute rule: if the action takes less than two minutes, do it now and record `done` with the reason.
4. Record the decision in the sync-point store (`promoted`, `dismissed`, `deferred`, `waiting`, or `done`) with the reason, optional `outcome`/`next_action`/`waiting_on`, and `recheck_after`.
5. Move keepers to a human Reminders list or create a confirmed event in Familie, Privat, or Arbeit in Calendar yourself; the agent records `promoted` and treats it as terminal for the inbox.
6. Review waiting-for items (including `waiting_on` and follow-up dates), tickler-due items, and someday/maybe (`deferred` with no `recheck_after`; they remain undated in the AI Inbox list).
7. Run the report-only `reconcile` and resolve any orphaned or duplicate projections; hide the AI Inbox list if the owner prefers a pristine view.

Moving or deleting an inbox reminder is visible to the sync point on the next reconcile, but the sync-point store, not the Reminders list, is what prevents recreation. If a reminder is moved or deleted without a decision record, the AI may recreate it next week.

## Optional hardening

- **Reminders permission boundary:** macOS grants the sync point full Reminders access through TCC; grant it only to the account/process you intend to use and keep the AI Inbox list unshared.
- **Dedupe and conflict awareness:** the sync point can only inspect the AI Inbox list, so record promotions when the owner moves a reminder to a human list.
- **Hide the inbox between reviews:** keep the AI Inbox list unshared and out of the way between reviews; the weekly review event reminds the owner to inspect it.
- **Notification defaults:** all-day due dates use the iOS/Reminders default notification behaviour; set the global default alert in Reminders if a specific time is desired.
- **Legacy CalDAV credential:** the iCloud app-specific password and `caldav-password` file are only needed for the migration window; remove them after the legacy AI Inbox calendar is retired.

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

- Do not create a separate AI list per topic (Finanzen, Schule, Versicherung …). One inbox, categories in names.
- Do not let the AI write into human Reminders lists, shared family calendars, or subscribed iCal feeds.
- Do not use a read-only ICS subscription as the write path: no editing, sync lag, duplicates.
- Do not put the main Apple ID password in config or chat. The app-specific password is only for the legacy CalDAV migration window.
- Do not manually create, update, or delete reminders or legacy calendar events outside the sync point.
- Do not put sensitive financial identifiers in reminder names or bodies.
- Do not turn the AI Inbox into a universal GTD tracker or task manager: no human-authored tasks, project/horizon hierarchy, GTD context/energy/priority taxonomy, or completion tracking after promotion.
- Do not treat the AI Inbox list as the trusted GTD action list; it is a staging projection, not a commitment list.
- Do not let AI clarification pass as final; outcome and next action are proposals until a human confirms them at triage.
- Do not invent `ai-inbox://` links; the custom URL handler is deferred.

## Tool notes

- **Source data:** MoneyMoney/Moneypenny tools (`list_statements`, `read_statement`, `search_transactions`, `list_payments`) are the source for financial items. Re-verify dates and amounts before creating reminders.
- **Projection writes:** the embedded Swift EventKit helper (`swift/AIInboxReminders.swift`) creates, updates, deletes, and lists reminders only in the configured AI Inbox list; never call calendar or reminder APIs directly.
- **Migration writes:** `ai-inbox migrate` is the only path that uses the legacy CalDAV adapter to clean the old AI Inbox calendar; it keeps unknown events and events for items whose reminder projection failed.
- **All-day due dates:** EventKit date-only components represent all-day due dates; keep the real past date.

## Definition of done

- An unshared iCloud Reminders list **AI Inbox** exists and syncs to iPhone and Mac.
- The sync point writes only to the AI Inbox Reminders list through the EventKit helper.
- Create, edit, delete, and reconcile work against Reminders and sync to iPhone and Mac.
- The global `ai-inbox` skill is installed and the `AGENTS.md` policy is in place.
- The weekly review event exists.
- The sync-point store from ADR-0003/0004 exists and has a record for every triaged source; the YAML ledger is not used operationally.
- Re-running the same source does not recreate an item recorded as `dismissed`, `deferred`, `waiting`, `promoted`, or `done`; undated waiting/someday items remain visible until triaged.
- The weekly review view exposes untriaged, waiting-for, tickler-due, someday/maybe, and overdue items.
- At least one real item has been created, verified, clarified if needed, and then promoted, deferred, dismissed, or completed with a decision record in the sync-point store.
- Legacy migration is clean: open items exist in Reminders, `migrate` reports no errors or unknown events, the AI Inbox calendar has been deleted, and legacy CalDAV settings/password were removed if no longer needed.
- The final Reminders list name is recorded in the repository documentation.
