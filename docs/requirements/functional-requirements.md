# Functional requirements

huddle meets all 66 of the functional requirements below in full; the last 7 came with 1.1, from the [terminal board UX review](../reviews/2026-12-tui-ux-review.md). Each requirement holds on every surface that offers the operation (CLI, MCP and, where noted, the terminal board), because all of them call the same functions in `src/board.rs`.

Part of the [huddle documentation](../README.md). Status values: **Done**, **Partial** (gap named), **Planned**. Planned items are scheduled in the [roadmap](../roadmap.md).

| Area | Done | Partial | Planned |
|---|---|---|---|
| [Tasks](#tasks) | 13 | 0 | 0 |
| [Workflow](#workflow) | 4 | 0 | 0 |
| [Projects and git](#projects-and-git) | 5 | 0 | 0 |
| [Notes](#notes) | 3 | 0 | 0 |
| [Sprints](#sprints) | 5 | 0 | 0 |
| [Time](#time) | 4 | 0 | 0 |
| [Facts and reports](#facts-and-reports) | 4 | 0 | 0 |
| [MCP server](#mcp-server) | 5 | 0 | 0 |
| [CLI](#cli) | 6 | 0 | 0 |
| [Terminal board](#terminal-board) | 15 | 0 | 0 |
| [Hooks](#hooks) | 2 | 0 | 0 |
| **Total** | **66** | **0** | **0** |

## Tasks

| ID | Requirement | Status | Code |
|---|---|---|---|
| FR-TASK-1 | Create a task with a required title and optional project, due date, priority, status (default todo), description, sprint, points (0–1000), parent, repeat rule and tags; return it with its id (`#12`). A task created blocked needs a reason | Done | `board.rs:579` |
| FR-TASK-2 | Change any field of a task; `none` clears due, sprint, points, parent and repeat; an empty tag list clears tags | Done | `board.rs:523` |
| FR-TASK-3 | Soft-delete and restore a task; deleted tasks stay out of every list except the trash (`list_tasks` with status `deleted`, `list --deleted`, most recently deleted first), which gives the ids to restore | Done | `board.rs:588` |
| FR-TASK-4 | Accept task ids as `#12`, `12` or with a letter-hyphen prefix, `O-12`; "v2" or "Q4" is text, not an id | Done | `board.rs:276` |
| FR-TASK-5 | Support four priorities: urgent, high, normal (default), low; output gives both the number (0–3) and `priority_name` | Done | `board.rs:260` |
| FR-TASK-6 | Store tags lowercased, without `#`, deduplicated and sorted; filter lists by one tag | Done | `board.rs:370` |
| FR-TASK-7 | Make a task a subtask by giving it a parent; the parent reports done/total subtasks. Loops (A→B→A) and deleted parents are refused | Done | `board.rs:492` |
| FR-TASK-8 | Repeat a task daily, on weekdays, weekly or monthly; finishing it creates the next copy in todo, due at the next turn and never in the past, with the same parent and sprint (the current one if that sprint has closed). Monthly keeps its day (31 Jan → 28 Feb → 31 Mar). Reopening withdraws an untouched copy and finishing again reuses it, so undo never leaves duplicates | Done | `board.rs:628` |
| FR-TASK-9 | List tasks by status (or open, all), project, text or id, due-before, sprint (`none` for no sprint), tag and parent, most urgent first; `%` and `_` in search text are literal. Pages of 50 by default (`limit` up to 500, `offset`), with the total and `has_more`, so a cut-off list says so; the CLI keeps a plain array and says it on stderr, or prints the object with `--with-total` | Done | `board.rs:850` |
| FR-TASK-10 | Record that a task is blocked by others (`blocked_by`; `waiting_on` while any isn't done; loops refused), and recommend the next ready task by an urgency score with the reasons (`next_task`, `huddle next`); the board shows "⧗ waiting on" | Done | `board.rs` `set_deps`, `next_task` |
| FR-TASK-11 | Hold acceptance criteria per task (`criteria`, checked with `check`/`uncheck` or 1-9 on the task page) and refuse done until they are met; `definition_of_done` in the config adds criteria to every new task; a "fixes #12" commit moves a task with criteria not met to review | Done | `board.rs` `set_criteria`, `check_criteria` |
| FR-TASK-12 | Offer an inbox status for quick capture, cleared during day planning: `facts` lists it as `inbox`, "plan today" proposes where each goes, `next_task` skips it, and the board shows its column when it has tasks or is picked | Done | `board.rs` migration 6, `skills/scrum/SKILL.md` |
| FR-TASK-13 | Set a reminder at a time, alone or on a task (`remind`, `huddle remind <when> "<text>"`); the session hook shows each due reminder once (marked fired), and it stays listed (`reminders`, the board resource) until dismissed. Stand-ups at a set time are scheduled with Claude Code's own scheduled tasks running the `standup` prompt | Done | `board.rs` `add_reminder`, `fire_reminders`; `hooks.rs` `session_summary` |

## Workflow

| ID | Requirement | Status | Code |
|---|---|---|---|
| FR-FLOW-1 | Allow any move between inbox, backlog, todo, doing, review, blocked and done | Done | `board.rs:576` |
| FR-FLOW-2 | Require a reason to block a task (a new one or the one it already has); clear the reason when it leaves blocked | Done | `board.rs:531` |
| FR-FLOW-3 | Set the done time when a task moves to done and clear it when it moves out | Done | `board.rs:582` |
| FR-FLOW-4 | Log every add, move, change, delete and restore as an event with from, to and the fields changed | Done | `board.rs:611` |

## Projects and git

| ID | Requirement | Status | Code |
|---|---|---|---|
| FR-PROJ-1 | Register a project by slug (a–z, 0–9, `.`, `_`, `-`) and repo path, stored as the repo's top folder (the main checkout for a worktree) from any subfolder. Moving a slug to another folder needs `--replace`; a folder already registered under another slug is refused, naming it | Done | `board.rs:292`, `hooks.rs:285` |
| FR-PROJ-2 | On registration, install a post-commit hook in the repo's own `.git/hooks` (or a `core.hooksPath` inside the git folder or ignored by git), adding one line to an existing sh hook, before a closing `exit` of any kind; it can be skipped (`--no-hook`). A hooks folder outside the repo or tracked in it (husky's `.husky/`), a hook in another language, and one whose end can't be read safely (such as `exec`) are left alone, and the result names the line to add; the line for a tracked hook does nothing where huddle isn't installed | Done | `hooks.rs:202` |
| FR-PROJ-3 | After a new commit (not an amend, rebase or cherry-pick), in the repo or any of its worktrees, start tasks named as `#12` (from backlog or todo) and finish tasks after a closing word (`fixes #12, #13`), only within that repo's project; tasks with no project never move. A GitHub `(#45)` squash suffix, links and code spans are skipped; a bare `#45` meaning a GitHub issue can still match. The hook runs `huddle` or `huddle.cmd` and says on stderr when nothing moved, without blocking the commit | Done | `hooks.rs:142` |
| FR-PROJ-4 | Include the user's own commits (by each repo's `user.email`) from every registered project in stand-up facts | Done | `board.rs:1003` |
| FR-PROJ-5 | Move tasks from branch names and pull-request events: a commit on a branch named for a task (`12-fix-login`) starts it; with `github = true`, `huddle sync` (and the session hook, for the folder's project) reads your pull requests through `gh`: opened → review (doing while a draft), merged → done (review while criteria aren't met), for each task the title, body or branch names; `refs #12` (or `see`, `re`, `related`) links without moving. The first sync of a project only sets a starting point; only your own pull requests move tasks | Done | `github.rs` `apply_prs`, `hooks.rs` `branch_ref` |

## Notes

| ID | Requirement | Status | Code |
|---|---|---|---|
| FR-NOTE-1 | Save a note of kind note, decision or report, optionally tied to a task or project | Done | `board.rs:692` |
| FR-NOTE-2 | Include the period's decisions and the latest saved report in stand-up facts | Done | `board.rs:1064` |
| FR-NOTE-3 | Read notes back, newest first, by task, project or kind (`list_notes`, `huddle notes`), with the task they belong to (`get_task`, `huddle show`), and on the board's task page | Done | `board.rs`, `mcp.rs` |

## Sprints

| ID | Requirement | Status | Code |
|---|---|---|---|
| FR-SPR-1 | Create a sprint with a name, optional goal and project, a start (default today) and an end: a last day, or a length (`+14d` is 14 days); default two weeks | Done | `board.rs:941` |
| FR-SPR-2 | Put tasks in a sprint by id or as `current` | Done | `board.rs:386` |
| FR-SPR-3 | Report progress in points (tasks when none have points), days left, scope `planned` at the start and `added` since, and a daily burndown with remaining, scope and done per day and an ideal line drawn from the planned scope. A task counts from the day an event put it in the sprint (`sprint` in its `task.add`/`task.update`/`task.status` payload; older tasks from their creation) | Done | `board.rs` `sprint_detail` |
| FR-SPR-4 | List open or all sprints, with a sprint past its end but not closed shown as `over` (in facts and reports too; `sprint current` names it); close one and return what is unfinished; closing a closed sprint is refused; edit a sprint's name, goal and dates, and reopen a closed one (`update_sprint`, `sprint edit`, `sprint reopen`) | Done | `board.rs` `update_sprint` |
| FR-SPR-5 | Roll unfinished work into another sprint or a new next one when closing (`into`: an id, `current` or `new`, same length and project, named "Sprint 13" after "Sprint 12"), and suggest capacity from past velocity (`capacity`: the mean done of the last three closed sprints of the project, in the same unit) | Done | `board.rs` `close_sprint`, `capacity` |

## Time

| ID | Requirement | Status | Code |
|---|---|---|---|
| FR-TIME-1 | Start a timer on an open task; one runs at a time, starting another stops it, and a backlog or todo task moves to doing | Done | `board.rs:817` |
| FR-TIME-2 | Stop the timer and report this session's time and the task's total | Done | `board.rs:830` |
| FR-TIME-3 | Show tracked time on tasks and in facts and reports (total and top 8 tasks) | Done | `board.rs:844` |
| FR-TIME-4 | Log time after the fact (`log_time`, `huddle log <id> 1h30 [--at]`), change or discard an entry (`huddle entry <n>`), cap a timer left running at `timer_cap_hours` (8 by default; `stop_timer` says when it capped), and list gaps of 30 minutes or more between tracked time on the same day in the report's `time` | Done | `board.rs` `log_time`, `time_in` |

## Facts and reports

| ID | Requirement | Status | Code |
|---|---|---|---|
| FR-FACT-1 | Return facts for `last_workday` (the latest day in 14 with board activity or commits), `today` or `week`: done, added, moved, doing, review, blocked, due today, overdue, todo count, the inbox, decisions, commits, pull requests opened, merged and reviewed (from `huddle sync`), last report, time, and sprints running or over. Every open task counts; the window is local ISO with offset | Done | `board.rs:1337` |
| FR-FACT-2 | Return a report for `today` or `week`: done per day for 14 days, totals, workday streak (weekdays only, no cap), cycle time (median and average, for tasks seen in doing), hours blocked, per-project counts, the 8 tasks sitting still longest, carry-overs, time and sprints | Done | `board.rs:1191` |
| FR-FACT-3 | Report on today, the last 7 days (`week`), the last 30 (`month`) or a range of whole days (`2026-11-01..2026-11-30`), and compare with the period before of the same length (`previous`: done, added and minutes tracked, with the change) | Done | `board.rs` `report` |
| FR-FACT-4 | Let the user set the stand-up's format once, in settings or the config file: the section headings (default Yesterday, Today, Blockers), their order and which appear; the style (Markdown, Slack, Teams or plain text); what a line may include (task ids, project names, time spent, commits and pull requests listed or summed up); the text for an empty section (default "None"); and an optional first line. The board, `huddle standup` and Claude all write the stand-up in this format, and the settings screen shows a live preview from your own board | Done | `board.rs` `standup_lines`, `config.rs` `sections` |

## MCP server

| ID | Requirement | Status | Code |
|---|---|---|---|
| FR-MCP-1 | Speak JSON-RPC 2.0 over stdio, one message per line: `initialize` (agreeing a protocol version), `ping`, `tools/list`, `tools/call`, `prompts/list`, `prompts/get`; notifications get no reply; malformed messages get the JSON-RPC error codes | Done | `mcp.rs` |
| FR-MCP-2 | Offer 21 tools matching the CLI operations; mark read-only tools with `readOnlyHint` | Done | `mcp.rs` |
| FR-MCP-3 | Return bad input as tool results with `isError`, so Claude can fix and retry; an unknown tool is −32602 and a board failure −32603 | Done | `mcp.rs` |
| FR-MCP-4 | Send the facts-only, keep-it-true and ask-before-bulk rules as server instructions | Done | `mcp.rs:10` |
| FR-MCP-5 | Offer the rituals as MCP prompts (`standup`, `plan_today`, `end_of_day`, `weekly_review`, `report`, `plan_sprint`, `sprint_review`, taken from the skill), the board at a glance as the resource `huddle://board`, and a lean tool set (`mcp_tools = "lean"`: tasks, next task, notes and facts) | Done | `mcp.rs`, `board.rs` `board_summary` |

## CLI

| ID | Requirement | Status | Code |
|---|---|---|---|
| FR-CLI-1 | Print results as JSON on stdout; print `Error: …` on stderr and exit non-zero on failure | Done | `main.rs:23` |
| FR-CLI-2 | Accept `--name value` and `--name=value`; reject unknown options, options the command doesn't take, single-dash options and stray words with the usage text, so nothing slips into a title; text after `--` is taken as is | Done | `cli.rs:42` |
| FR-CLI-3 | Read dates as ISO dates or times, today, tomorrow, whole weekday names, `next fri`, `+30m`, `+2h`, `+3d`, `+2w`, each with an optional time; a date with no time means 18:00; today's weekday after its time means next week; out-of-range values are errors | Done | `time.rs:112` |
| FR-CLI-4 | With no command and no terminal, print the usage instead of opening the board | Done | `main.rs:16` |
| FR-CLI-5 | Change one setting from the command line (`huddle config set <key> <value>`): the value is checked by reading the whole new file, the comments and the rest of the file are kept, and the file is replaced in one step | Done | `config.rs` `set`, `set_in_text` |
| FR-CLI-6 | Check GitHub Releases once a day for a newer version (`update_check`, on by default), say so on the board's footer and settings screen and in the session summary, and install it on request (`huddle upgrade`, or `U` on the settings screen) by running the release's own installer; `huddle upgrade check` only looks | Done | `update.rs` |

## Terminal board

| ID | Requirement | Status | Code |
|---|---|---|---|
| FR-TUI-1 | Show one column per status with a card per task (priority, id, title, due date coloured by urgency, blocker, points, subtasks, time, repeat, project, tags); done shows today's, or the last 7 days (`D`). Priority shows as a letter (U, H) and overdue dates as "!", so neither needs colour | Done | `ui.rs:360` |
| FR-TUI-2 | Edit from the keyboard: move, done, block and unblock, add, title, description, project, due, points, tags, priority, delete with confirmation, priority up (`p`, `+`) and down (`-`), one-step undo that puts back only the fields it changed. `a` adds to the column it was pressed in; only `y` deletes, and `n`, `esc` or `enter` keep the task; an answer that fails (a date huddle can't read) keeps the prompt open with what was typed | Done | `tui.rs:621` |
| FR-TUI-3 | Search as you type by text and by `@project`, `#tag`, `!priority` and `due:date` (due by then); show one project, or tasks with none, picked from a list (`P`); switch to a single list view | Done | `pick.rs` `query`, `tui.rs` `shown` |
| FR-TUI-4 | Show the selected task's details, a 14-day done chart and per-project counts when the window is at least 90×24; a panel that can't fit everything says how much more there is ("↓ 3 more") | Done | `ui.rs:479` |
| FR-TUI-5 | Open stand-up, report, sprint and help screens that scroll (j/k, ↑/↓, PgUp/PgDn, g/G, Home/End, the mouse wheel) with a scrollbar and a "↓ N more" marker, and close only on `q` or `esc` | Done | `tui.rs:440`, `ui.rs:603` |
| FR-TUI-6 | Run a focus timer (25 minutes, or `focus_minutes` in the config file) on the selected task that records its time. The header shows any running timer, wherever it was started; focus ends when its timer is stopped or replaced elsewhere; quitting stops the focus timer and says so | Done | `tui.rs:882`, `ui.rs:210` |
| FR-TUI-7 | Reload the board every 2 seconds so changes made by Claude appear; a reload that fails keeps the last board on screen and says why | Done | `tui.rs:437` |
| FR-TUI-8 | Open a full task page on `enter` (description, subtasks, tracked time, notes, history), where `E` writes the description and `f` focuses; fold columns on screens under 90 columns, and drop the list's project and due columns under about 80 so titles stay readable; edit prompts at a cursor that steps by whole characters, accents and emoji sequences included (←/→, Home/End, Delete, ctrl-w, ctrl-u); paste safely (a pasted newline never submits; descriptions keep line breaks); click to pick and scroll with the wheel. **Note:** the legacy Windows console has no bracketed paste, so there a paste arrives as typed keys | Done | `tui.rs:185`, `tui.rs:464`, `ui.rs:305` |
| FR-TUI-9 | A settings screen (`,`) lists every config setting with its value and whether it is the default: each with an editor that fits it (FR-TUI-10), saved to the config file as `config set` does; it also shows the version, with `U` to install a newer one and `c` to check now | Done | `tui.rs` `settings_key`, `ui.rs` `settings` |
| FR-TUI-10 | Give every setting an editor that fits its type, so nothing needs typing that could be picked: on/off switches; every choice shown with the current one marked; steppers for numbers and times with their range shown (`←` `→`, shift for bigger steps); seven day toggles for the work week; a list editor (add, edit, remove, reorder) for the Definition of Done; a checked path for the board file. Rows use plain names in groups, the selected row shows a one-line description and its full value, `r` resets it to the default, and long values are cut in the middle, not wrapped | Done | `config.rs` `SPECS`, `tui.rs` `settings_key`, `ui.rs` `settings` |
| FR-TUI-11 | Show the stand-up on `s` exactly as it will be pasted, in the user's format (FR-FACT-4), and copy it with `y` (OSC 52, so it works over SSH); `,` there opens its format. Warnings and the last report show under a line, and aren't copied | Done | `tui.rs` `screen_key`, `ui.rs` `standup` |
| FR-TUI-12 | Paint a darker background by default, near-black (`#0B0B10`) like the README art and the website, with panels and the selected card each lifted a step above it; `background = "terminal"` keeps the terminal's own background. Every text colour keeps 4.5:1 contrast on the background and on panels (NFR-A11Y-4) | Done | `ui.rs` `ground`, `BASE`, `PANEL` |
| FR-TUI-13 | Pick, don't type, in task prompts: project and tags from a list filtered as you type (new tags still allowed); due dates from quick choices (today, tomorrow, Friday, next week, none) with the date a typed one means; and quick syntax when adding a task (`Fix login !high @web due:fri #bug`), where `tab` lists the projects and what was understood shows before `enter`. A word that isn't a known project, priority or date stays in the title, and the prompt says so | Done | `pick.rs`, `tui.rs` `Prompt::choose` |
| FR-TUI-14 | Edit every task field from the task page: `e` lists the fields with what each holds, and opens the editor that fits: a list for status, priority, project, tags, due, points, sprint, repeat rule, dependencies and parent, a line of text otherwise. `c` goes straight to the acceptance criteria: add, reword, remove (`1`-`9` still tick them). `u` undoes any of these | Done | `tui.rs` `edit_task`, `edit_field` |
| FR-TUI-15 | Make every action findable and clickable: a command palette on `:` that finds any action by name and shows its key; a footer that drops the least-used keys first on a narrow terminal instead of cutting a word; and clickable footer actions, project filter, settings rows, switches, choices, and rows of a pick list | Done | `tui.rs` `COMMANDS`, `click`, `ui.rs` `footer` |

### Terminal board keys

| Key | Action | Key | Action |
|---|---|---|---|
| ← → ↑ ↓, h j k l | pick a task | `<` `>` | move back or forward along backlog → done |
| `d` | done | `b` | block (asks the reason) or unblock |
| `a` | add to this column; `tab` picks the project | `e` / `E` | edit title / description |
| `o` | set project | `t` | set due date |
| `p` / `+`, `-` | raise, lower priority | `n` / `g` | story points / tags |
| `x` | delete (asks) | `u` | undo the last change |
| `/` | search as you type, with `@project`, `#tag`, `!priority`, `due:date` | `P` | pick the project shown |
| `tab` | columns ↔ list | `esc` | clear filters |
| `f` | focus (25 min or `focus_minutes`), or stop it | `s` / `r` / `S` | stand-up / report / sprint |
| `D` | done: today or the last 7 days | `?` | help and recent errors |
| `:` | find any command by name | `,` | settings |
| `q`, ctrl-c | quit (stops a focus timer) | | |
| `enter` | open the task page | click, wheel | pick a task, a footer key, a setting or a list row; scroll |
| On the task page: `e` | edit any field | `E`, `c`, `1`-`9`, `f` | description, criteria, tick one, focus |
| On the stand-up: `y` | copy it | `,` | change its format |
| On a screen: j k, ↑ ↓, PgUp PgDn | scroll | g G, Home End | top or end; `q` or `esc` closes |
| In a prompt: ↑ ↓, `tab` | pick from the list, finish a word | space | switch one of several on or off |
| In a prompt: ← →, Home End | move the cursor | Delete, ctrl-w, ctrl-u | delete a character, a word, everything |

## Hooks

| ID | Requirement | Status | Code |
|---|---|---|---|
| FR-HOOK-1 | At Claude Code session start, print what is doing, blocked, in review and overdue (at most 5 tasks a line, about 2,000 characters in all, with the true open count) and whether the folder is a huddle project; offer to register an unregistered repo only on a new session, not on resume, clear or compact; print nothing when there is nothing to say | Done | `hooks.rs:250` |
| FR-HOOK-2 | Catch work a session did with no task moved: a Stop hook reminds Claude once per session when files in a registered repo changed (uncommitted, or committed since the session began) and no task moved. Mirror Claude Code's own task list where it names the board: a TaskCreated to-do naming #12 starts task 12, TaskCompleted finishes it (review while criteria aren't met); only this folder's project, and to-dos naming no task change nothing | Done | `hooks.rs` `on_stop`, `on_claude_task` |
