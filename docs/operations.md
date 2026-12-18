# AI Inbox review runbook

This is the hands-on runbook for the owner. It covers what you do, what the agent does, and what to expect. Technical design lives in the [ADRs](adr/README.md); agent workflow lives in the `ai-inbox` skill.

## What you'll see

- An unshared iCloud Reminders list called **AI Inbox**.
- New items appear there automatically. Names look like `[AI][Finanzen] Aktion – Quelle`; the body carries the source, source date, deadline, action, and any clarification details.
- Due dates are real action-by dates, even when they are in the past; Reminders shows overdue naturally. Undated waiting and someday items remain in the list without a due date.
- When source links were provided, the first opens from the reminder's URL field and every link is listed in the reminder body as `Quelle-Link: <url>`.
- Your own Reminders lists and calendars are never written by the AI. The AI Inbox list is a staging area, not your trusted task list.

## Roles

- **You:** verify the source, make the decision, do two-minute actions, and move keepers into your own Reminders lists or Calendar.
- **Agent:** runs the review, records your confirmed decisions, reconciles the list, and takes backups. The agent never moves or deletes your human reminders or calendar events.
- You do not need to type CLI commands. Talk to the agent; it records decisions only after you confirm them.

## Weekly review (15 minutes)

Do this once a week — a repeating 15-minute event in your `Privat` calendar helps. Open Reminders to the **AI Inbox** list and ask the agent to run the AI Inbox weekly review. The agent runs `ai-inbox review` and walks you through its queues:

- **Untriaged:** new items you have not decided on yet.
- **Due and overdue:** untriaged items whose action-by date has arrived or passed.
- **Waiting for:** things you are waiting on from someone else.
- **Tickler due:** deferred items whose recheck date has arrived.
- **Someday/maybe:** deferred items with no date (they stay in the list without a due date).
- **Orphaned projections:** anything out of sync between the store and the Reminders list.

For each item, go through these steps:

1. **Verify the source.** Open the underlying statement, letter, transaction, or link and confirm the item is real and the date is right.
2. **Decide what it is.** Use the table below; the agent records the decision after you confirm it in words.
3. **Check what happened.** The reminder should then update, move, or disappear as described in the last column.
4. **Apply the two-minute rule.** If an action takes less than two minutes, do it now and tell the agent it is done.

| Your decision | What you do | Tell the agent | What you should see |
|---|---|---|---|
| **Promote** | Move the reminder into one of your own Reminders lists, or create a confirmed event in `Familie`, `Privat`, or `Arbeit` in Calendar. | "Promoted — I moved it to …" | The reminder leaves AI Inbox; the `[AI]` prefix and details stay with it; the AI never touches it again. |
| **Done** | Do the action during the review (or it was already done). | "Done." | The reminder disappears from the AI Inbox list. |
| **Defer to a date** (tickler) | Pick the date you want to see it again. | "Defer until YYYY-MM-DD." | The reminder gets that due date and resurfaces on it. |
| **Someday/maybe** | Decide there is nothing to do now and no date to pick. | "Someday/maybe." | The reminder stays in the AI Inbox list without a due date and appears in the review. |
| **Waiting for** | Say who or what you are waiting on; optionally set a follow-up date. | "Waiting on …; follow up YYYY-MM-DD." | The reminder stays; it gets the follow-up date if you gave one, otherwise it remains undated in the list. |
| **Dismiss** | It is noise or reference only. | "Dismiss — noise/reference." | The reminder disappears from the AI Inbox list. |

Before you finish the review:

- Revisit **Waiting for**, **Tickler due**, and **Someday/maybe** and decide whether anything changed.
- Ask the agent to **reconcile** and **back up** the AI Inbox.
- Hide or collapse the AI Inbox list until next week if you prefer a clean view.

## Between reviews

- New AI-discovered items appear in the AI Inbox list automatically; you do not need to file them immediately.
- Do not edit, complete, move, or delete reminders in the **AI Inbox** list by hand. If you accidentally do, tell the agent in the same session so it can record the decision; otherwise the next scan may recreate the item.
- Once you promote something to your own Reminders list or Calendar, it is yours; the AI Inbox will not track it further.
- If an item is overdue, Reminders shows it as overdue on the real date; the AI does not push it to today or rename it.
- If a reminder is temporarily missing or the list looks out of sync, ask the agent to reconcile. The store — not the Reminders list — is the AI’s memory.

## What to expect from the agent

- The agent verifies and clarifies only AI-discovered items; it does not capture your own tasks or build a GTD project system.
- It never writes to your human Reminders lists, calendars, or external calendar feeds.
- If Reminders is temporarily unavailable, it still saves the item or decision and tells you the projection is pending; it retries later rather than writing to Reminders directly.
- It keeps names and bodies free of IBANs, account numbers, and amounts; names can show on lock screens and widgets.

## If something looks wrong

- **Reminders not updating or access warnings:** ask the agent to run `ai-inbox doctor`. If macOS is blocking access, allow the sync point in System Settings → Privacy & Security → Reminders.
- **Missing, duplicate, or unexpected reminders:** ask the agent to reconcile and report drift; do not delete or move items by hand.
- **Backups:** ask the agent to back up the AI Inbox store after the review. Snapshots are local; restore is an owner-approved recovery step, not routine.

## Setup checklist

Use this if you are setting up AI Inbox from scratch or rebuilding it.

1. **Create the list:** in iCloud Reminders, create an unshared list named **AI Inbox**; do not share it.
2. **Install:** the agent builds/installs `ai-inbox` from the repository and runs `ai-inbox doctor`.
3. **Grant access:** on the first run, allow the sync point full Reminders access when macOS prompts; verify the list is found in `ai-inbox doctor`.
4. **Skill and policy:** the agent installs the global `ai-inbox` skill and adds its policy to `AGENTS.md`.
5. **Weekly review:** create a recurring 15-minute “AI-Inbox weekly review” event in your `Privat` calendar.
6. **Record and back up:** confirm the Reminders list name is recorded, then ask the agent to take a backup.

## Technical references

- Projection surface, EventKit bridge, reminder contract, and calendar retirement: [ADR-0008](adr/0008-reminder-bridge-and-projection-surface.md).
- Purpose, scope, and GTD boundaries: [ADR-0001](adr/0001-purpose-scope-and-characteristics.md).
- Store, append-only decisions, projection ordering, and reconciliation: [ADR-0003](adr/0003-persistence-and-data-model.md), [ADR-0005](adr/0005-projection-and-outbox.md).
- Legacy CalDAV adapter: [ADR-0007](adr/0007-calendar-adapter-and-home-assistant-role.md).
- Agent rules and command reference: [`skills/ai-inbox/SKILL.md`](../skills/ai-inbox/SKILL.md) and `ai-inbox --help`.
