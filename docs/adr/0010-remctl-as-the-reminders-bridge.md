# ADR-0010: remctl as the Reminders bridge

- **Status:** Proposed (2027-01-01; open for discussion — the owner chose to continue with the embedded EventKit helper for now and revisit later)
- **Date:** 2027-01-01
- **Deciders:** Steffen (owner)
- **Related:** [ADR-0002](0002-implementation-language-and-runtime.md), [ADR-0005](0005-projection-and-outbox.md), [ADR-0008](0008-reminder-bridge-and-projection-surface.md), [ADR-0009](0009-reminders-lists-as-gtd-projects.md)

## Context

The Reminders bridge accepted in ADR-0008 is an embedded Swift EventKit helper: `build.rs` compiles `swift/AIInboxReminders.swift`, the binary is embedded in `ai-inbox`, extracted to `~/Library/Application Support/ai-inbox/bin/ai-inbox-reminders`, and spawned per operation. The helper holds its own macOS Reminders permission grant. It lists, creates, updates, and deletes reminders in the configured **AI Inbox** list only.

The owner has since installed **remctl**, a macOS Reminders CLI and MCP server. remctl runs its data commands in a signed capability host that holds the macOS permissions, reads the local Reminders database, and writes through EventKit or, with the owner's opt-in, ReminderKit. It already covers the whole surface the sync point needs and much more: per-list listing, create, field edits, delete, list resolution, sections, tags, subtasks, ordering and nesting, smart lists, templates, groups, and `doctor`.

That raised the fair question of whether `ai-inbox` is needed at all. The conclusion was: they solve different layers. remctl is the write path; `ai-inbox` is the ledger. Dropping `ai-inbox` would keep the writes and lose decision memory, source-keyed idempotency, triage queues, and the enforced write boundary. Dropping the *custom bridge* in favour of remctl loses nothing.

| Concern | `ai-inbox` store | remctl |
|---|---|---|
| "Already dealt with this" | `source_key` unique forever; `check` returns `create` / `exists` / `skip` / `wait` / `recheck` | none; a deleted reminder leaves no trace, so a later scan would recreate it |
| Idempotency | `add` is idempotent by source key, not title | title or marker string matching only |
| Decision memory | append-only decisions with actor, reason, `recheck_after`, `outcome`, `next_action`, `waiting_on` | notes, completion, flags; no history and no *why* |
| State semantics | `created`, `deferred` with/without date, `waiting`, `promoted` terminal, `dismissed`, `done` | due date, completion, list membership |
| Triage queues | `review`: untriaged, due/overdue, waiting-for, tickler-due, someday/maybe, orphaned projections, aging | `today`, `upcoming`, `overdue` |
| Write boundary | single writer; only the configured list; `promoted` terminal and rejected afterwards | any agent can write any list and any reminder |
| Crash/offline safety | store-first, `pending` with `projection_error`, read-only `reconcile` | direct write; a timeout can leave the outcome unknown |
| Cross-workspace contract | one CLI and one store shared by all workspaces | a generic Reminders API; conventions would be re-invented per workspace |

While waiting, the guidance is deliberately narrow: do not grow the Swift helper, and do not derive anything from its identifier space, so the swap stays the same size later.

## Proposal

`ai-inbox` keeps the store, state machine, review, reconcile, and backup, and deletes its own Reminders adapter. The `RemindersClient` trait in `src/reminders.rs` stays as the seam; a new `RemctlReminders` implementation replaces `EventKitReminders`.

### Bridge contract

The sync point is a program, not an agent turn, so it invokes the `remctl` CLI with `--json` rather than the MCP server.

| Trait method | remctl call |
|---|---|
| `list_reminders()` | `remctl show "<reminders_list_name>" --json` |
| `create_reminder(spec)` | `remctl add <name> -l "<list>" -d <due> -n <body> --json` |
| `update_reminder(id, spec)` | `remctl edit <id> --title <name> -n <body> -d <due> --json`, with `-d clear` to drop a due date |
| `delete_reminder(id)` | `remctl delete <id> --force --json` |

`RemoteReminder` maps as `name ← title`, `body ← notes`, `due_date ← dueDate` (all-day `YYYY-MM-DD`), `id ← id` (numeric, kept as a string), `completed ← completed`.

### URL-field rule (amends ADR-0008)

ADR-0008 puts the first durable source link in the reminder URL field and lists every link in the body as `Quelle-Link: <url>`. remctl's rich links accept only `http`, `https`, and app links; `file:` and other schemes are refused, and without `--private` a URL is appended to the notes instead.

