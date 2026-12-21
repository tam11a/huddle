# Technical requirements

huddle is one Rust 2024-edition binary with a handful of dependencies (listed below) and SQLite compiled in. It exposes three contracts, all of which callers depend on: the CLI's JSON output, the MCP tool schemas, and the hook commands. This document fixes those contracts and the toolchain, storage, build and release rules around them.

Part of the [huddle documentation](../README.md). How the parts fit together is in [system-architecture.md](../architecture/system-architecture.md); the schema in detail is in [data-model.md](../architecture/data-model.md).

## Language and toolchain

| ID | Requirement | Status |
|---|---|---|
| TR-LANG-1 | Rust, edition 2024, on the stable toolchain (edition 2024 needs rustc 1.85 or later) | Done |
| TR-LANG-2 | One binary crate named `huddle`; no workspace, no library crate | Done |
| TR-LANG-3 | No async runtime; all I/O is blocking, and the MCP server handles one request at a time | Done |
| TR-LANG-4 | Code passes `cargo clippy` with the `[lints]` in `Cargo.toml` and no warnings, and `cargo fmt --check` with `rustfmt.toml` | Done |

## Dependencies

Adding a dependency needs a reason that the standard library and these can't cover; binary size and build time matter. This table lists every `[dependencies]` entry in `Cargo.toml`.

| Crate | Version | Features | Used for |
|---|---|---|---|
| `rusqlite` | 0.41 | `bundled` | SQLite compiled into the binary, so no system library is needed and `unixepoch('subsec')` (SQLite 3.42+) is available |
| `ratatui` | 0.30 | `crossterm_0_29`, `layout-cache`; default features off | The terminal board, drawn through crossterm |
| `chrono` | 0.4 | `clock`, `std`; default features off | Local time, day boundaries, DST-safe date arithmetic |
| `serde_json` | 1.0 | `preserve_order` | JSON output with stable key order; MCP messages |
| `unicode-segmentation` | 1.13 | — | Grapheme clusters, so the prompt cursor steps over an accent or emoji sequence whole |
| `unicode-width` | 0.2 | — | Display width of wide characters and emoji, so cards and columns line up |

| ID | Requirement | Status |
|---|---|---|
| TR-DEP-1 | No HTTP client, telemetry or networking crate | Done |
| TR-DEP-2 | `Cargo.lock` is committed so builds are reproducible | Done |

## Data storage

