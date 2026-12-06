# Technical requirements

huddle is one Rust 2024-edition binary with four dependencies and SQLite compiled in. It exposes three contracts, all of which callers depend on: the CLI's JSON output, the MCP tool schemas, and the hook commands. This document fixes those contracts and the toolchain, storage, build and release rules around them.

Part of the [huddle documentation](../README.md). How the parts fit together is in [system-architecture.md](../architecture/system-architecture.md); the schema in detail is in [data-model.md](../architecture/data-model.md).

## Language and toolchain

| ID | Requirement | Status |
|---|---|---|
| TR-LANG-1 | Rust, edition 2024, on the stable toolchain (edition 2024 needs rustc 1.85 or later) | Done |
| TR-LANG-2 | One binary crate named `huddle`; no workspace, no library crate | Done |
| TR-LANG-3 | No async runtime; all I/O is blocking, and the MCP server handles one request at a time | Done |
| TR-LANG-4 | Code passes `cargo clippy` with the `[lints]` in `Cargo.toml` and no warnings, and `cargo fmt --check` with `rustfmt.toml` | Done |

## Dependencies

Adding a dependency needs a reason that the standard library and these four can't cover; binary size and build time matter.

| Crate | Version | Features | Used for |
|---|---|---|---|
| `rusqlite` | 0.41 | `bundled` | SQLite compiled into the binary, so no system library is needed and `unixepoch('subsec')` (SQLite 3.42+) is available |
| `ratatui` | 0.30 | `crossterm_0_29`, `layout-cache`; default features off | The terminal board, drawn through crossterm |
| `chrono` | 0.4 | `clock`, `std`; default features off | Local time, day boundaries, DST-safe date arithmetic |
| `serde_json` | 1.0 | `preserve_order` | JSON output with stable key order; MCP messages |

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
| TR-DATA-8 | One config file, read by `main.rs` before any entry point runs (CLI, MCP server, terminal board, both hooks): `$HUDDLE_CONFIG`; else `$XDG_CONFIG_HOME/huddle/config.toml` (when absolute); else `%APPDATA%\huddle\config.toml` on Windows; else `$HOME/.config/huddle/config.toml` (`%USERPROFILE%` when `HOME` is unset). Flat `key = value` TOML with the keys `db`, `workdays`, `end_of_day`, `focus_minutes`, `theme`, `colors`, `intro`. A missing file means the defaults; an unknown key, a table or a bad value is an error naming the file and line | Done |

## CLI contract

| ID | Requirement | Status |
|---|---|---|
| TR-CLI-1 | `huddle` with no arguments opens the terminal board only when both stdin and stdout are terminals; otherwise it prints the usage | Done |
| TR-CLI-2 | On success, print one JSON value (or plain text for `help`, `hook`, `config path`, and `export` as CSV or Markdown) on stdout and exit 0. A list cut short by its page also says so on stderr (`huddle: showing tasks 1-50 of 73; add --offset 50 …`) | Done |
| TR-CLI-3 | On failure, print `Error: <message>` on stderr and exit 1 | Done |
| TR-CLI-4 | Options take `--name value` or `--name=value`; `--` ends options; `-h` means `--help`. Any other single-dash word (`-p`), an option the command doesn't take and a word past the command's arguments are errors | Done |
| TR-CLI-5 | A title, sprint name, note or path is one argument (quoted), or for titles, names and notes the words after `--` joined by spaces; unquoted words are refused with the quoted form in the message | Done |

### Commands

