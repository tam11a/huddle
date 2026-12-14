# Non-functional requirements

huddle meets 31 of 33 quality requirements in full and 2 in part; none are planned. Its strongest qualities are privacy and data safety, and the performance targets are measured (`cargo test --release -- --ignored speed`). Its weakest is still packaging: prebuilt binaries and install scripts are ready, but no package manager carries huddle yet.

Part of the [huddle documentation](../README.md). Status values: **Done**, **Partial** (gap named), **Planned**.

| Quality | Done | Partial | Planned |
|---|---|---|---|
| [Privacy](#privacy) | 3 | 0 | 0 |
| [Reliability](#reliability) | 6 | 0 | 0 |
| [Performance](#performance) | 4 | 0 | 0 |
| [Portability](#portability) | 3 | 0 | 0 |
| [Usability](#usability) | 2 | 1 | 0 |
| [Accessibility](#accessibility) | 4 | 0 | 0 |
| [Maintainability](#maintainability) | 4 | 0 | 0 |
| [Security](#security) | 2 | 1 | 0 |
| [Compatibility](#compatibility) | 3 | 0 | 0 |
| **Total** | **31** | **2** | **0** |

## Privacy

| ID | Requirement | Status | How it is met or checked |
|---|---|---|---|
| NFR-PRIV-1 | Keep all data in one local SQLite file; make no network calls other than running the local `git`, except a once-a-day check of GitHub Releases for a newer huddle (`curl`, sending nothing about the user; `update_check = false` turns it off) and, when the user sets `github = true`, `gh` reading their pull requests | Done | No HTTP client in the dependency tree; the subprocesses are `git`, `curl` for the update check (6 s, then killed; never for an in-memory board), and `gh` only with `github = true` |
| NFR-PRIV-2 | Collect no telemetry or usage data | Done | No telemetry code |
| NFR-PRIV-3 | Let the user choose the board file, the same for every entry point: `db` in the config file (read by the CLI, MCP server, terminal board and both hooks), or `SCRUM_DB`, which still wins | Done | `config.rs`, `board.rs` (`db_source`); test `every_entry_point_reads_one_config_file` |

## Reliability

| ID | Requirement | Status | How it is met or checked |
|---|---|---|---|
| NFR-REL-1 | Run every write in a transaction (`BEGIN IMMEDIATE`) and roll back on any error | Done | `board.rs:125` |
| NFR-REL-2 | Let Claude and the terminal board write at once: WAL journal and a 5 s busy timeout | Done | `board.rs:117` |
| NFR-REL-3 | Upgrade older boards in place with append-only migrations tracked by `user_version`; never edit a shipped migration | Done | `board.rs:59`; test `migration_2_upgrades_an_existing_board_in_place` |
| NFR-REL-4 | Never fail a stand-up because a repo is missing, isn't git or has no email; skip it | Done | `board.rs:1010` |
| NFR-REL-5 | Time out `git` calls so a dead network mount can't hang a stand-up: 5 s a repo, then the call is killed and `facts` says which repo it left out; the board's stand-up reads commits off the UI thread | Done | `board.rs` (`GIT_TIMEOUT`), `tui.rs` |
| NFR-REL-6 | Export, import and back up the board (JSON, Markdown, CSV), and send a task to GitHub as an issue | Done | `huddle issue <id>` (with `github = true`: `gh issue create` in the project's repo, description and criteria as a checklist, the issue linked in a note), `huddle export` (`--format` json, csv or md), `huddle import` (all or nothing; a board in use needs `--merge`, and the same export twice `--force`), `huddle backup` (`VACUUM INTO`, then the copy is checked); tests `a_json_export_restores_into_an_empty_board_exactly`, `merging_adds_rows_with_new_ids_and_keeps_their_links`, `export_import_and_backup_round_trip_through_files` |

## Performance

| ID | Requirement | Status | How it is met or checked |
|---|---|---|---|
| NFR-PERF-1 | Answer any CLI or MCP call in under 200 ms on a 1,000-task board, excluding `git` | Done | Measured by `speed_on_a_big_board` (`cargo test --release -- --ignored speed`): the slowest calls (`facts week`, `report month`, the board resource) take about 30 ms; the `events_task` index (migration 7) took `facts week` from 238 ms to 29 ms |
| NFR-PERF-2 | Use almost no CPU when the terminal board is idle: redraw at ~30 fps only while something moves, otherwise sleep until a key or the 2 s refresh | Done | `ui.rs:102` |
| NFR-PERF-3 | Show every task on boards up to 1,000 tasks and keep search fast to 5,000 | Done | The terminal board loads every open task (5,000 in about 100 ms) and search on 5,000 takes about 30 ms, in `speed_on_a_big_board` |
| NFR-PERF-4 | Build a small release binary: LTO, one codegen unit, stripped, opt-level 3 | Done | `Cargo.toml` `[profile.release]` |

## Portability

| ID | Requirement | Status | How it is met or checked |
|---|---|---|---|
| NFR-PORT-1 | Run on Linux, macOS and Windows. The session hook's command runs in sh, Git Bash or PowerShell; the commit hook finds `huddle` or `huddle.cmd` in Git for Windows' sh | Done | `hooks/hooks.json`, `hooks.rs:14`; CI on all three |
| NFR-PORT-2 | Store times as UTC epoch milliseconds and read days in local time, safe across daylight-saving changes | Done | `time.rs:15` |
| NFR-PORT-3 | Let the user set the work week, end-of-day time and focus length | Done | Config keys `workdays` (streaks, `weekdays` repeats), `end_of_day` (a date with no time), `focus_minutes`; defaults Mon–Fri, 18:00, 25 min (`config.rs`) |

## Usability

| ID | Requirement | Status | How it is met or checked |
|---|---|---|---|
| NFR-USE-1 | Make every error say what was wrong and how to fix it (known projects, accepted date forms, valid statuses) | Done | e.g. `board.rs:310`, `time.rs:106` |
| NFR-USE-2 | Fit or scroll every screen at 80×24 | Done | Screens scroll with a scrollbar and "↓ N more"; columns fold under 90 columns; tested at 80×24 and 60×20 in `tui.rs` |
| NFR-USE-3 | Install without a Rust toolchain (prebuilt binaries, package managers). **Gap:** no Homebrew, Scoop or winget package yet, and the binaries appear with the first tagged release | Partial | `.github/workflows/v-release.yml` builds five targets on a `v*` tag; shell and PowerShell installers; README "Install"; [releasing](../releasing.md) |

## Accessibility

| ID | Requirement | Status | How it is met or checked |
|---|---|---|---|
| NFR-A11Y-1 | Turn colour off when `NO_COLOR` is set | Done | `ui.rs:50` |
| NFR-A11Y-2 | Never carry meaning by colour alone | Done | Urgent and high show as U and H, overdue dates as "!", and under `NO_COLOR` (and in the light theme in 16 colours) the selected card or list row is reverse video (`ui.rs` `reverse_selection`) |
| NFR-A11Y-3 | Offer a light theme and a 256-colour fallback | Done | `theme = "light"` (Catppuccin Latte) or `"mono"`; `colors = "auto"` picks truecolor only when `COLORTERM` says so or in Windows Terminal, else the nearest xterm-256 colours; `"16"` maps by hue to the ANSI colours, and the light theme's greys by role (black text, dark grey dim text, a bright white background) so text stays readable on a light terminal (`ui.rs` `paint`, `light16`) |
| NFR-A11Y-4 | Keep text readable: at least 4.5:1 contrast (WCAG 2) for every text colour on the background, in both themes | Done | Latte's yellow, peach, green, teal, pink, blue and greys are darkened, keeping their hue, and Mocha's dim text lightened; text is also at least 3:1 on the selected card's background, and body text 4.5:1. Borders and empty bar segments are decoration and exempt. A test computes every ratio (`ui.rs` `text_colours_reach_wcag_contrast_in_both_themes`) |

## Maintainability

| ID | Requirement | Status | How it is met or checked |
|---|---|---|---|
| NFR-MAINT-1 | Keep every rule in `src/board.rs`; CLI, MCP, terminal board and hooks only call it | Done | Code review |
| NFR-MAINT-2 | Test board logic, argument parsing, MCP handling, hooks and terminal rendering, plus end-to-end tests of the binary | Done | Unit tests in each module; `tests/cli.rs` |
| NFR-MAINT-3 | Run tests, clippy and rustfmt in CI on all three operating systems | Done | `.github/workflows/ci.yml` |
| NFR-MAINT-4 | Keep the version in one place: `Cargo.toml`, copied to `Cargo.lock` and `.claude-plugin/plugin.json` by `scripts/set-version.sh` | Done | CI job `versions` runs `scripts/set-version.sh --check`; `tests/versions.rs` checks the plugin version and that `CHANGELOG.md` has the version's section |

## Security

| ID | Requirement | Status | How it is met or checked |
|---|---|---|---|
| NFR-SEC-1 | Pass every value to SQL as a bound parameter; build statements only from fixed column names | Done | `board.rs:599` |
| NFR-SEC-2 | Never overwrite a user's existing git hook; add one line, once, and only to a sh hook it can run in; never edit a hooks folder other repos share | Done | `hooks.rs:181` |
| NFR-SEC-3 | Make Claude ask before changing more than one task. **Gap:** a rule in the skill and MCP instructions, not enforced in code | Partial | `SKILL.md`, `mcp.rs:10` |

## Compatibility

| ID | Requirement | Status | How it is met or checked |
|---|---|---|---|
| NFR-COMP-1 | Open boards made by older versions: migration 1 unchanged, letter-prefixed ids, one event payload shape | Done | Tests `migration_2_upgrades_an_existing_board_in_place`, `events_keep_their_payload_shape` |
| NFR-COMP-2 | Negotiate the MCP protocol version: the client's version when it is one huddle supports (2024-11-05, 2025-06-18, 2025-11-25), else the newest supported one older than it, else the newest. 2025-03-26 isn't offered, since it requires JSON-RPC batches | Done | `mcp.rs` |
| NFR-COMP-3 | Follow the Claude Code plugin, marketplace and hooks formats | Done | `.claude-plugin/`, `hooks/hooks.json` |
