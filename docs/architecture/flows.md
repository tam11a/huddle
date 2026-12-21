# Key flows

Five flows carry almost everything huddle does: Claude moving a task, the stand-up, a commit moving tasks, a Claude Code session starting, and a key press on the terminal board. Each one ends in the same `board.rs` functions and the same SQLite file.

Part of the [huddle documentation](../README.md). Components are described in [system-architecture.md](system-architecture.md).

## 1. Claude moves a task

The user says "I'm blocked on #4, waiting for design". Claude calls one MCP tool; huddle validates, writes, logs and returns the task.

```mermaid
sequenceDiagram
    actor U as Developer
    participant C as Claude
    participant M as huddle mcp
    participant B as board.rs
    participant DB as scrum.db

    U->>C: "I'm blocked on #4, waiting for design"
    C->>M: tools/call move_task {id: "#4", status: "blocked", reason: "waiting for design"}
    M->>B: update_task("#4", Patch{status, blocked_reason})
    B->>DB: BEGIN IMMEDIATE
    B->>DB: read task 4
    alt no reason given and none stored
        B-->>M: Error "blocking a task needs a reason"
        M-->>C: result, isError: true
    else valid
        B->>DB: UPDATE tasks SET status, blocked_reason, done_at, updated_at
        B->>DB: INSERT events (task.status, {from, to, fields})
        B->>DB: COMMIT
        B-->>M: Task
        M-->>C: result: task JSON
        C-->>U: "Moved #4 to blocked: waiting for design."
    end
```

Finishing a task with a repeat rule adds one more step inside the same transaction: a copy is inserted in todo, due at the next turn of the rule, and the returned task carries `next`.

## 2. Stand-up

The user says "scrum". Claude makes one `facts` call and passes on the text huddle wrote ([ADR-14](decisions.md#adr-14-huddle-writes-the-stand-up-text)).

```mermaid
sequenceDiagram
    actor U as Developer
    participant C as Claude (scrum skill)
    participant M as huddle mcp
    participant B as board.rs
    participant G as git (each project)
    participant DB as scrum.db

    U->>C: "scrum"
    C->>M: facts {period: "last_workday"}
    M->>B: facts("last_workday")
    B->>DB: latest event before today (14-day lookback)
    B->>G: git log --author=<user.email> (14 days, once, 5 s a repo)
    Note over B: last workday = the latest day with an event or a commit
    B->>DB: done, added, moved, decisions in that day
    Note over B: that day's commits come from the same read
    B->>DB: doing, review, blocked, due today, overdue, last report
    Note over B: standup_text writes both halves in the user's format
    B-->>C: facts JSON with formatted
    C-->>U: one code block: formatted, word for word
```

The `last_workday` window is why Monday's stand-up covers Friday. Each registered repo is asked separately; a repo that is missing, isn't git or has no `user.email` is skipped rather than failing the stand-up. git gets 5 s a repo; a repo it gives up on, a missing git or an unreadable project list adds a line to `warnings`, so Claude can say commits may be missing. On the terminal board, `s` runs the git read on another thread and shows "reading your commits…" until it answers.

## 3. A commit moves tasks

The user commits `Fix the payment webhook, fixes #12` in a registered repo.

```mermaid
sequenceDiagram
    actor U as Developer
    participant G as git
    participant H as huddle hook commit
    participant B as board.rs
    participant DB as scrum.db

    U->>G: git commit -m "Fix the payment webhook, fixes #12"
    G->>H: post-commit hook (cwd = repo)
    H->>G: git rev-parse --show-toplevel, --git-common-dir
    H->>B: list_projects()
    Note over H: find the project whose path is this checkout's top folder or the main checkout
    alt repo not registered, or not a new commit (git reflog -1)
        H-->>G: exit quietly
    else registered as "web"
        H->>G: git log -1 --format=%B and %h
        Note over H: refs() → [(12, closes = true)]
        H->>B: list_tasks(project = web, query = 12, status = all)
        alt task 12 is in project web and not done
            H->>B: update_task(12, status = done)
            B->>DB: UPDATE + events, in one transaction
            H-->>G: prints "huddle: #12 Fix the payment webhook → done"
        else task 12 is elsewhere or already done
            H-->>G: nothing moves
        end
    end
```

| Commit message | Effect on task 12 (in this repo's project) |
|---|---|
| `Start on #12` | backlog or todo → doing; other statuses unchanged |
| `fixes #12` / `closes #12` / `done #12` | → done, unless already done |
| `fixes #12, #13 and #14` | all three → done |
| `#12` when task 12 belongs to another project, or to none | nothing |
| `Add search (#45)` (GitHub's squash suffix) | nothing |
| `#12` inside a link or backticks | nothing |
| `git commit --amend`, `git rebase`, `git cherry-pick` | nothing (the reflog says it isn't a new commit) |
| A commit in a linked worktree of the repo | the same as in the main checkout |

A bare `#45` that means a GitHub issue still moves task 45 if it is in this project. The hook line runs `huddle` or `huddle.cmd`; if neither runs, it prints `huddle: no tasks moved …` to stderr. It never blocks the commit.

## 4. A Claude Code session starts

```mermaid
sequenceDiagram
    participant CC as Claude Code
    participant H as huddle hook session
    participant B as board.rs
    participant G as git

    CC->>H: SessionStart (cwd = project folder, 10 s timeout; `startup` added for a new session)
    H->>B: list_tasks(open)
    H->>G: git rev-parse --show-toplevel
    H->>B: list_projects()
    alt nothing in flight and not a git repo
        H-->>CC: (no output)
    else
        H-->>CC: "Huddle board (7 open): - doing: … - blocked: … This folder is the huddle project `web`. Keep it true: …"
    end
    Note over CC: the text is added to Claude's context
```

Each line names at most 5 tasks, then "and N more"; the whole summary stays near 2,000 characters, and the count is every open task. If the folder is a git repo that isn't registered, a new session's summary tells Claude to offer, once, to register it; resume, clear and compact don't repeat it.

## 5. A key press on the terminal board

The user presses `>` on a task in doing.

```mermaid
sequenceDiagram
    actor U as Developer
    participant L as run loop (tui.rs)
    participant P as press / board_key
    participant B as board.rs
    participant D as ui::draw

    U->>L: key ">"
    L->>P: press(">")
    P->>B: load_board() (fresh snapshot)
    P->>B: get_task(id) (kept for undo)
    P->>B: update_task(id, status = review)
    P->>B: load_board() (follow the task to its new column)
    Note over P: cursor moves to review, flash starts, toast "→ review"
    L->>B: load_board()
    L->>D: draw at ~30 fps while the flash and toast animate
    Note over L: then sleep until the next key or the 2 s reload
```

Every other path through the board follows the same shape: a key either edits local state (filters, view, overlay), opens a prompt whose `return` calls `board.rs`, or calls `board.rs` directly. While an overlay (help, stand-up, report, sprint) is open, any key closes it; this is the cause of the scrolling problem described in the [review](../reviews/2026-12-review.md).