| Command | Arguments | Returns |
|---|---|---|
| `add "<title>"` | `--project --due --priority --status --desc --sprint --points --parent --every --tags` | task |
| `move <id> <status>` | `--reason` | task |
| `update <id>` | `--title --due --priority --project --desc --delete --restore --sprint --points --parent --every --tags` | task |
| `list` | `--status` (a status, `open`, `all`, `deleted`) `--all --deleted --project --query --due-before --sprint --tag --parent --limit --offset --with-total` | task[] (50 by default, up to 500); with `--with-total` `{tasks, total, offset, has_more}` |
| `show <id>` | — | `{task, subtasks, notes, time_entries, history}` |
| `note "<text>"` | `--kind --task --project` | `{id, kind, saved, saved_iso}` |
| `notes` | `--task --project --kind --limit --offset --with-total` | note[] (`{id, kind, content, task, project, written, written_iso}`), newest first; with `--with-total` `{notes, total, offset, has_more}` |
| `project add <slug> [path]` | `--no-hook`, `--replace` | `{slug, path, hook}` |
| `project list` | — | `{slug, path}[]` |
| `sprint add "<name>"` | `--project --start --end --goal` | sprint detail |
| `sprint list` | `--all` | sprint summary[] |
| `sprint show <id\|current>` | — | sprint detail |
| `sprint close <id\|current>` | — | sprint detail with `unfinished` |
| `start <id>` / `stop` | — | `{started, stopped}` / `{id, title, this_time, time_spent}` |
| `facts <period>` | `last_workday`, `today`, `week` | facts object; `warnings` (string[]) only when commits may be missing |
| `report [period]` | `today` (default), `week` | report object |
| `hook <commit\|session>` | — | plain text |
| `mcp` | — | runs the MCP server |
| `export` | `--format` (`json` default, `csv`, `md`) `--out` | json: `{huddle_export: 1, huddle_version, schema, exported_at, exported_iso, projects, sprints, tasks (each with tags), notes, time_entries, reminders, events}` with raw rows and ids; csv: live tasks, one row each, tags joined with commas (which a tag can't contain); md: a readable summary. With `--out`: `{file, format, bytes}`; an existing file is never overwritten |
| `import <file.json>` | `--merge` `--force` | `{imported: {<table>: count}, merged, ids_kept, export}`. Into an empty board ids are kept; a board in use is refused unless `--merge`, which adds rows with new ids, keeps their links and matches projects by slug, and stops a merged running timer at the export's time. `export` is the file's fingerprint, kept in the `board.import` event; merging an export the board already has is refused unless `--force`. Reads UTF-8 (with or without a byte-order mark) and UTF-16 with one. One transaction |
| `backup` | `--out` | `{file, bytes, tasks}`; a `VACUUM INTO` copy, by default `<board>-backup-<YYYYMMDD-HHMMSS>.db` next to the board, with `-2`, `-3`… when that name is taken; never overwrites |
| `config` | — | `{file, file_from, file_exists, settings: {<key>: {value, from}}}`; `from` is `default`, `config`, or for `db` also `SCRUM_DB` |
| `config path` | — | the config file path, plain text |
| `config init` | — | `{file, created}`; writes a commented default file only if there is none |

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
| `description` | string? | | Left out of `facts` |
| `deleted`, `deleted_iso` | string? | | Only on a deleted task (the trash, `get_task`) |

Other times come in pairs too: a readable one and an `_iso` one (`now_iso` in `facts`, `written_iso` on notes and the last report, `saved_iso` from `add_note`, `starts_iso` and `ends_iso` on sprints, where `ends_iso` is the midnight after the last day). Days in `report` and burndowns also carry a `date` like `2026-11-02`.

## MCP contract

| ID | Requirement | Status |
|---|---|---|
| TR-MCP-1 | Transport: stdio, one JSON-RPC 2.0 message per line, UTF-8; the server exits at end of input | Done |
| TR-MCP-2 | Methods: `initialize` (returns `protocolVersion`, `capabilities.tools` and `capabilities.prompts`, `serverInfo`, `instructions`), `ping`, `tools/list`, `tools/call`, `prompts/list`, `prompts/get`; any other request gets −32601 | Done |
| TR-MCP-3 | Messages without an `id` are notifications and get no reply, nor do responses from the client | Done |
| TR-MCP-4 | A tool result is `{"content":[{"type":"text","text":"<JSON>"}]}`. Bad input (a wrong id, date, status or argument type) sets `isError: true` with the message as text, so Claude can fix it; a board failure (the database) is JSON-RPC error −32603 | Done |
| TR-MCP-5 | Arguments given as numbers are accepted as text; booleans also as `"true"`/`"false"`; any other wrong type is a tool error. `tags` may be an array of strings or a comma-separated string; a tag can't contain a comma, and a non-string or comma in an array item is an error | Done |
| TR-MCP-6 | Supported protocol versions: `2025-11-25`, `2025-06-18`, `2025-03-26`, `2024-11-05`. `initialize` answers with the client's version when it is one of these, otherwise `2025-11-25`; the session keeps it | Done |
| TR-MCP-7 | From `2025-06-18` on, a tool result whose JSON is an object also carries it as `structuredContent` (lists of projects or sprints are arrays, so text only). **Gap:** no `outputSchema` yet | Partial |
| TR-MCP-8 | Errors: a line that isn't JSON gets −32700; a batch (array) or any non-object gets −32600 with `id: null`; a request with no method, a non-string method, a wrong `jsonrpc` or an `id` that is null or not a string or integer gets −32600; `params` that aren't an object, an unknown tool, `arguments` that aren't an object and an unknown prompt get −32602 | Done |
| TR-MCP-9 | `list_tasks` and `list_notes` take `limit` (1–500, default 50) and `offset` and return `{tasks\|notes, total, offset, has_more}` | Done |
| TR-MCP-10 | Prompts: `standup`, `plan_today`, `end_of_day`, `weekly_review`, `report`, `plan_sprint`, `sprint_review`, each with an optional `extra` argument. The text is the ritual's section of `skills/scrum/SKILL.md`, built into the binary with `include_str!`, so the skill and the prompts can't drift | Done |

### Tools

| Tool | Required | Optional | Read-only |
|---|---|---|---|
| `add_task` | `title` | `project, due, priority, status, description, sprint, points, parent, repeats, tags` | |
| `move_task` | `id, status` | `reason` | |
| `update_task` | `id` | `title, due, priority, project, description, delete, restore, sprint, points, parent, repeats, tags` | |
| `list_tasks` | — | `status` (a status, `open`, `all` or `deleted`), `project, query, due_before, sprint, tag, parent, limit, offset` | yes |
| `get_task` | `id` | — (returns `{task, subtasks, notes, time_entries, history}`; deleted tasks too) | yes |
| `add_note` | `content` | `kind, task, project` | |
| `list_notes` | — | `task, project, kind, limit, offset` | yes |
| `add_project` | `slug` | `path, hook, replace` | |
| `list_projects` | — | — | yes |
| `facts` | `period` | — | yes |
| `report` | — | `period` | yes |
| `add_sprint` | `name` | `project, start, end, goal` | |
| `list_sprints` | — | `all` | yes |
| `sprint` | — | `sprint` | yes |
| `close_sprint` | `sprint` | — | |
| `start_timer` | `id` | — | |
| `stop_timer` | — | — | |

## Hook contracts

| ID | Requirement | Status |
|---|---|---|
| TR-HOOK-1 | `project add` finds the top folder with `git rev-parse --show-toplevel` and writes one line to its `post-commit` hook: in `git config --type=path core.hooksPath` if set (relative to the top folder; `.husky/_` means `.husky/`), else `git rev-parse --git-path hooks` run from the top folder. A hooks path outside the repo and its git folder is skipped. An existing hook gets the line only if it has no `#!` or runs sh, bash, zsh or dash, and doesn't end in `exec`; the line goes before a closing `exit 0`. A new hook file starts `#!/bin/sh` and is made executable on Unix | Done |
| TR-HOOK-2 | `huddle hook commit` acts only when `git reflog -1 --format=%gs` starts with `commit:`, `commit (initial):` or `commit (merge):`. It reads the last commit (`git log -1`), finds the registered project whose path is the checkout's top folder or the main checkout (the parent of `git rev-parse --git-common-dir`), and moves only that project's tasks | Done |
| TR-HOOK-3 | Commit references: `#<n>` anywhere except a trailing `(#<n>)` on the subject line, inside a URL or inside backticks; a closing word (fix, fixes, fixed, close, closes, closed, resolve, resolves, resolved, done) applies to the references that follow it, continued by `and` and commas. Titles are printed without control characters | Done |
| TR-HOOK-4 | `huddle hook session [startup]` prints at most 5 tasks a line and about 2,000 characters of plain text to stdout, and nothing when there is nothing to report. `hooks/hooks.json` runs `huddle hook session startup` on the `startup` matcher and `huddle hook session` on `resume\|clear\|compact\|fork`, with a 10 s timeout and no `shell` field, so the same command runs in sh, Git Bash or PowerShell; a failure shows as a non-blocking hook notice | Done |
| TR-HOOK-5 | The commit hook's line runs `huddle`, else `huddle.cmd` through `cmd.exe /c` with MSYS path conversion off, and prints `huddle: no tasks moved …` to stderr when that fails; it never fails the commit | Done |

## Dates and times

| ID | Requirement | Status |
|---|---|---|
| TR-TIME-1 | Stored times are UTC epoch milliseconds; days start at local midnight, computed so DST gaps move forward an hour. Day counts (`+3d`, `+2w`, the week window, sprint lengths) are calendar days in local time, so a week across a DST change is still 7 days. Times Claude reads are local; window times are local ISO with offset | Done |
| TR-TIME-2 | Accepted input: `2026-10-31`, `2026-10-31T09:30`, RFC 3339, `today`, `tomorrow`/`tmrw`, weekday names (`fri`, `friday`), `next fri`, `+30m`, `+2h`, `+3d`, `+2w`, `in 2h`, each with an optional time (`9:30`, `5pm`, `at 9`). Results must fall in years 1000–9999; anything else is an error, never a wrapped or 1970 date | Done |
| TR-TIME-3 | A date with no time means the end of the workday (`end_of_day` in the config file, 18:00 by default); a time with no date means its next occurrence; today's weekday name after its time means next week; `next fri` is Friday of next week (weeks start Monday) | Done |
| TR-TIME-4 | Weekday names match whole words only; `next <weekday>` and weeks (`+2w`) are accepted. **Gap:** no months (`+1mo`), `eow` or `eom` | Partial |

## Terminal board

| ID | Requirement | Status |
|---|---|---|
| TR-TUI-1 | crossterm raw mode and alternate screen through `ratatui::try_init`, restored on exit and on panic | Done |
| TR-TUI-2 | Colours from the config file: `theme` dark (Catppuccin Mocha), light (Catppuccin Latte) or mono; `colors` auto (truecolor when `COLORTERM` is `truecolor`/`24bit` or in Windows Terminal, else xterm-256), `truecolor`, `256` or `16`. `NO_COLOR` set and non-empty turns colour off. `intro = false` skips the greeting | Done |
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
| TR-BUILD-6 | CI runs build, test, clippy and fmt on Linux, macOS and Windows for every push to `main` and every pull request | Done |

## Release and distribution

| ID | Requirement | Status |
|---|---|---|
| TR-REL-1 | Install from source with `cargo install --git https://github.com/tam11a/huddle` (needs `CARGO_NET_GIT_FETCH_WITH_CLI=true` while the repo is private); prebuilt binaries come first (TR-REL-4) | Done |
| TR-REL-2 | The Claude Code plugin installs from the repo's marketplace: `/plugin marketplace add tam11a/huddle`, `/plugin install huddle@huddle` | Done |
| TR-REL-3 | The plugin version in `.claude-plugin/plugin.json` equals the crate version | Done (`scripts/set-version.sh`; checked by CI and `tests/versions.rs`) |
| TR-REL-4 | Prebuilt binaries for Linux (x86_64, aarch64), macOS (x86_64, aarch64) and Windows (x86_64) on GitHub Releases, with SHA-256 checksums and shell/PowerShell installers, built by `.github/workflows/v-release.yml` (cargo-dist) only when a `v*` tag is pushed. **Gap:** Homebrew and Scoop/winget packages | Partial |
| TR-REL-5 | A CHANGELOG entry for every release: `CHANGELOG.md` keeps an `Unreleased` section, and `tests/versions.rs` fails unless the crate version has its own section ([releasing](../releasing.md)) | Done |
