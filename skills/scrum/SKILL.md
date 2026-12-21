---
name: scrum
description: Personal scrum board and stand-up assistant. Use when the user wants to add, move, block, finish or list their tasks; asks for a stand-up / scrum update (yesterday, today, blockers); wants to plan today or the week; wants an end-of-day summary or weekly review; or wants a document turned into tasks.
---

# Scrum

The board lives in one SQLite file, managed by `huddle`. Use the huddle MCP tools when they are available. Otherwise run the same operation as a command, `huddle <command> [args]`, which prints the same JSON (`huddle --help` shows the usage). If neither is available, tell the user how to install it and stop: first a prebuilt binary from the latest release, with `curl --proto '=https' --tlsv1.2 -LsSf https://github.com/tam11a/huddle/releases/latest/download/huddle-installer.sh | sh` on Linux or macOS, or `powershell -ExecutionPolicy Bypass -c "irm https://github.com/tam11a/huddle/releases/latest/download/huddle-installer.ps1 | iex"` on Windows (from the first tagged release on); otherwise, with Rust, `cargo install --git https://github.com/tam11a/huddle`. Don't run an installer yourself. `huddle --version` says which version is installed.

| Tool | Command | What it does |
|---|---|---|
| `add_task` | `add "<title>" [--project p] [--due d] [--priority p] [--status s] [--reason text] [--desc text] [--sprint id\|current] [--points n] [--parent id] [--every rule] [--tags a,b] [--blocked-by id,id] [--criteria "a; b"]` | Create a task; returns it with its id (`#12`). `reason` only with status `blocked` |
| `move_task` | `move <id> <status> [--reason text]` | Move a task: `inbox`, `backlog`, `todo`, `doing`, `review`, `blocked` (needs a reason), `done` |
| `update_task` | `update <id> [--title t] [--due d\|none] [--priority p] [--project p\|none] [--status s] [--reason text] [--desc text] [--sprint id\|current\|none] [--points n\|none] [--parent id\|none] [--every rule\|none] [--tags a,b] [--blocked-by id,id\|none] [--criteria "a; b"\|none] [--check n,n\|all] [--uncheck n,n\|all] [--delete] [--restore]` | Change a task (MCP: `id`, `title`, `due`, `priority`, `project`, `status`, `reason`, `description`, `sprint`, `points`, `parent`, `repeats`, `tags`, `blocked_by`, `criteria`, `check`, `uncheck`, `delete`, `restore`). `"none"` or `""` clears project, due, sprint, points, parent and repeats; `tags`, `blocked_by` and `criteria` replace what was there (`""` or `[]` clears). `reason` only for a task that is or becomes `blocked` |
| `list_tasks` | `list [--status s\|open\|all\|deleted] [--all] [--deleted] [--project p] [--query words] [--due-before d] [--sprint id\|current\|none] [--tag t] [--parent id] [--limit n] [--offset n] [--with-total]` | Open tasks by default, most urgent first, 50 at a time |
| `get_task` | `show <id>` | One task in full: subtasks, notes, time entries and history; deleted tasks too |
| `next_task` | `next [--project p] [--sprint id\|current] [--limit n]` | The task to work on next: the most urgent open task nothing holds up, with its `urgency` and `why`, the next few (`then`), and the tasks `waiting` on unfinished work |
| `add_note` | `note "<text>" [--kind note\|decision\|report] [--task id] [--project p]` | Save a note; `report` notes are read back by the next stand-up |
| `list_notes` | `notes [--task id] [--project p] [--kind k] [--limit n] [--offset n] [--with-total]` | Notes, newest first |
| `add_project` / `list_projects` | `project add <slug> [path] [--no-hook] [--replace]` / `project list` | Register a repo (path defaults to the current folder); your git commits there feed the stand-up. A slug already used for another folder needs `replace` |
| `facts` | `facts last_workday\|today\|week` | Everything a stand-up or review needs: done, moved, doing, review, blocked, due today, overdue, decisions, your commits, pull requests opened, merged and reviewed (with `github = true`), the last report, time tracked, sprints running or `over` (ended but not closed: say it needs closing), and `warnings` when commits may be missing (say so) |
| — | `standup` | The stand-up as text, in the user's format: the same as `formatted` in `facts last_workday` |
| `report` | `report [today\|week\|month\|2026-11-01..2026-11-30]` | The numbers for a report, with `previous` (the same totals for the period before, and the change): done per day, streak, cycle time, hours blocked, per project, sitting still, carry-overs, time tracked |
| `add_sprint` / `list_sprints` / `sprint` / `update_sprint` / `close_sprint` | `sprint add "<name>" [--project p] [--start d] [--end d] [--goal text]`, `sprint list [--all]`, `sprint show <id\|current>`, `sprint edit <id> [--name n] [--goal text] [--start d] [--end d]`, `sprint reopen <id>`, `sprint close <id\|current> [--into id\|current\|new]` | Time-boxed sprints with a goal; `sprint` gives progress, scope `planned` and `added`, `capacity` from past sprints and a burndown; closing with `into` moves unfinished work on (`new` starts the next sprint) |
| `start_timer` / `stop_timer` | `start <id>` / `stop` | Track time on a task; one timer runs at a time, and counts at most `timer_cap_hours` (8) at a stretch |
| `remind` | `remind <when> "<text>" [--task id]`, `reminders [--all]`, `dismiss <n>` | A reminder at a time, alone or on a task; it comes up at the first session start once due (the summary says "reminders due"). List with `list`, finish with `dismiss` |
| — | `issue <id>` | Open a GitHub issue from a task (needs `github = true`); it writes to GitHub, so run it only when the user asks for that task |
| `log_time` | `log <id> <spent> [--at when]`, `entry <n> [--spent d] [--at when] [--discard]` | Log time after the fact ("I spent 2h on #12 this morning"), or fix or discard an entry (`get_task` lists `time_entries` with each `entry` number) |

