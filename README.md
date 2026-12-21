<p align="center"><img src="docs/assets/readme/banner.svg" alt="huddle: a personal scrum board and stand-up assistant for Claude Code. The huddle logo and tagline on the left; on the right, a small terminal board with doing, review and done columns, the card that just landed in done highlighted, above a chart of tasks done over the last 14 days." width="100%"></p>

<p align="center">
  <img alt="version 1.0.0" src="https://img.shields.io/badge/version-1.0.0-8839EF?style=flat-square&labelColor=0B0B10">
  <img alt="Rust edition 2024" src="https://img.shields.io/badge/Rust-edition%202024-1E1E2E?style=flat-square&labelColor=0B0B10&logo=rust&logoColor=CBA6F7">
  <img alt="MCP server over stdio" src="https://img.shields.io/badge/MCP-stdio%20server-1E1E2E?style=flat-square&labelColor=0B0B10">
  <img alt="SQLite, one local file" src="https://img.shields.io/badge/SQLite-one%20local%20file-1E1E2E?style=flat-square&labelColor=0B0B10&logo=sqlite&logoColor=CBA6F7">
  <img alt="MIT licence" src="https://img.shields.io/badge/licence-MIT-1E1E2E?style=flat-square&labelColor=0B0B10">
</p>

<p align="center">
  <b><a href="docs/README.md">Docs</a></b> ·
  <b><a href="docs/requirements/functional-requirements.md">Status</a></b> ·
  <b><a href="docs/requirements/product-requirements.md">Requirements</a></b> ·
  <b><a href="docs/architecture/decisions.md">Decisions</a></b> ·
  <b><a href="docs/roadmap.md">Roadmap</a></b> ·
  <b><a href="docs/reviews/2026-12-review.md">Open issues</a></b>
</p>

---

