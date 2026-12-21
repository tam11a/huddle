# Roadmap

Four steps took huddle from 0.7.0 to 1.0.0, released on 15 December 2026 as the first tagged release (0.8, 0.9 and 0.10 were never tagged on their own). Each one ships on its own, and each has an exit gate that must hold before the next starts. No dates are set; order matters more than timing for a one-maintainer project. Next is 1.1, a more comfortable terminal board.

Part of the [huddle documentation](README.md). The reasoning behind each item is in the [December 2026 review](reviews/2026-12-review.md).

```mermaid
flowchart LR
    v07["0.7.0<br/>board, MCP, TUI,<br/>sprints, time"]
    v08["0.8 Fix what's there<br/>scrolling, bugs,<br/>CI, binaries"]
    v09["0.9 Agent-native<br/>dependencies, next task,<br/>acceptance criteria"]
    v010["0.10 Git and sprints<br/>PR automation,<br/>sprint rollover"]
    v10["1.0.0 (now)<br/>config, themes,<br/>export, reminders"]
    v07 --> v08
    v08 -- "gate: no cut-off screens,<br/>CI green on 3 OSes" --> v09
    v09 -- "gate: Claude picks next task<br/>from the board alone" --> v010
    v010 -- "gate: a merged PR<br/>closes its task" --> v10
```

## 0.8: Fix what's there

| Item | Requirements |
|---|---|
| **Done:** scroll every overlay (help, stand-up, report, sprint): keys, mouse wheel, scrollbar, "↓ N more"; close only on `q`/`esc` | FR-TUI-5, NFR-USE-2 |
| **Done:** a full task page on `enter`: description, subtasks, time, notes, history | FR-TUI-4, FR-TUI-8 |
| **Done:** cursor editing, bracketed paste, multi-line descriptions, mouse | FR-TUI-8 |
| **Done:** a layout that works at 80×24 | NFR-USE-2 |
| **Done:** show any running timer in the header; quitting during focus stops its timer and says so | FR-TUI-6 |
| **Done:** fix repeat duplicates, subtask loops, "month" as Monday, past "fri" dates, re-closing sprints, `LIKE` wildcards | FR-TASK-7, FR-TASK-8, FR-CLI-3, FR-SPR-4 |
| **Done:** one config file read by every entry point (ends the `SCRUM_DB` split); `huddle config` | NFR-PRIV-3, TR-DATA-8 |
| **Done:** lists report totals and support paging (MCP and CLI); ISO dates and priority names in JSON | FR-TASK-5, FR-TASK-9 |
| **Done:** `list_notes`, `get_task` with notes and history; a trash list (MCP and CLI: `notes`, `show`, `list --deleted`) | FR-NOTE-3, FR-TASK-3 |
| **Done:** the CLI refuses stray words and short options instead of adding them to the title; the skill lists every option | FR-CLI-2 |
| **Done:** `git` calls time out (5 s a repo), commits are read once per `facts`, and the board's stand-up doesn't freeze | NFR-REL-5 |
| **Done:** commit hook falls back to `huddle.cmd` and says when it can't run | FR-PROJ-3, NFR-PORT-1 |
| **Done:** CI (test, clippy, fmt) on Linux, macOS, Windows; a release workflow for prebuilt binaries on a `v*` tag, with install scripts (the first tag is still to push) | NFR-MAINT-3, NFR-USE-3, TR-REL-4 |

**Exit gate:** no screen cuts content at 80×24, CI is green on all three operating systems, and a clean machine installs without Rust.

## 0.9: Agent-native

