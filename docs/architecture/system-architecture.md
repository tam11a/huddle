# System architecture

huddle is one process, started fresh for each command, MCP session, hook or board session, that reads and writes one SQLite file. Five thin entry points (CLI, MCP server, terminal board, two hooks) all call one module, `src/board.rs`, which owns every rule, and all read the same settings from one config file (`src/config.rs`). That single-core design is what keeps Claude, the terminal board and git commits in agreement.

Part of the [huddle documentation](../README.md). See also: [data model](data-model.md), [key flows](flows.md), [design decisions](decisions.md).

## Context

Who and what talks to huddle.

```mermaid
flowchart LR
    user(["Developer"])
    subgraph cc["Claude Code"]
        skill["scrum skill<br/>(rituals, rules)"]
        client["MCP client"]
        ssh["SessionStart hook"]
    end
    repo[("Registered git repos")]
    huddle["huddle binary"]
    db[("scrum.db<br/>SQLite file")]

    user -- "asks: scrum, plan my day…" --> skill
    skill --> client
    client -- "huddle mcp<br/>JSON-RPC over stdio" --> huddle
    ssh -- "huddle hook session" --> huddle
    user -- "huddle (terminal board)<br/>huddle add, list, move…" --> huddle
    repo -- "post-commit:<br/>huddle hook commit" --> huddle
    huddle -- "git log, git config" --> repo
    huddle <--> db
```

| Actor | Talks to huddle through | Purpose |
|---|---|---|
| Developer | The terminal board and the CLI | See and change the board by hand |
| Claude (via Claude Code or another MCP client) | `huddle mcp`, or the CLI when MCP isn't set up | Keep the board true; read facts for rituals |
| Claude Code | `huddle hook session` at session start | Give Claude what's in flight |
| git | `huddle hook commit` after each commit | Move tasks named in commit messages |
| huddle → git | `git log`, `git config`, `git rev-parse` | Read the user's commits for stand-ups; find repo roots |

| huddle → curl | `curl` GitHub's latest-release API; `huddle upgrade` runs the release installer | Once a day, unless `update_check = false`: say when a newer huddle is out; install it when asked |
| huddle → gh | `gh api user`, `gh pr list`, `gh issue create` | Only with `github = true`: read your pull requests to move tasks and list them in stand-ups; open an issue from a task when you run `huddle issue` |

Nothing in huddle opens a network connection itself. The other processes it starts are `git`, `curl` for the daily update check, and `gh` when the config turns GitHub on.

## Components

```mermaid
flowchart TB
    main["main.rs<br/>dispatch by arguments"]
    cli["cli.rs<br/>argument parsing,<br/>JSON output"]
    mcp["mcp.rs<br/>JSON-RPC, tools, prompts"]
    tui["tui.rs<br/>state, keys, event loop"]
    ui["ui.rs<br/>drawing, animation"]
    hooks["hooks.rs<br/>commit refs, hook install,<br/>session summary"]
    board["board.rs<br/>schema, migrations, rules,<br/>facts, reports, sprints, time"]
    time["time.rs<br/>date parsing and formatting"]
    config["config.rs<br/>settings file"]
    sqlite[("SQLite<br/>(rusqlite, bundled)")]
    git["git (subprocess)"]

    main -- "reads first" --> config
    main -- "no args, a terminal" --> tui
    main -- "mcp" --> mcp
    main -- "any other command" --> cli
    tui --> ui
    cli -- "project add, hook" --> hooks
    mcp -- "add_project" --> hooks
    cli --> board
    mcp --> board
    tui --> board
    ui -. "reads Board, State" .-> tui
    hooks --> board
    hooks --> git
    board --> time
    board -. "db, workdays" .-> config
    time -. "end_of_day" .-> config
    tui -. "focus, theme, intro" .-> config
    board --> sqlite
    board -- "commits()" --> git
```