huddle is a personal scrum board and stand-up assistant for [Claude Code](https://claude.com/claude-code). It's for a developer who works with Claude and doesn't want to rebuild yesterday from memory every morning, or run a team tracker for a personal list. You tell Claude what you're working on and it keeps the board; each morning it writes your stand-up from what actually happened.

- **A board** with inbox, backlog, todo, doing, review, blocked and done, plus priorities, due dates, projects, tags, subtasks and repeating tasks.
- **Rituals:** stand-up, plan today, end of day, weekly review, reports, sprint planning and review, and turning a document into tasks.
- **Sprints and time:** sprints with a burndown, and timers that show up on cards, stand-ups and reports.
- **Git-aware:** your commits feed the stand-up, and in a registered repo a commit naming `#12` starts that project's task, `fixes #12` finishes it.
- **A terminal board** in the style of btop, for seeing and fixing everything by hand.

Facts come from the board, words come from Claude: it can't invent a task, commit or blocker.

> **New here?** Read the [product requirements](docs/requirements/product-requirements.md). They walk through every ritual, what you say and what changes on the board.

## The rules every feature follows

| Rule | Source |
|---|---|
| **Facts from the board, words from Claude.** No task, commit or blocker appears that isn't recorded. | PR-1 |
| **Keep the board true while working.** Claude moves a task when it starts, finishes, hands off or gets blocked, and says so in one line. | PR-2 |
| **Ask before bulk changes.** Creating or changing more than one task, starting a sprint or planning the day needs your yes. | PR-3 |
| **One file, one binary.** Every surface reads and writes the same SQLite file through the same rules. | PR-4 |
| **Usable without Claude.** The terminal board and the CLI cover daily work on their own. | PR-5 |
| **Nothing leaves your machine.** All data is one local file. The only network calls are a once-a-day check for a newer huddle release (it sends nothing about you; `update_check = false` turns it off) and, if you turn on GitHub (`github = true`), reading your pull requests with `gh`. | NFR-PRIV-1 |

<p align="center"><img src="docs/assets/readme/flow.svg" alt="Five steps from left to right: you tell Claude what happened, Claude moves the task over MCP, your commits move tasks too, every change is logged to one local SQLite file, and the stand-up is written from those facts only." width="100%"></p>

## How it fits together

<p align="center"><img src="docs/assets/readme/architecture.svg" alt="You and Claude Code reach huddle through four entry points: the terminal board, the CLI, the MCP server and two hooks. All of them call one core module, board.rs, which reads and writes one SQLite file and reads your git repos. Everything runs on your machine, and huddle's only network calls are a daily check for a newer release and, if you turn it on, GitHub." width="100%"></p>

- **Every rule lives in `src/board.rs`.** The CLI, MCP server, terminal board and hooks only call it, so a task moved by Claude, a key or a commit leaves the same trail (ADR-3).
- **One SQLite file, in WAL mode,** so Claude's MCP server and the terminal board can write at the same time (ADR-2).
- **An append-only event log** is the source for stand-ups, cycle time and hours blocked (ADR-7).
- **A commit moves only its own project's tasks,** so `#12` meaning a GitHub issue elsewhere is left alone (ADR-8).

The reasoning and trade-offs behind each one are in [design decisions](docs/architecture/decisions.md); the parts and flows are in [system architecture](docs/architecture/system-architecture.md).

## What's in the repo

```text
.github/          CI: fmt, clippy and tests on Linux, macOS and Windows, dist and actionlint checks; the release workflow (on a v* tag)
.claude-plugin/   Claude Code plugin manifest and marketplace entry (declares the huddle mcp server)
brand/            logo masters, exports, presentation board and usage guidelines
docs/             requirements, architecture, roadmap and reviews
site/             the landing page at huddle.tam11a.dev: one HTML file, no build step (netlify.toml publishes it)
hooks/            Claude Code hooks: what's in flight at session start, task-list mirroring, a Stop reminder
skills/scrum/     the skill: the tools, rules and rituals Claude follows
src/              the huddle binary: board.rs, CLI, MCP server, terminal board, hooks, config file
tests/            end-to-end tests of the built binary
Cargo.toml        crate manifest: version, dependencies, lints, release profile
rustfmt.toml      formatting settings for cargo fmt
scripts/          set-version.sh: sets the version in Cargo.toml, Cargo.lock, the plugin manifest, this README's badge and the landing page
CHANGELOG.md      what changed in each release
dist-workspace.toml  cargo-dist settings for the release workflow (targets, installers)
```

## Quick start

You need git and Claude Code. huddle is one binary with SQLite inside it.

### Install

**Prebuilt binary (no Rust needed).** From 1.0.0 on, each release has binaries for Linux (x86_64, ARM64), macOS (Intel, Apple silicon) and Windows (x86_64), with SHA-256 checksums ([releasing](docs/releasing.md)). The install scripts download the right one, check it, and put `huddle` in `~/.cargo/bin`.

On Linux or macOS:

```bash
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/tam11a/huddle/releases/latest/download/huddle-installer.sh | sh
```

On Windows, in PowerShell:

```powershell
powershell -ExecutionPolicy Bypass -c "irm https://github.com/tam11a/huddle/releases/latest/download/huddle-installer.ps1 | iex"
```

**Updating.** huddle checks GitHub for a newer release once a day and says so on the board and at the start of a Claude Code session. Press `,` then `U` on the board, or run `huddle upgrade`, to install it the same way as above (`huddle upgrade check` only looks).

Or download your platform's archive from [Releases](https://github.com/tam11a/huddle/releases), compare it with its `.sha256` file, and put `huddle` (`huddle.exe`) on your `PATH`. `huddle --version` says which version you have.

**From source.** With Rust (edition 2024, so rustc 1.85 or newer):

```bash
cargo install --git https://github.com/tam11a/huddle
```

### Set up Claude Code

Once `huddle` is on your `PATH`, in Claude Code:

```text
/plugin marketplace add tam11a/huddle
```

```text
/plugin install huddle@huddle
```

The plugin brings the `scrum` skill, the MCP server and the session-start summary. In each repo you work in, register it so its commits show up in stand-ups:

```bash
huddle project add myapp
```

This also adds the post-commit hook. A commit naming `#12` starts task 12 and `fixes #12` finishes it, but only if task 12 belongs to this project; tasks with no project never move from commits. The hook skips GitHub's `(#45)` squash suffix, links and code spans, and acts only on new commits, not on amends, rebases or cherry-picks. One limit remains: a bare `#45` that means a GitHub issue still moves huddle task 45 if that task is in the same project. huddle writes the hook only where it stays on your machine (`.git/hooks`). If the repo's hooks folder is shared with other repos (a global `core.hooksPath`) or committed with the repo (husky's `.husky/`), or the hook isn't a shell script or its end can't be read safely (an `exec`, or an `exit` after other commands), huddle leaves it alone and prints the line to add yourself. The line for a committed hook does nothing, silently, on a teammate's machine without huddle. In a hook that ends with `exit` (`exit 0`, `exit $?`), the line goes just before it.

Then ask Claude things like "add a task to fix the checkout bug, due fri", "scrum" or "plan my day", and open the board:

```bash
huddle
```

| To | Do this |
|---|---|
| See the board | Run `huddle` in a terminal (it refreshes every 2 s, so you can watch Claude change it) |
| Get a stand-up | Say "scrum" to Claude, press `s` on the board (`y` copies it) or run `huddle standup`: all three give the same text |
| Change its format | Press `,` on the stand-up: headings, their order, Markdown, Slack, Teams or plain, and what the lines carry, with a live preview |
| Find your data | `~/.local/share/huddle/scrum.db`, or the `db` in your config file; `huddle config` says which ([TR-DATA-1](docs/requirements/technical-requirements.md#data-storage)) |
| Change settings | Press `,` on the board: pick a setting with `↑` `↓` and change it with `←` `→` (theme, focus length, end of day), `space` or `1`–`7` (the days you work) or `enter` (the Definition of Done, the board file); `r` goes back to the default. Or `huddle config set github true`. Either one keeps the comments in your config file. Or edit it yourself: `huddle config init` writes a commented config file (`huddle config path` says where): board file, work week, end of day, focus length, light or mono theme, 256 colours, intro on/off ([TR-DATA-8](docs/requirements/technical-requirements.md#data-storage)) |
| Add a task with everything on it | Press `a` and type `Fix login !high @web due:fri #bug`; `tab` lists your projects |
| Find tasks | Press `/` and type words, `@web`, `#bug`, `!high` or `due:fri` in any mix; `P` picks the project the board shows |
| Read or edit a whole task | Press `enter` on it: description, subtasks, time and history; `e` edits any field, `c` the acceptance criteria, `f` starts focus, `esc` closes |
| Find any command | Press `:` and type what you want to do |
| Change priority, or see older done work | `p` or `+` raises, `-` lowers; `D` switches done between today and the last 7 days |
| See what went wrong | `?` lists the keys and the last 20 errors |
| Stop the board | Press `q` or `ctrl-c` (a focus session's timer stops too) |
| Stop the MCP server | Nothing to do: it ends with the Claude Code session |

To use the board from another MCP client, such as Claude Desktop or Claude Code without the plugin:

```bash
claude mcp add -s user huddle -- huddle mcp
```

## Commands

| Command | What it does |
|---|---|
| `huddle` | Opens the terminal board (`?` lists every key) |
| `huddle --help` | Prints every command, option and accepted date form (`-h` and `help` too); `huddle --version` prints the version. Neither opens the board |
| `huddle add "Write the API docs" --due fri --priority high` | Adds a task and prints it with its id |
| `huddle move 4 blocked --reason "waiting for design"` | Moves a task; blocked needs a reason |
| `huddle list` | Lists open tasks, most urgent first, 50 at a time (`--limit`, `--offset`; `--all` adds done ones, `--deleted` lists the trash) |
| `huddle show 12` | Prints one task in full: subtasks, notes, time and history |
| `huddle notes --task 12` | Lists notes, newest first |
| `huddle standup` | Prints your stand-up, ready to paste, in the format you set |
| `huddle facts today` | Prints what a stand-up needs: doing, due, overdue, blocked, commits |
| `huddle report week` | Prints the week in numbers: done per day, streak, cycle time, hours blocked |
| `huddle sprint show current` | Prints sprint progress and the burndown |
| `huddle start 12` / `huddle stop` | Starts and stops the timer on a task |
| `huddle project add <slug>` | Registers the current repo (from any of its folders) and installs its post-commit hook |
| `huddle export --format md` | Prints the board as Markdown; `--format json` is everything, for `import`; `csv` is tasks; `--out file` writes a new file |
| `huddle import board.json` | Restores a JSON export into an empty board (`--merge` adds it to a board in use, with new ids; the same export twice needs `--force`). Reads UTF-8, with or without a byte-order mark, and UTF-16 with one |
| `huddle backup` | Copies the board file safely, even while Claude is using it, to a dated file next to it (or `--out file`) |
| `huddle config` | Prints the settings in force and where each came from; `config path` prints the file, `config init` writes a commented one, `config set <key> <value>` changes one |
| `huddle upgrade` | Installs the latest release from GitHub; `huddle upgrade check` only says whether there is one |
| `cargo build --release` | Builds the release binary |
| `cargo test` | Runs the unit tests and the end-to-end tests |
| `cargo fmt` / `cargo clippy --all-targets -- -D warnings` | Formats the code and checks it the way CI does |
| `scripts/set-version.sh 0.8.0` | Sets the version everywhere it is written; tagging `v0.8.0` then builds the release ([releasing](docs/releasing.md)) |

The commands print JSON, which is what Claude reads; only `--help`, `--version`, `config path`, the hooks and `export` as CSV or Markdown print plain text, with control characters taken out of board text so a title can't send escape codes to your terminal. The MCP server also offers the rituals (stand-up, plan today, end of day, weekly review, report, sprint planning and review) as prompts. Five things to know:

- **A title or path with spaces goes in quotes,** or after `--` (`huddle add --due fri -- Fix the login`). A stray word or a short option such as `-p` is an error rather than part of the title.
- **`none` or `""` clears a field:** project, due date, sprint, points, parent and repeat (`huddle update 12 --project none`), in the CLI and the MCP tools alike. A `--reason` is only for a task that is or becomes blocked; with any other status it is refused.

- **Choose a board in the config file,** not only in Claude Code's `env` settings: `db = "~/boards/work.db"` in `huddle config path`'s file is read by Claude's MCP server, the session hook, the git commit hook and the terminal board alike. `SCRUM_DB` still works and wins over the file, but the git hook and a terminal only see it if your shell sets it too ([NFR-PRIV-3](docs/requirements/non-functional-requirements.md#privacy)). A mistake in a setting only the terminal board uses (`theme`, `colors`, `intro`, `focus_minutes`) is a warning on stderr for the CLI, Claude's MCP server and the hooks, which carry on; only the board waits until it's fixed.
- **Copying the stand-up with `y`** uses the terminal's own clipboard code (OSC 52), so it also works over SSH. Some terminals have it off, and tmux needs `set -g set-clipboard on`; `huddle standup` prints the same text.
- **The board takes the mouse** (a click picks a task, a footer key, a setting or a list row; the wheel scrolls), so selecting text needs your terminal's override, usually shift-drag. `HUDDLE_NO_MOUSE=1 huddle` leaves the mouse alone ([FR-TUI-8](docs/requirements/functional-requirements.md#terminal-board)).
- **To change the logo,** edit `brand/tools/build_logo.py` and run it; don't edit the SVGs in `brand/logo/` ([brand guide](brand/README.md)).

## How we work

- **Docs move with the code:** change a requirement's status in the same commit that ships or removes the behaviour ([docs guide](docs/README.md#keeping-these-documents-current)).
- **CI must pass:** every push to `main` and every pull request runs fmt, clippy and the tests on Linux, macOS and Windows.
- **IDs are never reused:** new requirements go at the end of their area.
- **New tables, tools, commands or hooks** update the technical requirements, data model or architecture in the same commit.
- **Design choices get an ADR** at the end of [decisions.md](docs/architecture/decisions.md).
- **Name tasks in commits** in registered repos: `#12` starts a task, `fixes #12` finishes it.

**More reading:** [docs index](docs/README.md) · [business requirements](docs/requirements/business-requirements.md) · [technical requirements](docs/requirements/technical-requirements.md) · [data model](docs/architecture/data-model.md) · [key flows](docs/architecture/flows.md) · [roadmap](docs/roadmap.md) · [brand guide](brand/README.md)

<p align="center"><sub>Built by tam11a · MIT licence</sub></p>
