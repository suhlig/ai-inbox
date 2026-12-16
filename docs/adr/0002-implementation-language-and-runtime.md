# ADR-0002: Implementation language and runtime

- **Status:** Accepted (2026-12-15: Rust; macOS-only first version; CLI with JSON first; MCP adapter later; bundled SQLite via `rusqlite`)
- **Date:** 2026-12-14
- **Deciders:** Steffen (owner)
- **Related:** [ADR-0001](0001-purpose-scope-and-characteristics.md), [ADR-0003](0003-persistence-and-data-model.md), [ADR-0004](0004-integration-surface-and-discovery.md)

## Context

The sync point is a small, local, security-sensitive piece of software. It owns a persistent store, talks to iCloud CalDAV (with optional Home Assistant connectivity checks), validates records, enforces the state machine, and is called by agents from many separate workspaces. It needs to be reliable and easy to run without per-workspace setup.

The owner is not fond of Python. The existing Python scripts in `finanzanalyse` are data-analysis scripts; they do not dictate the implementation language of this component. The owner is leaning toward **Rust or Go** and wants to know whether libraries that exist only in other languages would make a big difference. The macOS host currently has Go, Rust, Node, Ruby, Swift, and `sqlite3` available, so there is no tooling constraint forcing a particular choice.

The owner has also decided (2026-12-14) that the code lives in this dedicated `ai-inbox` repository, separate from `finanzanalyse`, with the live database in a separate data location and the CLI or MCP server as the canonical access path. That does not change the language criteria, but it reinforces the preference for a small, self-contained implementation with reproducible builds.

Owner decisions (2026-12-15): Rust; macOS-only target for the first version; CLI with JSON first; MCP adapter later; bundled SQLite via `rusqlite`.

## Decision drivers

- Single-binary or near-zero runtime setup for use across workspaces.
- Strong SQLite support with transactions, constraints, WAL, and migrations.
- Good HTTP and JSON client support for Home Assistant and, if needed, WebSocket, CalDAV, or iCloud.
- Good CLI ergonomics and structured JSON output.
- Straightforward testing and reproducible builds.
- A good fit for a small domain model; this is not a performance-critical service.
- Cross-platform potential: macOS now, Linux or Home Assistant host or containers later.
- Maintainability by the owner and by coding agents.
- A viable path to an MCP server or local HTTP API if the integration surface needs one.
- No hidden runtime dependency that every workspace must install and keep in sync.

## Options considered

| Language | Strengths | Costs and risks |
|---|---|---|
| **Go** | Single static binary; strong standard library for HTTP, JSON, and `database/sql`; excellent concurrency; pure-Go SQLite driver (`modernc.org/sqlite`) or CGO (`mattn/go-sqlite3`); easy cross-compilation; fast startup; toolchain present. | More verbose than Ruby or TypeScript; SQL driver choice; MCP libraries less mature than Node; owner may not know it. |
| **Rust** | Strongest correctness and type safety; single binary; `rusqlite` with bundled SQLite; `clap` for CLI; `reqwest` for HTTP; `serde` for JSON/YAML; MCP crates exist; toolchain present. | Slower iteration and compile times; steeper learning curve; more ceremony for a small tool; some ecosystem areas are less mature than Go; owner may not know it. |
| **TypeScript / Node** | Fast development; the most mature MCP SDK ecosystem; excellent JSON support; `better-sqlite3` or `node:sqlite`; many CLI libraries; Node present. | Requires Node/npm runtime and dependency management; native SQLite module builds; larger supply-chain surface; packaging a standalone binary is less natural. |
| **Ruby** | Pleasant for small tools; YAML built in; `sqlite3` gem; custom Ruby 4.0.10 present. | Gem and runtime management; `sqlite3` needs a native extension; weaker MCP and agent ecosystem; less compelling for a standalone operational binary. |
| **Swift** | Native macOS; EventKit could write iCloud calendars and Apple Reminders directly without Home Assistant; SQLite C API; Swift Package Manager; toolchain present. | macOS-only; TCC and calendar permission prompts; weaker server and MCP ecosystem; coupling to Apple's EventKit model; less attractive if the sync point later runs on Linux or Home Assistant. |
| **Python** | Already used for the finance scripts; rich ecosystem, including the `caldav` library. | Owner explicitly does not want Python for this; runtime and venv management; less attractive for a small standalone binary. |
| **Shell / Make scripts** | Minimal setup. | No adequate transactional, schema, or concurrency guarantees; rejected. |

## Library and ecosystem check

