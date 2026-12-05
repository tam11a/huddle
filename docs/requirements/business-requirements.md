# Business requirements (BRD)

huddle exists so a developer spends under a minute on status reporting while Claude keeps their task board accurate. It grew out of Charlie, the author's AI co-worker, and keeps Charlie Lite's schema so the two stay compatible.

Part of the [huddle documentation](../README.md). Version covered: 0.7.0.

## Problem

- **Stand-ups are rebuilt from memory.** Developers reconstruct yesterday from git logs, chat and recall each morning, and the result is often incomplete.
- **Boards drift from reality.** Moving cards is a chore, so boards say "doing" long after work has stopped or finished.
- **AI agents work without a shared record.** Claude Code sessions start cold; without a board they can't tell what is in flight, blocked or overdue.
- **Team trackers are too heavy for one person.** Jira or Linear bring accounts, cloud sync and process that a solo developer's personal list doesn't need.

## Business goals

| ID | Goal |
|---|---|
| BR-1 | Produce a ready-to-paste stand-up (Yesterday, Today, Blockers) in one request, built only from recorded facts |
| BR-2 | Keep the board accurate with little manual effort: Claude and git commits move tasks as work happens |
| BR-3 | Give Claude the context of what is in flight at the start of every session |
| BR-4 | Keep all data on the user's machine, with no account and no network service |
| BR-5 | Show the developer how their work flows: throughput, cycle time, blocked time, sprint progress |
| BR-6 | Install and run with one binary on macOS, Linux and Windows |
| BR-7 | Stay usable without Claude, through a terminal board and a plain CLI |

## Users and stakeholders

| Who | Need |
|---|---|
| Solo developer using Claude Code (primary) | Fast stand-ups, a board that stays true, a plan for the day |
| Developer on a team that runs stand-ups in Slack or Teams | A paste-ready update that matches what they really did |
| Freelancer across several client repos | Per-project tracking, time spent, a weekly review per client |
| Claude, as the agent using the tools | Unambiguous tool contracts, complete data, clear rules on what it may change |
| Maintainer (tam11a) | A small codebase that is easy to change and release |

## Market position

huddle competes with three groups:

| Group | Examples | What they do better today |
|---|---|---|
| Agent task servers | Task Master AI, Backlog.md, Shrimp, Claude Code plugin boards | Task dependencies, "next task" recommendations, acceptance criteria, sync with Claude Code's own task list |
| Terminal task tools | Taskwarrior, dstask, Timewarrior | Urgency scoring, contexts, git-backed sync, retroactive time entries |
| Team trackers | Linear, Plane, GitHub Projects | Pull-request automation, sprint rollover, capacity planning |

huddle's differentiators are a local-first board, a real terminal UI, stand-ups written from board facts *and* commits, and the rule that Claude may word things but may not invent tasks. Its main gaps are task dependencies, acceptance criteria, pull-request automation and prebuilt installers. The full comparison, with sources, is in [the December 2026 review](../reviews/2026-12-review.md#5-what-similar-tools-do).

## Success measures (proposed targets)

These targets are proposals for the maintainer to confirm. huddle collects no telemetry, so they are checked by hand or from the user's own board.

| Measure | Target | Goal |
|---|---|---|
| Time from "scrum" to a paste-ready stand-up | Under 30 s | BR-1 |
| Stand-up items not traceable to a task, commit or note | Zero | BR-1 |
| Tasks in doing with no move for 5+ workdays | Fewer than 2 at any time | BR-2 |
| Install to first task on a clean machine | Under 5 min, no Rust toolchain (after prebuilt binaries ship) | BR-6 |
| Regressions caught before release | All tests pass in CI on Linux, macOS and Windows | BR-6 |

## Constraints

- One maintainer, so features must stay small and well tested.
- No server, no account, no telemetry.
- Migration 1 must stay identical to Charlie Lite's schema.
- Claude Code plugin, MCP and hook formats are set by Anthropic and can change.
- MIT licence.

## Assumptions

- The user runs Claude Code or another MCP client on the same machine as the board.
- Each registered project is a local git repo with `user.email` set.
- One person writes to a board. Concurrent writers are rare: the terminal board and Claude at the same moment.

## Risks

| Risk | Effect | Mitigation |
|---|---|---|
| Installing needs a Rust toolchain | Few people try it | Ship prebuilt binaries ([roadmap](../roadmap.md) 0.8) |
| Claude writes a stand-up item with no fact behind it | Trust is lost | Rule in the skill and MCP instructions; facts-only tool output |
| Two board files in use without the user knowing (`SCRUM_DB` set only for Claude) | Stand-ups miss commits and moves | A config file read by every entry point (roadmap 0.8) |
| Claude Code changes its hook or plugin formats | Session context or install breaks | Keep hooks thin; check against current docs each release |
| A board grows past 1,000 tasks | The terminal board hides tasks | Paging and FTS5 search (noted in the code) |

## Traceability

| Goal | Met by |
|---|---|
| BR-1 | FR-FACT-1, FR-PROJ-4, FR-NOTE-2, PR-1, stand-up ritual |
| BR-2 | FR-PROJ-3, FR-HOOK-1, FR-TUI-7, PR-2 |
| BR-3 | FR-HOOK-1, FR-MCP-4 |
| BR-4 | NFR-PRIV-1, NFR-PRIV-2, TR-DATA-1 |
| BR-5 | FR-FACT-2, FR-SPR-3, FR-TIME-3 |
| BR-6 | NFR-PORT-1, NFR-USE-3, TR-REL-1 |
| BR-7 | FR-CLI-1, FR-TUI-1 to FR-TUI-6 |