| Item | Requirements |
|---|---|
| **Done:** task dependencies (`blocked_by`) and a `next_task` tool with an urgency score | FR-TASK-10 |
| **Done:** acceptance criteria per task; an optional Definition of Done checked on done | FR-TASK-11 |
| **Done:** an `inbox` status for quick capture, cleared in "plan my day" | FR-TASK-12 |
| **Done:** Claude Code hooks: mirror TaskCreated/TaskCompleted (where a to-do names a task); a Stop hook for work with no task moved | FR-HOOK-2 |
| **Done:** rituals as MCP prompts; protocol version negotiation; JSON-RPC error codes; `structuredContent` | FR-MCP-5, NFR-COMP-2 |
| **Done:** board summary as an MCP resource; a lean tool set (`mcp_tools = "lean"`; the default stays `all`, since the rituals use the sprint and report tools) | FR-MCP-5 |

**Exit gate:** asked "what next?", Claude picks a task using only `next_task`, and a session that edits code without moving a task gets a reminder.

## 0.10: Git and sprints

| Item | Requirements |
|---|---|
| **Done:** branch names and pull-request events through `gh` (opt-in, `github = true`): opened → review, merged → done; `refs #12` links without moving | FR-PROJ-5 |
| **Done:** stand-ups include pull requests and reviews, not only commits | FR-FACT-1 |
| **Done:** sprints: edit, reopen, roll unfinished work into the next sprint, scope history, capacity from velocity | FR-SPR-3, FR-SPR-4, FR-SPR-5 |

**Exit gate:** merging a pull request that names a task moves it to done with no other action.

## 1.0: Polish and portability

| Item | Requirements |
|---|---|
| **Done:** config: work week, end-of-day time, focus length, theme, intro on/off | NFR-PORT-3 |
| **Done:** light theme, 256- and 16-colour fallbacks, non-colour signals for priority and overdue | NFR-A11Y-2, NFR-A11Y-3 |
| **Done:** time: manual entries, edit or discard, a cap on a forgotten timer, gaps in the report | FR-TIME-4 |
| **Done:** reports for a month or custom range, compared with the previous period | FR-FACT-3 |
| **Done:** export (JSON, Markdown, CSV), import of a JSON export, `huddle backup`, and a task to a GitHub issue (`huddle issue`) | NFR-REL-6 |
| **Done:** reminders (the table already existed), shown at session start; scheduled stand-ups through Claude Code's scheduled tasks | FR-TASK-13 |
| **Done:** version set in one place (`scripts/set-version.sh`), and a CHANGELOG checked by the tests | NFR-MAINT-4, TR-REL-5 |

**Exit gate:** every requirement marked Partial in 0.7.0 is Done, and the documentation matches the shipped behaviour.

**Still open after 1.0.0:** every functional requirement is Done. Two others are Partial, and neither can be closed in code alone:
- **NFR-USE-3 and TR-REL-4 (packaging):** the binaries and installers ship from 1.0.0; Homebrew, Scoop or winget each need a tap or manifest repository.
- **NFR-SEC-3 (asking before bulk changes):** it's a rule Claude follows, not a check in code. Enforcing it in the MCP server would also block the bulk moves the user has already approved, such as closing a sprint `into` the next one.

## 1.1: A comfortable board

From the [terminal board UX review](reviews/2026-12-tui-ux-review.md): you never type what you could pick, and you never need a config key's spelling.

| Item | Requirements |
|---|---|
| **Done:** a stand-up format you set once (headings, order, style, what lines include), used by the board, the CLI and Claude, with a live preview | FR-FACT-4 |
| **Done:** an editor per setting: switches, visible choices, steppers, day toggles for the work week, a list editor for the Definition of Done, plain names, descriptions, reset | FR-TUI-10 |
| **Done:** the stand-up on `s` as it will be pasted, copied with `y` | FR-TUI-11 |
| **Done:** a darker background by default, near-black like the README and website, or the terminal's own | FR-TUI-12 |
| **Done:** pick lists and quick choices in task prompts, and quick syntax when adding a task | FR-TUI-13 |
| **Done:** every task field editable from the task page | FR-TUI-14 |
| **Done:** a command palette on `:`, a footer that never cuts a word, clickable actions | FR-TUI-15 |

**Exit gate:** every setting can be changed without typing a value that could have been picked, and the stand-up on the board is the one Claude writes.
