# ADR-0007: Calendar adapter and Home Assistant role

- **Status:** Accepted (2026-12-16; records the implemented calendar adapter: direct iCloud CalDAV, with Home Assistant optional and read-only; amended 2026-12-18: Home Assistant support removed from the codebase)
- **Date:** 2026-12-16
- **Deciders:** Steffen (owner)
- **Related:** [ADR-0002](0002-implementation-language-and-runtime.md), [ADR-0004](0004-integration-surface-and-discovery.md), [ADR-0005](0005-projection-and-outbox.md), [Operations](../operations.md)

## Context

The original proposal bridged the sync point to iCloud through Home Assistant's CalDAV integration (ADR-0006). ADR-0002 left the calendar adapter as a remaining question because Home Assistant's CalDAV integration may not cover update and delete operations. ADR-0005 requires create, update, and delete of one managed event per item, plus a marker search for adoption and reconciliation.

The implemented adapter (`src/calendar.rs`) talks directly to iCloud CalDAV using the app-specific password in the restricted `caldav-password` file. Home Assistant's CalDAV integration exposes event creation only (`supported_features: 1`); update and delete are not supported. The sync point itself needs no Home Assistant token or entity for calendar writes.

## Options considered

| Option | Pros | Cons |
|---|---|---|
| **Home Assistant CalDAV integration only** | One bridge and one credential location; HA can show the calendar. | HA supports event creation only; update and delete are not available, so projection updates, decision removal, and reconciliation cannot meet ADR-0005. Not viable for the sync point. |
| **Direct iCloud CalDAV adapter in Rust** | Full create, update, delete, marker search, and reconciliation; one writer; no HA dependency for the core flow; keeps the accepted Rust language choice. | The sync point holds the app-specific password directly; the adapter must implement enough CalDAV for iCloud; Rust CalDAV libraries are less mature than Go's, but a small `ureq`/`quick-xml` client is sufficient for the required REPORT, PUT, and DELETE operations. Chosen and implemented. |
| **Switch to Go for a mature CalDAV library** | Mature `emersion/go-webdav` support. | Changes an accepted language decision (ADR-0002) for a small adapter; not needed for the required operations. Rejected. |

## Decision

Use the **direct iCloud CalDAV adapter** in the sync point as the only calendar writer, configured with `caldav_url`, `caldav_username`, and `caldav_calendar_name` in `config.toml` and the app-specific password in the separate `0600` `caldav-password` file.

Home Assistant's CalDAV integration is **optional** and has no role in the sync point's write path. It may be configured only if the owner wants Home Assistant read visibility, dedupe against promoted events, or a daily digest of AI Inbox events. The optional `ha_url` and `calendar_entity` configuration and `ha-token` file enable the connectivity check in `ai-inbox doctor`; without them, Home Assistant is not contacted.

### Amendment (2026-12-18)

The owner no longer uses Home Assistant in this project, so Home Assistant support was removed from the codebase: the optional `ha_url`, `calendar_entity`, and `ha-token`/`AI_INBOX_HA_TOKEN_FILE` configuration, the `probe_ha` check and its `doctor` output, the `permissions.token` field, and the HA test fixture are gone. `calendar_id` remains the fixed value `calendar.ai_inbox` for projection bookkeeping. Home Assistant is not part of the sync point, its configuration, or its setup. Mentions of Home Assistant in earlier ADRs are historical context.

## Consequences

- Calendar create, update, delete, and reconciliation work through the direct CalDAV adapter and do not depend on Home Assistant being available.
- The owner may skip or remove the Home Assistant CalDAV integration; the AI Inbox calendar still syncs between iCloud, iPhone, Mac, and the sync point. Only the optional HA read visibility and digest automations would be lost.
- The app-specific password is held by the sync point regardless of whether Home Assistant also uses it. The owner enters it directly into the `0600` file and must not paste it into chat.
- The setup checklist in [operations documentation](../operations.md) records the calendar name; Home Assistant setup and verification were removed by the 2026-12-18 amendment.
- ADR-0002's remaining question about direct CalDAV is resolved: the Rust direct adapter met the need.
