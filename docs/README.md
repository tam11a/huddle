# huddle documentation

huddle is a local-first scrum board and stand-up assistant for one developer working with Claude Code. One Rust binary serves a CLI, an MCP server and a terminal board over one SQLite file. These documents record what huddle must do, why, and how it is built, as of **version 0.7.0** (commit `7f50a2a`, 1 Nov 2026).

## Layout

```
docs/
├── README.md                          this index
├── roadmap.md                         releases 0.8 to 1.0
├── releasing.md                       how to cut a release: version, changelog, tag
├── requirements/
│   ├── business-requirements.md       BRD: why, for whom, success measures
│   ├── product-requirements.md        PRD: principles, journeys, features, scope
│   ├── functional-requirements.md     FR: testable behaviour, by area, with status
│   ├── non-functional-requirements.md NFR: privacy, reliability, performance, usability…
│   └── technical-requirements.md      TR: toolchain, data, interfaces, build, release
├── architecture/
│   ├── system-architecture.md         context, components, modules, deployment
│   ├── data-model.md                  schema, entities, event log, migrations
│   ├── flows.md                       sequence diagrams of the key flows
│   └── decisions.md                   design decisions and their trade-offs
└── reviews/
    ├── 2026-12-review.md              issues found, market comparison, improvement plan
    ├── 2026-12-audit.md               line-by-line code audit and fix order
    ├── 2026-12-reaudit.md             re-audit after the audit fixes: data, board, interfaces
    └── 2026-12-tui-ux-review.md       terminal board UX gaps and the 1.1 fixes
```

## Documents

| Document | Answers |
|---|---|
| [Business requirements](requirements/business-requirements.md) | Why huddle exists, for whom, how success is judged |
| [Product requirements](requirements/product-requirements.md) | What the product does: principles, user journeys, features by surface, scope |
| [Functional requirements](requirements/functional-requirements.md) | What each part must do, testably, with status |
| [Non-functional requirements](requirements/non-functional-requirements.md) | The qualities it must have, with status |
| [Technical requirements](requirements/technical-requirements.md) | Toolchain, dependencies, storage, interface contracts, build and release |
| [System architecture](architecture/system-architecture.md) | How the binary is put together and where it runs |
| [Data model](architecture/data-model.md) | Tables, relationships, the event log, migrations |
| [Key flows](architecture/flows.md) | Step-by-step sequences: task moves, stand-up, commit hook, session start, board loop |
| [Design decisions](architecture/decisions.md) | Why it is built this way, and what each choice costs |
| [Roadmap](roadmap.md) | What ships next, in what order |
| [Releasing](releasing.md) | How to set the version, write the changelog and tag a release |
| [Review, Dec 2026](reviews/2026-12-review.md) | Bugs, gaps, competitor features, improvement list |
| [Code audit, Dec 2026](reviews/2026-12-audit.md) | 55 more issues from a line-by-line audit, with a fix order |
| [Re-audit, Dec 2026](reviews/2026-12-reaudit.md) | 41 issues found after the audit fixes, with a fix order |
| [Terminal board UX review, Dec 2026](reviews/2026-12-tui-ux-review.md) | 12 places the board makes you work too hard, and the 1.1 fixes |

**Reading order:** business requirements say why; product requirements turn that into journeys and scope; the functional and non-functional lists state testable behaviour and qualities; technical requirements and architecture say how the code meets them.

## Conventions

**Requirement IDs**

| Prefix | Document | Example |
|---|---|---|
| `BR-n` | Business requirements | BR-1 |
| `PR-n` | Product requirements | PR-3 |
| `FR-AREA-n` | Functional requirements | FR-TASK-2 |
| `NFR-AREA-n` | Non-functional requirements | NFR-PRIV-1 |
| `TR-AREA-n` | Technical requirements | TR-DATA-4 |
| `ADR-n` | Design decisions | ADR-3 |

**Status values**

| Status | Meaning |
|---|---|
| Done | Shipped in 0.7.0 |
| Partial | Shipped with a known gap, named in the requirement |
| Planned | On the roadmap, not built |

**Code references** use `path:line` at commit `7f50a2a`, for example `src/board.rs:523`.

**Diagrams** are Mermaid code blocks; GitHub and most Markdown viewers render them.

## Keeping these documents current

- Change a requirement's status in the same commit that ships or removes the behaviour.
- Add new requirements at the end of their area; never reuse an ID.
- When a migration, MCP tool, command or hook is added, update [technical-requirements.md](requirements/technical-requirements.md), [data-model.md](architecture/data-model.md) or [system-architecture.md](architecture/system-architecture.md) in the same commit.
- Record a significant design choice as a new ADR in [decisions.md](architecture/decisions.md).