| ID | Requirement | Status |
|---|---|---|
| TR-DATA-1 | All data lives in one SQLite file, found in this order: `$SCRUM_DB`; `db` in the config file (TR-DATA-8); `$XDG_DATA_HOME/huddle/scrum.db` (when absolute); `$HOME/.local/share/huddle/scrum.db` (`%USERPROFILE%` when `HOME` is unset). With none of them set it fails with an error, never a relative path. `$SCRUM_DB` and `db` follow one rule: absolute, or starting with `~/`; a relative one is refused, since it would mean a different board in every folder (`:memory:` is allowed for tests, TR-DATA-7). On Windows the path needs a drive letter (`C:\boards\scrum.db`) or a network path (`\\server\share\scrum.db`); a Git Bash path such as `/c/boards/scrum.db` is read as `C:\boards\scrum.db`, and any other path starting with `/` or `\` is refused, because Windows would put it on whichever drive is current. The folder is created if missing | Done |
| TR-DATA-2 | Every connection sets `busy_timeout=5000` first, then `journal_mode=WAL` (retried for up to 5 s while another process holds the file, since SQLite skips the busy handler there) and `foreign_keys=ON` | Done |
| TR-DATA-3 | The schema version is `PRAGMA user_version`; migrations are an append-only array, each applied in its own `BEGIN IMMEDIATE` transaction that reads the version again inside it, so several processes opening a new or older board at once each see every migration run exactly once. A board whose version is above what this huddle knows is refused ("made by a newer huddle (schema N); upgrade huddle") and left untouched | Done |
| TR-DATA-4 | Tables are `STRICT`; times are INTEGER epoch milliseconds (UTC); booleans and enums are checked by `CHECK` constraints | Done |
| TR-DATA-5 | Tasks are soft-deleted (`deleted_at`); nothing in normal use hard-deletes a task | Done |
| TR-DATA-6 | Every task, note, project and sprint change appends a row to `events` with a JSON payload (`{"from","to","fields"}` for status changes, also when made with a delete or restore). A failed `COMMIT` rolls back | Done |
| TR-DATA-7 | `:memory:` works as a board path, for tests | Done |
| TR-DATA-8 | One config file, read by `main.rs` before any entry point runs (CLI, MCP server, terminal board, both hooks): `$HUDDLE_CONFIG`; else `$XDG_CONFIG_HOME/huddle/config.toml` (when absolute); else `%APPDATA%\huddle\config.toml` on Windows; else `$HOME/.config/huddle/config.toml` (`%USERPROFILE%` when `HOME` is unset). Flat `key = value` TOML with the keys `db`, `workdays`, `end_of_day`, `focus_minutes`, `theme`, `background` (`theme` or `terminal`), `colors`, `intro`, `definition_of_done` (a list of one-line criteria every new task gets), `mcp_tools` (`all` or `lean`), `timer_cap_hours` (1 to 24, default 8), `update_check` (true by default), `github` (true lets huddle run `gh`; false by default), `standup_sections` (parts in order, `"yesterday: Done"` gives one its own heading), `standup_style` (`markdown`, `slack`, `teams` or `plain`), `standup_include` (any of `ids`, `projects`, `time`, `commits`, `pull_requests`), `standup_empty`, `standup_intro`. A missing file means the defaults; an unknown key, a table or a bad value is an error naming the file and line. A bad value of a key only the terminal board reads (`focus_minutes`, `theme`, `background`, `colors`, `intro`) is instead a warning on stderr (`huddle: warning: config file …: line N: …`) for the CLI, the MCP server and both hooks, which go on with that key's default, and is listed under `warnings` by `huddle config`; only the terminal board refuses to open until it is fixed | Done |

## CLI contract

| ID | Requirement | Status |
|---|---|---|
| TR-CLI-1 | `huddle` with no arguments opens the terminal board only when both stdin and stdout are terminals; otherwise it prints the usage without opening the board | Done |
| TR-CLI-2 | On success, print one JSON value (or plain text for `help`, `--version`, `hook`, `config path`, and `export` as CSV or Markdown) on stdout and exit 0. Board text in plain-text output has its control characters taken out by one function, `board::printable` (CSV cells keep `\n` and `\t`); so do error messages. A list cut short by its page also says so on stderr (`huddle: showing tasks 1-50 of 73; add --offset 50 …`) | Done |
| TR-CLI-3 | On failure, print `Error: <message>` on stderr and exit 1 | Done |
| TR-CLI-4 | Options take `--name value` or `--name=value`; `--` ends options; `-h` means `--help`. Any other single-dash word (`-p`), an option the command doesn't take and a word past the command's arguments are errors | Done |
| TR-CLI-5 | A title, sprint name, note or path is one argument (quoted), or for titles, names and notes the words after `--` joined by spaces; unquoted words are refused with the quoted form in the message | Done |
| TR-CLI-6 | `--help`, `-h` or `help` (`--help` or `-h` anywhere before `--`) prints the usage and `--version` prints `huddle <version>`; neither opens or creates a board, and help still prints when the config file has a mistake (said on stderr). `mcp` followed by anything is an error naming the extra argument | Done |
| TR-CLI-7 | `"none"` (any case) or `""` clears a task's project, due date, sprint, points, parent and repeat, when adding (as if not given) and when updating; `none` can't be a project slug. A blocked reason is stored only for a task that is or becomes blocked; one given with any other status is refused | Done |

### Commands

| Command | Arguments | Returns |
|---|---|---|
| `add "<title>"` | `--project --due --priority --status --reason --desc --sprint --points --parent --every --tags --blocked-by --criteria` (`;`-separated) | task |
| `move <id> <status>` | `--reason` | task |
| `update <id>` | `--title --due --priority --project --status --reason --desc --delete --restore --sprint --points --parent --every --tags --blocked-by --criteria --check --uncheck` (`--check`/`--uncheck`: numbers from 1, or `all`) | task |
| `list` | `--status` (a status, `open`, `all`, `deleted`) `--all --deleted --project --query --due-before --sprint --tag --parent --limit --offset --with-total` | task[] (50 by default, up to 500); with `--with-total` `{tasks, total, offset, has_more}` |
| `show <id>` | — | `{task, subtasks, notes, time_entries, history}` |
| `next` | `--project --sprint --limit` (1–20, default 3) | `{next, then, ready, waiting}`: `next` and each of `then` are tasks in the short form with `urgency` (number) and `why` (string[]); `ready` counts the tasks that could start; `waiting` lists `{id, title, waiting_on}` |
| `note "<text>"` | `--kind --task --project` | `{id, kind, saved, saved_iso}` |
| `notes` | `--task --project --kind --limit --offset --with-total` | note[] (`{id, kind, content, task, project, written, written_iso}`), newest first; with `--with-total` `{notes, total, offset, has_more}` |
| `project add <slug> [path]` | `--no-hook`, `--replace` | `{slug, path, hook}` |
| `project list` | — | `{slug, path}[]` |
| `sprint add "<name>"` | `--project --start --end --goal` | sprint detail |
| `sprint list` | `--all` | sprint summary[] |
| `sprint show <id\|current>` | — | sprint detail |
| `sprint close <id\|current>` | `--into` (an id, `current` or `new`) | sprint detail with `unfinished`; with `--into`, `moved` and `into` (the target sprint's detail) instead |
| `sprint edit <id\|current>` | `--name --goal --start --end` | sprint detail |
| `sprint reopen <id>` | — | sprint detail |
| `start <id>` / `stop` | — | `{started, stopped}` / `{id, title, this_time, time_spent}` |
| `standup` | none | the stand-up as plain text, in the format the `standup_*` keys set; warnings go to stderr |
| `facts <period>` | `last_workday`, `today`, `week` | facts object, with the whole stand-up as `formatted` for `last_workday`; `warnings` (string[]) only when commits may be missing |
| `report [period]` | `today` (default), `week`, `month`, or a range `2026-11-01..2026-11-30` | report object, with `previous` (the period before and the change) |
| `remind <when> "<text>"` | `--task` | reminder `{id, text, due, due_iso, task, status}` |
| `reminders` | `--all` | reminder[] |
| `dismiss <n>` | — | reminder |
| `log <id> <spent>` | `--at` | `{id, title, time_spent}` |
| `entry <n>` | `--spent --at --discard` | `{id, title, time_spent}` |
| `issue <id>` | — | `{id, title, issue}` (the issue's URL); refused unless `github = true` and the task has a project |
| `sync` | — | `{moved, pull_requests, warnings}`; refused unless `github = true` |
| `hook <commit\|session\|claude-task\|stop>` | `session [startup\|resume\|…]`, `claude-task created\|completed` | plain text; `stop` prints `{"decision":"block","reason"}` or nothing. Claude Code's hooks read its JSON on stdin (`session_id`, `task_subject`, `task_description`, `stop_hook_active`); `session` records a `session.start` event and `stop` a `session.remind` one |
| `mcp` | — (any argument is an error) | runs the MCP server |
| `--help`, `-h`, `help` / `--version` | — | the usage / `huddle <version>`, plain text; no board is opened |
| `export` | `--format` (`json` default, `csv`, `md`) `--out` | json: `{huddle_export: 1, huddle_version, schema, exported_at, exported_iso, projects, sprints, tasks (each with tags, and `blocked_by` ids when it waits on others), criteria, notes, time_entries, reminders, events}` with raw rows and ids; csv: live tasks, one row each, tags joined with commas (which a tag can't contain); md: a readable summary. With `--out`: `{file, format, bytes}`; an existing file is never overwritten |
| `import <file.json>` | `--merge` `--force` | `{imported: {<table>: count}, merged, ids_kept, export}`. Into an empty board ids are kept; a board in use is refused unless `--merge`, which adds rows with new ids, keeps their links and matches projects by slug, and stops a merged running timer at the export's time. `export` is the file's fingerprint, kept in the `board.import` event; merging an export the board already has is refused unless `--force`. Reads UTF-8 (with or without a byte-order mark) and UTF-16 with one. One transaction |
| `backup` | `--out` | `{file, bytes, tasks}`; a `VACUUM INTO` copy, by default `<board>-backup-<YYYYMMDD-HHMMSS>.db` next to the board, with `-2`, `-3`… when that name is taken; never overwrites |
| `config` | — | `{file, file_from, file_exists, settings: {<key>: {value, from}}}`; `from` is `default`, `config`, or for `db` also `SCRUM_DB` |
| `config path` | — | the config file path, plain text |
| `config init` | — | `{file, created}`; writes a commented default file only if there is none |
| `config set <key> <value>` | — | `{file, set, value}`; `true`, a number, a list (`"mon, tue"`; `definition_of_done` splits on `;`) or text, checked by reading the whole new file before it replaces the old one |
| `upgrade [check]` | — | plain text from the installer; `check` gives `{current, latest, newer}` |

### Task JSON shape

Keys appear in this order; optional keys are left out when empty.

| Key | Type | Example | Notes |
|---|---|---|---|
| `id` | string | `"#12"` | |
| `title` | string | `"Write the API docs"` | |
| `status` | string | `"doing"` | |
| `priority` | integer | `1` | 0 urgent … 3 low; `facts` omits it when normal |
| `priority_name` | string | `"high"` | `urgent`, `high`, `normal` or `low`; left out with `priority` |
| `project` | string? | `"web"` | |
| `due` | string? | `"Mon 2 Nov, 18:00"` | Local time, for reading |
| `due_iso` | string? | `"2026-11-02T18:00:00.000+01:00"` | The same time as local ISO 8601 with its offset |
| `blocked_reason` | string? | `"waiting on keys"` | |
| `sprint` | string? | `"Sprint 1 (#1)"` | |
| `points` | integer? | `5` | |
| `parent` | string? | `"#3"` | |
| `repeats` | string? | `"weekly"` | |
| `tags` | string[]? | `["bug","ui"]` | |
| `subtasks` | string? | `"1/2 done"` | |
| `time_spent` | string? | `"1h05"` | |
| `next` | string? | `"#13"` | Only right after finishing a repeating task |
| `blocked_by` | string[]? | `["#3"]` | The tasks it waits for |
| `waiting_on` | string[]? | `["#3"]` | Those of them not done yet; also in `facts` |
| `criteria` | object[]? | `[{"n":1,"text":"Tested","met":true}]` | Acceptance criteria; in `facts` and `next_task` the short form `"1/2 met"` |
| `description` | string? | | Left out of `facts` |
| `deleted`, `deleted_iso` | string? | | Only on a deleted task (the trash, `get_task`) |

Other times come in pairs too: a readable one and an `_iso` one (`now_iso` in `facts`, `written_iso` on notes and the last report, `saved_iso` from `add_note`, `starts_iso` and `ends_iso` on sprints, where `ends_iso` is the midnight after the last day). Days in `report` and burndowns also carry a `date` like `2026-11-02`.

## MCP contract

| ID | Requirement | Status |
|---|---|---|
| TR-MCP-1 | Transport: stdio, one JSON-RPC 2.0 message per line, UTF-8 (a line that isn't gets −32700 and the server goes on); the server exits at end of input | Done |
| TR-MCP-2 | Methods: `initialize` (returns `protocolVersion`, `capabilities.tools` `capabilities.prompts` and `capabilities.resources`, `serverInfo`, `instructions`), `ping`, `tools/list`, `tools/call`, `prompts/list`, `prompts/get`, `resources/list`, `resources/templates/list` (empty), `resources/read` (`huddle://board`: `{now, now_iso, open, counts, doing, blocked, review, inbox, overdue, due_today, next, sprints, timer}`; an unknown uri gets −32002); any other request gets −32601 | Done |
| TR-MCP-3 | Messages without an `id` are notifications and get no reply, nor do responses from the client | Done |
| TR-MCP-4 | A tool result is `{"content":[{"type":"text","text":"<JSON>"}]}`. Bad input (a wrong id, date, status or argument type) sets `isError: true` with the message as text, so Claude can fix it; a board failure (the database) is JSON-RPC error −32603 | Done |
| TR-MCP-5 | Arguments given as numbers are accepted as text; booleans also as `"true"`/`"false"`; any other wrong type is a tool error. `tags` and `blocked_by` may be an array or a comma-separated string; an item can't contain a comma, and a comma in an array item, or an item that isn't a string (or, in `blocked_by`, a number), is an error. Every `inputSchema` sets `additionalProperties: false`, and an argument the schema doesn't list is a tool error (`invalid params: <tool> doesn't take the argument "x"; it takes …. Nothing was changed`) before anything runs. `"none"` or `""` clears as in TR-CLI-7 | Done |
| TR-MCP-6 | Supported protocol versions: `2025-11-25`, `2025-06-18`, `2024-11-05`. `initialize` answers with the client's version when it is one of these, otherwise the newest supported version older than the one asked for, otherwise `2025-11-25`; the session keeps it. `2025-03-26` is not supported because it requires JSON-RPC batches, which the server doesn't take: its clients get `2024-11-05` | Done |
| TR-MCP-7 | From `2025-06-18` on, a tool result whose JSON is an object also carries it as `structuredContent`, and every tool that always answers with an object declares `outputSchema: {"type": "object"}`. `list_projects`, `list_sprints` and `remind` can answer with a list, so they declare none and answer as text only | Done |
| TR-MCP-8 | Errors: a line that isn't UTF-8 or isn't JSON gets −32700 with `id: null`; a batch (array) or any non-object gets −32600 with `id: null`; a request with no method, a non-string method, a wrong `jsonrpc` or an `id` that is null or not a string or integer gets −32600; `params` that aren't an object, an unknown tool, `arguments` that aren't an object and an unknown prompt get −32602 | Done |
| TR-MCP-9 | `list_tasks` and `list_notes` take `limit` (1–500, default 50) and `offset` and return `{tasks\|notes, total, offset, has_more}` | Done |
| TR-MCP-10 | Prompts: `standup`, `plan_today`, `end_of_day`, `weekly_review`, `report`, `plan_sprint`, `sprint_review`, each with an optional `extra` argument. The text is the ritual's section of `skills/scrum/SKILL.md`, built into the binary with `include_str!`, so the skill and the prompts can't drift | Done |

### Tools

| Tool | Required | Optional | Read-only |
|---|---|---|---|
| `add_task` | `title` | `project, due, priority, status, reason, description, sprint, points, parent, repeats, tags, blocked_by, criteria` | |
| `move_task` | `id, status` | `reason` | |
| `update_task` | `id` | `title, due, priority, project, status, reason, description, delete, restore, sprint, points, parent, repeats, tags, blocked_by, criteria, check, uncheck` | |
| `list_tasks` | — | `status` (a status, `open`, `all` or `deleted`), `project, query, due_before, sprint, tag, parent, limit, offset` | yes |
| `get_task` | `id` | — (returns `{task, subtasks, notes, time_entries, history}`; deleted tasks too) | yes |
| `next_task` | — | `project, sprint, limit` (returns `{next, then, ready, waiting}`, as `huddle next`) | yes |
| `add_note` | `content` | `kind, task, project` | |
| `list_notes` | — | `task, project, kind, limit, offset` | yes |
| `add_project` | `slug` | `path, hook, replace` | |
| `list_projects` | — | — | yes |
| `facts` | `period` | — | yes |
| `report` | — | `period` | yes |
| `add_sprint` | `name` | `project, start, end, goal` | |
| `list_sprints` | — | `all` | yes |
| `sprint` | — | `sprint` | yes |
| `remind` | — | `text, when, task, list, dismiss` | |
| `log_time` | — | `id, entry, spent, at, discard` | |
| `close_sprint` | `sprint` | `into` | |
| `update_sprint` | `sprint` | `name, goal, start, end, reopen` | |
| `start_timer` | `id` | — | |
| `stop_timer` | — | — | |

## Hook contracts

| ID | Requirement | Status |
|---|---|---|
| TR-HOOK-1 | `project add` finds the top folder with `git rev-parse --show-toplevel` and writes one line to its `post-commit` hook, only where the hook stays on this machine: `git rev-parse --git-path hooks` run from the top folder, or `git config --type=path core.hooksPath` (relative to the top folder) when that is inside the git folder or ignored by git (`git check-ignore`). A `core.hooksPath` outside the repo and its git folder (shared with other repos), or inside the working tree and tracked or trackable (such as husky's `.husky/`, which `.husky/_` means), is left alone: the answer says why and gives the line to add by hand (for a tracked hook, the shared line of TR-HOOK-5, and the file: `.husky/post-commit` for husky). An existing hook gets the line only if it has no `#!` or runs sh, bash, zsh or dash; it goes before a closing `exit` of any kind (`exit`, `exit 0`, `exit $?`, `exit "$status"`), otherwise at the end. A hook whose end can't be read safely (an `exec`; an `exit`, `exec` or `return` after other commands on its last line; a last line or a line before the closing exit that carries on with `\`, `&&`, `\|\|` or `\|`; an unfinished here-document) is not changed, and the answer gives the exact line: huddle never reports a line installed that wouldn't run. A new hook file starts `#!/bin/sh` and is made executable on Unix | Done |
| TR-HOOK-2 | `huddle hook commit` acts only when `git reflog -1 --format=%gs` starts with `commit:`, `commit (initial):` or `commit (merge):`. It reads the last commit (`git log -1`), finds the registered project whose path is the checkout's top folder or the main checkout (the parent of `git rev-parse --git-common-dir`), and moves only that project's tasks | Done |
| TR-HOOK-3 | Commit references: `#<n>` anywhere except a trailing `(#<n>)` on the subject line, inside a URL or inside backticks; a closing word (fix, fixes, fixed, close, closes, closed, resolve, resolves, resolved, done) applies to the references that follow it, continued by `and` and commas. Titles are printed without control characters (`board::printable`) | Done |
| TR-HOOK-4 | `huddle hook session [startup]` prints at most 5 tasks a line and about 2,000 characters of plain text to stdout, and nothing when there is nothing to report; titles and blocked reasons have their control characters taken out (`board::printable`). `hooks/hooks.json` runs `huddle hook session startup` on the `startup` matcher and `huddle hook session` on `resume\|clear\|compact\|fork`, with a 10 s timeout and no `shell` field, so the same command runs in sh, Git Bash or PowerShell; a failure shows as a non-blocking hook notice | Done |
| TR-HOOK-5 | The commit hook's line runs `huddle`, else, when `cmd.exe /c where /q huddle.cmd` finds one, `huddle.cmd` through `cmd.exe /c` with MSYS path conversion off (so a missing huddle.cmd prints nothing from cmd.exe), and prints `huddle: no tasks moved …` to stderr when that fails or neither is found; it never fails the commit. The shared line (`SHARED_HOOK_LINE`, for a hook the repo tracks) is the same except that where huddle isn't installed it does nothing and prints nothing. Installing again replaces a line an earlier huddle wrote | Done |

