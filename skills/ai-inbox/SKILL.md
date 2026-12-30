---
name: ai-inbox
description: Capture, query, review, and triage AI-discovered reminders and follow-ups in the shared local AI Inbox. Use when a workspace discovers a time-bound item (deadline, renewal, payment, reply, waiting item), or when the owner asks for the weekly review, to check whether an item is known, add it, list items, record a confirmed triage decision, reconcile the inbox Reminders list, or back up the store.
---

# AI Inbox

AI Inbox is a local macOS sync point for AI-discovered reminders and follow-ups. Its core rule is **AI proposes, human promotes**: the sync point stores items in SQLite, projects open items into the unshared iCloud Reminders list **AI Inbox** through a Swift EventKit helper, and remembers triage decisions so later scans do not recreate items. The AI Inbox list is a staging area, not a trusted list; the owner promotes keepers by moving the reminder to a human Reminders list or creating a confirmed event in `Familie`, `Privat`, or `Arbeit` in Calendar.app.

## First checks

1. Run `ai-inbox --version` to confirm the CLI is on `PATH`.
2. If `ai-inbox` is missing, install it from the repository once on the Mac: `git clone https://github.com/suhlig/ai-inbox && cargo install --path ai-inbox --locked`, then run `ai-inbox --version`. Do not download an unknown binary and do not copy credentials into the workspace.
3. Run `ai-inbox doctor` (alias `validate`) before first use or when behavior is unexpected. Treat `"ok": false` or warnings as setup problems to report; an item can still be captured while Reminders is unavailable, with an explicit pending projection.
4. Run `ai-inbox --help` or `ai-inbox <command> --help` if the installed version differs from this skill.

## Hard rules

- Use only the `ai-inbox` CLI (or a future MCP adapter that serves the same core). Never open the SQLite database directly; its default path is `~/Library/Application Support/ai-inbox/inbox.sqlite`.
- Never create, update, or delete calendar events or reminders directly. Only the sync point writes to the unshared Reminders list **AI Inbox**, and only to that list.
- Never write to human Reminders lists, `Familie`, `Privat`, `Arbeit`, external feeds, or the legacy AI Inbox calendar; only `ai-inbox migrate` may clean migrated legacy calendar events when the owner asks to retire that calendar.
- Never edit config or secret files (`config.toml`, legacy `caldav-password`) and never ask the owner to paste secrets into chat.
- Capture only AI-discovered items with a stable `source_key`; never capture human-authored tasks or build a GTD project/context tracker.
- Only a human decides. AI may propose `outcome`, `next_action`, dates, and dispositions, but record a triage decision only after the owner confirms it conversationally.
- Never delete or move an AI Inbox reminder by hand; record the decision through the sync point first. The sync point removes an AI Inbox reminder only after `dismissed` or `done` is safely stored; for `promoted`, the owner moves the reminder or creates a calendar event and the sync point never touches human lists or calendars.
- Keep names and bodies free of sensitive identifiers (no IBANs, account numbers, or amounts); names appear on lock screens and widgets.
- Ask the owner before creating more than 3 reminders in one run.

## Source keys

Derive `source_key` from the source, not from the reminder name; it must be non-empty, at most 256 characters, and contain no whitespace or control characters. Examples: `consorsbank:doc:638`, `norisbank:statement:2026-11-30`, `moneymoney:transaction:32156`, `invoice:wackenhut:8130006`, `feed:<event-uid>`. A revised or new document gets a new key and may legitimately be raised again.

## Workflow

### 1. Check before capturing

```sh
ai-inbox check --source-key "consorsbank:doc:638"
```

Use the returned `action`: `create` means unknown, so add it; `exists` means it is already open and `add` keeps it and retries a pending projection if needed; `skip` means `promoted`, `dismissed`, or `done` (do not recreate); `wait` means `deferred` or `waiting` with a future `recheck_after` (wait); `recheck` means the recheck date has arrived and `add` resurfaces it.

### 2. Capture an item

```sh
ai-inbox add \
  --source-key "consorsbank:doc:638" \
  --source "Consorsbank" \
  --source-date "2026-10-15" \
  --title "AGB zustimmen" \
  --category "Finanzen" \
  --due-date "2026-12-16" \
  --source-url "file:///path/to/statement-638.pdf" \
  --source-url "https://example.com/context" \
  --outcome "AGB-/PLV-Änderung akzeptiert" \
  --next-action "Online-Banking öffnen und zustimmen"
```

`--source`, `--source-date`, and `--title` are required. `--title` is the action phrase used in the reminder name `[AI][<Kategorie>] <Aktion> – <Quelle>`; do not add the `[AI]` prefix yourself. `--due-date` is the action-by date and may be omitted for undated items; undated waiting and someday items appear in the AI Inbox list without a due date. `--source-url` is an optional durable source link (`file://`, `message://`, `https://`) and may be repeated; the reminder URL field gets the first link and every link appears in the body as `Quelle-Link: <url>`; no `ai-inbox://` links yet. `--outcome`, `--next-action`, and `--waiting-on` are optional AI proposals until the owner confirms them at triage. `--dry-run` shows what would happen without writing. `add` is idempotent by `source_key`; if the returned `projection_status` is pending or `projection_error` is non-null, the item is safely stored but the reminder projection is still pending. Reminder due dates are all-day and keep real past dates; Reminders shows overdue naturally.