The arrows all point toward `board.rs`; nothing in `board.rs` knows which entry point called it. Each entry point turns its input into the same calls (`add_task`, `update_task`, `list_tasks`, `facts`, `report`…) and turns the result back into its own output: JSON text, an MCP result, or a redraw.

## Modules

| Module | Lines | Owns | Depends on |
|---|---|---|---|
| `main.rs` | 40 | Reading the config file; choosing the mode from the arguments and whether stdin/stdout are terminals; printing results and errors; the exit code | all entry points |
| `board.rs` | 1,717 | The schema and migrations; the `Task` type and its JSON views; every validation and state rule; tasks, notes, projects, sprints, timers; `facts`, `report`, stats; reading commits | `time.rs`, rusqlite, git |
| `cli.rs` | 316 | The usage text; argv parsing, checked against what each command takes; mapping commands to board calls | `board.rs`, `hooks.rs` |
| `mcp.rs` | 535 | The JSON-RPC loop and its error codes; `initialize`, version negotiation and server instructions; the 17 tool schemas; mapping tool arguments to board calls; the ritual prompts, sliced from `skills/scrum/SKILL.md` | `board.rs`, `hooks.rs`, `SKILL.md` |
| `pick.rs` | 380 | What the board's prompts offer to pick from, the short forms a new task's title understands (`!high @web #bug due:fri`), and the search query |
| `hooks.rs` | 205 | Parsing `#12` / `fixes #12` from commit messages; installing the post-commit hook; the session-start summary; registering projects with the hook | `board.rs`, git |
| `tui.rs` | 980 | Board state (`Board`, `State`, prompts, focus, undo, filters); key handling; the event loop and the 2 s reload; the stand-up's git read on a background thread | `board.rs`, `ui.rs` |
| `ui.rs` | 1,164 | All drawing: header, columns, cards, list view, detail, chart, projects, footer, overlays, intro; colours and animation timing | `tui.rs` types |
| `time.rs` | 175 | Local-time helpers, DST-safe day boundaries, parsing human dates, formatting | chrono |
| `config.rs` | 440 | Finding and reading the config file (a flat TOML subset), its defaults, `huddle config` output and the `config init` template | `board.rs` errors |

### Outside `src/`

| Path | What it is |
|---|---|
| `skills/scrum/SKILL.md` | The skill Claude loads: the tool table, the rules, and the nine rituals |
| `.claude-plugin/plugin.json` | Plugin manifest; declares the `huddle mcp` server |
| `.claude-plugin/marketplace.json` | Lets `/plugin marketplace add tam11a/huddle` find the plugin |
| `hooks/hooks.json` | Claude Code `SessionStart` hook running `huddle hook session` |
| `tests/cli.rs` | End-to-end tests of the built binary |

## Runtime modes

| Mode | Started by | Lifetime | Writes? |
|---|---|---|---|
| CLI command | Claude (Bash tool), the user, scripts | One command, then exit | Depends on the command |
| MCP server | The MCP client, from the plugin manifest or `claude mcp add` | The client's session; exits at end of stdin | Yes |
| Terminal board | The user running `huddle` in a terminal | Until `q` or ctrl-c | Yes |
| Commit hook | git, after every commit in a registered repo | One commit | Yes (task moves) |
| Session hook | Claude Code, at session start | One call, 10 s timeout | No |

Several of these can run at once against the same file, typically an MCP server and the terminal board. SQLite's WAL mode lets readers run during a write, `BEGIN IMMEDIATE` makes writers queue rather than deadlock, and the 5 s busy timeout absorbs the wait. The terminal board reloads every 2 s, so changes Claude makes appear on screen without any message passing between processes.

## Inside the terminal board

