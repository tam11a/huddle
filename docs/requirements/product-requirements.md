# Product requirements (PRD)

huddle's product promise: tell Claude what you're working on, and the board and your stand-up take care of themselves. Claude writes the words; every fact comes from the board, the event log or git.

Part of the [huddle documentation](../README.md). Version covered: 0.7.0. Business goals are in [business-requirements.md](business-requirements.md); detailed behaviour is in [functional-requirements.md](functional-requirements.md).

## Product principles

| ID | Principle |
|---|---|
| PR-1 | **Facts from the board, words from Claude.** No task, commit or blocker appears that isn't recorded. |
| PR-2 | **Keep the board true while working.** Claude moves a task when it starts, finishes, hands off or gets blocked, and says so in one line. |
| PR-3 | **Ask before bulk changes.** Creating or changing more than one task, starting a sprint or planning the day needs the user's yes. |
| PR-4 | **One file, one binary.** Every surface reads and writes the same SQLite file through the same rules. |
| PR-5 | **Usable without Claude.** The terminal board and CLI cover daily work on their own. |

## Personas

| Persona | Typical day with huddle |
|---|---|
| **Solo developer** (primary) | Says "scrum" at 9:30 and pastes the result into Slack. Claude moves tasks while they code; commits with `fixes #12` close tasks. Says "wrap up the day" at 18:00. |
| **Freelancer with several clients** | Registers each client repo as a project, tracks time with the focus timer, and runs "weekly review" per client on Friday. |
| **Developer who runs their own sprints** | Says "plan a sprint" every two weeks, watches the burndown on the board with `S`, closes the sprint with what's unfinished listed. |

## User journeys

Each ritual is triggered by plain words to Claude and defined in [`skills/scrum/SKILL.md`](../../skills/scrum/SKILL.md).

| Ritual | User says | What happens | Changes the board? |
|---|---|---|---|
| Stand-up | "scrum", "standup" | Reads facts for the last workday and today; replies with one paste-ready block: Yesterday, Today, Blockers | No |
| Plan today | "plan my day" | Proposes up to 5 tasks (overdue and due first), waits for OK, then moves them to doing and sets missing due dates to today | After yes |
| End of day | "wrap up the day" | Up to 8 lines: done, in progress, carry-overs, blockers; saved as a report note on yes; tomorrow's stand-up reads it | After yes |
| Weekly review | "weekly review" | Up to 15 lines: done by project, what slipped, top 5 for next week; saved on yes | After yes |
| Report | "how did my week go" | Numbers from `report` and `facts`: a chart page when Claude can publish one, otherwise Markdown bars | No |
| Sprint planning | "plan a sprint" | Proposes name, dates, goal and pointed tasks sized to past velocity; starts it on yes | After yes |
| Sprint review | "how's the sprint going" | Goal, done vs scope, days left, burndown vs ideal; closing lists unfinished work and asks where it goes | After yes |
| Plan from a document | "turn this spec into tasks" | Proposes a task table from the document only; creates the tasks on yes | After yes |
| Keep the board true | (implicit, while coding) | Claude moves matching tasks; commits naming `#12` start it and `fixes #12` finish it | Yes, one task at a time |

### The stand-up, end to end

1. The user says "scrum".
2. Claude calls `facts` for `last_workday`: the most recent day in the past 14 with board activity or commits, so Monday's stand-up covers Friday.
3. Claude calls `facts` for `today`: doing, due today, overdue, blocked, and the last saved report.
4. Claude merges done tasks, status moves and commits into plain sentences, with no ids, hashes or duplicates.
5. Claude replies with exactly one code block, ready to paste:

```
**Yesterday**
- Shipped the login page and fixed the session timeout bug
**Today**
- Payment webhook (due today)
**Blockers**
- Staging deploy: waiting on AWS keys from ops
```

## Feature set by surface

| Surface | Used by | Features in 0.7.0 |
|---|---|---|
| `scrum` skill | Claude | The nine journeys above; rules for ids, titles, project registration, timers |
| MCP server (`huddle mcp`) | Claude Code, Claude Desktop, any MCP client | 20 tools, a board resource and 7 ritual prompts: tasks, next task, notes, projects, facts, report, sprints, timers |
| CLI (`huddle <command>`) | Claude without MCP, scripts, the user | The same operations as the tools, with JSON output |
| Terminal board (`huddle`) | The user | Six columns, list view, search, project filter, editing keys, focus timer, undo, stand-up, report and sprint screens |
| Git post-commit hook | The user's commits | `#12` starts a task, `fixes #12` finishes it, scoped to the repo's project |
| SessionStart hook | Claude Code | A short summary of doing, blocked, review and overdue, and whether the folder is a huddle project |

### Task model

| Attribute | Values |
|---|---|
| Status | inbox (quick capture, cleared in "plan today"), backlog, todo, doing, review, blocked (needs a reason), done |
| Priority | urgent, high, normal (default), low |
| Due | a date and time; a date alone means 18:00 |
| Project | a registered slug, tied to a repo path |
| Sprint | a sprint id or `current` |
| Points | a whole number |
| Parent | another task, making this a subtask |
| Repeat | daily, weekdays, weekly, monthly |
| Tags | any number of lowercase words |
| Time | tracked through start/stop timers |

## Scope

**In scope:** one person's tasks across several projects; the task model above; sprints with burndown; time tracking; notes, decisions and saved reports; stand-ups, reviews and reports; the terminal board.

**Out of scope:** team accounts, assignees and permissions; a hosted service or web app; real-time sync between machines; chat bots that post on their own; billing or invoicing from tracked time.

## Release plan

The next four releases are in [roadmap.md](../roadmap.md): 0.8 fixes what's there, 0.9 makes huddle agent-native, 0.10 adds git and sprint automation, and 1.0 adds configuration, themes and portability.