## Dates and times

| ID | Requirement | Status |
|---|---|---|
| TR-TIME-1 | Stored times are UTC epoch milliseconds; days start at local midnight, computed so DST gaps move forward an hour. Day counts (`+3d`, `+2w`, the week window, sprint lengths) are calendar days in local time, so a week across a DST change is still 7 days. Times Claude reads are local; window times are local ISO with offset | Done |
| TR-TIME-2 | Accepted input: `2026-10-31`, `2026-10-31T09:30`, RFC 3339, `today`, `tomorrow`/`tmrw`, weekday names (`fri`, `friday`), `next fri`, `+30m`, `+2h`, `+3d`, `+2w`, `in 2h`, each with an optional time (`9:30`, `5pm`, `at 9`). Results must fall in years 1000–9999; anything else is an error, never a wrapped or 1970 date | Done |
| TR-TIME-3 | A date with no time means the end of the workday (`end_of_day` in the config file, 18:00 by default); a time with no date means its next occurrence; today's weekday name after its time means next week; `next fri` is Friday of next week (weeks start Monday) | Done |
| TR-TIME-4 | Weekday names match whole words only; `next <weekday>`, weeks (`+2w`), calendar months (`+1mo`, the 31st landing on a shorter month's last day), `eow` (the last workday of this week, next week's once it has passed) and `eom` (the last day of this month) are accepted | Done |

