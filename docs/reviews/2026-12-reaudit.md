# Re-audit, December 2026

A third pass over huddle at commit `de4a1f9`, after the [code audit](2026-12-audit.md) fixes landed, found **41 new issues**: 0 high, 18 medium or low-medium, 23 low. None of them can panic, and all 41 are now fixed, each with a test or a CI check. The worst ones fail to open a new board when several sessions start at once, bring back a stale repeat copy, let a merge double the board, and let terminal control characters or unknown arguments through.

Part of the [huddle documentation](../README.md). This adds to the [first review](2026-12-review.md) and the [code audit](2026-12-audit.md); nothing here repeats them.

## How it was done

| Area | Files | Method |
|---|---|---|
| Data, config and export | `src/board.rs`, `src/config.rs`, `src/time.rs`, `src/cli.rs` (import, export, backup) | Read in full; races reproduced with several processes opening one new board; repeats, merges and dates reproduced with the built binary |
| Terminal board | `src/tui.rs`, `src/ui.rs` | Read in full; colours measured as WCAG contrast ratios against the theme's base; keys checked in crossterm's source |
| Interfaces and contracts | `src/mcp.rs`, `src/hooks.rs`, `src/main.rs`, `skills/scrum/SKILL.md`, `README.md`, `docs/` | Read in full; MCP calls sent by hand; hooks tried in scratch repos; docs compared with the code |

Each finding says whether it was **reproduced** (seen happen), or **traced** (followed through the code to specific lines). Line numbers are at `de4a1f9`.

## Fix first

DA-1 to DA-13, TB-1 to TB-14 and IC-1 to IC-14 are fixed, each with a test or a CI check.

| # | Finding | Where |
|---|---|---|
| 1 | Several sessions opening a **new or older board at once fail mid-migration** | `board.rs:173-176` |
| 2 | `import --merge` of the same export twice **duplicates every task** silently, and can leave two timers running | `board.rs:1973-2059` |
| 3 | Finishing a repeating task again **brings back a stale copy**: old rule, title, sprint, and a due date that may be past | `board.rs:700-705` |
| 4 | A hook line appended after a trailing `exit` **never runs, though huddle reports success** | `hooks.rs:189-195` |
| 5 | MCP tools **silently ignore unknown or misplaced arguments**, so a typo changes nothing and says it worked | `mcp.rs:258-261` |
| 6 | Control characters reach the terminal through `export --format md|csv` to stdout | `cli.rs:362-377`, `hooks.rs:261` |

## Data, config and export