**The inbox** is for quick capture: when the user mentions something to look at later, without saying when, add it with status `inbox` rather than guessing a priority or due date. It's cleared during "plan today". `next_task` skips it.

Tasks can also have a sprint (`sprint`: an id like `#3`, or `current`), story `points`, a `parent` (making them subtasks), a repeat rule (`daily`, `weekdays`, `weekly`, `monthly`: finishing one makes the next), `tags`, and `blocked_by`: the tasks it waits for (`--blocked-by` on the command line). A task shows `waiting_on` while any of those isn't done, and isn't ready to start until then. Tasks can also have acceptance `criteria` (`--criteria "a; b"`, separated by `;` on the command line): each comes back as `{n, text, met}`, and the task can't be done until every one is met. Check them by number with `check` (`[1, 3]` or `"all"`), and `uncheck` the same way; checking and moving to done can go in one `update_task`. A Definition of Done in the config file (`definition_of_done`) adds the same criteria to every new task. The MCP field `repeats` is `--every` on the command line, and `description` is `--desc`. A tag can't contain a comma.

- **Arguments are checked.** A tool refuses an argument its schema doesn't list (`state` for `status`, `due_date` for `due`) with an error naming the ones it takes, and changes nothing: fix the name and call it again.
- **Lists come in pages.** `list_tasks` and `list_notes` return `{tasks or notes, total, offset, has_more}`; when `has_more` is true, ask again with `offset` (or a bigger `limit`, up to 500) before saying what's on the board. On the command line, `list` prints a plain array and says on stderr when it was cut; `--with-total` prints the object.
- **The trash:** `list_tasks` with status `deleted` (`list --deleted`) lists deleted tasks, so you can find the id to restore (`update_task` with `restore`).
- **On the command line,** put a title, name, note or path with spaces in one pair of quotes, or after `--` (`huddle add --due fri -- Fix the login`). Stray words are refused, not added to the title.