```mermaid
flowchart LR
    loop["run loop<br/>(tui.rs:433)"]
    load["load_board()<br/>≤1,000 tasks, stats, sprints"]
    draw["ui::draw()<br/>header, columns or list,<br/>info strip, footer, overlays"]
    poll["event::poll()<br/>33 ms when moving,<br/>else until refresh or key"]
    press["press(key)<br/>prompt, overlay, or board_key"]
    dbw[("board.rs writes")]

    loop --> load --> draw --> poll
    poll -- "timeout" --> loop
    poll -- "key" --> press --> dbw
    press --> loop
```

State lives in two structs. `Board` is a snapshot from the database: tasks by status, done per day, project stats, running sprints. `State` is everything local to the session: selected column and row, filters, list view, the open prompt or overlay, focus timer, one-step undo, toast text, and animation clocks. `ui.rs` only reads them; all changes go through `tui.rs` and `board.rs`.

## Deployment

```mermaid
flowchart TB
    subgraph machine["Developer's machine"]
        bin["huddle binary<br/>~/.cargo/bin"]
        data[("~/.local/share/huddle/scrum.db<br/>+ -wal, -shm")]
        subgraph plugin["Claude Code plugin (huddle@huddle)"]
            pj["plugin.json → huddle mcp"]
            hj["hooks.json → huddle hook session"]
            sk["skills/scrum/SKILL.md"]
        end
        subgraph repos["Each registered repo"]
            pc[".git/hooks/post-commit<br/>huddle hook commit || true"]
        end
    end
    pj --> bin
    hj --> bin
    pc --> bin
    bin --> data
```

| Piece | Installed by | Location |
|---|---|---|
| `huddle` binary | A release's install script or archive, or `cargo install --git …` | `~/.cargo/bin/huddle` (on `PATH`) |
| Config file (optional) | `huddle config init`, or by hand | `$HUDDLE_CONFIG`, else `$XDG_CONFIG_HOME/huddle/config.toml`, else `%APPDATA%\huddle\config.toml` on Windows, else `~/.config/huddle/config.toml` |
| Board file | Created on first run | `$SCRUM_DB`, else `db` in the config file, else `$XDG_DATA_HOME/huddle/scrum.db`, else `~/.local/share/huddle/scrum.db` |
| Plugin (skill, MCP server, session hook) | `/plugin install huddle@huddle` in Claude Code | Claude Code's plugin folder |
| Post-commit hook | `huddle project add` | Each repo's hooks folder |

All pieces find the binary through `PATH`, which is why the binary must be installed before the plugin, and why a git GUI or a shell without `~/.cargo/bin` on its `PATH` silently skips the commit hook.

## Cross-cutting concerns

| Concern | How it is handled |
|---|---|
| Errors | One `Error(String)` type; every module returns `Result<T>`; messages are written for the user and say how to fix the input |
| Transactions | `board::tx` wraps every multi-statement write in `BEGIN IMMEDIATE … COMMIT`, rolling back on error |
| Audit | Every change appends to `events`; reports and stand-ups are computed from it |
| Time | Stored as UTC milliseconds; all day logic goes through `time.rs` |
| Output | `Task::view` (full) and `Task::brief` (for facts) are the only two task shapes any caller sees |
| Settings | `config.rs` reads one file before any entry point runs (ADR-12); every process, the git hook included, sees the same board file, work week, end of day, focus length, theme, colour depth and intro. `config::get()` gives the defaults inside unit tests |
| Colour | `ui.rs` routes every colour through `c()`, which honours `NO_COLOR` and the `mono` theme, swaps Mocha for Latte in the `light` theme, and maps to xterm-256 or the 16 ANSI colours when the terminal has no truecolor |

## Known architectural limits

| Limit | Consequence | Planned change |
|---|---|---|
| Each surface reloads everything | The board reloads all tasks 2–3 times per key; each `facts` call runs `git log` once in every repo | Targeted queries (0.10) |
| Correlated subqueries per task row (tags, subtasks, time) | Fine at hundreds of tasks; slower in the thousands | Joins or materialised counts if needed |
| One-step undo held in memory | Undo is lost on quit and can't reverse side effects (repeat copies) | Undo through the event log |
