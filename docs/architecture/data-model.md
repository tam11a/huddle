# Data model

The board is one SQLite file with ten tables at schema version 7. Tasks are the centre; an append-only `events` table records every change and is the source for cycle time, blocked time and the "moved" list in stand-ups. Migration 1 is the original schema, never changed; migration 2 adds sprints, points, subtasks, repeats, tags and time tracking; migration 3 links a repeat's copy to its task and keeps a monthly repeat's day; migration 4 adds dependencies between tasks; migration 5 adds acceptance criteria; migration 6 adds the `inbox` status; migration 7 indexes events by task.

Part of the [huddle documentation](../README.md). Schema source: `src/board.rs:59`.

## Entities

```mermaid
erDiagram
    projects ||--o{ tasks : "has"
    projects ||--o{ notes : "has"
    projects ||--o{ sprints : "scopes"
    sprints ||--o{ tasks : "contains"
    tasks ||--o{ tasks : "parent of"
    tasks ||--o{ tags : "labelled"
    tasks ||--o{ time_entries : "tracked by"
    tasks ||--o{ notes : "about"
    tasks ||--o{ events : "logged in"
    tasks |o--o{ reminders : "reminds about"

    projects {
        int id PK
        text slug UK
        text path
        text test_cmd "unused"
    }
    tasks {
        int id PK
        int project_id FK
        text title
        text description
        text status "inbox (v6) backlog todo doing review blocked done"
        int priority "0 urgent to 3 low"
        int due_at "ms"
        text blocked_reason
        int created_at
        int updated_at
        int done_at
        int deleted_at "soft delete"
        int sprint_id FK "v2"
        int points "v2, >= 0"
        int parent_id FK "v2"
        text recur "v2: daily weekdays weekly monthly"
        int repeat_of FK "v3: the task this is a repeat copy of"
        int recur_day "v3: day of the month, 1-31"
    }
    sprints {
        int id PK
        int project_id FK
        text name
        text goal
        int starts_at
        int ends_at
        int closed_at
        int created_at
    }
    criteria {
        int id PK "v5"
        int task_id FK
        text text
        int done_at "null until met"
        int created_at
    }
    deps {
        int task_id PK, FK "v4: the task that waits"
        int blocked_by PK, FK "v4: the task it waits for"
    }
    tags {
        int task_id PK, FK
        text tag PK
    }
    time_entries {
        int id PK
        int task_id FK
        int started_at
        int ended_at "null while running"
    }
    notes {
        int id PK
        int project_id FK
        int task_id FK
        text kind "note decision report"
        text content
        int created_at
    }
    events {
        int id PK
        text type
        text source "always scrum"
        int task_id
        text payload "JSON"
        int created_at
    }
    reminders {
        int id PK
        text text
        int due_at
        int task_id FK
        text status
        int fired_at
    }
```

All times are INTEGER epoch milliseconds (UTC). All tables are `STRICT`.

## Tables

| Table | Added | Rows mean | Key rules |
|---|---|---|---|
| `projects` | v1 | A registered git repo | `slug` unique, a–z 0–9 `. _ -`; re-registering updates `path`; `test_cmd` unused |
| `tasks` | v1, extended v2 | A task | `status` and `priority` checked; `deleted_at` hides it; `done_at` set only while done; `blocked_reason` kept only while blocked |
| `notes` | v1 | A note, decision or saved report | `decision` notes feed facts; the latest `report` note is read by the next stand-up; plain `note` is never read back |
| `reminders` | v1 | A reminder at a time, alone or on a task | `pending` until due, `fired` once the session hook shows it, `dismissed` when the user is done with it |
| `events` | v1 | One change | Append-only; indexed on `created_at` |
| `sprints` | v2 | A time-boxed set of tasks | `starts_at` is local midnight of the first day; `ends_at` is midnight after the last day; `closed_at` set on close |
| `tags` | v2 | One tag on one task | Primary key (task_id, tag); cascades on task delete |
| `criteria` | v5 | One acceptance criterion of one task, in id order | `done_at` set when met; replacing the list keeps `done_at` for the same text. `update_task` refuses done while any is null; a repeat's copy gets the same criteria, none met; cascades on task delete |
| `deps` | v4 | One task waiting for another | Primary key (task_id, blocked_by); a task can't wait on itself, and `set_deps` refuses a loop; cascades on either task's delete. A blocker that is done or soft-deleted no longer holds the task up |
| `time_entries` | v2 | One timer run | `ended_at` null while running; at most one open entry in practice |

### Foreign keys

| Column | References | On delete |
|---|---|---|
| `tasks.project_id` | `projects.id` | set null |
| `tasks.sprint_id` | `sprints.id` | set null |
| `tasks.parent_id` | `tasks.id` | set null |
| `tasks.repeat_of` | `tasks.id` | set null |
| `sprints.project_id` | `projects.id` | set null |
| `tags.task_id` | `tasks.id` | cascade |
| `deps.task_id`, `deps.blocked_by` | `tasks.id` | cascade |
| `criteria.task_id` | `tasks.id` | cascade |
| `time_entries.task_id` | `tasks.id` | cascade |
| `notes.project_id`, `notes.task_id` | `projects.id`, `tasks.id` | no action |

Tasks are soft-deleted, so the cascades only matter if a row is ever removed by hand.

### Indexes

| Index | Columns | Serves |
|---|---|---|
| `events_time` | `events(created_at)` | Facts and reports over a time window |
| `tasks_sprint` | `tasks(sprint_id)` | Sprint detail and filters |
| `tasks_parent` | `tasks(parent_id)` | Subtask counts |
| `tasks_repeat_of` | `tasks(repeat_of)` | Finding a repeat's copy |
| `time_task` | `time_entries(task_id)` | Time spent per task |
| `deps_blocker` | `deps(blocked_by)` | What a task holds up (`next_task`) |
| `criteria_task` | `criteria(task_id)` | A task's criteria |

