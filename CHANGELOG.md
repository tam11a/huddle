# Changelog

Every release of huddle, newest first. The version is set in one place (`Cargo.toml`; `scripts/set-version.sh` copies it to `Cargo.lock` and the plugin manifest), and each release gets a section here before it is tagged ([releasing](docs/releasing.md)). The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/); versions follow [Semantic Versioning](https://semver.org/).

## [Unreleased]

### Added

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

### Changed

- **The CLI refuses** stray words and short options (such as `-p`) instead of adding them to a title. ([#9])
- **Stand-ups:** `git` calls time out after 5 s a repo, commits are read once per `facts`, and the board's stand-up no longer freezes the screen. ([#9])
- **Priority keys:** `-` lowers priority, and `p`/`+` raise it without wrapping round. ([#7])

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

## [0.7.0] - 2026-11-01 (not tagged)

The first version in Rust: one `huddle` binary with a terminal board, a CLI that prints JSON, an MCP server for Claude Code, a git post-commit hook and a session-start summary, all on one local SQLite file. It has sprints, story points, subtasks, tags, repeating tasks and time tracking.

[Unreleased]: https://github.com/tam11a/huddle/compare/93d87bc...main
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