Proposed amendment: source links live in the body `Quelle-Link:` lines, which is already the accepted fallback; the URL field carries the first link only when its scheme is `http` or `https`, written with `--private --url`. `file://` links (the normal case for statements and letters) stay body-only. As a consequence, `reminder_matches_spec` and `ReminderSpec::content_hash` must stop comparing the URL field, or every pass would see a stale reminder.

### Identifier space

The helper stores `EKReminder.calendarItemIdentifier` (a UUID) in `projections.event_uid`. remctl's operative id is the numeric Reminders id; `remctl add --json` returns the UUID in `id` and the number in `numericId`, while `show --json` rows carry the numeric `id`. Stored `event_uid` values therefore become dead references after the swap.

No schema change is needed: `event_uid` stays a `TEXT` column and simply holds the numeric id. Existing rows are re-adopted through the `Quelle-ID:` marker, which `apply_present` and `apply_absent` already fall back to and `choose_canonical` handles with a missing stored id. Whether re-adoption is an explicit `ai-inbox adopt` step or the silent rewrite the next projection performs is an open question below.

### Write boundary

The Swift helper could not see or delete a reminder outside the configured list. remctl accepts any numeric id, so the adapter must preserve the invariant itself: operate only on ids returned by the configured list's listing in the same pass, and check the row's list membership before any write. The skill states the matching rule: agents never touch the **AI Inbox** list through remctl; only the sync point projects there.

### Doctor and failures

`probe_reminders` currently detects a missing list from the helper's `list_not_found` code. remctl reports an unknown or ambiguous list differently — including "several lists match" when two lists share a name — so the adapter maps those to the same code and may need the resolved list id. A missing or unready remctl capability host is reported as a bridge failure, not a store failure, keeping the existing pending-projection behaviour.

### Removed by this change

`swift/AIInboxReminders.swift`, `build.rs`, the `include_bytes!` and helper extraction in `src/reminders.rs`, the `AI_INBOX_REMINDERS_HELPER` override, and the sync point's own macOS Reminders permission grant. The stale `~/Library/Application Support/ai-inbox/bin/ai-inbox-reminders` file holds that grant and is removed from the owner's machine. Tests keep working: the projection unit tests use the in-memory `FakeReminders`, and `tests/cli.rs` switches its fake helper script for a fake `remctl` on a configured path.

### Deployment order

1. This ADR is accepted or amended first; it is the only part that changes the reminder contract.
2. Implement `RemctlReminders` behind the existing trait and swap the three `EventKitReminders::from_config` call sites in `src/cli.rs` and the probe in `src/doctor.rs`.
3. Port `tests/cli.rs` to a fake remctl and run `cargo test`; idempotency, adoption, duplicates, pending/retry, and reconcile are covered without a real Reminders.
4. One real pass on the owner's Mac: `ai-inbox doctor`, `ai-inbox reconcile`, and a single item's re-adoption.
5. Delete the Swift helper, `build.rs`, and the embedded-binary plumbing last.

## Related work

remctl exposes list lifecycle (create, rename, remove), sections, tags, subtasks, ordering and nesting, and smart lists through EventKit and ReminderKit. That overlaps with several EventKit constraints ADR-0009 asks to verify before its managed-list work — list creation, reminder movement between lists, sections and tags, manual ordering. Adopting remctl would answer or narrow those questions, with the caveat that the richer fields come from a private framework that can drift between macOS releases.

## Open owner questions

- Is the swap wanted at all, or is the embedded helper good enough to keep indefinitely?
- Should `file://` source links stay body-only as proposed, or should the URL field keep carrying them (which would keep an EventKit write path alive for links)?
- Should re-adoption rewrite `event_uid` silently on the next projection, or be an explicit `ai-inbox adopt` with a report?
- Should `config.toml` gain `remctl_path` and an optional `reminders_list_id` to disambiguate duplicate list names?
- Does this ADR wait for ADR-0009, or proceed independently of the managed-list work?

## Consequences

- If accepted, this ADR amends ADR-0008's bridge decision (remctl instead of the embedded Swift helper) and its URL-field rule; the store-first projection, marker, and reconcile semantics of ADR-0005 and ADR-0008 are unchanged.
- The sync point loses its own macOS permission grant and stops depending on the Swift toolchain at build time; remctl's capability host becomes the only Reminders permission holder.
- The single-writer invariant becomes a checked convention in the adapter and a rule in the skill instead of a structural property of the helper.
- `ai-inbox` becomes a smaller binary whose justification is the ledger only.
- Implementation is deferred: the owner decided on 2027-01-01 to continue with the embedded EventKit helper for now and revisit this ADR later. Nothing in this repository changes until then.
