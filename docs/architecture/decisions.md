# Design decisions

These are the choices that shape huddle, recorded after the fact from the code and its history. Each says what was decided, why, and what it costs. New decisions are added at the end with the next number.

Part of the [huddle documentation](../README.md).

| ADR | Decision | Status |
|---|---|---|
| [ADR-1](#adr-1-one-binary-in-rust) | One binary, in Rust | Accepted |
| [ADR-2](#adr-2-sqlite-in-one-local-file) | SQLite in one local file | Accepted |
| [ADR-3](#adr-3-every-rule-lives-in-boardrs) | Every rule lives in `board.rs` | Accepted |
| [ADR-4](#adr-4-a-hand-written-mcp-server) | A hand-written MCP server | Accepted |
| [ADR-5](#adr-5-facts-from-the-board-words-from-claude) | Facts from the board, words from Claude | Accepted |
| [ADR-6](#adr-6-freeze-the-first-schema) | Freeze the first schema | Accepted |
| [ADR-7](#adr-7-an-append-only-event-log) | An append-only event log | Accepted |
| [ADR-8](#adr-8-commit-references-scoped-to-the-repos-project) | Commit references scoped to the repo's project | Accepted |
| [ADR-9](#adr-9-the-terminal-board-polls-the-database) | The terminal board polls the database | Accepted |
| [ADR-10](#adr-10-soft-delete) | Soft delete | Accepted |
| [ADR-11](#adr-11-human-friendly-json) | Human-friendly JSON | Under review |
| [ADR-12](#adr-12-one-config-file-read-by-every-entry-point) | One config file, read by every entry point | Accepted |
| [ADR-13](#adr-13-export-as-a-raw-dump-import-keeps-ids-only-into-an-empty-board) | Export as a raw dump; import keeps ids only into an empty board | Accepted |
| [ADR-14](#adr-14-huddle-writes-the-stand-up-text) | huddle writes the stand-up text | Accepted |

## ADR-1: One binary, in Rust

**Decision.** huddle is a single Rust binary. It began as a Node tool and was rewritten in Rust (commit `edab592`).

**Why.** One file to install and run on any OS; fast start-up, which matters because every hook and CLI call starts a new process; SQLite compiled in, so nothing else needs installing.

**Cost.** Installing from source needs a Rust toolchain, which is the main barrier to trying huddle until prebuilt binaries ship.

## ADR-2: SQLite in one local file

**Decision.** All data lives in one SQLite file in the user's data folder, opened in WAL mode with a 5 s busy timeout.

**Why.** Local-first and private by default; transactions and constraints for free; several processes (Claude's MCP server, the terminal board, a git hook) can safely share one file.

**Cost.** No sync between machines. Putting the file in a synced folder (Dropbox, iCloud) risks corrupting the WAL; a sync story needs its own design.

## ADR-3: Every rule lives in `board.rs`

**Decision.** CLI, MCP, the terminal board and hooks are thin adapters. Validation, state changes, events and derived numbers all live in `board.rs`.

**Why.** A task moved by Claude, by a key press or by a commit follows exactly the same rules and leaves the same trail, so stand-ups and reports can trust the data.

**Cost.** `board.rs` is a 1,300-line module covering many concerns. Splitting it (tasks, sprints, time, stats, facts) is likely as it grows.

## ADR-4: A hand-written MCP server

**Decision.** `huddle mcp` implements JSON-RPC over stdio by hand with `serde_json`, without an MCP SDK (commit `2df8a29`).

**Why.** The protocol surface huddle needs (initialize, ping, tools/list, tools/call) is small; no async runtime or extra dependency is needed.

**Cost.** Protocol changes must be tracked by hand. Today the server echoes the client's protocol version instead of negotiating, and offers no prompts, resources or structured output.

## ADR-5: Facts from the board, words from Claude

**Decision.** huddle returns facts; Claude writes the prose. The skill and the MCP server instructions both forbid inventing tasks, commits or blockers, and require asking before bulk changes.

**Why.** A stand-up is only useful if it is true. Keeping generation out of huddle keeps it deterministic and testable, and keeps any API key out of it.

**Cost.** The rules are instructions to the model, not checks in code. A misbehaving client could still make bulk changes.

## ADR-6: Freeze the first schema

**Decision.** Migration 1 never changes, including its `test_cmd` column, which nothing uses yet (its `reminders` table is used since 1.0). Ids with a letter prefix (`O-12`) are accepted, and event payloads keep one shape.

**Why.** Boards made by any earlier version open and upgrade in place.

**Cost.** Some unused schema stays until a feature (reminders, a per-project test command) puts it to work.

## ADR-7: An append-only event log

**Decision.** Every change appends a row to `events`; nothing updates or deletes events.

**Why.** "What moved yesterday", cycle time and hours blocked can only be answered from history, not from current state.

**Cost.** The log grows without bound (small rows, so this is years away from mattering). Reports scan it, and undo doesn't use it yet.

## ADR-8: Commit references scoped to the repo's project

**Decision.** The post-commit hook moves only tasks that belong to the project registered for that repo.

**Why.** `#12` in a commit usually means a GitHub issue. Scoping stops a commit in one repo from moving an unrelated task 12.

**Cost.** Tasks without a project are never moved by commits, and the user must register each repo.

## ADR-9: The terminal board polls the database

**Decision.** The board reloads from SQLite every 2 s and after each key, rather than being notified of changes.

**Why.** No IPC, no daemon, no file watcher; changes from Claude appear within 2 s, which is fast enough for a person watching.

**Cost.** Repeated full reloads (2–3 per key press). Fine at hundreds of tasks; worth narrowing in the thousands.

## ADR-10: Soft delete

**Decision.** Deleting sets `deleted_at`; restore clears it.

**Why.** Mistakes are cheap to undo, and history (events, time, notes) keeps pointing at a real row.

**Cost.** Deleted tasks pile up, and there is not yet a way to list them.

## ADR-11: Human-friendly JSON

**Decision.** Task JSON uses display forms: `"#12"` ids, `"Mon 2 Nov, 18:00"` dates, `"1h05"` durations, `"1/2 done"` subtasks.

**Why.** Claude can quote values straight into a stand-up without converting them.

**Cost.** No year in dates, which is ambiguous near New Year; priority is still a number. **Under review:** the plan for 0.8 adds ISO dates and priority names next to the display forms rather than replacing them.

## ADR-12: One config file, read by every entry point

**Decision.** Settings live in one TOML file: `$HUDDLE_CONFIG`; else `$XDG_CONFIG_HOME/huddle/config.toml` (when absolute); else `%APPDATA%\huddle\config.toml` on Windows; else `~/.config/huddle/config.toml`. `main.rs` reads it before anything else, so the CLI, the MCP server, both hooks and the terminal board see the same values. It holds `db`, `workdays`, `end_of_day`, `focus_minutes`, `theme`, `background`, `colors`, `intro`, `definition_of_done`, `mcp_tools`, `timer_cap_hours`, `github`, `update_check` and the five `standup_*` keys. `SCRUM_DB` still wins over `db`. A missing file means the defaults; a mistake (an unknown key, a bad value, a table) stops every command with the file and line, except `huddle config path` and `huddle config init`. The file is read by a small parser in `src/config.rs` that takes flat `key = value` lines only.

**Why.** Claude Code passes its `env` settings to the MCP server and the session hook, but not to the git post-commit hook or to a `huddle` typed in a terminal, so `SCRUM_DB` set there split the board in two (NFR-PRIV-3). A file every process reads has no such gap. Rejecting unknown keys catches typos such as `focus_minuts` instead of silently ignoring them. A hand-written parser adds no dependency (the `toml` crate would bring serde and several parser crates for seven flat keys).

**Cost.** Only a subset of TOML is accepted: no tables, no multi-line strings or arrays, no dates. A config written for a newer huddle with a new key stops an older binary until the key is removed. The theme and colour depth are read once when the board opens.

## ADR-13: Export as a raw dump; import keeps ids only into an empty board

**Decision.** `huddle export --format json` writes every table's rows as they are stored (ids, epoch milliseconds, the event log), each task carrying its tags, with a format version (`huddle_export: 1`) and the schema version. `huddle import` reads it back in one transaction. Into an empty board every row keeps its id. A board with anything on it is refused unless `--merge`, which adds every row with a new id, points references at the new ids, and treats a project whose slug is already registered as the same project. Each import records a fingerprint of the export (FNV-1a of its JSON) in its `board.import` event; merging an export the board already has is refused unless `--force`, and a merged timer that was still running is stopped at the export's time, so one timer runs at most. `huddle backup` is a separate `VACUUM INTO` copy of the SQLite file.

**Why.** A raw dump round-trips exactly, so a restore loses nothing (history, time entries, deleted tasks), and keeping ids means "#12" in old commits and notes still names the same task. Refusing a non-empty board by default means an import can never quietly mix two boards; `--merge` is the explicit way to do it, and it never overwrites a row. Column names are checked against the live schema, so an export from a newer huddle is refused rather than half-read. `VACUUM INTO` gives a consistent copy while Claude or the board is writing, which a file copy of a WAL database does not.

**Cost.** The JSON follows the schema, so a future migration that renames a column needs import to map the old name. A merge doesn't rewrite task ids written inside event payloads or note text. The CSV and Markdown exports are one-way.

## ADR-14: huddle writes the stand-up text

**Decision.** `board::standup_lines` turns facts into the finished stand-up, in the format the user set (`standup_sections`, `standup_style`, `standup_include`, `standup_empty`, `standup_intro`). The board's `s`, `huddle standup` and `facts last_workday` (as `formatted`) all give that same text, and the skill tells Claude to pass it on word for word. This narrows ADR-5: Claude still writes the plans, reviews and reports.

**Why.** A stand-up has a fixed shape that a team expects every day. Written by Claude it came out differently each time and differed from the one on the board; written once in code it is the same everywhere, testable, and can be previewed in the settings.

**Cost.** Lines are the board's own titles and commit subjects, not smoothed into sentences or merged when two say the same thing in different words. Only exact repeats are dropped, so a poorly named task or commit reads as it was written.