Priorities: `urgent`, `high`, `normal`, `low`. Dates: `2026-10-31`, `2026-10-31T09:30`, `today`, `tomorrow 9:30`, `fri`, `next fri`, `+2h`, `+3d`, `+2w`. A date with no time means the end of the workday (18:00 unless the user's config file sets `end_of_day`). Tasks come back with `due` ("Mon 2 Nov, 18:00", for reading) and `due_iso` (with the year and offset, for comparing), and `priority_name` next to the number.

## Rules

- **Facts come from the board, words come from you.** Never invent a task, commit or blocker. If `facts` returns nothing for a section, say so.
- **Keep the board true while you work.** When you start, finish, hand off for review or get blocked on work that matches a task on the board, move that task and say so in one line.
- **Acceptance criteria:** when moving a task to done is refused because criteria aren't met, check only the ones you have actually seen met (a test passed, the user confirmed), then finish it; otherwise say which are still open. A commit saying "fixes #12" moves a task with criteria not met to `review` instead of done.
- When the user asks what to do next, call `next_task` and suggest its `next`, saying why in a few words from `why`. Don't pick by reading the whole list yourself.
- Pass the id the user gives (`#12`, `12`) straight to `move_task` or `update_task`; there's no need to look it up first.
- Titles are short and start with a verb.
- If the current folder is a git repo that isn't registered (`list_projects`), offer once to register it, so its commits show up in stand-ups. Registering adds a post-commit hook: a commit naming `#12` starts that task, `fixes #12` finishes it, but only if task 12 belongs to that repo's project. Tasks with no project never move from commits.
- When you add a task while working in a registered repo, set its `project` to that repo's slug, so commits there can move it.
- Ask before creating or changing more than one task at a time.
- If the user wants to see the whole board, tell them to run `huddle` with no arguments in their terminal.
- Settings (which board file, work week, end of day, focus length, theme) live in one config file: `huddle config` shows them and where each came from, `huddle config init` writes a commented one, and `huddle config set <key> <value>` changes one (the board's settings screen, `,`, does the same). If the session summary says a newer huddle is out, tell the user once; `huddle upgrade` installs it, only when they ask. To use another board, set `db` there rather than only `SCRUM_DB` in Claude Code's settings, which the git hook and the terminal don't see.
- To move or save the board, use the command line (there is no MCP tool for it): `huddle export` (`--format json|csv|md`, `--out file`) writes the whole board, `huddle import file.json` restores a JSON export into an empty board (`--merge` adds it to a board in use, with new ids; merging the same export again is refused unless `--force`, since it would add every task twice), and `huddle backup` (`--out file`) copies the board file safely while it is in use. Ask before importing.
- When the session summary lists "reminders due", tell the user each one in a line at your first reply, and offer to dismiss it (`remind` with `dismiss`) once it's handled.
- "Remind me to …" sets a `remind`er: text, when, and the task if it's about one. For a stand-up at a set time each workday, use Claude Code's scheduled tasks (`/schedule`, or the scheduled-tasks tool) to run the `standup` prompt, not a reminder.
- When the user says they're starting focused work on a task, `start_timer` it; when they stop or switch, `stop_timer` (starting another stops the first). If `stop_timer` answers with `capped`, say so and ask how long they really worked; fix it with `log_time` and the entry. Time they mention after the fact goes in with `log_time`.

## Rituals

Use the matching one when the user asks for it. Anything the user adds after the request ("also mention the outage") goes in too.

### Stand-up ("scrum", "standup", "daily update")

1. Get `facts` for `last_workday`. Its `formatted` is the whole stand-up (what was done, today, blockers), already written in the user's own format: their headings, order and style.
2. Reply with exactly one code block holding `formatted`, word for word, and nothing else, ready to paste. Don't rewrite, reorder or shorten it. If the user asked for something more in it, add that as a line in the section it belongs to, written like the others.
3. If `facts` has `warnings`, add one line under the block saying what may be missing.

If the user wants other headings, another order, Slack or Teams formatting, ids, projects or time in it, change the format rather than the text: `huddle config set standup_sections "yesterday: Done, today: Doing, blockers: Stuck"`, `standup_style` (`markdown`, `slack`, `teams`, `plain`), `standup_include` (any of `ids`, `projects`, `time`, `commits`, `pull_requests`; the last two are summed up when left out), `standup_empty`, `standup_intro`. The board's settings screen (`,`) shows a preview. The MCP server reads a change when it next starts, so after changing one print the new stand-up with `huddle standup`.

### Plan today

1. Get `facts` for `today`, and `next_task` with a `limit` of 10.
2. If `facts` has an `inbox`, clear it first: for each task there, propose one line, `id · title · → todo, backlog or delete`, with a short reason.
3. Propose at most 5 tasks for today, taken from `next_task` in its order (`next`, then `then`); a task the user is waiting to hear about can be left out. One line each: `id · title · why`, using its `why`.
4. Ask "OK?" and stop. Change nothing yet.
5. After the user agrees (with or without edits), move each inbox task where they agreed (`move_task`, or `update_task` with `delete`), then `move_task` each chosen task to `doing` and give any without a due date a due of `today` with `update_task`. Confirm in one line.

### End of day

1. Get `facts` for `today`.
2. Write at most 8 lines: done today, still in progress, carry-overs for tomorrow (with ids), blockers.
3. Show it and ask "Save?" On yes (or after their edits), save it with `add_note`, kind `report`. Tomorrow's stand-up reads it.

### Weekly review

1. Get `facts` for `week`.
2. At most 15 lines: **Done** (grouped by project), **Slipped** (overdue, and anything that sat in doing all week), **Next week** (top 5 open tasks by due date and priority).
3. Offer to save it as a report. Save only on yes.

### Report ("report", "daily report", "how did my week go", "how was November")

1. Get `report` for `today`, `week`, `month` or a range like `2026-11-01..2026-11-30`, and `facts` for `today` or `week` when the period is one of those.
2. If you can publish a page here (an Artifact tool), make it a one-page report with real charts: tasks done per day (bars), the totals as stat tiles (done, streak, cycle time, hours blocked, open and overdue), each with its change from `previous`, done and open per project, what's sitting still, and what carries over. Use only the numbers from `report` and `facts`.
3. Otherwise, write it as markdown: the totals in one line, a bar chart of done per day drawn with `█`, then sitting still and carry-overs as short lists.
4. Tell the user they can press `r` in the `huddle` board for the same report in the terminal.

### Sprint planning ("plan a sprint", "start a sprint")

1. `list_tasks` (open) and `list_sprints`. If a sprint is still open, say so and offer to close it first.
2. Propose: a name, the dates (default two weeks from today), a one-line goal, and the tasks to include as a table: id · title · points (suggest points where missing: 1, 2, 3, 5, 8). Keep the total near the `capacity` the new sprint's `sprint` gives (`average_done` of the last three closed sprints of that project); before it exists, use the last closed sprint's `capacity` or its `done`. Say the capacity you planned against.
3. Ask "Start it?" and stop. On yes, `add_sprint` and note the id it returns (like `#4`), then `update_task` each chosen task with that id as `sprint` (not `current`: the new sprint may start later, or belong to another project) and its points. Confirm in one line.

### Sprint review ("how's the sprint going", "close the sprint")

1. Get `sprint` for `current` (or the id given).
2. Say: the goal, done vs scope, days left, whether the burndown is ahead of or behind the ideal line, and any scope `added` since the start. If you can publish a page here, chart the burndown (remaining and ideal per day, and scope when it changed).
3. To close: list what's unfinished, ask where it goes (the next sprint, an open sprint, or the backlog), and only on yes `close_sprint`, with `into` `new` or a sprint id to move it on in one step (for the backlog, close without `into` and `move_task` each). A sprint closed by mistake can be reopened with `update_sprint`.

### Plan from a document

1. Read the document the user names.
2. Propose tasks as a table: title · project · due (a weekday) · priority. Only what the document actually asks for.
3. Ask "Create these?" and stop. Only after yes, `add_task` each and list the new ids.