## Terminal board

| ID | Requirement | Status |
|---|---|---|
| TR-TUI-1 | crossterm raw mode and alternate screen through `ratatui::try_init`, restored on exit and on panic | Done |
| TR-TUI-2 | Colours from the config file: `theme` dark (Catppuccin Mocha on near-black), light (Catppuccin Latte) or mono; `background` theme (painted) or terminal (left as it is); `colors` auto (truecolor when `COLORTERM` is `truecolor`/`24bit` or in Windows Terminal, else xterm-256), `truecolor`, `256` or `16`. `NO_COLOR` set and non-empty turns colour off. `intro = false` skips the greeting | Done |
| TR-TUI-3 | The info strip (detail, chart, projects) shows at 90×24 or larger | Done |
| TR-TUI-4 | Frames every 33 ms while animating; otherwise wait for a key, the 2 s reload, or 60 s | Done |
| TR-TUI-5 | Load at most 1,000 tasks; done shows only today's | Done |
| TR-TUI-6 | Scroll state per overlay; mouse capture; bracketed paste | Planned |

## Build and test

| ID | Requirement | Status |
|---|---|---|
| TR-BUILD-1 | `cargo build --release` uses `opt-level = 3`, `lto = true`, `codegen-units = 1`, `strip = true` | Done |
| TR-BUILD-2 | `cargo test` runs unit tests in every module against `:memory:` boards, with fixed timestamps through `time::at` | Done |
| TR-BUILD-3 | Terminal rendering is tested with ratatui's `TestBackend` at 120×32 | Done |
| TR-BUILD-4 | `tests/cli.rs` runs the built binary end to end, including an MCP session over stdio | Done |
| TR-BUILD-5 | Hook tests create throwaway git repos in the temp folder | Done |
| TR-BUILD-6 | CI runs build, test, clippy and fmt on Linux, macOS and Windows for every push to `main` and every pull request; also `scripts/set-version.sh --check`, `dist generate --check` with the cargo-dist version pinned in `dist-workspace.toml` (cached), and actionlint (pinned, with shellcheck; `.github/actionlint.yaml`) on every workflow | Done |

## Release and distribution

| ID | Requirement | Status |
|---|---|---|
| TR-REL-1 | Install from source with `cargo install --git https://github.com/tam11a/huddle` (the repository is public, so no login is needed); prebuilt binaries come first (TR-REL-4) | Done |
| TR-REL-2 | The Claude Code plugin installs from the repo's marketplace: `/plugin marketplace add tam11a/huddle`, `/plugin install huddle@huddle` | Done |
| TR-REL-3 | The plugin version in `.claude-plugin/plugin.json` and the version badge in `README.md` equal the crate version | Done (`scripts/set-version.sh`; checked by CI and `tests/versions.rs`) |
| TR-REL-4 | Prebuilt binaries for Linux (x86_64, aarch64), macOS (x86_64, aarch64) and Windows (x86_64) on GitHub Releases, with SHA-256 checksums and shell/PowerShell installers, built by `.github/workflows/v-release.yml` (cargo-dist) only when a `v*` tag is pushed. **Gap:** Homebrew and Scoop/winget packages | Partial |
| TR-REL-5 | A CHANGELOG entry for every release: `CHANGELOG.md` keeps an `Unreleased` section, and `tests/versions.rs` fails unless the crate version has its own section ([releasing](../releasing.md)) | Done |