## Task lifecycle

```mermaid
stateDiagram-v2
    [*] --> todo: add (default)
    [*] --> backlog: add with status backlog
    backlog --> todo
    todo --> doing: move, start timer, commit "#12"
    backlog --> doing: start timer, commit "#12"
    doing --> review
    review --> doing
    doing --> blocked: needs a reason
    review --> blocked: needs a reason
    blocked --> doing: unblock (reason cleared)
    doing --> done
    review --> done
    blocked --> done
    todo --> done: commit "fixes #12"
    done --> doing: reopened (done_at cleared)
    done --> [*]: repeating task: next copy created in todo
```

A repeat's copy keeps the task's details, tags, parent and sprint (the sprint running now if the task's sprint has closed, else none) and points back with `repeat_of`. A monthly copy falls on `recur_day`, so 31 Jan → 28 Feb → 31 Mar. `recur_day` is the day of the due date when the repeat is set, or when a task that doesn't repeat yet gets a due date; moving one copy's due date (and moving it back, as an undo does) keeps it, and setting the repeat again with a new due date moves it. A task with no due date repeats from today at the configured end of day, as a wall-clock time. Reopening a finished repeating task soft-deletes its copy while nobody has touched it; finishing the task again restores that copy rather than making another, rebuilt from the task as it is then (title, rule, sprint, tags) with a due date from the next turn of its rule, never in the past.

Any status can move to any other through `move` or `update`; the diagram shows the usual paths. The terminal board's `<` and `>` keys step along backlog → todo → doing → review → done, treating blocked as sitting beside doing. Deleting is separate from status: a deleted task keeps its status and comes back with it on restore.

## The event log

Every write appends one row. `source` is always `scrum`.

| `type` | Written when | `payload` |
|---|---|---|
| `task.add` | A task is created, including a repeat's next copy | `{"title", "status"}`, plus `"repeats": "#12"` for a copy |
| `task.status` | The status changes, even in the same change as a delete or restore (then it comes first) | `{"from", "to", "fields": [...]}` |
| `task.update` | Other fields change | `{"fields": [...]}` |
| `task.delete` | Soft-deleted | `{"fields": [...]}`, plus `"auto": "#12 reopened"` when a repeat's copy is taken back |
| `task.restore` | Restored | `{"fields": [...]}`, plus `"auto": "#12 finished again"` when a repeat's copy comes back |
| `note.add` | A note is saved | `{"kind"}` |
| `project.add` | A project is registered or its path changes | `{"slug", "path"}` |
| `sprint.add` | A sprint is created | `{"sprint", "name"}` |
| `sprint.close` | A sprint is closed | `{"sprint"}` |
| `board.import` | `huddle import` restores or merges a JSON export (the export's own events are copied as they were) | `{"imported": {<table>: count}, "merged", "ids_kept"}` |

Timer starts and stops are recorded in `time_entries`, not in `events`.

### What is derived from it

| Derived value | Computed from | Used in |
|---|---|---|
| Last workday | Latest event (or commit) before today, within 14 days | `facts last_workday` |
| Moved | First `from` and last `to` per task among `task.status` events in the window | `facts` |
| Cycle time | Earliest move into doing (or creation in doing) to `done_at`; tasks never in doing are left out | `report` |
| Hours blocked | Pairs of `to: blocked` and `from: blocked` events, clipped to the window | `report` |
| Sitting still | Time since a task's latest `task.status` event | `report` |

## Migrations

| Version | Adds | Rule |
|---|---|---|
| 1 | `projects`, `tasks`, `notes`, `reminders`, `events` | The original schema, never to be edited |
| 2 | `sprints`, `tags`, `time_entries`; `tasks.sprint_id`, `points`, `parent_id`, `recur`; three indexes | huddle only |
| 3 | `tasks.repeat_of`, `recur_day`; one index | huddle only |
| 4 | `deps`; one index | huddle only |
| 5 | `criteria`; one index | huddle only |
| 6 | `inbox` in the `tasks.status` check | huddle only. SQLite can't alter a CHECK, and rebuilding `tasks` would fire the cascades on `tags` and `time_entries`, so the stored `CREATE TABLE` text is widened with `writable_schema` (SQLite's documented way for a change no row can fail) and `schema_version` is raised so other open connections reload it |
| 7 | `events_task` index on `events(task_id, type)` | Speed only: a task's history, cycle time and sprint joins read its own events instead of scanning the log. Like every migration, it makes an older huddle refuse the board ("made by a newer huddle") |

`open_db` reads `PRAGMA user_version` and applies each later migration in its own transaction, setting `user_version` in the same batch. An older board upgrades the first time huddle opens it; a repeating task from before version 3 keeps the day of its current due date. New schema changes are added as the next migration; a shipped migration is never edited.

## Sizes and limits

| Limit | Value | Where |
|---|---|---|
| Tasks loaded by the terminal board | 1,000 | `tui.rs:26` |
| Tasks returned by `list` (CLI and MCP) | 50 | `cli.rs:83`, `mcp.rs:91` |
| Default `list_tasks` limit | 200 | `board.rs:684` |
| Last-workday lookback | 14 days | `board.rs:14` |
| Report history | 14 days of done per day; 60 days for the streak | `board.rs:915` |
| Sitting-still and time lists | 8 tasks each | `board.rs:985`, `board.rs:854` |