The owner asked whether libraries that exist only in other languages would change the choice. For the architecture we are proposing, the answer is no decisive gap: the external integration is primarily Home Assistant's HTTP/JSON API, the store is SQLite, and the CLI is a small process. The relevant areas are:

- **SQLite:** Rust has `rusqlite` (with bundled SQLite) and `sqlx`; Go has `database/sql` with `modernc.org/sqlite` or `mattn/go-sqlite3`. Both are mature enough for ACID transactions, WAL, constraints, and migrations.
- **HTTP, JSON, and WebSocket to Home Assistant:** Rust has `reqwest`, `serde`, and WebSocket crates; Go has the standard `net/http`, `encoding/json`, and mature WebSocket libraries. No language-specific Home Assistant client is required, since Home Assistant exposes REST and WebSocket APIs. Python's `homeassistant` package is aimed at custom components, not external clients, and is not a reason to use Python here.
- **CLI and configuration:** Rust has `clap`; Go has `cobra` or the standard `flag` package. Both handle structured output and subcommands cleanly. Keychain integration exists in both (`keyring` in Rust, `go-keyring` in Go), or configuration can live in a restricted file.
- **CalDAV / iCloud:** If the sync point talks to iCloud directly, Go's `emersion/go-webdav` is more mature than Rust's CalDAV client options; Python's `caldav` library is also mature but ruled out by language preference. At decision time the design delegated iCloud/CalDAV to Home Assistant, so this was a watch item. Home Assistant's CalDAV integration proved insufficient for updates and deletes (ADR-0007); the implemented Rust adapter uses `ureq` and `quick-xml` directly against iCloud and covers the required REPORT, PUT, and DELETE operations, so the caveat did not overturn the language choice. Revisiting the adapter design remains reasonable if broader WebDAV features are later needed.
- **MCP:** TypeScript has the most mature MCP SDK and the richest feature coverage. Rust and Go have usable MCP libraries (including official or community SDKs) sufficient for a thin adapter exposing a handful of tools such as `check`, `add`, `list`, `decide`, and `reconcile`. If the MCP server were the primary interface with complex resources, sampling, OAuth, or streaming requirements, TypeScript would have an edge; for our thin adapter, it is not decisive.
- **Apple EventKit / Reminders:** EventKit is an Apple platform API available through Swift/Objective-C (and bridged languages). If we later want a native Apple Reminders bridge or direct EventKit access, a small Swift helper is the natural adapter. That is a reason for a possible Swift helper component, not a reason to make the whole sync point Swift.
- **Data analysis:** The existing finance analysis scripts use Python and numerical/plotting libraries; that workload is separate from the sync point and does not constrain this decision.

Conclusion: **Rust and Go are both viable, and no library that exists only in another language makes a big difference for the planned architecture.** Go has a slight edge in direct CalDAV/WebDAV and lower operational complexity; Rust has a slight edge in type safety and long-term correctness guarantees; TypeScript has an edge only if MCP-first becomes a rich primary interface; Swift is needed only for native Apple event/reminder adapters.

## Decision (accepted 2026-12-15)

Use **Rust** for the sync point. The first version targets **macOS only** and should be a small, self-contained binary. The CLI with JSON output is the first interface; the thin MCP adapter comes later. Go, TypeScript, Ruby, Swift, and Python remain documented above as considered alternatives.

Regardless of language, keep the domain logic in a small core package with adapters for storage and calendar access (iCloud CalDAV, with optional Home Assistant connectivity checks), and keep the external contract (commands or tools, JSON shapes, error semantics) language-neutral.

## Consequence analysis

- **Go:** fastest path to a portable, dependency-free binary; straightforward to test and deploy; good enough MCP/HTTP story; accepts more verbose code and a SQL driver decision.
- **Rust:** strongest safety and long-term rigor; pays with more development time and complexity; best if the owner values correctness guarantees over iteration speed.
- **TypeScript/Node:** best if MCP-first ergonomics matter more than a standalone binary; introduces Node runtime and dependency management across the host.
- **Ruby:** comfortable for a small tool; requires gem management and native SQLite; weaker fit if the tool later needs broad agent/MCP integration.
- **Swift:** attractive for Mac-only native EventKit/Reminders access; weak if the tool should also run on Linux or near Home Assistant.
- **Chosen direction:** Rust, macOS-only first version, single-binary target, CLI-first JSON interface, MCP adapter later.

## Remaining questions

Resolved 2026-12-15: Rust; macOS only for the first version; CLI with JSON first; MCP adapter later; bundled SQLite via `rusqlite`.

Resolved 2026-12-16: the sync point talks directly to iCloud CalDAV and Home Assistant is optional and read-only (ADR-0007). The direct Rust adapter covers the required operations.