| ID | Finding | Where | Severity | Confidence |
|---|---|---|---|---|
| DA-1 | **Fixed:** each migration runs in a `BEGIN IMMEDIATE` transaction that reads `user_version` again inside it, the busy timeout is set before WAL, and the switch to WAL retries while another process holds the file; a test opens a new and an older board from 8 threads at once, 10 rounds. Was: Several processes opening a new or older board at once fail mid-migration ("table projects already exists", "duplicate column name: repeat_of"): `open_db` reads `user_version` before `BEGIN IMMEDIATE`, and sets `busy_timeout` after `journal_mode=WAL` | `board.rs:173-176` | Medium | Reproduced |
| DA-2 | **Fixed:** the copy that comes back is rebuilt from the task as it is now (title, rule, sprint, tags, parent) with its due date from the next turn of the rule, never in the past; it keeps its id. Was: Finishing a repeating task again restores the old withdrawn copy unchanged: old rule, due date, title and sprint, and its due date can already be past | `board.rs:700-705` | Medium | Reproduced |
| DA-3 | **Fixed:** each import records the export's fingerprint; merging an export the board already has (directly, or through a board restored from it) is refused unless `--force`, and a merged timer that was running is stopped at the export's time. Was: `import --merge` can leave two open timers (breaking one timer at a time), and merging the same export twice duplicates every task silently | `board.rs:1973-2059` | Medium | Reproduced |
| DA-4 | **Fixed:** on Windows a board path needs a drive letter or a network path; a Git Bash path like `/c/hudtest/x.db` is read as `C:\hudtest\x.db`, and any other path starting with `/` or `\` is refused. The config template and TR-DATA-1 say so. Was: Config `db = "/c/hudtest/x.db"` (Git Bash style) is accepted on Windows but resolves to `<current drive>:\c\hudtest\x.db` | `config.rs:224-235` | Medium | Traced |
| DA-5 | **Fixed:** `recur_day` is set when the repeat is set (or a task that doesn't repeat gets a due date), and kept when one copy's due date moves, so the undo round trip keeps the 31st; setting the repeat again with a new due date moves the day. Was: Changing a monthly copy's due date and back (what undo sends) loses `recur_day`, so a repeat on the 31st moves to the 28th for good | `board.rs:806-812` | Low-medium | Reproduced |
| DA-6 | **Fixed:** such a copy is due at the configured `end_of_day` as a wall-clock time. Was: A repeat copy of a task with no due date gets 18:00 hard-coded as milliseconds after midnight: it ignores `end_of_day`, and is an hour off on a DST change day | `board.rs:715` | Low | Reproduced |
| DA-7 | **Fixed:** `SCRUM_DB` follows the config file's `db` rules (absolute or `~/`, a drive on Windows); `:memory:` still works. Was: A relative `SCRUM_DB` is accepted and makes a new board in every folder, though a relative `db` in the config file is refused | `board.rs:85-86` | Low | Reproduced |
| DA-8 | **Fixed:** a board whose `user_version` is above what this huddle knows is refused with "this board was made by a newer huddle (schema N …); upgrade huddle", and left untouched. Was: An older huddle opens and writes a board made by a newer one (`user_version` above what it knows) without a word | `board.rs:173-176` | Low | Reproduced |
| DA-9 | **Fixed:** import reads UTF-8 with or without a byte-order mark and UTF-16 with one; UTF-16 without one gets a message saying how to save it as UTF-8. Was: `import` fails on a file that starts with a UTF-8 byte-order mark, and PowerShell 5.1's `>` writes UTF-16 | `cli.rs:379-383` | Low | Reproduced |
| DA-10 | **Fixed:** a default name already taken gets `-2`, `-3`…; a name given with `--out` is still never overwritten. Was: Two default backups in the same second fail with "already exists; give another --out", though the user gave no name | `board.rs:2065-2080` | Low | Reproduced |
| DA-11 | **Fixed:** an unquoted value gets the hint for its key: quote it (`theme = "dark"`), write `true`/`false` in lower case, or give a whole number from 1 to 600. Was: Config errors suggest the wrong fix: `intro = True` says to quote it, and a focus_minutes that isn't a whole number does too | `config.rs:185` | Low | Reproduced |
| DA-12 | **Fixed:** tags are joined with commas, which a tag can't contain (tags are split on commas when set, and now when imported too). Was: The CSV tags cell joins tags with `;`, but a tag may contain `;`, so the cell can't be split back | `board.rs:1876` | Low | Reproduced |
| DA-13 | **Fixed:** the range is checked on the local calendar, a time past any calendar is refused rather than read as 1970, and RFC 3339 without seconds (`2026-12-31T09:30Z`, `…T09:30+01:00`) reads. Was: The date range check uses the UTC year, not the local one, and `2026-12-31T09:30Z` (RFC 3339 without seconds) is refused | `time.rs:107-112`, `194-199` | Low | Traced |

## Terminal board

| ID | Finding | Where | Severity | Confidence |
|---|---|---|---|---|
| TB-1 | **Fixed:** `a` fixes the column when it is pressed (in the prompt's label, "New task in doing"), so a refresh or a change by Claude while typing can't move the new task. Was: `a` adds to the column under the cursor when Enter is pressed, not when `a` was; a refresh while typing can move it | `tui.rs:630`, `696` | Medium | Traced |
| TB-2 | **Fixed:** with DA-5, the day a monthly repeat keeps survives the board's undo; a board test sets a due date with `t`, undoes it with `u` and finishes the task, and the next copy is due on the 31st. Was: Undoing a due-date change resets a monthly repeat's `recur_day` (the board side is DA-5) | `tui.rs:436`, `board.rs:808` | Medium | Reproduced |
| TB-3 | **Fixed:** in 16 colours the light theme maps its greys by role: black text, dark grey dim text, light grey borders, a bright white background; the selected card or row is reverse video there. Was: The light theme in 16 colours is unreadable: DIM maps to Gray on White, SURFACE and BASE are both White, so the selection doesn't show | `ui.rs:150-160` | Medium | Traced |
| TB-4 | **Fixed:** Latte's yellow, peach, green, teal, pink, blue and greys are darkened, keeping their hue, to at least 4.5:1 on the base (and 3:1 on the selection); Mocha's dim text goes from 4.4:1 to 4.6:1. Text drawn in the border grey uses the dim colour. A test computes every ratio in both themes (NFR-A11Y-4). Was: Light theme in truecolor: YELLOW is 2.31:1 on the Latte base, PEACH 2.64, GREEN 2.96, TEAL 3.31, all under the 4.5:1 text minimum | `ui.rs:57-72` | Low-medium | Measured |
| TB-5 | **Fixed:** any key that gives a message restarts the toast, even with the same text; a key that says nothing still leaves an error red until it fades. Was: The same toast message twice in a row gives no feedback, a side effect of the T-11 fix | `tui.rs:589` | Low-medium | Traced |
| TB-6 | **Fixed:** focus ends, and says so, when its timer is stopped or replaced elsewhere, and the header shows the timer that runs instead of the focus countdown. Was: Focus keeps counting, and hides another running timer, after its own timer is stopped elsewhere | `tui.rs:406-423`, `ui.rs:406-413` | Low-medium | Traced |
| TB-7 | **Fixed:** ctrl+alt+letter is typed as the character only on Windows, which reports AltGr that way; elsewhere it is ignored like ctrl or alt alone. Was: Ctrl+Alt+letter acts as the plain key on Linux and macOS; the AltGr exception should be Windows only | `tui.rs:801` | Low-medium | Traced |
| TB-8 | **Fixed:** under about 80 columns the list drops its project column, then the due date, so the title keeps at least 16 cells. Was: The list view loses task titles under about 70 columns | `ui.rs:570` | Low | Reproduced |
| TB-9 | **Fixed:** the gauge takes a quarter of the header (12 to 30 cells); counts show whole or not at all, and a sprint or the file name that doesn't fit ends in "…". Was: Header stats are cut on narrow screens: the gauge is a fixed 30 cells | `ui.rs:378` | Low | Reproduced |
| TB-10 | **Fixed:** the prompt cursor moves and deletes by grapheme cluster (`unicode-segmentation`, already a dependency) and draws an accent or emoji sequence whole. Was: The prompt cursor splits combining marks and emoji sequences | `tui.rs:145-154`, `ui.rs:815` | Low | Traced |
| TB-11 | **Fixed:** `E` writes the description and `f` starts or stops focus on the task page, and its bottom line names them. Was: The task page's hints name keys (`E`, `f`) that do nothing there | `ui.rs:1204`, `1228`, `tui.rs:487` | Low | Traced |
| TB-12 | **Fixed:** help says the configured length ("focus: 50 minutes on it, or stop"). Was: Help always says focus lasts 25 minutes, ignoring `focus_minutes` | `ui.rs:875` | Low | Traced |
| TB-13 | **Fixed:** only `y` deletes and only `n`, `esc` or `enter` keep the task; the wheel and other keys leave the question open. Was: The mouse wheel cancels the delete confirmation | `tui.rs:603`, `969` | Low | Traced |
| TB-14 | **Fixed:** a failed answer keeps the prompt open with what was typed; a failed reload keeps the last board and says why (logged once while it lasts); a key typed into an open prompt no longer reads the board again; the stand-up error goes through the same 20-entry log. Was: An error closes the prompt and loses the typed text; a failed board load in the main loop quits the board. Also each key loads the board twice, and the stand-up error path skips the 20-entry log cap | `tui.rs:585`, `943`, `977` | Low | Traced |

## Interfaces and contracts

| ID | Finding | Where | Severity | Confidence |
|---|---|---|---|---|
| IC-1 | **Fixed:** a closing `exit` of any kind (`exit $?`, `exit 1`, `exit "$status"`) gets the line just before it; a hook whose end can't be read safely (`exec`, an `exit` or `return` after other commands on the last line, a line that carries on, an unfinished here-document) is left alone and the answer gives the exact line, so nothing is reported installed that wouldn't run. Was: A hook line appended after a trailing `exit $?` or `exit 1` never runs, but huddle reports success | `hooks.rs:189-195` | Medium | Reproduced |
| IC-2 | **Fixed:** an argument the tool's schema doesn't list is a tool error naming it and the ones the tool takes, and nothing changes; every `inputSchema` sets `additionalProperties: false`. `update_task`'s schema now lists `status` and `reason`, which it always took. Was: MCP tools silently ignore unknown or misplaced arguments (`update_task {"state":"done"}`, `add_task {"due_date":"fri"}`) | `mcp.rs:258-261` | Medium | Reproduced |
| IC-3 | **Fixed:** README, `docs/releasing.md` and TR-REL-1 no longer say the repo is private or that installing needs a login or `CARGO_NET_GIT_FETCH_WITH_CLI`; the ARM runner note says the runner is free for public repos and what to do when it has no capacity. Was: The docs say the repo is private, but it is public | `README.md:97-100`, `docs/releasing.md:57-58`, `technical-requirements.md:194` (TR-REL-1) | Medium | Traced |
| IC-4 | **Fixed:** huddle writes only to `.git/hooks`, or a `core.hooksPath` inside the git folder or ignored by git; a tracked or trackable one such as `.husky/` is left alone, and the answer says why and gives the line to add (to `.husky/post-commit` for husky). That shared line does nothing and prints nothing where huddle isn't installed, and both lines ask `where /q huddle.cmd` first, so cmd.exe never prints "is not recognized". Was: huddle writes into an in-repo hooks folder that is usually committed (`.husky/post-commit`), spreading the line to teammates and printing cmd.exe errors on machines without huddle | `hooks.rs:204-214` | Medium | Traced |
| IC-5 | **Fixed:** one sanitiser, `board::printable`, takes control characters out of titles, descriptions, blocked reasons, tags, sprint names and paths in `export --format md\|csv` (stdout or `--out`; a CSV cell keeps `\n` and `\t`), the session summary (blocked reasons too), the commit hook's lines and error messages. Was: Control characters reach the terminal through `export --format md|csv` to stdout, and the session summary doesn't strip them from blocked reasons | `cli.rs:362-377`, `hooks.rs:261` | Medium | Reproduced |
| IC-6 | **Fixed:** `"none"` (any case) and `""` clear project, due, sprint, points, parent and repeats, when adding and updating, through the CLI and MCP alike; `none` can't be a project slug; the schemas and SKILL.md say so. Was: Clearing fields is inconsistent: project `"none"` fails, while due `""` silently clears | `mcp.rs:406` | Low-medium | Reproduced |
| IC-7 | **Fixed:** a reason given with any status but blocked (or to a task that isn't blocked) is refused with a message saying so; the board's undo sends a reason back only to a blocked status. Was: A `blocked_reason` given with `--reason` is stored on a task that isn't blocked | `cli.rs:295`, `mcp.rs:284` | Low | Reproduced |
| IC-8 | **Fixed:** 2025-03-26 is no longer offered, since it requires batches; a client asking for it (or any unknown version) gets the newest supported version older than its own, here 2024-11-05. Was: Protocol 2025-03-26 is accepted but its batches are refused, though that version requires batch support | `mcp.rs:9`, `76` | Low | Traced |
| IC-9 | **Fixed:** lines are read as bytes; one that isn't UTF-8 gets a −32700 parse error with `id: null`, and the server reads on. Was: One line of invalid UTF-8 stops the MCP server | `mcp.rs:42` | Low | Reproduced |
| IC-10 | **Fixed:** `--help`, `-h`, `help` and the new `--version` print without opening or creating a board, even with a broken config file; a mistake in `theme`, `colors`, `intro` or `focus_minutes` is a warning on stderr for the CLI, MCP server and hooks (and listed by `huddle config`), and only the terminal board refuses to open; a bad `db` still stops everything. Was: `huddle --help` opens or creates the board; a config error that only matters to the terminal board (`theme = "x"`) stops `--help`, the session hook and the MCP server; there's no `--version` | `main.rs:18-27` | Low | Reproduced |
| IC-11 | **Fixed:** `huddle mcp <x>` says "mcp takes no arguments, got "x""; `huddle mcp --help` prints the usage. Was: `huddle mcp <anything>` says unknown command "mcp" | `main.rs:24` | Low | Reproduced |
| IC-12 | **Fixed:** SKILL.md gives the prebuilt-binary install first, then `cargo install`; its `update_task` row names every schema argument (a test holds it to the schema); `sprint close <id\|current>`; the rest of the table was checked against the code. Was: SKILL.md's install route, `update_task --status/--reason` against the schema, and `sprint close <id|current>` disagree with the code and docs | `skills/scrum/SKILL.md` | Low | Traced |
| IC-13 | **Fixed:** `scripts/set-version.sh` writes the README badge and `--check` (CI) compares it, as does a test in `tests/versions.rs`; `docs/releasing.md` says so; the README no longer counts dependencies and TR's dependency table lists all six. Was: The README's version badge is hard-coded and not updated by `scripts/set-version.sh`; the README says four dependencies, `Cargo.toml` has six | `README.md`, `scripts/set-version.sh` | Low | Traced |
| IC-14 | **Fixed:** CI installs the cargo-dist version `dist-workspace.toml` pins (cached) and runs `dist generate --check`, and runs actionlint 1.7.12 with shellcheck on every workflow. Was: CI never runs `dist generate --check`, so the release workflow can drift from `dist-workspace.toml` | `.github/workflows/` | Low | Traced |

**Checked and sound:** no panics from the new import, export and backup code; SQL still always uses bound parameters; the config parser refuses unknown keys and tables.

## Suggested order

1. **Data safety:** DA-1, DA-2, DA-3, DA-5, DA-8. Done: these stop failed opens, stale copies and doubled boards.
2. **Paths and files:** DA-4, DA-7, DA-9, DA-10, DA-12, DA-13, DA-6, DA-11. Done, each with a test.
3. **Interfaces:** IC-1, IC-2, IC-5, IC-4, then IC-6 to IC-14. Done: these stop silent failures Claude and the user can't see.
4. **Terminal board:** TB-1, TB-2 (with DA-5), TB-3, TB-4, then TB-5 to TB-14. Done.