### 2a. Update source links on an existing item

```sh
ai-inbox set-sources \
  --source-key "consorsbank:doc:638" \
  --source-url "file:///path/to/statement-638.pdf" \
  --source-url "https://example.com/context"
```

`set-sources` replaces an item's durable source links; repeat `--source-url` for multiple links or use `--clear` to remove them. It works for promoted items too. Open items are re-projected so the reminder body and URL field update; promoted items stay promoted and their human reminder is never written by the sync point, so report the stored links to the owner if they want to add them to the human reminder manually.

### 3. Run the weekly review

```sh
ai-inbox review
```

The read-only review returns the queues `untriaged`, `due_and_overdue`, `waiting_for`, `tickler_due`, `someday_maybe`, and `orphaned_projections`, plus `counts`, `aging`, `projection_issues`, `reminders_checked`, and `reminders_error`. Present the queues to the owner, verify each source (statement, letter, transaction), clarify `outcome` and `next_action`, and apply the two-minute rule: if an action takes less than two minutes, the owner may do it now and have you record `done` with the reason.

Use `ai-inbox list` for ad-hoc queries:

```sh
ai-inbox list --state created
ai-inbox list --waiting-on "Bank"
ai-inbox list --due-from 2026-12-01 --due-to 2026-12-31
ai-inbox list --undated
ai-inbox list --source "Consorsbank" --history
```

#### Answering "what is open" ad hoc

`created` items with a future `due_date` are scheduled reminders, not work to start today. When the owner asks what is open, lead with what is actionable now: split into due and overdue (`due_date <= today`), upcoming (with due date and days remaining), waiting, and undated, and say plainly when nothing is due today. The same applies when the owner picks an item to work on: check its due date first, and if it is not due yet, state that and confirm whether they want to act early before starting.

### 4. Record confirmed decisions

```sh
ai-inbox decide \
  --source-key "consorsbank:doc:638" \
  --decision deferred \
  --reason "Owner wants to review the new price list first" \
  --recheck-after "2026-12-23" \
  --outcome "AGB-/PLV-Änderung geprüft" \
  --next-action "Online-Banking öffnen und zustimmen"
```

`--reason` is required. `--actor` defaults to `agent` (use `human` only when the owner runs the command themselves). `--recheck-after` is valid only for `deferred` or `waiting`. `decide` appends to the audit trail and runs the projection pass; inspect `desired_state`, `projection_status`, and `projection_error` in the result. `--dry-run` previews without writing.

Decision semantics:

- `promoted` — terminal for the AI Inbox; the owner has moved the reminder to a human Reminders list or created a confirmed calendar event. Never rewrite it and never recreate the source key.
- `dismissed` — trash or reference; no action ever.
- `deferred` — with `recheck_after` it is a tickler and resurfaces on that date; without it, someday/maybe and shown undated in the AI Inbox list and listed in review.
- `waiting` — waiting for another person or entity; optional `waiting_on`; with `recheck_after` it projects a follow-up on that date, and undated waiting items remain visible in the list without a due date.
- `done` — completed during triage, including the two-minute rule.

`promoted` is terminal for the AI Inbox; the CLI rejects further decisions on a promoted item. `set-sources` is the only metadata update allowed on promoted items.

### 5. Reconcile, migrate legacy calendar, and backup

```sh
ai-inbox reconcile
ai-inbox migrate
ai-inbox backup
ai-inbox verify-backup --file "/path/to/backup.sqlite"
```

`reconcile` is strictly read-only: it reports missing, stale, duplicate, orphaned, and unknown reminders in the AI Inbox list and never repairs or modifies anything. Run it during the weekly review and report drift to the owner.

`migrate` is a one-time owner-approved operation to retire the legacy AI Inbox calendar: it projects every store item to Reminders, removes matching legacy AI Inbox calendar events only when the reminder projection is safely stored, and keeps unknown events or events whose reminder projection failed. Show the returned counters and errors to the owner; do not run it routinely or delete calendar events by hand.

`backup` writes a verified local snapshot to `~/Library/Application Support/ai-inbox/backups/` or to `--to <path>`; `verify-backup` checks a file without modifying it. Restore always requires an explicit target and is an owner-approved recovery operation, not a routine agent step.

## Output and failure handling

All commands emit JSON on stdout; failures emit `{"ok":false,"error":"..."}` on stderr and exit non-zero. Do not print secrets or config contents. When Reminders is unavailable, `add` and `decide` still commit the store update and report a pending projection with `projection_error`; tell the owner the item is saved and will be projected later rather than retrying blindly or writing to Reminders directly. Retry with the same idempotent `add` or `decide` when the bridge is back, or run `ai-inbox doctor` to diagnose configuration, Reminders access, and list discovery.

## References

- Repository contract and ADRs: https://github.com/suhlig/ai-inbox (ADR-0008 covers the Reminders projection)
- Operations, reminder contract, and setup checklist: `docs/operations.md` in the repository.
