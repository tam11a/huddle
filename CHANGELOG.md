# Changelog

Every release of huddle, newest first. The version is set in one place (`Cargo.toml`; `scripts/set-version.sh` copies it to `Cargo.lock`, the plugin manifest and the README badge), and each release gets a section here before it is tagged ([releasing](docs/releasing.md)). The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/); versions follow [Semantic Versioning](https://semver.org/).

## [Unreleased]

### Added

- **A landing page** for huddle.tam11a.dev in `site/`: plain HTML with no build step, published by Netlify (`netlify.toml`). Its board pictures are real frames drawn by the terminal board (`cargo test site_frames -- --ignored`), and `scripts/set-version.sh` keeps its version in step.
- **`background` in the config file:** `"theme"` (the default) paints the theme's own background, `"terminal"` leaves your terminal's, transparent ones included (FR-TUI-12).
- **Your own stand-up format:** set its headings, their order and which appear, the style (Markdown, Slack, Teams or plain text), whether lines carry ids, projects and time, whether commits and pull requests are listed or summed up, the text for an empty section, and a first line. The settings screen previews it from your own board. `s` on the board, the new `huddle standup` and Claude all give the same text, and `y` on the board copies it, over SSH too (FR-FACT-4, FR-TUI-11).
- **Pick a project, tags, a due date or points from a list** on the board, instead of typing them from memory. The list narrows as you type, and a typed date shows the day it means (FR-TUI-13).
- **Choose the project while adding a task,** with its priority, date and tags: `Fix login !high @web due:fri #bug`. `tab` lists the projects, and the prompt shows what it understood before you press `enter` (FR-TUI-13).
- **Filters in the search:** `@project`, `#tag`, `!priority` and `due:date` narrow it, with or without words, and `@none` finds tasks with no project (FR-TUI-3).
- **Edit everything about a task on its page:** `e` lists every field with what it holds, now including sprint, repeat rule, what it waits for and parent. `c` adds, rewords and removes acceptance criteria (FR-TUI-14). `u` undoes these too.
- **A command palette:** `:` lists everything the board can do, with its key, and finds it by name (FR-TUI-15).
- **Click more of the board:** the keys in the footer, the project filter in the header, settings with their switches and choices, and the rows of a list (FR-TUI-15).

### Changed

- **Projects show as `@web` and tags as `#bug`** on the board, the way you type them; they were `#web` and `•bug`.
- **`P` picks the project the board shows** from a list with each one's open tasks, instead of stepping through them one by one. The header says which one shows.
- **Claude passes on the stand-up huddle writes** instead of wording its own (`formatted` in `facts last_workday`). A blocked task shows only under Blockers, not again under Today.
- **Settings you pick instead of type:** every setting has an editor that fits it. Switches and choices show every value, numbers and times step with `←` `→` (shift for bigger steps), the work week is seven day toggles, and the Definition of Done is a list you add to, edit and reorder. Rows have plain names in groups with a line on what each does, and `r` goes back to the default (FR-TUI-10).
- **A darker board:** the dark theme's background is now the near-black of the README and the website (`#0B0B10`), painted everywhere, with panels and the selected card each a step lighter.

### Fixed

- On a narrow terminal the board's footer leaves out its least-used keys instead of cutting a word in half, and always keeps `?` and `:`.
- Changing a setting no longer replaces a config file that is there but can't be read (not UTF-8, say) with the template.

## [1.0.0] - 2026-12-15

The first tagged release, with prebuilt binaries. It holds everything since 0.7.0: the 0.8 fixes, and the 0.9, 0.10 and 1.0 work from the [roadmap](docs/roadmap.md), none of which was tagged on its own. The board's schema goes from 2 (0.7.0) to 7 the first time 1.0.0 opens it; a huddle older than 1.0.0 then refuses the board, so back it up first if you might go back (`huddle backup`).

### Added

- **Dependencies and `next_task`:**
  - A task can wait on others (`blocked_by`, `--blocked-by`); it shows `waiting_on` until they are done, and a loop is refused.
  - `next_task` (`huddle next`) picks the most urgent task nothing holds up and says why: priority, due date, work already started, tasks waiting on it, the running sprint and age.
  - The board shows "⧗ waiting on #3" on a task's strip and page, and exports and imports carry dependencies.
- **Acceptance criteria and a Definition of Done:**
  - A task can have acceptance criteria (`criteria`, `--criteria "a; b"`), checked by number (`check`, `uncheck`, or 1-9 on the board's task page); it can't be done until all are met.
  - `definition_of_done` in the config file adds the same criteria to every new task.
  - A "fixes #12" commit moves a task with criteria not met to review instead of done.
- **Claude Code hooks:**
  - TaskCreated and TaskCompleted: a to-do of Claude's that names a board task (#12) of this folder's project starts it, and completing the to-do finishes it (review while criteria aren't met). To-dos naming no task change nothing.
  - Stop: once per session, when files in a registered repo changed and no task moved, Claude is asked to move the matching task or say there is none.
- **MCP:** the board at a glance as the resource `huddle://board`, and `mcp_tools = "lean"` in the config for a smaller tool set.
- **Speed:** an index on a task's events (migration 7) makes stand-up facts on a 1,000-task board eight times faster (238 ms to 29 ms), and the terminal board now shows every open task, not the first 1,000. `cargo test --release -- --ignored speed` measures it.
- **Dates:** `+1mo` (calendar months), `eow` (the last workday of the week) and `eom` (the last day of the month).
- **GitHub issues:** `huddle issue 12` opens an issue from a task in its project's repo (with `github = true`), its criteria as a checklist, and links it in a note.
- **Reminders:** `remind` (and `huddle remind <when> "<text>" [--task]`) sets one; the session hook shows each once it's due, and it stays listed until dismissed. The skill schedules a daily stand-up through Claude Code's scheduled tasks.
- **Reports:** `report` takes `month` (the last 30 days) or a range (`2026-11-01..2026-11-30`) as well as `today` and `week`, and every report has `previous`: the same totals for the period before, and the change.
- **Settings screen:** press `,` on the board to see and change every setting (GitHub on or off, the update check, theme, colours, focus length, work week, Definition of Done and the rest); `huddle config set <key> <value>` does the same from the command line. Both keep your config file's comments and refuse a value that wouldn't read.
- **Updates:** once a day huddle asks GitHub for the latest release (`update_check = false` turns it off) and says on the board, and at session start, when a newer one is out. `U` on the settings screen or `huddle upgrade` installs it with the release's installer; `huddle upgrade check` only looks.
- **Time:** log time after the fact (`log_time`, `huddle log 12 1h30`), change or discard an entry (`huddle entry`), a timer left running counts at most `timer_cap_hours` (8) at a stretch, and the report's `time` lists untracked gaps of half an hour or more.
- **Pull requests (opt-in):** with `github = true` in the config, `huddle sync` and the session hook read your pull requests through `gh`: opening one that names a task (#12, or a branch like `12-fix-login`) sends it to review, merging it finishes it, and `refs #12` only links it. Stand-up facts list pull requests opened, merged and reviewed. This is huddle's only network call, and it's off by default.
- **Branches and links:** a commit on a branch named for a task (`12-fix-login`) starts it; `refs #12`, `see #12` and `re #12` in a commit link it without moving it.
- **Sprints:** edit and reopen a sprint (`update_sprint`, `sprint edit`, `sprint reopen`); close it `into` another sprint or a `new` next one, moving its unfinished work; the burndown draws scope added mid-sprint from the day it came in (`planned`, `added`, per-day `scope`); and `capacity` suggests a load from the last three closed sprints.
- **An inbox:** a status for quick capture (migration 6). `facts` lists it, "plan today" clears it first, `next_task` skips it, and the board shows the column when it has tasks or you move onto it.

- **Prebuilt binaries:**
  - A release workflow builds huddle for Linux (x86_64, aarch64), macOS (x86_64, Apple silicon) and Windows (x86_64) when a `v*` tag is pushed.
  - Archives, SHA-256 checksums and shell and PowerShell installers are uploaded to the GitHub release.
  - `scripts/set-version.sh` keeps `Cargo.toml`, `Cargo.lock` and `.claude-plugin/plugin.json` in step, and a test fails if the plugin version or this changelog falls behind. ([#12])
- **`huddle export`, `import` and `backup`:**
  - The board can be exported as JSON (everything, for `import`), CSV (tasks) or Markdown (to read).
  - A JSON export restores into an empty board with its ids, or into a board in use with `--merge`.
  - `backup` writes a consistent copy of the board file. ([#11])
- **One config file, read by every entry point** (`huddle config`, `config path`, `config init`):
  - `db` chooses the board for Claude, the hooks and the terminal alike.
  - `workdays`, `end_of_day` and `focus_minutes` replace the fixed Mon–Fri, 18:00 and 25 minutes.
  - `theme` adds a light (Catppuccin Latte) and a mono theme, `colors` falls back to 256 or 16 colours, and `intro` turns the greeting off. ([#10])
- **CLI:** `show` (a task with subtasks, notes, time and history), `notes`, `list --all`, `--deleted`, `--limit`, `--offset` and `--with-total`. ([#9])
- **MCP:**
  - `get_task`, `list_notes`, paging with totals, and the trash (`status: deleted`).
  - The rituals are offered as prompts, the protocol version is negotiated, errors use JSON-RPC codes, and results carry `structuredContent`.
  - Task JSON adds ISO dates (`due_iso` and others) and `priority_name`. ([#8])
- **Terminal board:**
  - Every screen scrolls (keys, wheel, scrollbar, "↓ N more"), `enter` opens a full task page, and the layout works at 80×24.
  - Prompts have a cursor; bracketed paste and the mouse work. ([#6])
  - Notes show on the task page. ([#9])
  - The help screen lists the last errors, and any running timer shows in the header.
  - `D` shows the last 7 days of done work.
  - Urgent and high show as `U` and `H` and overdue dates get `!`, so nothing depends on colour alone. ([#7])
- **CI:** fmt, clippy and the tests on Linux, macOS and Windows; a lint table; rustfmt settings; a check that the plugin version matches the crate. ([#3])
  - `dist generate --check` keeps the release workflow in step with `dist-workspace.toml`, actionlint checks every workflow, and the README's version badge is checked and set by `scripts/set-version.sh`. ([#15])
- **`huddle --version`.** `--help`, `-h` and `help` no longer open or create a board. ([#15])

### Changed

- **The CLI refuses** stray words and short options (such as `-p`) instead of adding them to a title. ([#9])
- **Stand-ups:** `git` calls time out after 5 s a repo, commits are read once per `facts`, and the board's stand-up no longer freezes the screen. ([#9])
- **Priority keys:** `-` lowers priority, and `p`/`+` raise it without wrapping round. ([#7])
- **Interfaces** (re-audit IC-1 to IC-14; things Claude or a script may notice): ([#15])
  - MCP tools refuse an argument their schema doesn't list (`state`, `due_date`) with an error naming the ones they take, and change nothing; every schema sets `additionalProperties: false`, and `update_task` lists `status` and `reason`.
  - The MCP server no longer offers protocol 2025-03-26 (it requires batches); a client asking for it gets 2024-11-05.
  - `"none"` and `""` clear project, due, sprint, points, parent and repeats everywhere, and `none` can't be a project slug. A blocked reason with any other status is refused rather than stored or dropped.
  - A mistake in `theme`, `colors`, `intro` or `focus_minutes` is a warning on stderr for the CLI, the MCP server and the hooks, which carry on; only the terminal board waits for it to be fixed.
  - `project add` no longer writes into a hooks folder the repo tracks (husky's `.husky/`): it prints the line to add, which does nothing where huddle isn't installed.

### Fixed

- **Commit hook:**
  - It registers the repo's top folder, works in linked worktrees, and acts only on new commits (not amends, rebases or cherry-picks).
  - It skips `(#45)` squash suffixes, links and code.
  - It falls back to `huddle.cmd` on Windows and says when it can't run.
  - It never moves or doubles a project silently. ([#4])
- **Session-start hook:** it runs in sh, Git Bash and PowerShell, its summary is capped, and it offers to register a repo only at startup. ([#4])
- **Data and dates:**
  - Repeating tasks no longer duplicate, and subtask loops are refused.
  - "month" is no longer Monday, and "fri" on a Friday evening means next week.
  - A closed sprint can't be closed again, and search treats `%` and `_` literally.
  - `facts` counts every open task, cycle time and streaks are right, monthly repeats keep their day, and days are counted correctly across daylight-saving changes. ([#5])
- **Terminal board:**
  - Undo writes back only what it changed.
  - A new task under a filter stays visible.
  - Alt-numpad input works on Windows.
  - Wide characters and emoji line up.
  - Ctrl-C quits during the intro. ([#7])
- **Board file, import and backup** (re-audit DA-1 to DA-13):
  - Several sessions opening a new or older board at once no longer fail mid-migration, and a board from a newer huddle is refused.
  - `SCRUM_DB` must be absolute like `db`; on Windows a path needs a drive letter, and `/c/...` means `C:\...`.
  - Merging the same export twice needs `--force`, a merged running timer stops at the export time, and import reads a byte-order mark and UTF-16.
  - A second backup in the same second gets its own name, and CSV tags are joined with commas.
  - Finishing a repeating task again brings its copy back up to date, a monthly repeat keeps its day through an undo, and a repeat with no due date uses `end_of_day`.
  - `2026-12-31T09:30Z` reads, and the year range uses the local calendar. Config errors give the right fix. ([#13])
- **Terminal board** (re-audit TB-1 to TB-14):
  - `a` adds to the column it was pressed in; a bad answer keeps the prompt and its text; only `y` deletes, so the wheel no longer cancels.
  - Light theme text reaches 4.5:1 contrast, and in 16 colours its greys stay readable and the selection shows.
  - Focus ends when its timer is stopped elsewhere; the same message twice shows again; a failed reload keeps the board.
  - The list and header fit narrow screens, the prompt cursor steps over accents and emoji whole, `E` and `f` work on the task page, and help gives the focus length. ([#14])
- **Interfaces** (re-audit IC-1 to IC-14):
  - A hook ending in `exit $?`, `exit 1` or any other `exit` gets the line before it; a hook whose end can't be read is left alone with the line to add, never reported as installed.
  - The commit hook no longer prints cmd.exe's "is not recognized" on Windows when huddle isn't installed.
  - `export --format md|csv`, the session summary (blocked reasons too) and error messages drop control characters, through one sanitiser.
  - A line of invalid UTF-8 gets a parse error instead of stopping the MCP server; `huddle mcp <x>` names the stray argument.
  - The docs no longer call the repo private, SKILL.md installs prebuilt binaries first and matches the tool schemas, and the README no longer miscounts dependencies. ([#15])

## [0.7.0] - 2026-11-01 (not tagged)

The first version in Rust: one `huddle` binary with a terminal board, a CLI that prints JSON, an MCP server for Claude Code, a git post-commit hook and a session-start summary, all on one local SQLite file. It has sprints, story points, subtasks, tags, repeating tasks and time tracking.

[Unreleased]: https://github.com/tam11a/huddle/compare/v1.0.0...HEAD
[1.0.0]: https://github.com/tam11a/huddle/compare/93d87bc...v1.0.0
[0.7.0]: https://github.com/tam11a/huddle/tree/93d87bc
[#3]: https://github.com/tam11a/huddle/pull/3
[#4]: https://github.com/tam11a/huddle/pull/4
[#5]: https://github.com/tam11a/huddle/pull/5
[#6]: https://github.com/tam11a/huddle/pull/6
[#7]: https://github.com/tam11a/huddle/pull/7
[#8]: https://github.com/tam11a/huddle/pull/8
[#9]: https://github.com/tam11a/huddle/pull/9
[#10]: https://github.com/tam11a/huddle/pull/10
[#11]: https://github.com/tam11a/huddle/pull/11
[#12]: https://github.com/tam11a/huddle/pull/12
[#13]: https://github.com/tam11a/huddle/pull/13
[#14]: https://github.com/tam11a/huddle/pull/14
[#15]: https://github.com/tam11a/huddle/pull/15
