# ADR-0006: Original proposal context and superseded choices

- **Status:** Accepted as historical record (2026-12-15) — current behavior is in the [README](../../README.md), [operations documentation](../operations.md), ADR-0001 through ADR-0005, and ADR-0007; superseded choices are marked below
- **Date:** 2026-12-15
- **Deciders:** Steffen (owner)
- **Related:** [ADR-0001](0001-purpose-scope-and-characteristics.md), [ADR-0002](0002-implementation-language-and-runtime.md), [ADR-0003](0003-persistence-and-data-model.md), [ADR-0004](0004-integration-surface-and-discovery.md), [ADR-0005](0005-projection-and-outbox.md), [ADR-0007](0007-calendar-adapter-and-home-assistant-role.md), [README](../../README.md), [Operations](../operations.md)
- **Origin:** the original `ai-inbox-proposal.md` from 2026-12-13, now replaced by the README and this historical record

## Context

On 2026-12-13 the owner asked which upcoming family-finance event required action or a response. Home Assistant had no finance calendar; its only calendars were `calendar.burotag` (local_calendar, recurring office days) and `calendar.mahssias` (Husqvarna Automower schedule). The nearest real items were in MoneyMoney/Moneypenny (a Consorsbank AGB/fee consent, a pending transfer, pending card payments, standing orders, and a Tagesgeld promo). That exposed a gap: AI-discovered events had nowhere structured to go.

The requirements were:

- **a)** AI can add discovered events.
- **b)** iPhone and Mac remain the single trusted view of what matters.
- **c)** setup, permissions, and confusion stay under control.

At that time, the owner's iCloud calendars were not connected to Home Assistant, external iCal feeds were read-only subscriptions in iCloud, and MoneyMoney/Moneypenny was available as the source for financial documents and transactions.

## Original decisions (2026-12-13)

The original sketch chose:

- iCloud as the canonical store for calendar events, with one unshared **AI Inbox** calendar as the only AI-writable target.
- Home Assistant CalDAV as the bridge between the AI and iCloud.
- An append-only decision ledger to prevent recreation; deleting a calendar event is not a decision.
- A weekly human triage that promotes keepers into `Familie`, `Privat`, or `Arbeit`.
- External iCal feeds read-only; HA-local calendars stay HA-local; no per-topic AI calendars — categories go in event titles.
- A YAML ledger `ai-calendar-ledger.yaml` in the `finanzanalyse` repository and Python-flavoured tooling for the first sketch.
- Calendar layout, event contract, weekly triage, setup checklist, optional hardening, anti-patterns, and tool notes that now live in [operations documentation](../operations.md).

## Superseded choices

| Original choice | Current decision |
|---|---|
| YAML ledger `ai-calendar-ledger.yaml` in `finanzanalyse` | SQLite store in a separate application data directory, accessed only through the sync point ([ADR-0003](0003-persistence-and-data-model.md), [ADR-0004](0004-integration-surface-and-discovery.md)) |
| Python-flavoured tooling; early prototype | Rust, macOS only; prototype removed ([ADR-0002](0002-implementation-language-and-runtime.md)) |
| Agents writing to the calendar directly via HA/CalDAV | Sync point owns the store and AI Inbox writes; workspaces call the CLI with JSON; MCP adapter later ([ADR-0004](0004-integration-surface-and-discovery.md)) |
| Weekly triage as the only review notion | GTD-inspired weekly review with capture/clarify/organize/reflect semantics, optional clarification fields, tickler/someday/maybe ([ADR-0001](0001-purpose-scope-and-characteristics.md), [ADR-0003](0003-persistence-and-data-model.md)) |
| Calendar projection as a partial sketch | Dated items are projected immediately on add; inbox is private to the owner ([ADR-0001](0001-purpose-scope-and-characteristics.md)) |

Still current from the original sketch: the iCloud AI Inbox calendar, the single writable calendar rule, human promotion, the event contract, setup checklist, weekly review, and anti-patterns. Operational details are in [operations documentation](../operations.md).

## Observed finance items (2026-12-13)

These were observations from MoneyMoney, not calendar entries, and are kept only as historical examples.

| When | Item | Action / status |
|---|---|---|
| Wed 16.12.2026 | Consorsbank letter of 15.10.2026: new AGB and price list effective 16.12.2026 | Explicit consent requested: online banking → “Benachrichtigungen” → “Zu den AGB” → “Ich stimme zu” → “Freigeben”. |
| Since 02.12.2026 | 330,00 EUR transfer from clearing account to own account (reference omitted) | Still “Gesendet”, not booked after 11 days. Waiting for the bank. |
| Since 12.12.2026 | Two card payments: 24,10 EUR and 0,39 EUR | Pending booking. |
| Mon 28.12.2026 | 250 EUR standing order to Julian | Automatic. |
| Mon 04.01.2027 | Standing orders: 5 EUR Fischer, 150 EUR Schrimm/Werkstatt, 5 EUR Volksverpetzer | Automatic. |
| Until 15.03.2027 | Consorsbank 3,50 % p.a. Tagesgeld promo for new money (account reference omitted) | Opportunity, not a deadline. |

Negative confirmations: the norisbank deposit-insurance letter of 27.11.2026 explicitly needs no acknowledgement, and the Consorsbank Tagesgeld interest notice of 05.11.2026 needs no reply.

## Why the design fits the requirements

- **a) AI can add events:** one writable target, reachable through the calendar adapter. Under ADR-0004 the sync point wraps this path for validation, storage, and dedupe; no new ingestion pipeline.
- **b) iPhone/Mac stay the trusted view:** iCloud is canonical; the calendar bridge is not a second store. Everything appears in Calendar.app, and AI items are visibly marked and separate.
- **c) Low setup and low confusion:** one new calendar, one integration, one password, one policy, one decision store, one weekly review. No per-category calendars, no AI writes into shared calendars, no read-only feed becoming a write target.

## Consequences

- Historical context is preserved without keeping an obsolete proposal document in the repository.
- Current behavior is documented in the [README](../../README.md), the [ADRs](README.md), and [operations documentation](../operations.md); this ADR is not an implementation specification.
