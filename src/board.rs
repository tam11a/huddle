// The board: tasks, notes, projects and stand-up facts in one SQLite file.
// Migrations are append-only, so boards made by older versions open and upgrade in place.
use crate::time::{DAY, add_days, fmt_day, fmt_when, iso, iso_date, iso_local, next_day, parse_when, start_of_day};
use rusqlite::types::Value as Sql;
use rusqlite::{Connection, OptionalExtension, params, params_from_iter};
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use std::{env, fmt, fs};

pub const STATUSES: [&str; 7] = ["inbox", "backlog", "todo", "doing", "review", "blocked", "done"];

/// A status's place in STATUSES: its column on the board.
pub fn col(status: &str) -> usize {
    STATUSES.iter().position(|s| *s == status).unwrap_or(0)
}
pub const NOTE_KINDS: [&str; 3] = ["note", "decision", "report"];
pub const PERIODS: [&str; 3] = ["last_workday", "today", "week"];
const LOOKBACK_DAYS: i64 = 14;

/// What went wrong: the message, whose fault it is, and the error underneath, if any.
#[derive(Debug)]
pub struct Error(pub String, pub Kind, Option<Box<dyn std::error::Error + Send + Sync>>);
pub type Result<T> = std::result::Result<T, Error>;

/// Invalid: the input was wrong (a bad id, date or status), so the caller can fix it and try again.
/// Internal: the board itself failed (the database, the file system), whatever the input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Invalid,
    Internal,
}

impl Error {
    pub fn invalid(msg: impl Into<String>) -> Self {
        Error(msg.into(), Kind::Invalid, None)
    }
    pub fn internal(e: impl std::error::Error + Send + Sync + 'static) -> Self {
        Error(e.to_string(), Kind::Internal, Some(Box::new(e)))
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.2.as_deref().map(|e| e as &(dyn std::error::Error + 'static))
    }
}
/// Date parsing reports bad input as a String.
impl From<String> for Error {
    fn from(e: String) -> Self {
        Error::invalid(e)
    }
}
impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        Error::internal(e)
    }
}
impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::internal(e)
    }
}

/// Board text made safe to print on a terminal or into a file a terminal may show: control characters (escape codes,
/// bells, carriage returns, C1 codes) are taken out, so a title can't move the cursor, retitle the window or clear the
/// screen. With `lines`, for a format that can hold them (a CSV cell, an error message), `\n` and `\t` stay; without,
/// every run of whitespace, line breaks included, becomes one space. The one sanitiser for everything huddle prints
/// as plain text: exports, hook output and errors (JSON escapes control characters itself; ratatui drops them).
pub fn printable(s: &str, lines: bool) -> String {
    if lines {
        return s.replace("\r\n", "\n").chars().filter(|c| !c.is_control() || *c == '\n' || *c == '\t').collect();
    }
    let spaced: String = s.chars().map(|c| if c.is_whitespace() { ' ' } else { c }).filter(|c| !c.is_control()).collect();
    spaced.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn err<T>(msg: impl Into<String>) -> Result<T> {
    Err(Error::invalid(msg))
}

// ---------- db ----------

pub fn db_file() -> Result<String> {
    db_source().map(|(f, _)| f)
}

/// The board file and what chose it: "SCRUM_DB", "config" or "default".
pub fn db_source() -> Result<(String, &'static str)> {
    db_file_from(|k| env::var_os(k), crate::config::get().db.as_deref(), cfg!(windows))
}

/// The board file from SCRUM_DB, the config file's `db`, XDG_DATA_HOME, HOME or USERPROFILE. With none of them it
/// fails rather than fall back to a path relative to the current folder, which would quietly start a second board.
/// SCRUM_DB follows the config file's `db` rules (absolute, or `~/`; on Windows a drive letter, a network path or a Git
/// Bash `/c/...` path), so a relative one can't start a board in every folder; ":memory:" is a board that lasts one run.
fn db_file_from(var: impl Fn(&str) -> Option<std::ffi::OsString>, config: Option<&str>, windows: bool) -> Result<(String, &'static str)> {
    let var = |k: &str| var(k).filter(|v| !v.is_empty());
    if let Some(f) = var("SCRUM_DB") {
        let f = f.to_string_lossy();
        if f == ":memory:" {
            return Ok((f.into(), "SCRUM_DB"));
        }
        let home = var("HOME").or_else(|| var("USERPROFILE")).map(PathBuf::from);
        return crate::config::board_path(&f, home.as_deref(), windows, "SCRUM_DB").map(|f| (f, "SCRUM_DB")).map_err(Error::invalid);
    }
    if let Some(f) = config {
        return Ok((f.into(), "config"));
    }
    // XDG_DATA_HOME must be absolute to count, as the XDG spec says
    let data = match var("XDG_DATA_HOME").map(PathBuf::from).filter(|p| p.is_absolute()) {
        Some(d) => d,
        None => match var("HOME").or_else(|| var("USERPROFILE")) {
            Some(home) => PathBuf::from(home).join(".local/share"),
            None => return err("can't find the board: set HOME (or USERPROFILE on Windows), db in the config file, or SCRUM_DB"),
        },
    };
    Ok((data.join("huddle/scrum.db").to_string_lossy().into(), "default"))
}

// Append-only: never edit a shipped migration, add a new one.
// Migration 1 is the original schema (its test_cmd column is not used yet); migration 2
// adds sprints, points, subtasks, recurring tasks, tags and time tracking; migration 3 links a repeat's copy to the task
// it came from and keeps the day of the month a monthly repeat falls on; migration 4 adds dependencies (a task blocked by
// others until they are done); migration 5 adds acceptance criteria; migration 6 adds the inbox status.
const MIGRATIONS: [&str; 7] = [
    "
  CREATE TABLE projects (id INTEGER PRIMARY KEY, slug TEXT NOT NULL UNIQUE, path TEXT NOT NULL, test_cmd TEXT) STRICT;

  CREATE TABLE tasks (
    id INTEGER PRIMARY KEY,
    project_id INTEGER REFERENCES projects(id) ON DELETE SET NULL,
    title TEXT NOT NULL, description TEXT NOT NULL DEFAULT '',
    status TEXT NOT NULL DEFAULT 'todo' CHECK (status IN ('backlog','todo','doing','review','blocked','done')),
    priority INTEGER NOT NULL DEFAULT 2 CHECK (priority BETWEEN 0 AND 3),
    due_at INTEGER, blocked_reason TEXT,
    created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, done_at INTEGER, deleted_at INTEGER
  ) STRICT;

  CREATE TABLE notes (
    id INTEGER PRIMARY KEY, project_id INTEGER REFERENCES projects(id), task_id INTEGER REFERENCES tasks(id),
    kind TEXT NOT NULL DEFAULT 'note' CHECK (kind IN ('note','decision','report')),
    content TEXT NOT NULL, created_at INTEGER NOT NULL
  ) STRICT;

  CREATE TABLE reminders (
    id INTEGER PRIMARY KEY, text TEXT NOT NULL, due_at INTEGER NOT NULL, task_id INTEGER REFERENCES tasks(id),
    status TEXT NOT NULL DEFAULT 'pending' CHECK (status IN ('pending','fired','dismissed')), fired_at INTEGER
  ) STRICT;

  CREATE TABLE events (
    id INTEGER PRIMARY KEY, type TEXT NOT NULL, source TEXT NOT NULL, task_id INTEGER,
    payload TEXT NOT NULL DEFAULT '{}', created_at INTEGER NOT NULL
  ) STRICT;
  CREATE INDEX events_time ON events(created_at);
",
    "
  CREATE TABLE sprints (
    id INTEGER PRIMARY KEY, project_id INTEGER REFERENCES projects(id) ON DELETE SET NULL,
    name TEXT NOT NULL, goal TEXT NOT NULL DEFAULT '',
    starts_at INTEGER NOT NULL, ends_at INTEGER NOT NULL, closed_at INTEGER, created_at INTEGER NOT NULL
  ) STRICT;
  ALTER TABLE tasks ADD COLUMN sprint_id INTEGER REFERENCES sprints(id) ON DELETE SET NULL;
  ALTER TABLE tasks ADD COLUMN points INTEGER CHECK (points >= 0);
  ALTER TABLE tasks ADD COLUMN parent_id INTEGER REFERENCES tasks(id) ON DELETE SET NULL;
  ALTER TABLE tasks ADD COLUMN recur TEXT CHECK (recur IN ('daily','weekdays','weekly','monthly'));
  CREATE INDEX tasks_sprint ON tasks(sprint_id);
  CREATE INDEX tasks_parent ON tasks(parent_id);

  CREATE TABLE tags (task_id INTEGER NOT NULL REFERENCES tasks(id) ON DELETE CASCADE, tag TEXT NOT NULL, PRIMARY KEY (task_id, tag)) STRICT;

  CREATE TABLE time_entries (
    id INTEGER PRIMARY KEY, task_id INTEGER NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    started_at INTEGER NOT NULL, ended_at INTEGER
  ) STRICT;
  CREATE INDEX time_task ON time_entries(task_id);
",
    "
  ALTER TABLE tasks ADD COLUMN repeat_of INTEGER REFERENCES tasks(id) ON DELETE SET NULL;
  ALTER TABLE tasks ADD COLUMN recur_day INTEGER CHECK (recur_day BETWEEN 1 AND 31);
  CREATE INDEX tasks_repeat_of ON tasks(repeat_of);
",
    "
  CREATE TABLE deps (
    task_id INTEGER NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    blocked_by INTEGER NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    PRIMARY KEY (task_id, blocked_by), CHECK (task_id != blocked_by)
  ) STRICT;
  CREATE INDEX deps_blocker ON deps(blocked_by);
",
    "
  CREATE TABLE criteria (
    id INTEGER PRIMARY KEY, task_id INTEGER NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    text TEXT NOT NULL, done_at INTEGER, created_at INTEGER NOT NULL
  ) STRICT;
  CREATE INDEX criteria_task ON criteria(task_id);
",
    // SQLite can't alter a CHECK constraint, and rebuilding tasks would fire the cascades on tags and time entries.
    // Widening it in the stored schema is SQLite's documented way: no row changes, and every old row still passes.
    "
  PRAGMA writable_schema = ON;
  UPDATE sqlite_schema SET sql = replace(sql, 'CHECK (status IN (''backlog'',', 'CHECK (status IN (''inbox'',''backlog'',')
    WHERE type = 'table' AND name = 'tasks';
  PRAGMA writable_schema = OFF;
",
    // a task's own events (its history, cycle time, when it joined a sprint) are read per task
    "
  CREATE INDEX events_task ON events(task_id, type);
",
];

pub fn open_db(file: &str) -> Result<Connection> {
    if file != ":memory:"
        && let Some(dir) = Path::new(file).parent()
    {
        fs::create_dir_all(dir)?;
    }
    let db = Connection::open(file)?;
    // the timeout first, so a second process switching a new board to WAL at the same moment waits instead of failing
    db.busy_timeout(Duration::from_secs(5))?;
    // switching to WAL needs the file to itself, and SQLite skips the busy handler where waiting could deadlock, so a
    // board opened by several processes at once retries for as long as the timeout would have waited
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match db.query_row("PRAGMA journal_mode=WAL", [], |r| r.get::<_, String>(0)) {
            Err(e) if is_busy(&e) && Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            r => {
                r?;
                break;
            }
        }
    }
    db.execute_batch("PRAGMA foreign_keys=ON;")?;
    migrate(&db)?;
    Ok(db)
}

fn is_busy(e: &rusqlite::Error) -> bool {
    matches!(e.sqlite_error_code(), Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked))
}

/// Brings the board up to the newest schema, one migration per transaction. The version is read again inside each
/// write transaction, so when several processes open a new or older board at once, each migration runs exactly once
/// and the others see it done. A board from a newer huddle is refused rather than written with an older schema.
fn migrate(db: &Connection) -> Result<()> {
    let known = MIGRATIONS.len() as i64;
    let newer = |v: i64| Error::invalid(format!("this board was made by a newer huddle (schema {v}; this huddle knows up to {known}); upgrade huddle"));
    let version: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if version > known {
        return Err(newer(version));
    }
    if version == known {
        return Ok(());
    }
    loop {
        let done = tx(db, || {
            let v: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
            if v > known {
                return Err(newer(v));
            }
            if v == known {
                return Ok(true);
            }
            let Some(sql) = usize::try_from(v).ok().and_then(|i| MIGRATIONS.get(i)) else { return Err(newer(v)) };
            db.execute_batch(&format!("{sql}\nPRAGMA user_version = {};", v + 1))?;
            if sql.contains("writable_schema") {
                // a schema edited in place needs a new schema version, so every connection reads it again
                let sv: i64 = db.query_row("PRAGMA schema_version", [], |r| r.get(0))?;
                db.execute_batch(&format!("PRAGMA schema_version = {};", sv + 1))?;
                let ok: bool = db.query_row("SELECT sql LIKE '%''inbox''%' FROM sqlite_schema WHERE type = 'table' AND name = 'tasks'", [], |r| r.get(0))?;
                if !ok {
                    return Err(Error(format!("migration {} couldn't add the inbox status to this board's tasks table", v + 1), Kind::Internal, None));
                }
            }
            Ok(false)
        })?;
        if done {
            return Ok(());
        }
    }
}

/// Runs `f` in a write transaction; inside one already (one board call made of others), it joins that one.
pub(crate) fn tx<T>(db: &Connection, f: impl FnOnce() -> Result<T>) -> Result<T> {
    if !db.is_autocommit() {
        return f();
    }
    db.execute_batch("BEGIN IMMEDIATE")?;
    match f() {
        Ok(v) => match db.execute_batch("COMMIT") {
            Ok(()) => Ok(v),
            Err(e) => {
                // a failed COMMIT leaves the transaction open; roll back so the next call doesn't join it
                let _ = db.execute_batch("ROLLBACK");
                Err(e.into())
            }
        },
        Err(e) => {
            let _ = db.execute_batch("ROLLBACK");
            Err(e)
        }
    }
}

// ---------- tasks ----------

#[derive(Clone, Debug)]
pub struct Task {
    pub id: i64,
    pub title: String,
    pub description: String,
    pub status: String,
    pub priority: i64,
    pub due_at: Option<i64>,
    pub blocked_reason: Option<String>,
    pub deleted_at: Option<i64>,
    pub project: Option<String>,
    pub sprint_id: Option<i64>,
    pub sprint: Option<String>,
    pub points: Option<i64>,
    pub parent_id: Option<i64>,
    pub recur: Option<String>,
    pub tags: Vec<String>,
    /// (done, total) subtasks
    pub subtasks: (i64, i64),
    /// Tracked time in ms, a running timer counted up to now.
    pub spent: i64,
    /// The next copy of a recurring task, when finishing this one just created it.
    pub next: Option<i64>,
    /// The tasks this one waits for, and those of them not done yet (a deleted one doesn't hold it up).
    pub blocked_by: Vec<i64>,
    pub waiting_on: Vec<i64>,
    /// Acceptance criteria in order: (text, met). The task can't be done while any isn't met.
    pub criteria: Vec<(String, bool)>,
}

pub fn fmt_minutes(ms: i64) -> String {
    let m = ms / 60_000;
    if m >= 60 { format!("{}h{:02}", m / 60, m % 60) } else { format!("{m}m") }
}

impl Task {
    pub fn view(&self) -> Value {
        let mut v = self.brief_base();
        v.insert("priority".into(), self.priority.into());
        v.insert("priority_name".into(), priority_name(self.priority).into());
        self.extras(&mut v);
        let mut put = |k: &str, x: Value| v.insert(k.into(), x);
        if let Some(s) = &self.sprint {
            put("sprint", json!(format!("{s} (#{})", self.sprint_id.unwrap_or(0))));
        }
        if let Some(p) = self.points {
            put("points", p.into());
        }
        if let Some(p) = self.parent_id {
            put("parent", fmt_id(p).into());
        }
        if let Some(r) = &self.recur {
            put("repeats", r.clone().into());
        }
        if !self.tags.is_empty() {
            put("tags", self.tags.clone().into());
        }
        if self.subtasks.1 > 0 {
            put("subtasks", format!("{}/{} done", self.subtasks.0, self.subtasks.1).into());
        }
        if self.spent > 0 {
            put("time_spent", fmt_minutes(self.spent).into());
        }
        if let Some(n) = self.next {
            put("next", fmt_id(n).into());
        }
        if !self.blocked_by.is_empty() {
            put("blocked_by", ids(&self.blocked_by));
        }
        if !self.waiting_on.is_empty() {
            put("waiting_on", ids(&self.waiting_on));
        }
        if !self.criteria.is_empty() {
            put("criteria", self.criteria.iter().enumerate().map(|(i, (text, met))| json!({ "n": i + 1, "text": text, "met": met })).collect());
        }
        if !self.description.is_empty() {
            put("description", self.description.clone().into());
        }
        if let Some(d) = self.deleted_at {
            put("deleted", fmt_when(d).into());
            put("deleted_iso", iso_local(d).into());
        }
        Value::Object(v)
    }

    /// The short form stand-up facts use: priority only when it isn't normal, no description.
    pub fn brief(&self) -> Value {
        let mut v = self.brief_base();
        self.extras(&mut v);
        if self.priority != 2 {
            v.insert("priority".into(), self.priority.into());
            v.insert("priority_name".into(), priority_name(self.priority).into());
        }
        if let Some(b) = v.shift_remove("blocked_reason") {
            v.insert("blocked_reason".into(), b);
        }
        if !self.waiting_on.is_empty() {
            v.insert("waiting_on".into(), ids(&self.waiting_on));
        }
        if !self.criteria.is_empty() {
            v.insert("criteria".into(), format!("{}/{} met", self.met(), self.criteria.len()).into());
        }
        Value::Object(v)
    }

    /// How many acceptance criteria are met.
    pub fn met(&self) -> usize {
        self.criteria.iter().filter(|c| c.1).count()
    }

    fn brief_base(&self) -> Map<String, Value> {
        let mut v = Map::new();
        v.insert("id".into(), fmt_id(self.id).into());
        v.insert("title".into(), self.title.clone().into());
        v.insert("status".into(), self.status.clone().into());
        v
    }

    fn extras(&self, v: &mut Map<String, Value>) {
        if let Some(p) = &self.project {
            v.insert("project".into(), p.clone().into());
        }
        if let Some(d) = self.due_at {
            v.insert("due".into(), fmt_when(d).into());
            v.insert("due_iso".into(), iso_local(d).into());
        }
        if let Some(b) = self.blocked_reason.as_ref().filter(|b| !b.is_empty()) {
            v.insert("blocked_reason".into(), b.clone().into());
        }
    }
}

pub fn fmt_id(id: i64) -> String {
    format!("#{id}")
}

fn ids(xs: &[i64]) -> Value {
    xs.iter().map(|x| Value::from(fmt_id(*x))).collect()
}

/// "#42", "42", or an id with a letter-hyphen prefix like "O-42" → 42. "v2" or "Q4" is not an id, so searches find them as text.
pub fn parse_id(r: &str) -> Result<i64> {
    let s = r.trim();
    let s = match s.as_bytes() {
        [c, b'-', ..] if c.is_ascii_alphabetic() => &s[2..],
        _ => s,
    };
    let s = s.strip_prefix('#').unwrap_or(s);
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return err(format!("\"{r}\" is not a task id (looks like #12)"));
    }
    s.parse().map_err(|_| Error::invalid(format!("\"{r}\" is not a task id (looks like #12)")))
}

pub const PRIORITIES: [&str; 4] = ["urgent", "high", "normal", "low"];

/// 0-3 → "urgent", "high", "normal", "low".
pub fn priority_name(p: i64) -> &'static str {
    PRIORITIES.get(p.clamp(0, 3) as usize).copied().unwrap_or("normal")
}

pub fn parse_priority(p: &str) -> Result<i64> {
    let n = match p.to_lowercase().as_str() {
        "urgent" => 0,
        "high" => 1,
        "normal" | "medium" => 2,
        "low" => 3,
        other => other.parse().unwrap_or(-1),
    };
    if !(0..=3).contains(&n) {
        return err(format!("priority must be 0-3 or urgent/high/normal/low, got \"{p}\""));
    }
    Ok(n)
}

fn check_status(s: &str) -> Result<&'static str> {
    STATUSES.iter().find(|x| **x == s).copied().ok_or_else(|| Error::invalid(format!("status must be one of {}; got \"{s}\"", STATUSES.join(", "))))
}

pub(crate) fn log_event(db: &Connection, kind: &str, task: Option<i64>, payload: Value, now: i64) -> Result<()> {
    db.execute("INSERT INTO events (type, source, task_id, payload, created_at) VALUES (?1, 'scrum', ?2, ?3, ?4)", params![kind, task, payload.to_string(), now])?;
    Ok(())
}

/// The latest `limit` events on one task, newest first: (when, type, payload).
pub fn task_history(db: &Connection, id: i64, limit: i64) -> Result<Vec<(i64, String, Value)>> {
    let rows: Vec<(i64, String, String)> = db
        .prepare("SELECT created_at, type, payload FROM events WHERE task_id = ?1 ORDER BY id DESC LIMIT ?2")?
        .query_map(params![id, limit], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(rows.into_iter().map(|(at, kind, payload)| (at, kind, serde_json::from_str(&payload).unwrap_or(Value::Null))).collect())
}

/// Registers a project for a repo folder. Moving a slug that's already registered to another folder needs `replace`;
/// a folder already registered under another slug is refused, since its commits could only ever move one of them.
pub fn add_project(db: &Connection, slug: &str, path: &str, replace: bool) -> Result<Value> {
    let slug = slug.trim().to_lowercase();
    let ok = slug.bytes().next().is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        && slug.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._-".contains(&b));
    if !ok {
        return err(format!("project slug \"{slug}\" may only use a-z, 0-9, . _ -"));
    }
    if slug == "none" {
        return err("\"none\" can't be a project slug: it means no project when a task's project is set");
    }
    tx(db, || {
        for (s, p) in list_projects(db)? {
            if s == slug && !same_path(&p, path) && !replace {
                return err(format!("project \"{slug}\" is already registered for {p}; to move it to {path}, register it again with replace (--replace)"));
            }
            if s != slug && same_path(&p, path) {
                return err(format!("{path} is already registered as project \"{s}\"; use that slug, or register this one with a different folder"));
            }
        }
        db.execute("INSERT INTO projects (slug, path) VALUES (?1, ?2) ON CONFLICT(slug) DO UPDATE SET path = excluded.path", params![slug, path])?;
        log_event(db, "project.add", None, json!({ "slug": slug, "path": path }), crate::time::now())?;
        Ok(json!({ "slug": slug, "path": path }))
    })
}

/// Two folder paths name the same folder: compared after resolving links, `..` and case where the folders exist.
pub fn same_path(a: &str, b: &str) -> bool {
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

pub fn list_projects(db: &Connection) -> Result<Vec<(String, String)>> {
    let mut q = db.prepare("SELECT slug, path FROM projects ORDER BY slug")?;
    let rows = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
    Ok(rows)
}

/// Whether a field's new value means "clear it": "none" (any case) or nothing. The same for project, due, sprint,
/// points, parent and repeats, on every surface.
pub fn clears(v: &str) -> bool {
    let v = v.trim();
    v.is_empty() || v.eq_ignore_ascii_case("none")
}

/// The project a task is put in: a slug, or "none" / "" for no project.
fn task_project(db: &Connection, slug: &str) -> Result<Option<i64>> {
    if clears(slug) { Ok(None) } else { project_id(db, Some(slug)) }
}

fn project_id(db: &Connection, slug: Option<&str>) -> Result<Option<i64>> {
    let Some(slug) = slug.map(|s| s.trim().to_lowercase()).filter(|s| !s.is_empty()) else { return Ok(None) };
    if let Some(id) = db.query_row("SELECT id FROM projects WHERE slug = ?1", [&slug], |r| r.get(0)).optional()? {
        return Ok(Some(id));
    }
    let known: Vec<String> = list_projects(db)?.into_iter().map(|p| p.0).collect();
    let known = if known.is_empty() { "none yet; add one with `project add`".into() } else { known.join(", ") };
    err(format!("unknown project \"{slug}\" (known: {known})"))
}

const TASK_SELECT: &str = "SELECT t.id, t.title, t.description, t.status, t.priority, t.due_at, t.blocked_reason, t.deleted_at, p.slug,
    t.sprint_id, s.name, t.points, t.parent_id, t.recur,
    (SELECT group_concat(tag, ',') FROM (SELECT tag FROM tags WHERE task_id = t.id ORDER BY tag)),
    (SELECT COUNT(*) FROM tasks c WHERE c.parent_id = t.id AND c.deleted_at IS NULL AND c.status = 'done'),
    (SELECT COUNT(*) FROM tasks c WHERE c.parent_id = t.id AND c.deleted_at IS NULL),
    (SELECT COALESCE(SUM(COALESCE(e.ended_at, CAST(unixepoch('subsec') * 1000 AS INTEGER)) - e.started_at), 0) FROM time_entries e WHERE e.task_id = t.id),
    (SELECT group_concat(blocked_by, ',') FROM (SELECT blocked_by FROM deps WHERE task_id = t.id ORDER BY blocked_by)),
    (SELECT group_concat(id, ',') FROM (SELECT b.id FROM deps d JOIN tasks b ON b.id = d.blocked_by
        WHERE d.task_id = t.id AND b.status != 'done' AND b.deleted_at IS NULL ORDER BY b.id)),
    (SELECT json_group_array(json_array(text, json(IIF(done_at IS NULL, 'false', 'true')))) FROM (SELECT text, done_at FROM criteria WHERE task_id = t.id ORDER BY id))
  FROM tasks t LEFT JOIN projects p ON p.id = t.project_id LEFT JOIN sprints s ON s.id = t.sprint_id";

fn tasks(db: &Connection, sql: &str, args: Vec<Sql>) -> Result<Vec<Task>> {
    let mut q = db.prepare(sql)?;
    let rows = q.query_map(params_from_iter(args), |r| {
        Ok(Task {
            id: r.get(0)?,
            title: r.get(1)?,
            description: r.get(2)?,
            status: r.get(3)?,
            priority: r.get(4)?,
            due_at: r.get(5)?,
            blocked_reason: r.get(6)?,
            deleted_at: r.get(7)?,
            project: r.get(8)?,
            sprint_id: r.get(9)?,
            sprint: r.get(10)?,
            points: r.get(11)?,
            parent_id: r.get(12)?,
            recur: r.get(13)?,
            tags: r.get::<_, Option<String>>(14)?.map(|t| t.split(',').map(String::from).collect()).unwrap_or_default(),
            subtasks: (r.get(15)?, r.get(16)?),
            spent: r.get(17)?,
            next: None,
            blocked_by: id_list(r.get(18)?),
            waiting_on: id_list(r.get(19)?),
            criteria: serde_json::from_str::<Vec<(String, bool)>>(&r.get::<_, String>(20)?).unwrap_or_default(),
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn id_list(s: Option<String>) -> Vec<i64> {
    s.map(|s| s.split(',').filter_map(|x| x.parse().ok()).collect()).unwrap_or_default()
}

/// The tasks `id` waits for: "#3, 4" (replacing what it had), or "none" / "" for none. Each must be a live task other
/// than this one, and none may already wait on this one, directly or through others (A → B → A would never start).
fn set_deps(db: &Connection, id: i64, list: &str) -> Result<()> {
    let mut want = vec![];
    if !clears(list) {
        for r in list.split(',').map(str::trim).filter(|r| !r.is_empty()) {
            let b = get_row(db, parse_id(r)?)?;
            if b.id == id {
                return err("a task can't be blocked by itself");
            }
            if b.deleted_at.is_some() {
                return err(format!("{} is deleted, so nothing can wait on it; restore it first", fmt_id(b.id)));
            }
            let looped: bool = db.query_row(
                "WITH RECURSIVE up(id) AS (SELECT ?1 UNION SELECT d.blocked_by FROM deps d JOIN up ON d.task_id = up.id) SELECT EXISTS (SELECT 1 FROM up WHERE id = ?2)",
                [b.id, id],
                |r| r.get(0),
            )?;
            if looped {
                return err(format!("{} already waits on {}, so {} can't wait on it", fmt_id(b.id), fmt_id(id), fmt_id(id)));
            }
            want.push(b.id);
        }
    }
    db.execute("DELETE FROM deps WHERE task_id = ?1", [id])?;
    for b in want {
        db.execute("INSERT OR IGNORE INTO deps (task_id, blocked_by) VALUES (?1, ?2)", [id, b])?;
    }
    Ok(())
}

/// Replaces a task's acceptance criteria with `list` (one per line; "none" or "" for none). A criterion whose text is
/// already there keeps whether it was met. Returns whether anything changed.
fn set_criteria(db: &Connection, id: i64, list: &str, now: i64) -> Result<bool> {
    let want: Vec<&str> = if clears(list) { vec![] } else { list.lines().map(str::trim).filter(|l| !l.is_empty()).collect() };
    let have: Vec<(String, Option<i64>)> = db
        .prepare("SELECT text, done_at FROM criteria WHERE task_id = ?1 ORDER BY id")?
        .query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    if have.iter().map(|h| h.0.as_str()).eq(want.iter().copied()) {
        return Ok(false);
    }
    db.execute("DELETE FROM criteria WHERE task_id = ?1", [id])?;
    for w in want {
        let done = have.iter().find(|h| h.0 == w).and_then(|h| h.1);
        db.execute("INSERT INTO criteria (task_id, text, done_at, created_at) VALUES (?1, ?2, ?3, ?4)", params![id, w, done, now])?;
    }
    Ok(true)
}

/// Marks criteria met (or not): their numbers from 1, comma-separated, or "all". Returns whether anything changed.
fn check_criteria(db: &Connection, id: i64, which: &str, met: bool, now: i64) -> Result<bool> {
    let rows: Vec<(i64, Option<i64>)> = db
        .prepare("SELECT id, done_at FROM criteria WHERE task_id = ?1 ORDER BY id")?
        .query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    if rows.is_empty() {
        return err(format!("{} has no acceptance criteria to check; add them with criteria", fmt_id(id)));
    }
    let picked: Vec<usize> = if which.trim().eq_ignore_ascii_case("all") {
        (0..rows.len()).collect()
    } else {
        let mut v = vec![];
        for n in which.split(',').map(str::trim).filter(|n| !n.is_empty()) {
            match n.trim_start_matches('#').parse::<usize>() {
                Ok(i) if (1..=rows.len()).contains(&i) => v.push(i - 1),
                _ => return err(format!("\"{n}\" isn't one of {}'s criteria: give their numbers, 1 to {}, or all", fmt_id(id), rows.len())),
            }
        }
        v
    };
    let mut changed = false;
    for i in picked {
        if rows[i].1.is_some() != met {
            db.execute("UPDATE criteria SET done_at = ?2 WHERE id = ?1", params![rows[i].0, met.then_some(now)])?;
            changed = true;
        }
    }
    Ok(changed)
}

pub const RECUR: [&str; 4] = ["daily", "weekdays", "weekly", "monthly"];

/// "daily", "weekdays", "weekly", "monthly"; "none" or "" clears.
fn check_recur(r: &str) -> Result<Option<&'static str>> {
    match r.trim().to_lowercase().as_str() {
        r if clears(r) => Ok(None),
        r => RECUR.iter().find(|x| **x == r).copied().map(Some).ok_or_else(|| Error::invalid(format!("repeat must be one of {} or none; got \"{r}\"", RECUR.join(", ")))),
    }
}

pub const MAX_POINTS: i64 = 1000;

/// Story points: a whole number 0-1000 (so sprint totals can't overflow), or "none" / "" to clear.
fn parse_points(p: &str) -> Result<Option<i64>> {
    match p.trim() {
        p if clears(p) => Ok(None),
        p => p
            .parse::<i64>()
            .ok()
            .filter(|n| (0..=MAX_POINTS).contains(n))
            .map(Some)
            .ok_or_else(|| Error::invalid(format!("points must be a whole number from 0 to {MAX_POINTS}, got \"{p}\""))),
    }
}

/// "a, B ,c" → ["a", "b", "c"], deduplicated.
fn parse_tags(t: &str) -> Vec<String> {
    let mut tags: Vec<String> = t.split(',').map(|x| x.trim().trim_start_matches('#').to_lowercase()).filter(|x| !x.is_empty()).collect();
    tags.sort();
    tags.dedup();
    tags
}

/// Every tag on a task that isn't deleted, with how many tasks have it, most used first.
pub fn tags_in_use(db: &Connection) -> Result<Vec<(String, i64)>> {
    let mut q =
        db.prepare("SELECT g.tag, COUNT(*) FROM tags g JOIN tasks t ON t.id = g.task_id WHERE t.deleted_at IS NULL GROUP BY g.tag ORDER BY COUNT(*) DESC, g.tag")?;
    Ok(q.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?)
}

fn set_tags(db: &Connection, id: i64, tags: &[String]) -> Result<()> {
    db.execute("DELETE FROM tags WHERE task_id = ?1", [id])?;
    for t in tags {
        db.execute("INSERT INTO tags (task_id, tag) VALUES (?1, ?2)", params![id, t])?;
    }
    Ok(())
}

/// A sprint by id ("3", "#3"), "current" (the open sprint running now, in the project when one is given), or "none".
fn sprint_ref(db: &Connection, r: &str, project: Option<i64>, now: i64) -> Result<Option<i64>> {
    match r.trim() {
        r if clears(r) => Ok(None),
        "current" => current_sprint(db, project, now).map(Some),
        r => {
            let id = parse_id(r)?;
            db.query_row("SELECT id FROM sprints WHERE id = ?1", [id], |r| r.get(0))
                .optional()?
                .map(Some)
                .ok_or_else(|| Error::invalid(format!("no sprint {}", fmt_id(id))))
        }
    }
}

/// The open sprint running now. For a project: its own sprint, else the global one. With no project: the global
/// one, else the only one running; when several project sprints run and none is global, it asks for an id.
fn current_sprint(db: &Connection, project: Option<i64>, now: i64) -> Result<i64> {
    let running: Vec<(i64, Option<i64>, Option<String>)> = db
        .prepare(
            "SELECT s.id, s.project_id, p.slug FROM sprints s LEFT JOIN projects p ON p.id = s.project_id
         WHERE s.closed_at IS NULL AND s.starts_at <= ?1 AND s.ends_at > ?1 ORDER BY s.starts_at DESC, s.id DESC",
        )?
        .query_map([now], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let of = |p: Option<i64>| running.iter().find(|s| s.1 == p).map(|s| s.0);
    let found = match project {
        Some(p) => of(Some(p)).or_else(|| of(None)),
        None => of(None).or_else(|| (running.len() == 1).then(|| running[0].0)),
    };
    match found {
        Some(id) => Ok(id),
        None if project.is_none() && running.len() > 1 => {
            let list: Vec<String> = running.iter().map(|s| format!("{} ({})", fmt_id(s.0), s.2.as_deref().unwrap_or("all projects"))).collect();
            err(format!("several sprints are running: {}; give a sprint id or a project", list.join(", ")))
        }
        None => {
            // a sprint whose end has passed but that was never closed is the likely reason
            let over: Option<(i64, String, i64)> = db
                .query_row(
                    "SELECT id, name, ends_at FROM sprints WHERE closed_at IS NULL AND ends_at <= ?1 AND (?2 IS NULL OR project_id IS NULL OR project_id = ?2)
                     ORDER BY ends_at DESC, id DESC LIMIT 1",
                    params![now, project],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()?;
            match over {
                Some((id, name, ends)) => err(format!(
                    "no sprint is running now: sprint {} \"{name}\" ended {} but isn't closed; close it with `sprint close {id}`, then start the next with `sprint add`",
                    fmt_id(id),
                    fmt_day(ends - 1)
                )),
                None => err("no sprint is running now; start one with `sprint add`"),
            }
        }
    }
}

/// The parent for `child` (None while it's being created): a live task that isn't the child or one of its subtasks.
fn parent_ref(db: &Connection, r: &str, child: Option<i64>) -> Result<Option<i64>> {
    let parent = match r.trim() {
        r if clears(r) => return Ok(None),
        r => get_row(db, parse_id(r)?)?,
    };
    if parent.deleted_at.is_some() {
        return err(format!("{} is deleted, so it can't be a parent; restore it first", fmt_id(parent.id)));
    }
    if let Some(child) = child {
        // walk up from the new parent; meeting the child would close a loop (A → B → A)
        let looped: bool = db.query_row(
            "WITH RECURSIVE up(id) AS (SELECT ?1 UNION SELECT t.parent_id FROM tasks t JOIN up ON t.id = up.id WHERE t.parent_id IS NOT NULL)
             SELECT EXISTS (SELECT 1 FROM up WHERE id = ?2)",
            [parent.id, child],
            |r| r.get(0),
        )?;
        if looped {
            return err(if parent.id == child {
                "a task can't be its own parent".to_string()
            } else {
                format!("{} is a subtask of {}, so it can't be its parent", fmt_id(parent.id), fmt_id(child))
            });
        }
    }
    Ok(Some(parent.id))
}

/// When a repeating task is due next, after `from`: keeps the time of day, and never lands in the past. A monthly
/// repeat falls on `day` of the month (the 31st stays the 31st, or the month's last day when it is shorter). A
/// "weekdays" repeat lands on the configured workdays.
pub fn next_due(rule: &str, from: i64, now: i64, day: Option<u32>) -> i64 {
    next_due_in(rule, from, now, day, &crate::config::get().workdays)
}

/// next_due, with "weekdays" meaning the days in `workdays` (Monday first).
pub fn next_due_in(rule: &str, from: i64, now: i64, day: Option<u32>, workdays: &[bool; 7]) -> i64 {
    use chrono::{DateTime, Datelike, Duration as D, NaiveDate};
    let mut t = DateTime::from_timestamp_millis(from).unwrap_or_default().with_timezone(&chrono::Local).naive_local();
    let day = day.unwrap_or(t.day());
    loop {
        t = match rule {
            "daily" => t + D::days(1),
            "weekdays" => {
                let mut n = t + D::days(1);
                // at most a week ahead: the config always has at least one workday
                for _ in 0..7 {
                    if workdays[n.weekday().num_days_from_monday() as usize] {
                        break;
                    }
                    n += D::days(1);
                }
                n
            }
            "weekly" => t + D::days(7),
            _ => {
                let (y, m) = if t.month() == 12 { (t.year() + 1, 1) } else { (t.year(), t.month() + 1) };
                let date = (1..=day.clamp(1, 31)).rev().find_map(|d| NaiveDate::from_ymd_opt(y, m, d)).unwrap_or_default();
                date.and_time(t.time())
            }
        };
        let ms = crate::time::at_local(t);
        if ms > now {
            return ms;
        }
    }
}

/// One task by id, deleted ones included.
pub fn get_task(db: &Connection, id: i64) -> Result<Task> {
    get_row(db, id)
}

fn get_row(db: &Connection, id: i64) -> Result<Task> {
    tasks(db, &format!("{TASK_SELECT} WHERE t.id = ?"), vec![Sql::Integer(id)])?.pop().ok_or_else(|| Error::invalid(format!("no task {}", fmt_id(id))))
}

#[derive(Default)]
pub struct NewTask<'a> {
    pub title: &'a str,
    pub project: Option<&'a str>,
    pub due: Option<&'a str>,
    pub priority: Option<&'a str>,
    pub status: Option<&'a str>,
    /// why it's blocked; needed when status is blocked
    pub blocked_reason: Option<&'a str>,
    pub description: Option<&'a str>,
    /// a sprint id, "current" or "none"
    pub sprint: Option<&'a str>,
    pub points: Option<&'a str>,
    /// the parent task, for a subtask
    pub parent: Option<&'a str>,
    /// daily, weekdays, weekly or monthly
    pub recur: Option<&'a str>,
    /// comma-separated
    pub tags: Option<&'a str>,
    /// the tasks it waits for, comma-separated ids
    pub blocked_by: Option<&'a str>,
    /// acceptance criteria, one per line; the config's definition_of_done is added after them
    pub criteria: Option<&'a str>,
}

pub fn add_task(db: &Connection, t: &NewTask, now: i64) -> Result<Task> {
    let title = t.title.trim();
    if title.is_empty() {
        return err("a task needs a title");
    }
    let status = check_status(t.status.filter(|s| !s.is_empty()).unwrap_or("todo"))?;
    let reason = t.blocked_reason.map(str::trim).filter(|b| !b.is_empty());
    if status == "blocked" && reason.is_none() {
        return err("a blocked task needs a reason");
    }
    if status != "blocked" && reason.is_some() {
        return err(format!("a reason is only kept for a blocked task, and this one would be {status}; add it with status blocked, or leave the reason out"));
    }
    let priority = t.priority.filter(|p| !p.is_empty()).map(parse_priority).transpose()?.unwrap_or(2);
    let due = t.due.filter(|d| !clears(d)).map(|d| parse_when(d, now)).transpose()?;
    let points = t.points.map(parse_points).transpose()?.flatten();
    let recur = t.recur.map(check_recur).transpose()?.flatten();
    tx(db, || {
        let project = t.project.map(|p| task_project(db, p)).transpose()?.flatten();
        let parent = t.parent.map(|p| parent_ref(db, p, None)).transpose()?.flatten();
        let sprint = t.sprint.map(|s| sprint_ref(db, s, project, now)).transpose()?.flatten();
        db.execute(
            "INSERT INTO tasks (project_id, title, description, status, priority, due_at, created_at, updated_at, done_at, sprint_id, points, parent_id, recur,
                blocked_reason, recur_day)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
            params![
                project,
                title,
                t.description.unwrap_or(""),
                status,
                priority,
                due,
                now,
                (status == "done").then_some(now),
                sprint,
                points,
                parent,
                recur,
                reason,
                due.map(crate::time::day_of_month)
            ],
        )?;
        let id = db.last_insert_rowid();
        set_tags(db, id, &parse_tags(t.tags.unwrap_or("")))?;
        set_deps(db, id, t.blocked_by.unwrap_or(""))?;
        let mut criteria: Vec<&str> = t.criteria.unwrap_or("").lines().collect();
        criteria.extend(crate::config::get().definition_of_done.iter().map(String::as_str));
        set_criteria(db, id, &criteria.join("\n"), now)?;
        log_event(db, "task.add", Some(id), json!({ "title": title, "status": status, "sprint": sprint }), now)?;
        get_row(db, id)
    })
}

/// Finishing a repeating task makes its next copy: same details, parent and sprint, back in todo, due at the next turn
/// of its rule. If the task's sprint has closed, the copy goes in the current sprint, or none. Finishing it again after
/// it was reopened brings back the copy made the first time instead of making a second one, rebuilt from the task as
/// it is now (its rule, title, sprint and tags may have changed meanwhile) with a due date that is never in the past.
/// A task with no due date repeats from today at the configured end of day.
fn repeat(db: &Connection, t: &Task, now: i64) -> Result<i64> {
    let earlier: Option<(i64, Option<i64>)> =
        db.query_row("SELECT id, deleted_at FROM tasks WHERE repeat_of = ?1 ORDER BY id DESC LIMIT 1", [t.id], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
    let reuse = match earlier {
        Some((id, None)) => return Ok(id),
        Some((id, Some(_))) if withdrawn(db, id)? => Some(id),
        _ => None,
    };
    let (project, sprint_closed, day): (Option<i64>, bool, Option<u32>) = db.query_row(
        "SELECT t.project_id, COALESCE(s.closed_at IS NOT NULL, 0), t.recur_day FROM tasks t LEFT JOIN sprints s ON s.id = t.sprint_id WHERE t.id = ?1",
        [t.id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    let sprint = if sprint_closed { current_sprint(db, project, now).ok() } else { t.sprint_id };
    let from = t.due_at.unwrap_or_else(|| crate::time::at_time_on(now, crate::config::get().end_of_day));
    let day = day.unwrap_or_else(|| crate::time::day_of_month(from));
    let due = next_due(t.recur.as_deref().unwrap_or("daily"), from, now, Some(day));
    let id = match reuse {
        Some(id) => {
            db.execute(
                "UPDATE tasks SET (project_id, title, description, status, priority, due_at, updated_at, points, recur, sprint_id, recur_day, parent_id,
                     blocked_reason, done_at, deleted_at) =
                 (SELECT project_id, title, description, 'todo', priority, ?2, ?3, points, recur, ?4, ?5,
                     (SELECT p.id FROM tasks p WHERE p.id = t.parent_id AND p.deleted_at IS NULL), NULL, NULL, NULL
                  FROM tasks t WHERE t.id = ?1)
                 WHERE id = ?6",
                params![t.id, due, now, sprint, day, id],
            )?;
            log_event(db, "task.restore", Some(id), json!({ "fields": ["deleted_at", "due_at"], "auto": format!("{} finished again", fmt_id(t.id)) }), now)?;
            id
        }
        None => {
            db.execute(
                "INSERT INTO tasks (project_id, title, description, status, priority, due_at, created_at, updated_at, points, recur, sprint_id, repeat_of, recur_day, parent_id)
                 SELECT project_id, title, description, 'todo', priority, ?2, ?3, ?3, points, recur, ?4, id, ?5,
                     (SELECT p.id FROM tasks p WHERE p.id = t.parent_id AND p.deleted_at IS NULL)
                 FROM tasks t WHERE id = ?1",
                params![t.id, due, now, sprint, day],
            )?;
            let id = db.last_insert_rowid();
            log_event(db, "task.add", Some(id), json!({ "title": t.title, "status": "todo", "repeats": fmt_id(t.id), "sprint": sprint }), now)?;
            id
        }
    };
    set_tags(db, id, &t.tags)?;
    let criteria: Vec<&str> = t.criteria.iter().map(|c| c.0.as_str()).collect();
    db.execute("DELETE FROM criteria WHERE task_id = ?1", [id])?;
    set_criteria(db, id, &criteria.join("\n"), now)?;
    Ok(id)
}

/// The copy's last event is the delete made when its task was reopened, so nobody chose to delete it.
fn withdrawn(db: &Connection, copy: i64) -> Result<bool> {
    Ok(db
        .query_row("SELECT type = 'task.delete' AND json_extract(payload, '$.auto') IS NOT NULL FROM events WHERE task_id = ?1 ORDER BY id DESC LIMIT 1", [copy], |r| {
            r.get(0)
        })
        .optional()?
        .unwrap_or(false))
}

/// Reopening a finished repeating task takes back the copy finishing it made, while nobody has touched that copy,
/// so an undo leaves one open task, not two. The copy is soft-deleted, and finishing the task again restores it.
fn withdraw_copies(db: &Connection, id: i64, now: i64) -> Result<()> {
    let copies: Vec<i64> = db
        .prepare(
            "SELECT c.id FROM tasks c WHERE c.repeat_of = ?1 AND c.deleted_at IS NULL AND c.status = 'todo'
             AND NOT EXISTS (SELECT 1 FROM events e WHERE e.task_id = c.id AND e.type != 'task.add' AND json_extract(e.payload, '$.auto') IS NULL)",
        )?
        .query_map([id], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    for c in copies {
        db.execute("UPDATE tasks SET deleted_at = ?2, updated_at = ?2 WHERE id = ?1", params![c, now])?;
        log_event(db, "task.delete", Some(c), json!({ "fields": ["deleted_at"], "auto": format!("{} reopened", fmt_id(id)) }), now)?;
    }
    Ok(())
}

/// A change to a task. "none" or "" clears project, due, sprint, points, parent and repeats (`clears`).
#[derive(Default)]
pub struct Patch<'a> {
    pub status: Option<&'a str>,
    pub title: Option<&'a str>,
    pub description: Option<&'a str>,
    pub priority: Option<&'a str>,
    pub due: Option<&'a str>,
    pub project: Option<&'a str>,
    pub blocked_reason: Option<&'a str>,
    pub delete: bool,
    pub restore: bool,
    /// a sprint id, "current", or "none" to take it out
    pub sprint: Option<&'a str>,
    pub points: Option<&'a str>,
    pub parent: Option<&'a str>,
    pub recur: Option<&'a str>,
    /// replaces the tags; "" clears them
    pub tags: Option<&'a str>,
    /// replaces the tasks it waits for (comma-separated ids); "none" or "" clears them
    pub blocked_by: Option<&'a str>,
    /// replaces the acceptance criteria (one per line), keeping which were met; "none" or "" clears them
    pub criteria: Option<&'a str>,
    /// criteria to mark met, or not met: numbers from 1, comma-separated, or "all"
    pub check: Option<&'a str>,
    pub uncheck: Option<&'a str>,
}

pub fn update_task(db: &Connection, r: &str, p: &Patch, now: i64) -> Result<Task> {
    let id = parse_id(r)?;
    let given = |o: Option<&str>| o.is_some_and(|s| !s.is_empty());
    tx(db, || {
        let cur = get_row(db, id)?;
        if cur.deleted_at.is_some() && !p.restore {
            return err(format!("{} is deleted; restore it first", fmt_id(id)));
        }
        if p.status == Some("blocked") && !given(p.blocked_reason) && !given(cur.blocked_reason.as_deref()) {
            return err("blocking a task needs a reason");
        }
        // a reason belongs to a blocked task only, so one given for any other status would be kept for nothing
        let to = p.status.map(str::trim).unwrap_or(&cur.status);
        if given(p.blocked_reason.map(str::trim)) && to != "blocked" {
            return err(format!(
                "a reason is only kept for a blocked task, and {} would be {to}; move it to blocked with the reason, or leave the reason out",
                fmt_id(id)
            ));
        }
        let mut set: Vec<(&str, Sql)> = vec![];
        let mut put = |k: &'static str, v: Sql| match set.iter().position(|(x, _)| *x == k) {
            Some(i) => set[i].1 = v,
            None => set.push((k, v)),
        };
        let mut changes = Map::new();

        if let Some(t) = p.title.map(str::trim).filter(|t| !t.is_empty()) {
            put("title", Sql::Text(t.into()));
        }
        if let Some(d) = p.description {
            put("description", Sql::Text(d.into()));
        }
        if let Some(pr) = p.priority.filter(|x| !x.is_empty()) {
            put("priority", Sql::Integer(parse_priority(pr)?));
        }
        let new_due = match p.due {
            Some(d) => Some(if clears(d) { None } else { Some(parse_when(d, now)?) }),
            None => None,
        };
        if let Some(due) = new_due.filter(|d| *d != cur.due_at) {
            put("due_at", due.map_or(Sql::Null, Sql::Integer));
        }
        // The day a monthly repeat keeps is taken from the due date when the repeat is set, or when a task that doesn't
        // repeat yet gets a due date. Moving one copy's due date (and moving it back, as an undo does) keeps the day,
        // so a repeat on the 31st that lands on Feb 28 still comes back on Mar 31.
        let day_of = |d: Option<i64>| d.map_or(Sql::Null, |d| Sql::Integer(crate::time::day_of_month(d).into()));
        let recur_day: Option<i64> = db.query_row("SELECT recur_day FROM tasks WHERE id = ?1", [id], |r| r.get(0))?;
        if p.recur.is_some_and(|r| !r.trim().is_empty()) {
            put("recur_day", day_of(new_due.unwrap_or(cur.due_at)));
        } else if let Some(due) = new_due.filter(|d| *d != cur.due_at)
            && (cur.recur.is_none() || recur_day.is_none())
        {
            put("recur_day", day_of(due));
        }
        if let Some(pj) = p.project {
            put("project_id", task_project(db, pj)?.map_or(Sql::Null, Sql::Integer));
        }
        if let Some(b) = p.blocked_reason.map(str::trim).filter(|b| !b.is_empty()) {
            put("blocked_reason", Sql::Text(b.into()));
        }
        if let Some(s) = p.sprint {
            let project = db.query_row("SELECT project_id FROM tasks WHERE id = ?1", [id], |r| r.get::<_, Option<i64>>(0))?;
            put("sprint_id", sprint_ref(db, s, project, now)?.map_or(Sql::Null, Sql::Integer));
        }
        if let Some(pts) = p.points {
            put("points", parse_points(pts)?.map_or(Sql::Null, Sql::Integer));
        }
        if let Some(pa) = p.parent {
            // keeping the parent it has is always fine, so an undo can put it back even if that parent was deleted since
            let same = cur.parent_id.is_some() && parse_id(pa).ok() == cur.parent_id;
            let parent = if same { cur.parent_id } else { parent_ref(db, pa, Some(id))? };
            put("parent_id", parent.map_or(Sql::Null, Sql::Integer));
        }
        if let Some(r) = p.recur {
            put("recur", check_recur(r)?.map_or(Sql::Null, |r| Sql::Text(r.into())));
        }
        if let Some(s) = p.status {
            let s = check_status(s)?;
            if s != cur.status {
                put("status", Sql::Text(s.into()));
                changes.insert("from".into(), cur.status.clone().into());
                changes.insert("to".into(), s.into());
                put("done_at", if s == "done" { Sql::Integer(now) } else { Sql::Null });
                if s != "blocked" {
                    put("blocked_reason", Sql::Null);
                }
            }
        }
        if p.delete {
            put("deleted_at", Sql::Integer(now));
        }
        if p.restore {
            put("deleted_at", Sql::Null);
        }
        let tags = p.tags.map(parse_tags).filter(|t| *t != cur.tags);
        let deps = match p.blocked_by {
            Some(b) => {
                set_deps(db, id, b)?;
                let now_by: Vec<i64> =
                    db.prepare("SELECT blocked_by FROM deps WHERE task_id = ?1 ORDER BY blocked_by")?.query_map([id], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
                now_by != cur.blocked_by
            }
            None => false,
        };
        let mut crit = false;
        if let Some(c) = p.criteria {
            crit |= set_criteria(db, id, c, now)?;
        }
        if let Some(c) = p.check.filter(|c| !c.trim().is_empty()) {
            crit |= check_criteria(db, id, c, true, now)?;
        }
        if let Some(c) = p.uncheck.filter(|c| !c.trim().is_empty()) {
            crit |= check_criteria(db, id, c, false, now)?;
        }
        if changes.get("to").is_some_and(|t| t == "done") {
            let open: Vec<(i64, String)> = db
                .prepare("SELECT ROW_NUMBER() OVER (ORDER BY id), text, done_at FROM criteria WHERE task_id = ?1 ORDER BY id")?
                .query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, Option<i64>>(2)?)))?
                .filter_map(|r| r.map(|(n, t, d)| d.is_none().then_some((n, t))).transpose())
                .collect::<rusqlite::Result<_>>()?;
            if !open.is_empty() {
                let list: Vec<String> = open.iter().map(|(n, t)| format!("{n}. {t}")).collect();
                return err(format!(
                    "{} can't be done yet: {} of its acceptance criteria {} met ({}); check them when they are (check), or change the criteria",
                    fmt_id(id),
                    open.len(),
                    if open.len() == 1 { "isn't" } else { "aren't" },
                    list.join("; ")
                ));
            }
        }
        if set.is_empty() && tags.is_none() && !deps && !crit {
            return Ok(cur);
        }

        let mut fields: Vec<&str> = set.iter().map(|(k, _)| *k).collect();
        if !set.is_empty() {
            let cols: Vec<String> = set.iter().map(|(k, _)| format!("{k} = ?")).collect();
            let mut args: Vec<Sql> = set.iter().map(|(_, v)| v.clone()).collect();
            args.extend([Sql::Integer(now), Sql::Integer(id)]);
            db.execute(&format!("UPDATE tasks SET {}, updated_at = ? WHERE id = ?", cols.join(", ")), params_from_iter(args))?;
        }
        if let Some(tags) = &tags {
            set_tags(db, id, tags)?;
            fields.push("tags");
        }
        if deps {
            fields.push("blocked_by");
        }
        if crit {
            fields.push("criteria");
        }

        let moved = changes.contains_key("to");
        let finished = changes.get("to").is_some_and(|t| t == "done");
        if finished || p.delete {
            // time stops when the work does
            stop_timer_on(db, id, now)?;
        }
        changes.insert("fields".into(), fields.clone().into());
        // the sprint a task joins (or null when it leaves), so a burndown can draw scope from the day it was added
        let joined = fields.contains(&"sprint_id").then(|| set.iter().find(|(k, _)| *k == "sprint_id").map(|(_, v)| v.clone()));
        let joined = joined.flatten().map(|v| match v {
            Sql::Integer(i) => json!(i),
            _ => Value::Null,
        });
        if let Some(j) = &joined {
            changes.insert("sprint".into(), j.clone());
        }
        // a status change always gets its own event, even alongside a delete or restore, so cycle time and "moved" see it
        if moved {
            log_event(db, "task.status", Some(id), Value::Object(changes), now)?;
        }
        if p.delete || p.restore || !moved {
            let kind = if p.delete {
                "task.delete"
            } else if p.restore {
                "task.restore"
            } else {
                "task.update"
            };
            let mut payload = json!({ "fields": fields });
            if let Some(j) = joined {
                payload["sprint"] = j;
            }
            log_event(db, kind, Some(id), payload, now)?;
        }
        if cur.status == "done" && moved {
            withdraw_copies(db, id, now)?;
        }
        let mut t = get_row(db, id)?;
        if finished && t.recur.is_some() {
            t.next = Some(repeat(db, &t, now)?);
        }
        Ok(t)
    })
}

/// status: a status name, "open" (default: everything not done), "all", or "deleted" (only soft-deleted tasks, which
/// otherwise never show). done_since hides tasks done before that time. offset skips that many matches.
#[derive(Default)]
pub struct Filter<'a> {
    pub status: Option<&'a str>,
    pub project: Option<&'a str>,
    pub query: Option<&'a str>,
    pub due_before: Option<&'a str>,
    pub done_since: Option<i64>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
    /// a sprint id, "current", or "none" for tasks in no sprint
    pub sprint: Option<&'a str>,
    pub tag: Option<&'a str>,
    /// subtasks of this task
    pub parent: Option<&'a str>,
}

/// The page size Claude gets when it doesn't ask, and the most it can ask for.
pub const PAGE: i64 = 50;
pub const MAX_PAGE: i64 = 500;

/// A page size and offset as given ("20", 20 or none): a size 1-500, defaulting to `default`, and an offset from 0.
pub fn paging(limit: Option<&str>, offset: Option<&str>, default: i64) -> Result<(i64, i64)> {
    let num = |v: Option<&str>, what: &str, lo: i64, hi: i64, dflt: i64| match v.map(str::trim).filter(|v| !v.is_empty()) {
        None => Ok(dflt),
        Some(v) => {
            v.parse::<i64>().ok().filter(|n| (lo..=hi).contains(n)).ok_or_else(|| Error::invalid(format!("{what} must be a whole number from {lo} to {hi}, got \"{v}\"")))
        }
    };
    Ok((num(limit, "limit", 1, MAX_PAGE, default)?, num(offset, "offset", 0, i64::from(i32::MAX), 0)?))
}

/// One page of a longer list: what's on it, how many match in all, and where it starts.
pub struct Page<T> {
    pub items: Vec<T>,
    pub total: i64,
    pub offset: i64,
}

impl<T> Page<T> {
    /// `{ <name>: [...], total, offset, has_more }`, so a cut-off list says so.
    pub fn view(&self, name: &str, item: impl Fn(&T) -> Value) -> Value {
        let mut v = Map::new();
        v.insert(name.into(), self.items.iter().map(item).collect());
        v.insert("total".into(), self.total.into());
        v.insert("offset".into(), self.offset.into());
        v.insert("has_more".into(), (self.offset + (self.items.len() as i64) < self.total).into());
        Value::Object(v)
    }
}

fn task_where(db: &Connection, f: &Filter, now: i64) -> Result<(String, Vec<Sql>)> {
    let status = f.status.map(str::trim).filter(|s| !s.is_empty()).unwrap_or("open");
    let mut wh = vec![if status == "deleted" { "t.deleted_at IS NOT NULL" } else { "t.deleted_at IS NULL" }];
    let mut args = vec![];
    match status {
        "open" => wh.push("t.status != 'done'"),
        "all" | "deleted" => {}
        s => {
            wh.push("t.status = ?");
            args.push(Sql::Text(
                check_status(s).map_err(|_| Error::invalid(format!("status must be one of {}, open, all or deleted; got \"{s}\"", STATUSES.join(", "))))?.into(),
            ));
        }
    }
    if let Some(id) = project_id(db, f.project)? {
        wh.push("t.project_id = ?");
        args.push(Sql::Integer(id));
    }
    if let Some(q) = f.query.filter(|q| !q.trim().is_empty()) {
        if let Ok(id) = parse_id(q) {
            wh.push("t.id = ?");
            args.push(Sql::Integer(id));
        } else {
            // shortcut: LIKE scan, move to FTS5 if tasks pass ~5k rows. % and _ in the words are meant literally.
            let like = format!("%{}%", q.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"));
            wh.push(r"(t.title LIKE ? ESCAPE '\' OR t.description LIKE ? ESCAPE '\')");
            args.extend([Sql::Text(like.clone()), Sql::Text(like)]);
        }
    }
    if let Some(d) = f.due_before {
        wh.push("t.due_at IS NOT NULL AND t.due_at < ?");
        args.push(Sql::Integer(parse_when(d, now)?));
    }
    if let Some(t) = f.done_since {
        wh.push("(t.done_at IS NULL OR t.done_at >= ?)");
        args.push(Sql::Integer(t));
    }
    if let Some(s) = f.sprint.filter(|s| !s.is_empty()) {
        match sprint_ref(db, s, project_id(db, f.project)?, now)? {
            Some(id) => {
                wh.push("t.sprint_id = ?");
                args.push(Sql::Integer(id));
            }
            None => wh.push("t.sprint_id IS NULL"),
        }
    }
    if let Some(tag) = f.tag.map(parse_tags).and_then(|t| t.into_iter().next()) {
        wh.push("EXISTS (SELECT 1 FROM tags g WHERE g.task_id = t.id AND g.tag = ?)");
        args.push(Sql::Text(tag));
    }
    if let Some(p) = f.parent.filter(|p| !p.is_empty()) {
        wh.push("t.parent_id = ?");
        args.push(Sql::Integer(parse_id(p)?));
    }
    Ok((wh.join(" AND "), args))
}

/// Tasks matching the filter, most urgent first (the trash: most recently deleted first). At most `limit` (200 when
/// not given; -1 for every one), after skipping `offset`.
pub fn list_tasks(db: &Connection, f: &Filter, now: i64) -> Result<Vec<Task>> {
    let (wh, mut args) = task_where(db, f, now)?;
    let order = if f.status.map(str::trim) == Some("deleted") {
        "t.deleted_at DESC, t.id DESC"
    } else {
        "CASE t.status WHEN 'doing' THEN 0 WHEN 'blocked' THEN 1 WHEN 'review' THEN 2 WHEN 'todo' THEN 3 WHEN 'inbox' THEN 4 WHEN 'backlog' THEN 5 ELSE 6 END,
                  t.priority, t.due_at IS NULL, t.due_at, t.id"
    };
    args.extend([Sql::Integer(f.limit.unwrap_or(200)), Sql::Integer(f.offset.unwrap_or(0))]);
    tasks(db, &format!("{TASK_SELECT} WHERE {wh} ORDER BY {order} LIMIT ? OFFSET ?"), args)
}

/// One page of `list_tasks`, with the number of tasks that match in all.
pub fn list_page(db: &Connection, f: &Filter, now: i64) -> Result<Page<Task>> {
    let (wh, args) = task_where(db, f, now)?;
    let total = db.query_row(&format!("SELECT COUNT(*) FROM tasks t WHERE {wh}"), params_from_iter(args), |r| r.get(0))?;
    Ok(Page { items: list_tasks(db, f, now)?, total, offset: f.offset.unwrap_or(0) })
}

/// How urgent an open task is, and why: Taskwarrior's idea, in huddle's terms. Priority (urgent 6, high 3.9, normal
/// 1.8), a due date (12 when overdue or due today, falling to 2.4 two weeks out), work already started (4), tasks
/// waiting on it (8), the running sprint (3), backlog (-2) and age (up to 2 over a year).
fn urgency(t: &Task, blocks: i64, in_sprint: bool, created: i64, now: i64) -> (f64, Vec<String>) {
    let mut why = vec![];
    let mut score = [6.0, 3.9, 1.8, 0.0][t.priority.clamp(0, 3) as usize];
    if t.priority < 2 {
        why.push(priority_name(t.priority).to_string());
    }
    if let Some(due) = t.due_at {
        let days = (due - now) as f64 / DAY as f64;
        score += 12.0 * (0.2 + 0.8 * ((14.0 - days) / 14.0)).clamp(0.2, 1.0);
        why.push(if due < start_of_day(now) {
            format!("overdue since {}", fmt_day(due))
        } else if due < next_day(now) {
            "due today".into()
        } else {
            format!("due {}", fmt_day(due))
        });
    }
    match t.status.as_str() {
        "doing" => {
            score += 4.0;
            why.push("already started".into());
        }
        "backlog" => score -= 2.0,
        _ => {}
    }
    if blocks > 0 {
        score += 8.0;
        why.push(format!("{blocks} {} waiting on it", if blocks == 1 { "task is" } else { "tasks are" }));
    }
    if in_sprint {
        score += 3.0;
        why.push(format!("in the running sprint{}", t.sprint.as_deref().map(|s| format!(" \"{s}\"")).unwrap_or_default()));
    }
    score += 2.0 * ((now - created) as f64 / (365.0 * DAY as f64)).clamp(0.0, 1.0);
    ((score * 10.0).round() / 10.0, why)
}

/// The task to work on next, and the next few after it: open work (doing, todo, backlog) that nothing holds up, most
/// urgent first. A task waiting on another that isn't done, or with subtasks still open, isn't ready; blocked and
/// review are waiting on someone else. Only `project` or `sprint` when given.
pub fn next_task(db: &Connection, project: Option<&str>, sprint: Option<&str>, limit: i64, now: i64) -> Result<Value> {
    let f = Filter { project, sprint, status: Some("open"), limit: Some(-1), ..Default::default() };
    let open = list_tasks(db, &f, now)?;
    let running: Vec<i64> = db
        .prepare("SELECT id FROM sprints WHERE closed_at IS NULL AND starts_at <= ?1 AND ends_at > ?1")?
        .query_map([now], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let mut waiting = vec![];
    let mut ready = vec![];
    for t in open.into_iter().filter(|t| ["doing", "todo", "backlog"].contains(&t.status.as_str())) {
        if !t.waiting_on.is_empty() {
            waiting.push(json!({ "id": fmt_id(t.id), "title": t.title, "waiting_on": ids(&t.waiting_on) }));
            continue;
        }
        if t.subtasks.0 < t.subtasks.1 {
            continue; // its subtasks are the work
        }
        let (blocks, created): (i64, i64) = db.query_row(
            "SELECT (SELECT COUNT(*) FROM deps d JOIN tasks w ON w.id = d.task_id WHERE d.blocked_by = ?1 AND w.status != 'done' AND w.deleted_at IS NULL),
                    created_at FROM tasks WHERE id = ?1",
            [t.id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let (score, why) = urgency(&t, blocks, t.sprint_id.is_some_and(|s| running.contains(&s)), created, now);
        ready.push((score, t, why));
    }
    ready.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.id.cmp(&b.1.id)));
    let pick = |(score, t, why): &(f64, Task, Vec<String>)| {
        let mut v = t.brief();
        v["urgency"] = json!(score);
        v["why"] = json!(why);
        v
    };
    let mut it = ready.iter();
    Ok(json!({
        "next": it.next().map(pick),
        "then": it.take(limit.clamp(0, 20) as usize).map(pick).collect::<Vec<_>>(),
        "ready": ready.len(),
        "waiting": waiting,
    }))
}

pub fn add_note(db: &Connection, content: &str, kind: Option<&str>, task: Option<&str>, project: Option<&str>, now: i64) -> Result<Value> {
    let content = content.trim();
    if content.is_empty() {
        return err("a note needs content");
    }
    let kind = kind.filter(|k| !k.is_empty()).unwrap_or("note");
    if !NOTE_KINDS.contains(&kind) {
        return err(format!("note kind must be one of {}", NOTE_KINDS.join(", ")));
    }
    tx(db, || {
        let task = task.filter(|t| !t.is_empty()).map(parse_id).transpose()?;
        if let Some(id) = task {
            get_row(db, id)?;
        }
        db.execute(
            "INSERT INTO notes (project_id, task_id, kind, content, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![project_id(db, project)?, task, kind, content, now],
        )?;
        let id = db.last_insert_rowid();
        log_event(db, "note.add", task, json!({ "kind": kind }), now)?;
        Ok(json!({ "id": id, "kind": kind, "saved": fmt_when(now), "saved_iso": iso_local(now) }))
    })
}

// ---------- reminders ----------

/// A reminder at a time, alone or on a task. Claude Code shows it at the next session start once it's due.
pub fn add_reminder(db: &Connection, text: &str, when: &str, task: Option<&str>, now: i64) -> Result<Value> {
    let text = text.trim();
    if text.is_empty() || text.contains('\n') {
        return err("a reminder is one line of text");
    }
    let due = parse_when(when, now)?;
    tx(db, || {
        let task = task.filter(|t| !t.trim().is_empty()).map(parse_id).transpose()?;
        if let Some(id) = task {
            get_row(db, id)?;
        }
        db.execute("INSERT INTO reminders (text, due_at, task_id) VALUES (?1, ?2, ?3)", params![text, due, task])?;
        let id = db.last_insert_rowid();
        log_event(db, "reminder.add", task, json!({ "reminder": id }), now)?;
        reminder(db, id)
    })
}

fn reminder(db: &Connection, id: i64) -> Result<Value> {
    Ok(db.query_row("SELECT id, text, due_at, task_id, status FROM reminders WHERE id = ?1", [id], |r| {
        let due: i64 = r.get(2)?;
        Ok(json!({ "id": r.get::<_, i64>(0)?, "text": r.get::<_, String>(1)?, "due": fmt_when(due), "due_iso": iso_local(due),
            "task": r.get::<_, Option<i64>>(3)?.map(fmt_id), "status": r.get::<_, String>(4)? }))
    })?)
}

/// Reminders not dismissed, soonest first: pending ones, and those already shown (fired); with `all`, dismissed too.
pub fn list_reminders(db: &Connection, all: bool) -> Result<Vec<Value>> {
    let ids: Vec<i64> = db
        .prepare(&format!("SELECT id FROM reminders {} ORDER BY due_at, id", if all { "" } else { "WHERE status != 'dismissed'" }))?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    ids.into_iter().map(|id| reminder(db, id)).collect()
}

pub fn dismiss_reminder(db: &Connection, id: i64, now: i64) -> Result<Value> {
    tx(db, || {
        if db.execute("UPDATE reminders SET status = 'dismissed' WHERE id = ?1", [id])? == 0 {
            return err(format!("there's no reminder {id}"));
        }
        log_event(db, "reminder.dismiss", None, json!({ "reminder": id }), now)?;
        reminder(db, id)
    })
}

/// Pending reminders now due, marked as shown (fired) so each comes up once.
pub fn fire_reminders(db: &Connection, now: i64) -> Result<Vec<Value>> {
    tx(db, || {
        let ids: Vec<i64> = db
            .prepare("SELECT id FROM reminders WHERE status = 'pending' AND due_at <= ?1 ORDER BY due_at, id")?
            .query_map([now], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        for id in &ids {
            db.execute("UPDATE reminders SET status = 'fired', fired_at = ?2 WHERE id = ?1", params![id, now])?;
        }
        ids.into_iter().map(|id| reminder(db, id)).collect()
    })
}

#[derive(Clone, Debug)]
pub struct Note {
    pub id: i64,
    pub kind: String,
    pub content: String,
    pub task: Option<i64>,
    pub project: Option<String>,
    pub at: i64,
}

impl Note {
    pub fn view(&self) -> Value {
        let mut v = Map::new();
        v.insert("id".into(), self.id.into());
        v.insert("kind".into(), self.kind.clone().into());
        v.insert("content".into(), self.content.clone().into());
        if let Some(t) = self.task {
            v.insert("task".into(), fmt_id(t).into());
        }
        if let Some(p) = &self.project {
            v.insert("project".into(), p.clone().into());
        }
        v.insert("written".into(), fmt_when(self.at).into());
        v.insert("written_iso".into(), iso_local(self.at).into());
        Value::Object(v)
    }
}

/// Which notes to list: on one task, in one project, of one kind; newest first.
#[derive(Default)]
pub struct NoteFilter<'a> {
    pub task: Option<&'a str>,
    pub project: Option<&'a str>,
    pub kind: Option<&'a str>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

/// Notes, decisions and reports, newest first, with how many match in all.
pub fn list_notes(db: &Connection, f: &NoteFilter) -> Result<Page<Note>> {
    let mut wh = vec!["1"];
    let mut args = vec![];
    if let Some(t) = f.task.filter(|t| !t.trim().is_empty()) {
        wh.push("n.task_id = ?");
        args.push(Sql::Integer(parse_id(t)?));
    }
    if let Some(id) = project_id(db, f.project)? {
        wh.push("n.project_id = ?");
        args.push(Sql::Integer(id));
    }
    if let Some(k) = f.kind.map(str::trim).filter(|k| !k.is_empty()) {
        if !NOTE_KINDS.contains(&k) {
            return err(format!("note kind must be one of {}; got \"{k}\"", NOTE_KINDS.join(", ")));
        }
        wh.push("n.kind = ?");
        args.push(Sql::Text(k.into()));
    }
    let wh = wh.join(" AND ");
    let total = db.query_row(&format!("SELECT COUNT(*) FROM notes n WHERE {wh}"), params_from_iter(args.clone()), |r| r.get(0))?;
    let offset = f.offset.unwrap_or(0);
    args.extend([Sql::Integer(f.limit.unwrap_or(PAGE)), Sql::Integer(offset)]);
    let items = db
        .prepare(&format!(
            "SELECT n.id, n.kind, n.content, n.task_id, p.slug, n.created_at FROM notes n LEFT JOIN projects p ON p.id = n.project_id
             WHERE {wh} ORDER BY n.created_at DESC, n.id DESC LIMIT ? OFFSET ?"
        ))?
        .query_map(params_from_iter(args), |r| Ok(Note { id: r.get(0)?, kind: r.get(1)?, content: r.get(2)?, task: r.get(3)?, project: r.get(4)?, at: r.get(5)? }))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(Page { items, total, offset })
}

/// A whole task, deleted or not: the task, its subtasks, its notes, its time entries and its latest changes.
pub fn task_detail(db: &Connection, r: &str, now: i64) -> Result<Value> {
    let t = get_row(db, parse_id(r)?)?;
    let id = t.id.to_string();
    let subtasks = list_tasks(db, &Filter { parent: Some(&id), status: Some("all"), limit: Some(-1), ..Default::default() }, now)?;
    let notes = list_notes(db, &NoteFilter { task: Some(&id), limit: Some(MAX_PAGE), ..Default::default() })?;
    let entries: Vec<(i64, i64, Option<i64>)> = db
        .prepare("SELECT id, started_at, ended_at FROM time_entries WHERE task_id = ?1 ORDER BY started_at DESC LIMIT 50")?
        .query_map([t.id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let at = |ms: i64| (fmt_when(ms), iso_local(ms));
    Ok(json!({
        "task": t.view(),
        "subtasks": subtasks.iter().map(Task::brief).collect::<Value>(),
        "notes": notes.items.iter().map(Note::view).collect::<Value>(),
        "time_entries": entries.iter().map(|&(entry, start, end)| {
            let mut e = json!({ "entry": entry, "started": at(start).0, "started_iso": at(start).1, "time": fmt_minutes(end.unwrap_or(now).max(start) - start) });
            match end {
                Some(end) => { e["ended"] = at(end).0.into(); e["ended_iso"] = at(end).1.into(); }
                None => e["running"] = true.into(),
            }
            e
        }).collect::<Value>(),
        "history": task_history(db, t.id, 20)?.into_iter().map(|(when, kind, payload)| {
            let mut e = json!({ "at": at(when).0, "at_iso": at(when).1, "type": kind });
            if let (Some(e), Value::Object(p)) = (e.as_object_mut(), payload) {
                for (k, v) in p {
                    e.entry(k).or_insert(v);
                }
            }
            e
        }).collect::<Value>(),
    }))
}

// ---------- sprints ----------

pub fn add_sprint(db: &Connection, name: &str, project: Option<&str>, start: Option<&str>, end: Option<&str>, goal: Option<&str>, now: i64) -> Result<Value> {
    let name = name.trim();
    if name.is_empty() {
        return err("a sprint needs a name");
    }
    // a sprint starts at the beginning of its first day and ends at the end of its last; "+14d" is its length, so 14 days
    let starts = start.filter(|s| !s.is_empty()).map(|s| parse_when(s, now)).transpose()?.map_or(start_of_day(now), start_of_day);
    let ends = match end.filter(|e| !e.is_empty()) {
        Some(e) if crate::time::is_relative(e) => start_of_day(parse_when(e, starts)?),
        Some(e) => next_day(parse_when(e, starts)?),
        None => add_days(starts, 14),
    };
    if ends <= starts {
        return err("a sprint has to end after it starts");
    }
    tx(db, || {
        db.execute(
            "INSERT INTO sprints (project_id, name, goal, starts_at, ends_at, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![project_id(db, project)?, name, goal.unwrap_or(""), starts, ends, now],
        )?;
        let id = db.last_insert_rowid();
        log_event(db, "sprint.add", None, json!({ "sprint": id, "name": name }), now)?;
        sprint_detail(db, &id.to_string(), now)
    })
}

/// Progress for one sprint: tasks and points done, days left, and a burndown (remaining work at the end of each day so far).
pub fn sprint_detail(db: &Connection, r: &str, now: i64) -> Result<Value> {
    let id = sprint_ref(db, r, None, now)?.ok_or_else(|| Error::invalid("which sprint? give its id or \"current\""))?;
    let (name, goal, starts, ends, closed, project): (String, String, i64, i64, Option<i64>, Option<String>) = db.query_row(
        "SELECT s.name, s.goal, s.starts_at, s.ends_at, s.closed_at, p.slug FROM sprints s LEFT JOIN projects p ON p.id = s.project_id WHERE s.id = ?1",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
    )?;
    let work = tasks(db, &format!("{TASK_SELECT} WHERE t.deleted_at IS NULL AND t.sprint_id = ?"), vec![Sql::Integer(id)])?;
    // (weight, done at, joined at): a task joins when an event last put it in this sprint, else when it was made
    let rows: Vec<(i64, Option<i64>, i64)> = db
        .prepare(
            "SELECT COALESCE(t.points, 1), t.done_at, COALESCE((SELECT MAX(e.created_at) FROM events e WHERE e.task_id = t.id
                 AND e.type IN ('task.add', 'task.update', 'task.status', 'task.restore') AND json_extract(e.payload, '$.sprint') = ?1), t.created_at)
             FROM tasks t WHERE t.deleted_at IS NULL AND t.sprint_id = ?1",
        )?
        .query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let uses_points = work.iter().any(|t| t.points.is_some());
    let weight = |w: i64| if uses_points { w } else { 1 };
    let scope: i64 = rows.iter().map(|r| weight(r.0)).sum();
    let finished: i64 = rows.iter().filter(|r| r.1.is_some()).map(|r| weight(r.0)).sum();
    // what was in the sprint when it started; work added later raises the scope from the day it came in
    let planned: i64 = rows.iter().filter(|r| r.2 < next_day(starts)).map(|r| weight(r.0)).sum();

    let mut days = vec![];
    let mut day = starts;
    let span = ((ends - starts) as f64 / DAY as f64).round().max(1.0);
    while day < ends && day <= now {
        let end = next_day(day);
        let in_scope: i64 = rows.iter().filter(|r| r.2 < end).map(|r| weight(r.0)).sum();
        let done: i64 = rows.iter().filter(|r| r.2 < end && r.1.is_some_and(|d| d < end)).map(|r| weight(r.0)).sum();
        let ideal = planned as f64 * (1.0 - ((end - starts) as f64 / DAY as f64).round() / span);
        days.push(json!({
            "day": fmt_day(day), "date": iso_date(day), "remaining": in_scope - done, "scope": in_scope, "done": done,
            "ideal": (ideal * 10.0).round() / 10.0,
        }));
        day = end;
    }
    let state = if closed.is_some() {
        "closed"
    } else if now < starts {
        "planned"
    } else if now >= ends {
        "over"
    } else {
        "running"
    };
    Ok(json!({
        "id": fmt_id(id),
        "name": name,
        "goal": goal,
        "project": project,
        "state": state,
        "starts": fmt_day(starts),
        "ends": fmt_day(ends - 1),
        "starts_iso": iso_local(starts),
        "ends_iso": iso_local(ends),
        "days_left": if state == "running" { ((ends - now) as f64 / DAY as f64).ceil() as i64 } else { 0 },
        "unit": if uses_points { "points" } else { "tasks" },
        "done": finished,
        "scope": scope,
        "planned": planned,
        "added": scope - planned,
        "tasks": { "done": work.iter().filter(|t| t.status == "done").count(), "total": work.len() },
        "capacity": if closed.is_none() { capacity(db, id, if uses_points { "points" } else { "tasks" })? } else { Value::Null },
        "burndown": days,
        "open": work.iter().filter(|t| t.status != "done").map(Task::brief).collect::<Value>(),
    }))
}

/// How much past sprints of the same project got done, as a guide for this one: the mean of the last three closed
/// sprints that counted in the same unit, or null when there are none yet.
fn capacity(db: &Connection, id: i64, unit: &str) -> Result<Value> {
    let past: Vec<i64> = db
        .prepare(
            "SELECT p.id FROM sprints p, sprints s WHERE s.id = ?1 AND p.id != s.id AND p.closed_at IS NOT NULL AND p.project_id IS s.project_id
             ORDER BY p.ends_at DESC, p.id DESC",
        )?
        .query_map([id], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let mut done = vec![];
    for p in past {
        let (pts, n): (i64, i64) = db.query_row(
            "SELECT COALESCE(SUM(CASE WHEN t.done_at <= s.closed_at THEN t.points END), 0), COUNT(CASE WHEN t.done_at <= s.closed_at THEN 1 END)
             FROM sprints s LEFT JOIN tasks t ON t.sprint_id = s.id AND t.deleted_at IS NULL WHERE s.id = ?1",
            [p],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let any_points: bool = db.query_row("SELECT EXISTS (SELECT 1 FROM tasks WHERE sprint_id = ?1 AND points IS NOT NULL)", [p], |r| r.get(0))?;
        if any_points == (unit == "points") {
            done.push(if any_points { pts } else { n });
        }
        if done.len() == 3 {
            break;
        }
    }
    if done.is_empty() {
        return Ok(Value::Null);
    }
    let mean = done.iter().sum::<i64>() as f64 / done.len() as f64;
    Ok(json!({ "unit": unit, "average_done": (mean * 10.0).round() / 10.0, "from_sprints": done.len(), "done_each": done }))
}

/// Open sprints (or every sprint with `all`), newest first, each with its progress.
pub fn list_sprints(db: &Connection, all: bool, now: i64) -> Result<Vec<Value>> {
    let ids: Vec<i64> = db
        .prepare(&format!("SELECT id FROM sprints {} ORDER BY starts_at DESC, id DESC", if all { "" } else { "WHERE closed_at IS NULL" }))?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    ids.into_iter()
        .map(|id| {
            let mut s = sprint_detail(db, &id.to_string(), now)?;
            if let Some(o) = s.as_object_mut() {
                o.shift_remove("burndown");
                o.shift_remove("open");
            }
            Ok(s)
        })
        .collect()
}

/// A change to a sprint: its name, goal or dates, or reopening it once closed.
#[derive(Default)]
pub struct SprintPatch<'a> {
    pub name: Option<&'a str>,
    pub goal: Option<&'a str>,
    pub start: Option<&'a str>,
    /// the last day, or a length from the start like "+14d"
    pub end: Option<&'a str>,
    pub reopen: bool,
}

pub fn update_sprint(db: &Connection, r: &str, p: &SprintPatch, now: i64) -> Result<Value> {
    let id = sprint_ref(db, r, None, now)?.ok_or_else(|| Error::invalid("which sprint? give its id or \"current\""))?;
    tx(db, || {
        let (starts, ends, closed): (i64, i64, Option<i64>) =
            db.query_row("SELECT starts_at, ends_at, closed_at FROM sprints WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        let starts = p.start.filter(|s| !s.trim().is_empty()).map(|s| parse_when(s, now)).transpose()?.map_or(starts, start_of_day);
        let ends = match p.end.filter(|e| !e.trim().is_empty()) {
            Some(e) if crate::time::is_relative(e) => start_of_day(parse_when(e, starts)?),
            Some(e) => next_day(parse_when(e, starts)?),
            None => ends,
        };
        if ends <= starts {
            return err("a sprint has to end after it starts");
        }
        if p.reopen && closed.is_none() {
            return err(format!("sprint {} isn't closed", fmt_id(id)));
        }
        let name = p.name.map(str::trim);
        if name == Some("") {
            return err("a sprint needs a name");
        }
        db.execute(
            "UPDATE sprints SET name = COALESCE(?2, name), goal = COALESCE(?3, goal), starts_at = ?4, ends_at = ?5, closed_at = IIF(?6, NULL, closed_at) WHERE id = ?1",
            params![id, name, p.goal.map(str::trim), starts, ends, p.reopen],
        )?;
        log_event(db, if p.reopen { "sprint.reopen" } else { "sprint.update" }, None, json!({ "sprint": id }), now)?;
        sprint_detail(db, &id.to_string(), now)
    })
}

/// "Sprint 12" → "Sprint 13"; a name not ending in a number gets " 2".
fn next_name(name: &str) -> String {
    let digits = name.len() - name.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    match name[name.len() - digits..].parse::<u64>() {
        Ok(n) if digits > 0 => format!("{}{}", &name[..name.len() - digits], n + 1),
        _ => format!("{name} 2"),
    }
}

/// Closes a sprint. Its unfinished tasks come back in the answer; with `into` they move on: into another sprint (an
/// id or "current"), or "new", a next sprint of the same length and project that starts when this one ended (today,
/// if that has passed), named like "Sprint 13" after "Sprint 12".
pub fn close_sprint(db: &Connection, r: &str, into: Option<&str>, now: i64) -> Result<Value> {
    let id = sprint_ref(db, r, None, now)?.ok_or_else(|| Error::invalid("which sprint? give its id or \"current\""))?;
    let into = into.map(str::trim).filter(|i| !i.is_empty());
    let target = tx(db, || {
        let (closed, name, starts, ends, project): (Option<i64>, String, i64, i64, Option<i64>) =
            db.query_row("SELECT closed_at, name, starts_at, ends_at, project_id FROM sprints WHERE id = ?1", [id], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            })?;
        if let Some(at) = closed {
            return err(format!("sprint {} was already closed on {}", fmt_id(id), fmt_when(at)));
        }
        db.execute("UPDATE sprints SET closed_at = ?2 WHERE id = ?1", params![id, now])?;
        log_event(db, "sprint.close", None, json!({ "sprint": id }), now)?;
        let target = match into {
            None => None,
            Some("new") => {
                let from = ends.max(start_of_day(now));
                let next = next_name(&name);
                db.execute(
                    "INSERT INTO sprints (project_id, name, goal, starts_at, ends_at, created_at) VALUES (?1, ?2, '', ?3, ?4, ?5)",
                    params![project, next, from, from + (ends - starts), now],
                )?;
                let new = db.last_insert_rowid();
                log_event(db, "sprint.add", None, json!({ "sprint": new, "name": next, "after": id }), now)?;
                Some(new)
            }
            Some(r) => match sprint_ref(db, r, project, now)? {
                Some(t) if t == id => return err("a sprint's unfinished work can't move into the same sprint"),
                Some(t) => {
                    let shut: Option<i64> = db.query_row("SELECT closed_at FROM sprints WHERE id = ?1", [t], |r| r.get(0))?;
                    if shut.is_some() {
                        return err(format!("sprint {} is closed; reopen it first or pick another", fmt_id(t)));
                    }
                    Some(t)
                }
                None => None,
            },
        };
        let mut moved = vec![];
        if let Some(t) = target {
            let open: Vec<i64> = db
                .prepare("SELECT id FROM tasks WHERE sprint_id = ?1 AND deleted_at IS NULL AND status != 'done' ORDER BY id")?
                .query_map([id], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            for task in open {
                moved.push(update_task(db, &task.to_string(), &Patch { sprint: Some(&t.to_string()), ..Default::default() }, now)?.brief());
            }
        }
        Ok((target, moved))
    })?;
    let (target, moved) = target;
    let mut s = sprint_detail(db, &id.to_string(), now)?;
    if let Some(o) = s.as_object_mut() {
        let open = o.shift_remove("open").unwrap_or_default();
        o.shift_remove("burndown");
        match target {
            Some(t) => {
                o.insert("moved".into(), moved.into());
                o.insert("into".into(), sprint_detail(db, &t.to_string(), now)?);
            }
            None => {
                o.insert("unfinished".into(), open);
            }
        }
    }
    Ok(s)
}

/// Sprints running now, and those whose end has passed but that nobody closed ("over"), so a stand-up can say so.
fn live_sprints(db: &Connection, now: i64) -> Result<Vec<Value>> {
    Ok(list_sprints(db, false, now)?.into_iter().filter(|s| s["state"] == "running" || s["state"] == "over").collect())
}

/// The board at a glance, for the MCP resource `huddle://board`: open tasks per status, what's in flight or stuck,
/// what's due, the inbox, the task to do next, sprints running or over, and any running timer.
pub fn board_summary(db: &Connection, now: i64) -> Result<Value> {
    let open = list_tasks(db, &Filter { limit: Some(-1), ..Default::default() }, now)?;
    let (today, tomorrow) = (start_of_day(now), next_day(now));
    let some = |f: &dyn Fn(&Task) -> bool| open.iter().filter(|t| f(t)).map(Task::brief).collect::<Value>();
    let counts: Map<String, Value> = STATUSES.iter().filter(|s| **s != "done").map(|s| (s.to_string(), json!(open.iter().filter(|t| t.status == *s).count()))).collect();
    let timer = running_timer(db)?.map(|(_, task, started)| {
        let t = get_row(db, task).ok();
        json!({ "id": fmt_id(task), "title": t.map(|t| t.title), "since": fmt_when(started), "since_iso": iso_local(started) })
    });
    Ok(json!({
        "now": fmt_when(now),
        "now_iso": iso_local(now),
        "open": open.len(),
        "counts": counts,
        "doing": some(&|t| t.status == "doing"),
        "blocked": some(&|t| t.status == "blocked"),
        "review": some(&|t| t.status == "review"),
        "inbox": some(&|t| t.status == "inbox"),
        "overdue": some(&|t| t.due_at.is_some_and(|d| d < today)),
        "due_today": some(&|t| t.due_at.is_some_and(|d| d >= today && d < tomorrow)),
        "next": next_task(db, None, None, 1, now)?["next"],
        "sprints": live_sprints(db, now)?,
        "timer": timer,
        "reminders": list_reminders(db, false)?,
    }))
}

// ---------- time ----------

/// Starts tracking time on a task (stopping any timer already running). A task in backlog or todo moves to doing.
pub fn start_timer(db: &Connection, r: &str, now: i64) -> Result<Value> {
    let id = parse_id(r)?;
    let t = get_row(db, id)?;
    if t.deleted_at.is_some() || t.status == "done" {
        return err(format!("{} is {}; time goes on open tasks", fmt_id(id), if t.status == "done" { "done" } else { "deleted" }));
    }
    // one transaction, so two sessions starting at once can't both leave a timer open
    tx(db, || {
        let stopped = if running_timer(db)?.is_some() { Some(stop_timer(db, now)?) } else { None };
        db.execute("INSERT INTO time_entries (task_id, started_at) VALUES (?1, ?2)", params![id, now])?;
        let t = if ["inbox", "backlog", "todo"].contains(&t.status.as_str()) {
            update_task(db, &id.to_string(), &Patch { status: Some("doing"), ..Default::default() }, now)?
        } else {
            get_row(db, id)?
        };
        Ok(json!({ "started": t.view(), "stopped": stopped }))
    })
}

/// Stops the running timer (and any other left open); says what it was on and for how long.
pub fn stop_timer(db: &Connection, now: i64) -> Result<Value> {
    tx(db, || {
        let Some((_, task, started)) = running_timer(db)? else { return err("no timer is running") };
        db.execute(&format!("UPDATE time_entries SET ended_at = {END} WHERE ended_at IS NULL"), [now, cap()])?;
        let t = get_row(db, task)?;
        let mut out = json!({ "id": fmt_id(task), "title": t.title, "this_time": fmt_minutes((now - started).min(cap())), "time_spent": fmt_minutes(t.spent) });
        if now - started > cap() {
            out["capped"] =
                format!("the timer ran {}, so it counts {} (timer_cap_hours); fix it with log_time if you worked longer", fmt_minutes(now - started), fmt_minutes(cap()))
                    .into();
        }
        Ok(out)
    })
}

/// Stops the timer on one task, if one is running there; other tasks' timers keep going.
pub fn stop_timer_on(db: &Connection, task: i64, now: i64) -> Result<bool> {
    Ok(db.execute(&format!("UPDATE time_entries SET ended_at = {END} WHERE task_id = ?3 AND ended_at IS NULL"), params![now, cap(), task])? > 0)
}

/// Where a stopped timer ends: now (?1), but no more than the cap (?2) after it started, and never before it started.
const END: &str = "MAX(started_at, MIN(?1, started_at + ?2))";

/// The longest a timer counts at a stretch, from `timer_cap_hours`.
fn cap() -> i64 {
    crate::config::get().timer_cap_hours * 3_600_000
}

/// "1h30", "1h 30m", "90m", "2h" or "45" (minutes) → milliseconds; from a minute up to a day.
pub fn parse_span(s: &str) -> Result<i64> {
    let t = s.trim().to_lowercase().replace(' ', "");
    let (h, m) = match t.split_once('h') {
        Some((h, m)) => (h, m.trim_end_matches('m')),
        None => ("0", t.trim_end_matches('m')),
    };
    let num = |x: &str| if x.is_empty() { Some(0) } else { x.parse::<i64>().ok() };
    match (num(h), num(m)) {
        (Some(h), Some(m)) if (1..=24 * 60).contains(&(h * 60 + m)) && !t.is_empty() => Ok((h * 60 + m) * 60_000),
        _ => err(format!("\"{s}\" isn't a length of time from a minute to a day; try 1h30, 45m or 2h")),
    }
}

/// Time logged after the fact, or a fix to an entry. A new entry (`task`) gets `spent`, ending now or starting `at`.
/// An existing one (`entry`, its number from `get_task`) can get a new length, a new start, or be discarded.
pub struct TimeLog<'a> {
    pub task: Option<&'a str>,
    pub entry: Option<i64>,
    pub spent: Option<&'a str>,
    pub at: Option<&'a str>,
    pub discard: bool,
}

pub fn log_time(db: &Connection, l: &TimeLog, now: i64) -> Result<Value> {
    let spent = l.spent.map(parse_span).transpose()?;
    let at = l.at.filter(|a| !a.trim().is_empty()).map(|a| parse_when(a, now)).transpose()?;
    tx(db, || {
        let (task, kind) = match (l.task, l.entry) {
            (Some(r), None) => {
                let id = parse_id(r)?;
                if get_row(db, id)?.deleted_at.is_some() {
                    return err(format!("{} is deleted", fmt_id(id)));
                }
                let Some(spent) = spent else { return err("how long? give spent, like 1h30") };
                let start = at.unwrap_or(now - spent);
                if start + spent > now {
                    return err("time can't be logged in the future");
                }
                db.execute("INSERT INTO time_entries (task_id, started_at, ended_at) VALUES (?1, ?2, ?3)", params![id, start, start + spent])?;
                (id, "time.log")
            }
            (None, Some(e)) => {
                let row: Option<(i64, i64, Option<i64>)> =
                    db.query_row("SELECT task_id, started_at, ended_at FROM time_entries WHERE id = ?1", [e], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional()?;
                let Some((id, start, end)) = row else { return err(format!("there's no time entry {e}; get_task lists a task's entries")) };
                if l.discard {
                    db.execute("DELETE FROM time_entries WHERE id = ?1", [e])?;
                    (id, "time.discard")
                } else {
                    if end.is_none() && spent.is_some() {
                        return err("that timer is still running; stop it first, then change its length");
                    }
                    let start2 = at.unwrap_or(start);
                    let end2 = end.map(|end| start2 + spent.unwrap_or(end - start));
                    if start2 > now || end2.is_some_and(|e| e > now) {
                        return err("time can't be logged in the future");
                    }
                    db.execute("UPDATE time_entries SET started_at = ?2, ended_at = ?3 WHERE id = ?1", params![e, start2, end2])?;
                    (id, "time.edit")
                }
            }
            _ => return err("give a task (to log new time) or an entry (to change or discard it), not both"),
        };
        log_event(db, kind, Some(task), json!({ "entry": l.entry, "spent": l.spent, "at": l.at }), now)?;
        let t = get_row(db, task)?;
        Ok(json!({ "id": fmt_id(task), "title": t.title, "time_spent": fmt_minutes(t.spent) }))
    })
}

/// (entry, task, started_at) of the running timer.
pub fn running_timer(db: &Connection) -> Result<Option<(i64, i64, i64)>> {
    Ok(db
        .query_row("SELECT id, task_id, started_at FROM time_entries WHERE ended_at IS NULL ORDER BY started_at DESC LIMIT 1", [], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .optional()?)
}

/// Tracked time inside [from, to): per task (most first) and in total.
fn time_in(db: &Connection, from: i64, to: i64) -> Result<Value> {
    let rows: Vec<(i64, String, Option<String>, i64)> = db
        .prepare(
            "SELECT t.id, t.title, p.slug, SUM(MIN(COALESCE(e.ended_at, ?2), ?2) - MAX(e.started_at, ?1)) AS ms
         FROM time_entries e JOIN tasks t ON t.id = e.task_id LEFT JOIN projects p ON p.id = t.project_id
         WHERE t.deleted_at IS NULL AND e.started_at < ?2 AND COALESCE(e.ended_at, ?2) > ?1 GROUP BY t.id ORDER BY ms DESC",
        )?
        .query_map([from, to], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let total: i64 = rows.iter().map(|r| r.3).sum();
    // untracked stretches of half an hour or more between tracked ones on the same day
    let spans: Vec<(i64, i64)> = db
        .prepare(
            "SELECT MAX(e.started_at, ?1), MIN(COALESCE(e.ended_at, ?2), ?2) FROM time_entries e JOIN tasks t ON t.id = e.task_id
             WHERE t.deleted_at IS NULL AND e.started_at < ?2 AND COALESCE(e.ended_at, ?2) > ?1 ORDER BY e.started_at",
        )?
        .query_map([from, to], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut gaps = vec![];
    let mut last_end: Option<i64> = None;
    for (start, end) in spans {
        if let Some(prev) = last_end
            && start - prev >= 30 * 60_000
            && start_of_day(prev) == start_of_day(start)
        {
            gaps.push(json!({ "from": fmt_when(prev), "to": fmt_when(start), "untracked": fmt_minutes(start - prev) }));
        }
        last_end = Some(last_end.map_or(end, |p| p.max(end)));
    }
    Ok(json!({
        "total": fmt_minutes(total),
        "minutes": total / 60_000,
        "gaps": gaps,
        "tasks": rows.iter().take(8).map(|(id, title, project, ms)| json!({ "id": fmt_id(*id), "title": title, "project": project, "time": fmt_minutes(*ms) })).collect::<Value>(),
    }))
}

// ---------- stats ----------

/// Tasks finished on each of the last `days` days, oldest first.
pub fn done_per_day(db: &Connection, days: usize, now: i64) -> Result<Vec<u64>> {
    let starts = crate::time::last_days(days, now);
    let mut out = vec![0; days];
    for at in db.prepare("SELECT done_at FROM tasks WHERE deleted_at IS NULL AND done_at >= ?1")?.query_map([starts[0]], |r| r.get::<_, i64>(0))? {
        let at = at?;
        if let Some(i) = starts.iter().rposition(|s| at >= *s) {
            out[i] += 1;
        }
    }
    Ok(out)
}

pub struct ProjectStat {
    pub slug: String,
    pub open: i64,
    pub done: i64,
}

/// Open tasks, and tasks done since `since`, per registered project.
pub fn project_stats(db: &Connection, since: i64) -> Result<Vec<ProjectStat>> {
    let mut q = db.prepare(
        "SELECT p.slug, COALESCE(SUM(t.status != 'done'), 0), COALESCE(SUM(t.done_at >= ?1), 0)
         FROM projects p LEFT JOIN tasks t ON t.project_id = p.id AND t.deleted_at IS NULL GROUP BY p.id ORDER BY p.slug",
    )?;
    let rows = q.query_map([since], |r| Ok(ProjectStat { slug: r.get(0)?, open: r.get(1)?, done: r.get(2)? }))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Workdays in a row, back from today, with at least one task done. Days off neither count nor break it, a quiet
/// today doesn't break it, and there is no cap. Workdays come from the config file (Mon–Fri by default).
fn streak(db: &Connection, now: i64) -> Result<u64> {
    streak_in(db, now, &crate::config::get().workdays)
}

fn streak_in(db: &Connection, now: i64, workdays: &[bool; 7]) -> Result<u64> {
    let work = |day: i64| crate::time::is_workday_in(day, workdays);
    let mut days = std::collections::HashSet::new();
    for at in
        db.prepare("SELECT done_at FROM tasks WHERE deleted_at IS NULL AND done_at IS NOT NULL AND done_at < ?1")?.query_map([next_day(now)], |r| r.get::<_, i64>(0))?
    {
        days.insert(start_of_day(at?));
    }
    let Some(&oldest) = days.iter().min() else { return Ok(0) };
    let today = start_of_day(now);
    let (mut n, mut day) = (0, today);
    while day >= oldest {
        if days.contains(&day) {
            n += u64::from(work(day));
        } else if day != today && work(day) {
            break;
        }
        day = start_of_day(day - 1);
    }
    Ok(n)
}

fn median(mut xs: Vec<f64>) -> Option<f64> {
    xs.sort_by(f64::total_cmp);
    let n = xs.len();
    (n > 0).then(|| if n % 2 == 1 { xs[n / 2] } else { (xs[n / 2 - 1] + xs[n / 2]) / 2.0 })
}

/// The numbers behind a daily or weekly report: throughput, streak, cycle time, time blocked, what's sitting still and what carries over.
pub fn report(db: &Connection, period: &str, now: i64) -> Result<Value> {
    let today = start_of_day(now);
    // [from, to): today, the last 7 or 30 days, or a range of whole days like 2026-11-01..2026-11-30
    let (from, to) = match period {
        "today" => (today, now),
        "week" => (add_days(today, -6), now),
        "month" => (add_days(today, -29), now),
        _ => match period.split_once("..") {
            Some((a, b)) => {
                let from = start_of_day(parse_when(a.trim(), now)?);
                let to = next_day(start_of_day(parse_when(b.trim(), now)?)).min(now);
                if to <= from {
                    return err("a range runs forward and starts before now: 2026-11-01..2026-11-30");
                }
                (from, to)
            }
            None => return err("period must be today, week, month or a range like 2026-11-01..2026-11-30"),
        },
    };
    // the period before, of the same length, to compare with
    let before = (from - (to - from), from);
    let days = crate::time::last_days(14, now);
    let per_day = done_per_day(db, 14, now)?;
    let open = list_tasks(db, &Filter { limit: Some(-1), ..Default::default() }, now)?; // every open task, not a page
    let hours = |ms: i64| ms as f64 / 3_600_000.0;
    let round = |h: f64| (h * 10.0).round() / 10.0;

    // cycle time: first move into doing until done, for tasks finished in the window. A task never seen in doing
    // (created done, or moved straight to done) has no start, so it's left out rather than counted as 0 h.
    let cycles: Vec<f64> = db
        .prepare(
            "SELECT done_at - started FROM (SELECT t.done_at, (SELECT MIN(e.created_at) FROM events e WHERE e.task_id = t.id AND (
             (e.type = 'task.status' AND json_extract(e.payload, '$.to') = 'doing') OR
             (e.type = 'task.add' AND json_extract(e.payload, '$.status') = 'doing'))) AS started
         FROM tasks t WHERE t.deleted_at IS NULL AND t.done_at >= ?1 AND t.done_at < ?2) WHERE started IS NOT NULL",
        )?
        .query_map([from, to], |r| r.get::<_, i64>(0))?
        .map(|d| d.map(|d| hours(d.max(0))))
        .collect::<rusqlite::Result<_>>()?;

    // time blocked inside the window, from the status events
    let mut since = std::collections::HashMap::new();
    let (mut blocked_ms, mut blocked_tasks) = (0, std::collections::HashSet::new());
    let mut clip = |task: i64, a: i64, b: i64| {
        let ms = b.min(to) - a.max(from);
        if ms > 0 {
            blocked_ms += ms;
            blocked_tasks.insert(task);
        }
    };
    let mut q = db.prepare(
        "SELECT e.task_id, e.created_at, e.type, e.payload FROM events e JOIN tasks t ON t.id = e.task_id
        WHERE t.deleted_at IS NULL AND e.type IN ('task.add', 'task.status') AND e.created_at < ?1 ORDER BY e.created_at, e.id",
    )?;
    for row in q.query_map([to], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?)))? {
        let (task, at, kind, payload) = row?;
        let p: Value = serde_json::from_str(&payload).unwrap_or_default();
        let to = if kind == "task.add" { &p["status"] } else { &p["to"] };
        if p["from"] == "blocked"
            && let Some(start) = since.remove(&task)
        {
            clip(task, start, at);
        }
        if to == "blocked" {
            since.insert(task, at);
        }
    }
    for (task, start) in since {
        clip(task, start, to);
    }

    // tasks sitting in doing, review or blocked, by how long since their last move
    let mut aging: Vec<(i64, String, String, f64)> = db
        .prepare(
            "SELECT t.id, t.title, t.status, COALESCE((SELECT MAX(e.created_at) FROM events e WHERE e.task_id = t.id AND e.type = 'task.status'), t.created_at)
         FROM tasks t WHERE t.deleted_at IS NULL AND t.status IN ('doing', 'review', 'blocked')",
        )?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, (now - r.get::<_, i64>(3)?) as f64 / DAY as f64)))?
        .collect::<rusqlite::Result<_>>()?;
    aging.sort_by(|a, b| b.3.total_cmp(&a.3));

    let tomorrow = next_day(today);
    let count = |col: &str, (a, b): (i64, i64)| -> Result<i64> {
        Ok(db.query_row(&format!("SELECT COUNT(*) FROM tasks WHERE deleted_at IS NULL AND {col} >= ?1 AND {col} < ?2"), [a, b], |r| r.get(0))?)
    };
    let minutes = |w: (i64, i64)| -> Result<i64> { Ok(time_in(db, w.0, w.1)?["minutes"].as_i64().unwrap_or(0)) };
    let (done, added, tracked) = (count("done_at", (from, to))?, count("created_at", (from, to))?, minutes((from, to))?);
    let (done0, added0, tracked0) = (count("done_at", before)?, count("created_at", before)?, minutes(before)?);
    let label = if from == today { fmt_day(from) } else { format!("{} – {}", fmt_day(from), fmt_day(to - 1)) };
    Ok(json!({
        "period": period,
        "window": { "from": iso_local(from), "to": iso_local(to), "label": label },
        "previous": {
            "window": { "from": iso_local(before.0), "to": iso_local(before.1), "label": format!("{} – {}", fmt_day(before.0), fmt_day(before.1 - 1)) },
            "done": done0, "added": added0, "minutes_tracked": tracked0,
            "change": { "done": done - done0, "added": added - added0, "minutes_tracked": tracked - tracked0 },
        },
        "totals": {
            "done": done,
            "added": added,
            "open": open.len(),
            "doing": open.iter().filter(|t| t.status == "doing").count(),
            "blocked": open.iter().filter(|t| t.status == "blocked").count(),
            "overdue": open.iter().filter(|t| t.due_at.is_some_and(|d| d < today)).count(),
        },
        "streak_days": streak(db, now)?,
        "done_per_day": per_day.iter().zip(&days).map(|(n, d)| json!({ "day": fmt_day(*d), "date": iso_date(*d), "done": n })).collect::<Value>(),
        "cycle_time_hours": { "tasks": cycles.len(), "median": median(cycles.clone()).map(round), "average": (!cycles.is_empty()).then(|| round(cycles.iter().sum::<f64>() / cycles.len() as f64)) },
        "blocked_hours": { "total": round(hours(blocked_ms)), "tasks": blocked_tasks.len() },
        "projects": project_stats(db, from)?.into_iter().map(|p| json!({ "project": p.slug, "open": p.open, "done": p.done })).collect::<Value>(),
        "sitting_still": aging.iter().take(8).map(|(id, title, status, days)| json!({ "id": fmt_id(*id), "title": title, "status": status, "days": round(*days) })).collect::<Value>(),
        "carry_over": open.iter().filter(|t| matches!(t.status.as_str(), "doing" | "review") || t.due_at.is_some_and(|d| d < tomorrow)).map(Task::brief).collect::<Value>(),
        "time": time_in(db, from, to)?,
        "sprints": live_sprints(db, now)?,
    }))
}

// ---------- facts ----------

#[derive(Clone, Debug)]
pub struct Commit {
    pub project: String,
    pub hash: String,
    pub subject: String,
    pub at: i64,
}

/// How long git may take in one repo before its commits are left out, so a dead network mount can't hang a stand-up.
pub const GIT_TIMEOUT: Duration = Duration::from_secs(5);

/// The user's commits in [from, to), read once and shared by every period that needs them, and what went wrong
/// on the way (a repo git gave up on, git missing, the projects unreadable), so a stand-up can say so.
#[derive(Clone, Debug, Default)]
pub struct CommitLog {
    pub commits: Vec<Commit>,
    pub warnings: Vec<String>,
}

impl CommitLog {
    fn latest_before(&self, from: i64, to: i64) -> Option<i64> {
        self.commits.iter().map(|c| c.at).filter(|at| *at >= from && *at < to).max()
    }
}

pub(crate) enum Ran {
    Out(String),
    Failed,
    NoGit,
    TimedOut,
}

/// Runs a command for at most `limit`; past that it is killed. Its output is read on another thread, so a full
/// pipe can't stall it.
pub(crate) fn run_for(cmd: &mut Command, limit: Duration) -> Ran {
    let mut child = match cmd.stdout(Stdio::piped()).stderr(Stdio::null()).spawn() {
        Ok(c) => c,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ran::NoGit,
        Err(_) => return Ran::Failed,
    };
    let out = child.stdout.take();
    let reader = std::thread::spawn(move || {
        let mut buf = vec![];
        if let Some(mut o) = out {
            let _ = std::io::Read::read_to_end(&mut o, &mut buf);
        }
        buf
    });
    let deadline = Instant::now() + limit;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let buf = reader.join().unwrap_or_default();
                return if status.success() { Ran::Out(String::from_utf8_lossy(&buf).into_owned()) } else { Ran::Failed };
            }
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
            waited => {
                // the reader is left to finish on its own: a grandchild could keep the pipe open
                let _ = child.kill();
                let _ = child.wait();
                return if waited.is_ok() { Ran::TimedOut } else { Ran::Failed };
            }
        }
    }
}

/// Where the commits a period needs start: the whole lookback for last_workday, which has to find the day first.
pub fn commit_span(period: &str, now: i64) -> i64 {
    let today = start_of_day(now);
    match period {
        "today" => today,
        "week" => add_days(today, -6),
        _ => start_of_day(today - LOOKBACK_DAYS * DAY),
    }
}

/// Your commits in each repo, using its own user.email; each repo gets `limit` for its git calls. Needs no
/// database, so the board can run it on another thread.
pub fn git_commits(repos: &[(String, String)], from: i64, to: i64, limit: Duration) -> CommitLog {
    let mut log = CommitLog::default();
    for (slug, path) in repos {
        let started = Instant::now();
        let git = |args: &[&str]| run_for(Command::new("git").arg("-C").arg(path).args(args).stdin(Stdio::null()), limit.saturating_sub(started.elapsed()));
        let email = match git(&["config", "user.email"]) {
            Ran::Out(e) => e,
            Ran::NoGit => {
                log.warnings.push("git isn't installed or isn't on PATH, so commits are left out".into());
                break;
            }
            Ran::TimedOut => {
                log.warnings.push(format!("git took over {} s in {slug} ({path}), so its commits are left out", limit.as_secs()));
                continue;
            }
            // project path gone, not a repo, or no email set: skip it rather than fail the stand-up
            Ran::Failed => continue,
        };
        let since = format!("--since={}", iso(from));
        let until = format!("--until={}", iso(to));
        let author = format!("--author={}", email.trim());
        let out = match git(&["log", "--all", "--no-merges", &author, &since, &until, "--format=%h%x09%ct%x09%s"]) {
            Ran::Out(o) => o,
            Ran::TimedOut => {
                log.warnings.push(format!("git took over {} s in {slug} ({path}), so its commits are left out", limit.as_secs()));
                continue;
            }
            Ran::Failed | Ran::NoGit => continue,
        };
        for line in out.lines() {
            let mut part = line.splitn(3, '\t');
            if let (Some(hash), Some(ct), Some(subject)) = (part.next(), part.next(), part.next()) {
                log.commits.push(Commit { project: slug.clone(), hash: hash.into(), subject: subject.into(), at: ct.parse::<i64>().unwrap_or(0) * 1000 });
            }
        }
    }
    log.commits.sort_by_key(|c| c.at);
    log
}

/// Your commits in every registered project. A board that can't list its projects gives a warning, not silence.
pub fn commits(db: &Connection, from: i64, to: i64) -> CommitLog {
    match list_projects(db) {
        Ok(repos) => git_commits(&repos, from, to, GIT_TIMEOUT),
        Err(e) => CommitLog { warnings: vec![format!("couldn't read the registered projects ({e}), so commits are left out")], ..Default::default() },
    }
}

/// Pull requests opened, merged and reviewed in [from, to), as `huddle sync` recorded them from GitHub.
fn pull_requests(db: &Connection, from: i64, to: i64) -> Result<Value> {
    let rows = db
        .prepare(
            "SELECT type, payload FROM events WHERE type IN ('pr.open', 'pr.merge', 'pr.review')
             AND created_at >= ?1 AND created_at < ?2 ORDER BY created_at, id",
        )?
        .query_map([from, to], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows
        .into_iter()
        .map(|(what, p)| {
            let p: Value = serde_json::from_str(&p).unwrap_or_default();
            json!({ "what": crate::github::what(&what), "project": p["project"], "number": p["number"], "title": p["title"], "url": p["url"], "review": p.get("state") })
        })
        .collect())
}

/// The most recent day before today with any board activity or commits; yesterday if there's no history.
fn last_workday(db: &Connection, now: i64, log: &CommitLog) -> Result<(i64, i64)> {
    let today = start_of_day(now);
    let oldest = start_of_day(today - LOOKBACK_DAYS * DAY);
    let event: Option<i64> = db.query_row("SELECT MAX(created_at) FROM events WHERE created_at >= ?1 AND created_at < ?2", [oldest, today], |r| r.get(0))?;
    let latest = log.latest_before(oldest, today).max(event);
    let from = start_of_day(latest.unwrap_or(today - 1));
    Ok((from, next_day(from)))
}

/// Everything a stand-up, plan, end-of-day or weekly review needs, as one JSON object. Runs git once.
pub fn facts(db: &Connection, period: &str, now: i64) -> Result<Value> {
    if !PERIODS.contains(&period) {
        return err(format!("period must be one of {}", PERIODS.join(", ")));
    }
    let log = commits(db, commit_span(period, now), now);
    if period == "last_workday" {
        // the whole stand-up comes with the day it starts from, so Claude, the CLI and the board give the same one
        let (mut y, t) = standup(db, &log, now)?;
        y["formatted"] = standup_text(&y, &t).into();
        return Ok(y);
    }
    facts_from(db, period, now, &log)
}

/// The stand-up as it is pasted, in the format the config file sets, from its two halves.
pub fn standup_text(y: &Value, t: &Value) -> String {
    standup_lines(y, t).into_iter().map(|(_, l)| l).collect::<Vec<_>>().join("\n")
}

/// The stand-up's lines, and whether each is a heading.
pub fn standup_lines(y: &Value, t: &Value) -> Vec<(bool, String)> {
    let c = crate::config::get();
    let (bold, bullet) = match c.standup_style {
        "slack" => ("*", "• "),
        "teams" => ("**", "• "),
        "plain" => ("", "- "),
        _ => ("**", "- "),
    };
    let mut out = vec![];
    if !c.standup_intro.is_empty() {
        out.push((false, printable(&c.standup_intro, false)));
    }
    for (part, heading) in &c.standup_sections {
        // the blank line also keeps Markdown from reading the heading as part of the list above it
        if !out.is_empty() {
            out.push((false, String::new()));
        }
        out.push((true, format!("{bold}{}{bold}", printable(heading, false))));
        let mut items = match *part {
            "yesterday" => standup_yesterday(y),
            "today" => standup_today(t),
            _ => list(&t["blocked"]).map(|x| standup_item(x, t, &[], x["blocked_reason"].as_str())).collect(),
        };
        if items.is_empty() {
            items.push(c.standup_empty.clone());
        }
        out.extend(items.into_iter().map(|i| (false, format!("{bullet}{}", printable(&i, false)))));
    }
    out
}

fn list(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}

fn included(what: &str) -> bool {
    crate::config::get().standup_include.contains(&what)
}

/// One task's line: "web: Fix login (#12, 1h05, in review): waiting for a key", with only what the format includes.
fn standup_item(x: &Value, half: &Value, marks: &[&str], reason: Option<&str>) -> String {
    let text = |k: &str| x[k].as_str().unwrap_or("");
    let mut about: Vec<&str> = vec![];
    if included("ids") {
        about.push(text("id"));
    }
    if included("time") {
        about.extend(list(&half["time"]["tasks"]).find(|e| e["id"] == x["id"]).and_then(|e| e["time"].as_str()));
    }
    about.extend(marks);
    let project = if included("projects") && !text("project").is_empty() { format!("{}: ", text("project")) } else { String::new() };
    let about = if about.is_empty() { String::new() } else { format!(" ({})", about.join(", ")) };
    let reason = reason.map(|r| format!(": {r}")).unwrap_or_default();
    format!("{project}{}{about}{reason}", text("title"))
}

/// What was finished and moved on the last workday, then its pull requests and commits, listed or summed up.
fn standup_yesterday(y: &Value) -> Vec<String> {
    let mut out: Vec<String> = list(&y["done"]).map(|x| standup_item(x, y, &[], None)).collect();
    out.extend(list(&y["moved"]).map(|x| {
        let mark = match x["to"].as_str().unwrap_or("") {
            "doing" => "started".to_string(),
            "review" => "in review".into(),
            "blocked" => "blocked".into(),
            to => format!("moved to {to}"),
        };
        standup_item(x, y, &[&mark], None)
    }));
    let of = |x: &Value, k: &str| x[k].as_str().unwrap_or("").to_string();
    let prs: Vec<&Value> = list(&y["pull_requests"]).collect();
    if included("pull_requests") {
        out.extend(prs.iter().map(|x| {
            let what = of(x, "what");
            let project = if included("projects") { format!("{} ", of(x, "project")) } else { String::new() };
            format!("{}{} {project}PR #{}: {}", what[..1].to_uppercase(), &what[1..], x["number"], of(x, "title"))
        }));
    } else if !prs.is_empty() {
        let n = |what: &str| prs.iter().filter(|x| x["what"] == what).count();
        let parts: Vec<String> = ["opened", "merged", "reviewed"].iter().filter(|w| n(w) > 0).map(|w| format!("{} {w}", n(w))).collect();
        out.push(format!("Pull requests: {}", parts.join(", ")));
    }
    // the same subject twice (a rebased or cherry-picked commit) and one that only repeats a finished task say nothing new
    let mut seen: Vec<String> = list(&y["done"]).map(|x| of(x, "title").to_lowercase()).collect();
    let mut commits: Vec<&Value> = vec![];
    for x in list(&y["commits"]) {
        let subject = of(x, "subject").to_lowercase();
        if !seen.contains(&subject) {
            seen.push(subject);
            commits.push(x);
        }
    }
    if included("commits") {
        out.extend(commits.iter().map(|x| if included("projects") { format!("{}: {}", of(x, "project"), of(x, "subject")) } else { of(x, "subject") }));
    } else if !commits.is_empty() {
        let mut per: Vec<(String, usize)> = vec![];
        for x in &commits {
            match per.iter_mut().find(|(p, _)| *p == of(x, "project")) {
                Some((_, n)) => *n += 1,
                None => per.push((of(x, "project"), 1)),
            }
        }
        out.push(format!("Commits: {}", per.iter().map(|(p, n)| format!("{n} in {p}")).collect::<Vec<_>>().join(", ")));
    }
    out
}

/// What's in progress, then what's due today or overdue, each task once.
fn standup_today(t: &Value) -> Vec<String> {
    let has = |k: &str, x: &Value| list(&t[k]).any(|o| o["id"] == x["id"]);
    let mut seen = vec![];
    let mut out = vec![];
    for x in ["doing", "due_today", "overdue"].iter().flat_map(|k| list(&t[k])) {
        // a blocked task is under blockers, not something to do today
        if seen.contains(&&x["id"]) || has("blocked", x) {
            continue;
        }
        seen.push(&x["id"]);
        let marks: &[&str] = if has("overdue", x) {
            &["overdue"]
        } else if has("due_today", x) {
            &["due today"]
        } else {
            &[]
        };
        out.push(standup_item(x, t, marks, None));
    }
    out
}

/// The stand-up's two halves, last_workday and today, from one read of the commits.
pub fn standup(db: &Connection, log: &CommitLog, now: i64) -> Result<(Value, Value)> {
    Ok((facts_from(db, "last_workday", now, log)?, facts_from(db, "today", now, log)?))
}

/// `facts` with the commits already read: `log` must cover the period's span (`commit_span`) up to now.
pub fn facts_from(db: &Connection, period: &str, now: i64, log: &CommitLog) -> Result<Value> {
    if !PERIODS.contains(&period) {
        return err(format!("period must be one of {}", PERIODS.join(", ")));
    }
    let today = start_of_day(now);
    let tomorrow = next_day(today);
    let (from, to) = match period {
        "today" => (today, now),
        "week" => (add_days(today, -6), now),
        _ => last_workday(db, now, log)?,
    };
    let open = list_tasks(db, &Filter { limit: Some(-1), ..Default::default() }, now)?; // every open task, not a page
    let briefs = |keep: &dyn Fn(&Task) -> bool| open.iter().filter(|t| keep(t)).map(Task::brief).collect::<Value>();
    let live = |cond: &str| tasks(db, &format!("{TASK_SELECT} WHERE t.deleted_at IS NULL AND {cond}"), vec![Sql::Integer(from), Sql::Integer(to)]);

    // last status change per task in the window, ignoring moves to done (those are in `done`)
    let mut moved: Vec<(i64, String, String, String, Option<String>)> = vec![];
    let mut q = db.prepare(
        "SELECT e.task_id, e.payload, t.title, p.slug FROM events e JOIN tasks t ON t.id = e.task_id LEFT JOIN projects p ON p.id = t.project_id
        WHERE e.type = 'task.status' AND e.created_at >= ?1 AND e.created_at < ?2 AND t.deleted_at IS NULL ORDER BY e.created_at",
    )?;
    for row in q.query_map([from, to], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get(3)?)))? {
        let (id, payload, title, project) = row?;
        let p: Value = serde_json::from_str(&payload).unwrap_or_default();
        let (pf, pt) = (p["from"].as_str().unwrap_or("").to_string(), p["to"].as_str().unwrap_or("").to_string());
        match moved.iter_mut().find(|m| m.0 == id) {
            Some(m) => m.3 = pt,
            None => moved.push((id, title, pf, pt, project)),
        }
    }
    let decisions: Vec<String> = db
        .prepare("SELECT content FROM notes WHERE kind = 'decision' AND created_at >= ?1 AND created_at < ?2 ORDER BY created_at")?
        .query_map([from, to], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let last_report: Option<(String, i64)> = db
        .query_row(
            "SELECT content, created_at FROM notes WHERE kind = 'report' AND created_at < ?1 ORDER BY created_at DESC LIMIT 1",
            [if period == "week" { now } else { today }],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;

    let mut out = json!({
        "period": period,
        "window": {
            "from": iso_local(from),
            "to": iso_local(to),
            "label": if period == "week" { format!("{} – {}", fmt_day(from), fmt_day(now)) } else { fmt_day(from) },
        },
        "now": fmt_when(now),
        "now_iso": iso_local(now),
        "done": live("t.done_at >= ?1 AND t.done_at < ?2 ORDER BY t.done_at")?.iter().map(Task::brief).collect::<Value>(),
        "added": live("t.created_at >= ?1 AND t.created_at < ?2")?.iter().map(Task::brief).collect::<Value>(),
        "moved": moved.into_iter().filter(|m| m.3 != "done" && m.2 != m.3)
            .map(|(id, title, from, to, project)| json!({ "id": fmt_id(id), "title": title, "project": project, "from": from, "to": to })).collect::<Value>(),
        "doing": briefs(&|t| t.status == "doing"),
        "review": briefs(&|t| t.status == "review"),
        "blocked": briefs(&|t| t.status == "blocked"),
        "due_today": briefs(&|t| t.due_at.is_some_and(|d| d >= today && d < tomorrow)),
        "overdue": briefs(&|t| t.due_at.is_some_and(|d| d < today)),
        "todo_count": open.iter().filter(|t| t.status == "todo").count(),
        "inbox": briefs(&|t| t.status == "inbox"),
        "decisions": decisions,
        "commits": log.commits.iter().filter(|c| c.at >= from && c.at < to).map(|c| json!({ "project": c.project, "hash": c.hash, "subject": c.subject })).collect::<Value>(),
        "pull_requests": pull_requests(db, from, to)?,
        "last_report": last_report.map(|(text, at)| json!({ "written": fmt_when(at), "written_iso": iso_local(at), "text": text })),
        "time": time_in(db, from, to)?,
        "sprints": live_sprints(db, now)?,
    });
    // only when something went wrong: say why commits may be missing rather than show fewer of them
    if !log.warnings.is_empty() {
        out["warnings"] = log.warnings.clone().into();
    }
    Ok(out)
}

// ---------- export, import, backup ----------

/// The JSON export's format version; import refuses any other.
pub const EXPORT_VERSION: i64 = 1;
pub const EXPORT_FORMATS: [&str; 3] = ["json", "csv", "md"];
/// Every table in the order import fills them: what a row points at comes before it. A task's tags travel inside it.
const EXPORT_TABLES: [&str; 8] = ["projects", "sprints", "tasks", "criteria", "notes", "time_entries", "reminders", "events"];
/// The columns that hold another row's id, and that row's table. Import maps them to the ids the rows get.
const REFS: [(&str, &str, &str); 11] = [
    ("sprints", "project_id", "projects"),
    ("tasks", "project_id", "projects"),
    ("tasks", "sprint_id", "sprints"),
    ("tasks", "parent_id", "tasks"),
    ("tasks", "repeat_of", "tasks"),
    ("criteria", "task_id", "tasks"),
    ("notes", "project_id", "projects"),
    ("notes", "task_id", "tasks"),
    ("time_entries", "task_id", "tasks"),
    ("reminders", "task_id", "tasks"),
    ("events", "task_id", "tasks"),
];

fn sql_to_json(v: rusqlite::types::ValueRef) -> Value {
    use rusqlite::types::ValueRef as V;
    match v {
        V::Null | V::Blob(_) => Value::Null,
        V::Integer(i) => json!(i),
        V::Real(f) => json!(f),
        V::Text(t) => json!(String::from_utf8_lossy(t)),
    }
}

/// Every row of a table, column by column, in id order. `table` is always one of EXPORT_TABLES.
fn table_rows(db: &Connection, table: &str) -> Result<Vec<Map<String, Value>>> {
    let mut q = db.prepare(&format!("SELECT * FROM {table} ORDER BY rowid"))?;
    let names: Vec<String> = q.column_names().map(String::from).collect();
    let rows = q.query_map([], |r| (0..names.len()).map(|i| Ok((names[i].clone(), sql_to_json(r.get_ref(i)?)))).collect::<rusqlite::Result<Map<_, _>>>())?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// The whole board as one JSON value that `import` reads back: every table's rows with their ids, each task with its
/// tags, and a version.
pub fn export_json(db: &Connection, now: i64) -> Result<Value> {
    let schema: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    let mut out = Map::new();
    out.insert("huddle_export".into(), json!(EXPORT_VERSION));
    out.insert("huddle_version".into(), json!(env!("CARGO_PKG_VERSION")));
    out.insert("schema".into(), json!(schema));
    out.insert("exported_at".into(), json!(now));
    out.insert("exported_iso".into(), json!(iso_local(now)));
    let mut tags: std::collections::HashMap<i64, Vec<String>> = std::collections::HashMap::new();
    for row in db.prepare("SELECT task_id, tag FROM tags ORDER BY task_id, tag")?.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))? {
        let (task, tag) = row?;
        tags.entry(task).or_default().push(tag);
    }
    let mut deps: std::collections::HashMap<i64, Vec<i64>> = std::collections::HashMap::new();
    for row in db.prepare("SELECT task_id, blocked_by FROM deps ORDER BY task_id, blocked_by")?.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))? {
        let (task, by) = row?;
        deps.entry(task).or_default().push(by);
    }
    for table in EXPORT_TABLES {
        let mut rows = table_rows(db, table)?;
        if table == "tasks" {
            for r in &mut rows {
                let id = r["id"].as_i64().unwrap_or(0);
                r.insert("tags".into(), json!(tags.remove(&id).unwrap_or_default()));
                if let Some(by) = deps.remove(&id) {
                    r.insert("blocked_by".into(), json!(by));
                }
            }
        }
        out.insert(table.into(), Value::Array(rows.into_iter().map(Value::Object).collect()));
    }
    Ok(Value::Object(out))
}

/// One live task for CSV and Markdown: id, title, status, priority, project, sprint, parent, points, due, tags,
/// repeat rule, created, done, description, blocked reason.
type Row = (
    i64,
    String,
    String,
    i64,
    Option<String>,
    Option<String>,
    Option<i64>,
    Option<i64>,
    Option<i64>,
    Vec<String>,
    Option<String>,
    i64,
    Option<i64>,
    String,
    Option<String>,
);

fn export_rows(db: &Connection) -> Result<Vec<Row>> {
    let sql = "SELECT t.id, t.title, t.status, t.priority, p.slug, s.name, t.parent_id, t.points, t.due_at,
                      (SELECT group_concat(tag, char(10)) FROM tags WHERE task_id = t.id), t.recur, t.created_at, t.done_at, t.description, t.blocked_reason
               FROM tasks t LEFT JOIN projects p ON p.id = t.project_id LEFT JOIN sprints s ON s.id = t.sprint_id
               WHERE t.deleted_at IS NULL ORDER BY t.id";
    let mut q = db.prepare(sql)?;
    let rows = q.query_map([], |r| {
        let mut tags: Vec<String> = r.get::<_, Option<String>>(9)?.map(|t| t.split('\n').map(String::from).collect()).unwrap_or_default();
        tags.sort();
        Ok((
            r.get(0)?,
            r.get(1)?,
            r.get(2)?,
            r.get(3)?,
            r.get(4)?,
            r.get(5)?,
            r.get(6)?,
            r.get(7)?,
            r.get(8)?,
            tags,
            r.get(10)?,
            r.get(11)?,
            r.get(12)?,
            r.get(13)?,
            r.get(14)?,
        ))
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// One CSV field: quoted when it holds a comma, quote or line break; a leading = + - @ gets a ' so a spreadsheet
/// shows it as text instead of running it as a formula.
fn csv_field(s: &str) -> String {
    let s = printable(s, true);
    let s = if s.starts_with(['=', '+', '-', '@', '\t', '\r']) { format!("'{s}") } else { s };
    if s.contains([',', '"', '\n', '\r']) { format!("\"{}\"", s.replace('"', "\"\"")) } else { s }
}

/// Live tasks (not deleted) as CSV, one row each, with a header. Dates are local ISO with the offset. The tags cell
/// joins a task's tags with commas, which a tag can never contain (tags are split on commas when set or imported).
pub fn export_csv(db: &Connection) -> Result<String> {
    let mut out = String::from("id,title,status,priority,project,sprint,parent,points,due,tags,repeats,created,done,blocked_reason,description\r\n");
    let opt = |v: Option<i64>, f: fn(i64) -> String| v.map(f).unwrap_or_default();
    for (id, title, status, prio, project, sprint, parent, points, due, tags, recur, created, done, desc, reason) in export_rows(db)? {
        let fields = [
            id.to_string(),
            title,
            status,
            priority_name(prio).into(),
            project.unwrap_or_default(),
            sprint.unwrap_or_default(),
            opt(parent, |p| p.to_string()),
            opt(points, |p| p.to_string()),
            opt(due, iso_local),
            tags.join(","),
            recur.unwrap_or_default(),
            iso_local(created),
            opt(done, iso_local),
            reason.unwrap_or_default(),
            desc,
        ];
        out += &fields.iter().map(|f| csv_field(f)).collect::<Vec<_>>().join(",");
        out += "\r\n";
    }
    Ok(out)
}

/// The board as Markdown for reading: live tasks by status (done last), then sprints and projects.
pub fn export_md(db: &Connection, now: i64) -> Result<String> {
    let rows = export_rows(db)?;
    let one_line = |s: &str| printable(s, false);
    let open = rows.iter().filter(|r| r.2 != "done").count();
    let mut out = format!("# huddle board\n\nExported {} ({}): {open} open, {} done.\n", fmt_when(now), iso_local(now), rows.len() - open);
    for status in ["doing", "review", "blocked", "todo", "backlog", "done"] {
        let these: Vec<&Row> = rows.iter().filter(|r| r.2 == status).collect();
        if these.is_empty() {
            continue;
        }
        out += &format!("\n## {} ({})\n\n", status[..1].to_uppercase() + &status[1..], these.len());
        for (id, title, _, prio, project, sprint, parent, points, due, tags, recur, _, done, _, reason) in these {
            let mut about = vec![];
            about.extend(project.clone());
            if *prio < 2 {
                about.push(priority_name(*prio).to_string());
            }
            about.extend(due.map(|d| format!("due {}", fmt_when(d))));
            about.extend(done.filter(|_| status == "done").map(|d| format!("done {}", fmt_day(d))));
            about.extend(sprint.as_ref().map(|s| format!("sprint {}", one_line(s))));
            about.extend(parent.map(|p| format!("subtask of {}", fmt_id(p))));
            about.extend(points.map(|p| format!("{p} pt")));
            about.extend(recur.as_ref().map(|r| format!("repeats {r}")));
            about.extend(tags.iter().map(|t| format!("`{}`", one_line(t))));
            about.extend(reason.as_ref().filter(|_| status == "blocked").map(|r| format!("blocked: {}", one_line(r))));
            let tick = if status == "done" { "x" } else { " " };
            let about = if about.is_empty() { String::new() } else { format!(" ({})", about.join(", ")) };
            out += &format!("- [{tick}] {} {}{about}\n", fmt_id(*id), one_line(title));
        }
    }
    let sprints: Vec<(String, String, i64, i64, Option<i64>)> = db
        .prepare("SELECT name, goal, starts_at, ends_at, closed_at FROM sprints ORDER BY starts_at, id")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?
        .collect::<rusqlite::Result<_>>()?;
    if !sprints.is_empty() {
        out += "\n## Sprints\n\n";
        for (name, goal, start, end, closed) in sprints {
            let goal = if goal.trim().is_empty() { String::new() } else { format!(": {}", one_line(&goal)) };
            let closed = if closed.is_some() { ", closed" } else { "" };
            out += &format!("- {} ({} to {}{closed}){goal}\n", one_line(&name), fmt_day(start), fmt_day(end - 1));
        }
    }
    let projects = list_projects(db)?;
    if !projects.is_empty() {
        out += "\n## Projects\n\n";
        for (slug, path) in projects {
            out += &format!("- {slug}: `{}`\n", one_line(&path));
        }
    }
    Ok(out)
}

fn json_to_sql(v: &Value, what: &str) -> Result<Sql> {
    Ok(match v {
        Value::Null => Sql::Null,
        Value::Bool(b) => Sql::Integer(i64::from(*b)),
        Value::Number(n) => match n.as_i64() {
            Some(i) => Sql::Integer(i),
            None => Sql::Real(n.as_f64().unwrap_or_default()),
        },
        Value::String(s) => Sql::Text(s.clone()),
        _ => return err(format!("{what} must be a plain value, not a list or object")),
    })
}

/// A short fingerprint of an export's content (64-bit FNV-1a of its JSON, in hex), the same for the same file.
fn export_fingerprint(data: &Value) -> String {
    let hash = data.to_string().bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
    format!("{hash:016x}")
}

/// Counts of what an empty board would hold no rows of.
fn board_is_empty(db: &Connection) -> Result<bool> {
    for table in EXPORT_TABLES {
        let any: bool = db.query_row(&format!("SELECT EXISTS (SELECT 1 FROM {table})"), [], |r| r.get(0))?;
        if any {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Restores a JSON export. Into an empty board everything keeps its id, so "#12" still means the same task. A board
/// with anything on it is refused unless `merge`: then every row is added alongside what's there with a new id
/// (references follow), and a project whose slug is already registered is the same project. All or nothing.
///
/// Each import records the export's fingerprint, so merging the same export into a board that already has it is
/// refused unless `force` (it would add every task twice). A merged timer that was running when the export was taken
/// is stopped at the export's time, so at most one timer runs.
pub fn import(db: &Connection, data: &Value, merge: bool, force: bool, now: i64) -> Result<Value> {
    let version = data.get("huddle_export").and_then(Value::as_i64);
    if version != Some(EXPORT_VERSION) {
        return err(match version {
            None => "this isn't a huddle JSON export (no \"huddle_export\" version); make one with `huddle export --format json`".to_string(),
            Some(v) => format!("this export is format {v}; this huddle reads format {EXPORT_VERSION}"),
        });
    }
    let schema: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if data.get("schema").and_then(Value::as_i64).is_some_and(|s| s > schema) {
        return err("this export was made by a newer huddle; update huddle first");
    }
    let fingerprint = export_fingerprint(data);
    tx(db, || {
        let empty = board_is_empty(db)?;
        if !empty && !merge {
            return err(
                "the board isn't empty; import into a new board (set SCRUM_DB or db in the config file to a new file), or add --merge to add the export's rows alongside",
            );
        }
        if !empty && !force {
            let before: Option<i64> = db
                .query_row(
                    "SELECT created_at FROM events WHERE type = 'board.import' AND json_extract(payload, '$.export') = ?1 ORDER BY id DESC LIMIT 1",
                    [&fingerprint],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(at) = before {
                return err(format!(
                    "this export was already imported into this board ({}); importing it again would add every task twice. Add --force to do it anyway",
                    fmt_when(at)
                ));
            }
        }
        let keep_ids = empty;
        let mut ids: std::collections::HashMap<&str, std::collections::HashMap<i64, i64>> = std::collections::HashMap::new();
        let mut later: Vec<(i64, &str, i64)> = vec![]; // (task, column, old id it points at): set once every task has its id
        let mut waits: Vec<(i64, i64)> = vec![]; // (task, old id of a task it waits for), the same way
        let mut counts = Map::new();
        for table in EXPORT_TABLES {
            let rows = match data.get(table) {
                None | Some(Value::Null) => &vec![],
                Some(Value::Array(rows)) => rows,
                Some(_) => return err(format!("\"{table}\" must be a list")),
            };
            let cols: Vec<String> =
                db.prepare(&format!("SELECT name FROM pragma_table_info('{table}')"))?.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
            let mut n = 0;
            for row in rows {
                let Some(row) = row.as_object() else { return err(format!("each of \"{table}\" must be an object")) };
                let Some(old) = row.get("id").and_then(Value::as_i64) else { return err(format!("a row of \"{table}\" has no id")) };
                if !keep_ids && table == "projects" {
                    let slug = row.get("slug").and_then(Value::as_str).unwrap_or_default();
                    if let Some(id) = db.query_row("SELECT id FROM projects WHERE slug = ?1", [slug], |r| r.get::<_, i64>(0)).optional()? {
                        ids.entry(table).or_default().insert(old, id);
                        continue;
                    }
                }
                let (mut names, mut values) = (vec![], vec![]);
                for (k, v) in row {
                    if (table == "tasks" && (k == "tags" || k == "blocked_by")) || (k == "id" && !keep_ids) {
                        continue;
                    }
                    if !cols.contains(k) {
                        return err(format!("\"{table}\" has no column \"{k}\" here; was this export made by a newer huddle?"));
                    }
                    let mut v = json_to_sql(v, &format!("{table}.{k}"))?;
                    if let (Some((_, _, to)), Sql::Integer(r)) = (REFS.iter().find(|(t, c, _)| *t == table && c == k), &v) {
                        if table == "tasks" && *to == "tasks" {
                            later.push((old, if k == "parent_id" { "parent_id" } else { "repeat_of" }, *r));
                            v = Sql::Null;
                        } else {
                            // a reference to a row the export doesn't have becomes no reference
                            v = ids.get(to).and_then(|m| m.get(r)).map_or(Sql::Null, |id| Sql::Integer(*id));
                        }
                    }
                    names.push(k.as_str());
                    values.push(v);
                }
                let marks = vec!["?"; names.len()].join(", ");
                db.execute(&format!("INSERT INTO {table} ({}) VALUES ({marks})", names.join(", ")), params_from_iter(values))?;
                let id = if keep_ids { old } else { db.last_insert_rowid() };
                ids.entry(table).or_default().insert(old, id);
                if table == "tasks" {
                    for by in row.get("blocked_by").and_then(Value::as_array).into_iter().flatten() {
                        waits.push((old, by.as_i64().ok_or_else(|| Error::invalid("a task's blocked_by must be task ids"))?));
                    }
                    for tag in row.get("tags").and_then(Value::as_array).into_iter().flatten() {
                        let Some(tag) = tag.as_str() else { return err("a task's tags must be strings") };
                        // the same rules as setting tags, so a tag never holds a comma
                        for tag in parse_tags(tag) {
                            db.execute("INSERT OR IGNORE INTO tags (task_id, tag) VALUES (?1, ?2)", params![id, tag])?;
                        }
                    }
                }
                n += 1;
            }
            counts.insert(table.into(), json!(n));
        }
        if !keep_ids {
            // a timer running when the export was taken stops then, so the board keeps one timer at most
            let taken = data.get("exported_at").and_then(Value::as_i64).unwrap_or(now).min(now);
            for id in ids.get("time_entries").into_iter().flat_map(|m| m.values()) {
                db.execute("UPDATE time_entries SET ended_at = MAX(started_at, ?2) WHERE id = ?1 AND ended_at IS NULL", params![id, taken])?;
            }
        }
        let tasks = ids.remove("tasks").unwrap_or_default();
        for (task, column, points_at) in later {
            if let (Some(id), Some(to)) = (tasks.get(&task), tasks.get(&points_at)) {
                db.execute(&format!("UPDATE tasks SET {column} = ?1 WHERE id = ?2"), params![to, id])?;
            }
        }
        for (task, by) in waits {
            if let (Some(id), Some(by)) = (tasks.get(&task), tasks.get(&by))
                && id != by
            {
                db.execute("INSERT OR IGNORE INTO deps (task_id, blocked_by) VALUES (?1, ?2)", [id, by])?;
            }
        }
        let result = json!({ "imported": counts, "merged": !empty, "ids_kept": keep_ids, "export": fingerprint });
        log_event(db, "board.import", None, result.clone(), now)?;
        Ok(result)
    })
}

/// A consistent copy of the board in one SQLite file, taken with VACUUM INTO, so it is safe while Claude or the board
/// is writing. By default it goes next to the board as `<name>-backup-<date>-<time>.db`, with `-2`, `-3`… added when
/// that name is taken; a file named with `out` that already exists is refused. An existing file is never overwritten.
pub fn backup(db: &Connection, out: Option<&str>, now: i64) -> Result<Value> {
    let board = db.path().unwrap_or_default();
    let file = match out {
        Some(f) => PathBuf::from(f),
        None if board == ":memory:" || board.is_empty() => return err("this board is in memory; give --out <file>"),
        None => {
            let p = Path::new(board);
            let stem = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "scrum".into());
            let stamp = crate::time::stamp(now);
            (1..)
                .map(|n| p.with_file_name(if n == 1 { format!("{stem}-backup-{stamp}.db") } else { format!("{stem}-backup-{stamp}-{n}.db") }))
                .find(|f| !f.exists())
                .unwrap_or_default()
        }
    };
    if file.exists() {
        return err(format!("{} already exists; give another --out", file.display()));
    }
    if let Some(dir) = file.parent().filter(|d| !d.as_os_str().is_empty()) {
        fs::create_dir_all(dir)?;
    }
    db.execute("VACUUM INTO ?1", [file.to_string_lossy()])?;
    // read the copy back, so a backup that can't be opened is found now rather than when it's needed
    let copy = Connection::open(&file)?;
    let ok: String = copy.query_row("PRAGMA quick_check", [], |r| r.get(0))?;
    let tasks: i64 = copy.query_row("SELECT count(*) FROM tasks", [], |r| r.get(0))?;
    if ok != "ok" {
        return err(format!("the backup at {} failed its check: {ok}", file.display()));
    }
    Ok(json!({ "file": file.to_string_lossy(), "bytes": fs::metadata(&file)?.len(), "tasks": tasks }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::time::at;

    fn db() -> Connection {
        open_db(":memory:").unwrap()
    }
    fn add(db: &Connection, title: &str, status: Option<&str>, due: Option<&str>, now: i64) -> Task {
        add_task(db, &NewTask { title, status, due, ..Default::default() }, now).unwrap()
    }

    #[test]
    fn registering_never_moves_or_doubles_a_project_silently() {
        let db = db();
        add_project(&db, "web", "/tmp/web", false).unwrap();
        add_project(&db, "web", "/tmp/web", false).unwrap(); // again, same folder: fine
        let e = add_project(&db, "web", "/tmp/web2", false).unwrap_err().0;
        assert!(e.contains("already registered for /tmp/web") && e.contains("--replace"), "{e}");
        let e = add_project(&db, "site", "/tmp/web", false).unwrap_err().0;
        assert!(e.contains("already registered as project \"web\""), "{e}");
        assert!(add_project(&db, "site", "/tmp/web", true).is_err()); // replace moves a slug; it doesn't share a folder
        add_project(&db, "web", "/tmp/web2", true).unwrap();
        assert_eq!(list_projects(&db).unwrap(), [("web".to_string(), "/tmp/web2".to_string())]);
    }

    #[test]
    fn a_git_call_that_hangs_is_killed_at_its_time_limit() {
        // hash-object --stdin waits for input that never comes, on every OS
        let mut hang = Command::new("git");
        hang.args(["hash-object", "--stdin"]).stdin(Stdio::piped());
        let t = Instant::now();
        assert!(matches!(run_for(&mut hang, Duration::from_millis(300)), Ran::TimedOut));
        assert!(t.elapsed() < Duration::from_secs(3), "{:?}", t.elapsed());
        assert!(matches!(run_for(Command::new("git").arg("--version").stdin(Stdio::null()), Duration::from_secs(20)), Ran::Out(v) if v.starts_with("git version")));
        assert!(matches!(run_for(&mut Command::new("huddle-no-such-program"), Duration::from_secs(1)), Ran::NoGit));
    }

    #[test]
    fn facts_read_commits_once_and_say_when_they_are_missing() {
        let db = db();
        let (mon, wed) = (at("2026-10-26T15:00"), at("2026-10-28T10:00"));
        // one log, read before; the stand-up's last workday comes from its commits without running git again
        let log = CommitLog {
            commits: vec![Commit { project: "web".into(), hash: "abc1234".into(), subject: "Fix login".into(), at: mon }],
            warnings: vec!["git took over 5 s in api (/x), so its commits are left out".into()],
        };
        let (y, t) = standup(&db, &log, wed).unwrap();
        assert_eq!(y["window"]["label"], "Mon 26 Oct");
        assert_eq!(y["commits"][0]["subject"], "Fix login");
        assert_eq!(t["commits"], json!([])); // Monday's commit isn't today's
        assert!(t["warnings"][0].as_str().unwrap().contains("left out"));
        assert!(facts(&db, "today", wed).unwrap().get("warnings").is_none()); // nothing wrong, no key
        db.execute_batch("DROP TABLE projects").unwrap();
        assert!(commits(&db, mon, wed).warnings[0].contains("couldn't read the registered projects"));
    }

    #[test]
    fn the_stand_up_is_written_in_the_users_format() {
        let y = json!({
            "done": [{ "id": "#1", "title": "Fix login", "project": "web" }],
            "moved": [{ "id": "#2", "title": "Card form", "project": "web", "from": "doing", "to": "review" }],
            "pull_requests": [{ "what": "merged", "project": "web", "number": 7, "title": "Login" }],
            "commits": [
                { "project": "web", "subject": "Fix login" },
                { "project": "web", "subject": "Tidy up" },
                { "project": "web", "subject": "Tidy up" },
                { "project": "api", "subject": "Add a \u{1b}[31mroute" },
            ],
            "time": { "tasks": [{ "id": "#1", "time": "1h05" }] },
        });
        let t = json!({
            "doing": [{ "id": "#3", "title": "Search" }],
            "due_today": [{ "id": "#3", "title": "Search" }],
            "overdue": [{ "id": "#4", "title": "Upload" }, { "id": "#5", "title": "Docs" }],
            "blocked": [{ "id": "#4", "title": "Upload", "blocked_reason": "no bucket" }],
            "time": { "tasks": [] },
        });
        // as it is out of the box: the finished task's own commit and the repeated one say nothing new
        assert_eq!(
            standup_text(&y, &t),
            "**Yesterday**\n- Fix login\n- Card form (in review)\n- Merged PR #7: Login\n- Tidy up\n- Add a [31mroute\n\n\
             **Today**\n- Search (due today)\n- Docs (overdue)\n\n**Blockers**\n- Upload: no bucket"
        );
        let set = |k: &str, v: &str| crate::config::set(k, v).unwrap();
        set("standup_sections", "[\"blockers: Stuck\", \"yesterday: Done\"]");
        set("standup_style", "\"slack\"");
        set("standup_include", "[\"ids\", \"projects\", \"time\"]");
        set("standup_intro", "\"Morning!\"");
        assert_eq!(
            standup_text(&y, &t),
            "Morning!\n\n*Stuck*\n• Upload (#4): no bucket\n\n*Done*\n• web: Fix login (#1, 1h05)\n• web: Card form (#2, in review)\n\
             • Pull requests: 1 merged\n• Commits: 1 in web, 1 in api"
        );
        // plain, teams, and what an empty section says
        set("standup_sections", "[\"today\"]");
        set("standup_intro", "\"\"");
        set("standup_empty", "\"Nothing yet\"");
        set("standup_style", "\"plain\"");
        assert_eq!(standup_text(&json!({}), &json!({})), "Today\n- Nothing yet");
        set("standup_style", "\"teams\"");
        assert_eq!(standup_text(&json!({}), &json!({})), "**Today**\n• Nothing yet");
    }

    #[test]
    fn errors_say_whose_fault_they_are_and_keep_their_cause() {
        let db = db();
        assert_eq!(update_task(&db, "nine", &Patch::default(), 1).unwrap_err().1, Kind::Invalid);
        assert_eq!(add_task(&db, &NewTask { title: "x", due: Some("someday"), ..Default::default() }, 1).unwrap_err().1, Kind::Invalid);
        db.execute_batch("DROP TABLE notes").unwrap();
        let e = add_note(&db, "x", None, None, None, 1).unwrap_err();
        assert_eq!(e.1, Kind::Internal);
        assert!(std::error::Error::source(&e).is_some());
    }

    #[test]
    fn task_json_has_iso_dates_and_priority_names() {
        let db = db();
        let t = add_task(&db, &NewTask { title: "x", priority: Some("urgent"), due: Some("2026-11-02T09:30"), ..Default::default() }, 1).unwrap();
        let (v, b) = (t.view(), t.brief());
        assert_eq!((v["priority"].as_i64(), v["priority_name"].as_str()), (Some(0), Some("urgent")));
        assert_eq!((b["priority"].as_i64(), b["priority_name"].as_str()), (Some(0), Some("urgent")));
        assert_eq!(v["due_iso"], iso_local(at("2026-11-02T09:30")));
        assert_eq!(b["due_iso"], v["due_iso"]);
        assert_eq!(add(&db, "y", None, None, 1).view()["priority_name"], "normal");
        assert!(add(&db, "z", None, None, 1).brief().get("priority_name").is_none()); // brief leaves out normal, as before
    }

    #[test]
    fn paging_takes_1_to_500_and_counts_every_match() {
        assert_eq!(paging(None, None, PAGE).unwrap(), (50, 0));
        assert_eq!(paging(Some("500"), Some("10"), PAGE).unwrap(), (500, 10));
        for (l, o) in [(Some("0"), None), (Some("501"), None), (Some("ten"), None), (None, Some("-1"))] {
            assert!(paging(l, o, PAGE).is_err(), "{l:?} {o:?}");
        }
        let db = db();
        for i in 0..5 {
            add(&db, &format!("T{i}"), None, None, 1);
        }
        let p = list_page(&db, &Filter { limit: Some(2), offset: Some(4), ..Default::default() }, 2).unwrap();
        assert_eq!((p.items.len(), p.total), (1, 5));
        assert_eq!(p.view("tasks", Task::view)["has_more"], false);
        assert!(list_tasks(&db, &Filter { status: Some("gone"), ..Default::default() }, 2).unwrap_err().0.contains("deleted"));
    }

    #[test]
    fn parse_id_accepts_hash_bare_and_prefixed_ids() {
        assert_eq!(parse_id("#12").unwrap(), 12);
        assert_eq!(parse_id("12").unwrap(), 12);
        assert_eq!(parse_id("O-12").unwrap(), 12);
        assert!(parse_id("twelve").is_err());
    }

    #[test]
    fn tasks_move_through_the_board_and_blocking_needs_a_reason() {
        let db = db();
        let now = crate::time::now();
        let t = add_task(&db, &NewTask { title: "Write the API", priority: Some("high"), due: Some("2026-11-02"), ..Default::default() }, now).unwrap();
        assert_eq!(fmt_id(t.id), "#1");
        let block = |reason| Patch { status: Some("blocked"), blocked_reason: reason, ..Default::default() };
        assert!(update_task(&db, "#1", &block(None), now).unwrap_err().0.contains("reason"));
        assert_eq!(update_task(&db, "1", &block(Some("waiting on keys")), now).unwrap().blocked_reason.as_deref(), Some("waiting on keys"));
        assert_eq!(update_task(&db, "#1", &Patch { status: Some("doing"), ..Default::default() }, now).unwrap().blocked_reason, None);
        update_task(&db, "#1", &Patch { status: Some("done"), ..Default::default() }, now).unwrap();
        assert_eq!(list_tasks(&db, &Filter::default(), now).unwrap().len(), 0);
        let all = Filter { status: Some("all"), ..Default::default() };
        assert_eq!(list_tasks(&db, &all, now).unwrap().len(), 1);
        update_task(&db, "#1", &Patch { delete: true, ..Default::default() }, now).unwrap();
        assert_eq!(list_tasks(&db, &all, now).unwrap().len(), 0);
    }

    #[test]
    fn events_keep_their_payload_shape() {
        let db = db();
        add(&db, "Ship it", None, None, 1);
        update_task(&db, "#1", &Patch { status: Some("doing"), ..Default::default() }, 2).unwrap();
        let (kind, payload): (String, String) = db.query_row("SELECT type, payload FROM events ORDER BY id DESC LIMIT 1", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!(kind, "task.status");
        assert_eq!(payload, r#"{"from":"todo","to":"doing","fields":["status","done_at","blocked_reason"]}"#);
    }

    #[test]
    fn done_since_hides_older_done_tasks() {
        let db = db();
        add(&db, "Old win", Some("done"), None, at("2026-10-26T10:00"));
        add(&db, "Fresh win", Some("done"), None, at("2026-10-28T10:00"));
        add(&db, "Open", None, None, at("2026-10-26T10:00"));
        let f = Filter { status: Some("all"), done_since: Some(at("2026-10-28T00:00")), ..Default::default() };
        let titles: Vec<String> = list_tasks(&db, &f, at("2026-10-28T12:00")).unwrap().into_iter().map(|t| t.title).collect();
        assert_eq!(titles, ["Open", "Fresh win"]);
    }

    #[test]
    fn stats_count_done_per_day_and_per_project() {
        let db = db();
        add_project(&db, "web", "/tmp/web", false).unwrap();
        add_project(&db, "api", "/tmp/api", false).unwrap();
        let mon = at("2026-10-26T10:00");
        let wed = at("2026-10-28T10:00");
        add_task(&db, &NewTask { title: "A", status: Some("done"), project: Some("web"), ..Default::default() }, mon).unwrap();
        add_task(&db, &NewTask { title: "B", status: Some("done"), project: Some("web"), ..Default::default() }, wed).unwrap();
        add_task(&db, &NewTask { title: "C", project: Some("web"), ..Default::default() }, wed).unwrap();
        add(&db, "D", Some("done"), None, wed);
        add(&db, "Too old", Some("done"), None, at("2026-10-01T10:00"));

        assert_eq!(done_per_day(&db, 3, wed).unwrap(), [1, 0, 2]); // Mon, Tue, Wed
        let p = project_stats(&db, at("2026-10-27T00:00")).unwrap();
        assert_eq!(p.iter().map(|p| (p.slug.as_str(), p.open, p.done)).collect::<Vec<_>>(), [("api", 0, 0), ("web", 1, 1)]);
    }

    #[test]
    fn migration_2_upgrades_an_existing_board_in_place() {
        let file = env::temp_dir().join(format!("huddle-upgrade-{}.db", std::process::id()));
        let _ = fs::remove_file(&file);
        {
            let old = Connection::open(&file).unwrap();
            old.execute_batch(&format!("{}\nPRAGMA user_version = 1;", MIGRATIONS[0])).unwrap();
            old.execute("INSERT INTO tasks (title, created_at, updated_at) VALUES ('From before', 1, 1)", []).unwrap();
        }
        let db = open_db(&file.to_string_lossy()).unwrap();
        assert_eq!(db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0)).unwrap(), MIGRATIONS.len() as i64);
        let t = update_task(&db, "1", &Patch { points: Some("3"), tags: Some("old, Kept"), ..Default::default() }, 2).unwrap();
        assert_eq!((t.title.as_str(), t.points, t.tags.clone()), ("From before", Some(3), vec!["kept".to_string(), "old".to_string()]));
        drop(db);
        for ext in ["", "-wal", "-shm"] {
            let _ = fs::remove_file(format!("{}{ext}", file.to_string_lossy()));
        }
    }

    #[test]
    fn tags_points_and_subtasks() {
        let db = db();
        let parent = add_task(&db, &NewTask { title: "Checkout v2", points: Some("8"), tags: Some("frontend, #Payments, frontend"), ..Default::default() }, 1).unwrap();
        assert_eq!(parent.tags, ["frontend", "payments"]);
        add_task(&db, &NewTask { title: "Card form", parent: Some("#1"), ..Default::default() }, 1).unwrap();
        add_task(&db, &NewTask { title: "Receipt email", parent: Some("1"), status: Some("done"), ..Default::default() }, 1).unwrap();
        let p = get_task(&db, 1).unwrap();
        assert_eq!(p.subtasks, (1, 2));
        assert_eq!(p.view()["subtasks"], "1/2 done");
        let only = |f: Filter| list_tasks(&db, &f, 2).unwrap().into_iter().map(|t| t.title).collect::<Vec<_>>();
        assert_eq!(only(Filter { parent: Some("1"), status: Some("all"), ..Default::default() }), ["Card form", "Receipt email"]);
        assert_eq!(only(Filter { tag: Some("payments"), ..Default::default() }), ["Checkout v2"]);
        assert!(update_task(&db, "1", &Patch { parent: Some("1"), ..Default::default() }, 2).is_err());
        assert!(add_task(&db, &NewTask { title: "x", points: Some("lots"), ..Default::default() }, 1).is_err());
        let cleared = update_task(&db, "1", &Patch { points: Some("none"), tags: Some(""), ..Default::default() }, 3).unwrap();
        assert_eq!((cleared.points, cleared.tags.len()), (None, 0));
    }

    #[test]
    fn none_and_empty_both_clear_every_clearable_field() {
        let db = db();
        let now = at("2026-11-02T10:00");
        add_project(&db, "web", "/web", false).unwrap();
        add_sprint(&db, "S1", None, None, None, None, now).unwrap();
        add_task(&db, &NewTask { title: "Parent", ..Default::default() }, now).unwrap();
        for clear in ["none", "", "None"] {
            let full = NewTask {
                title: "Full",
                project: Some("web"),
                due: Some("fri"),
                sprint: Some("1"),
                points: Some("3"),
                parent: Some("1"),
                recur: Some("weekly"),
                ..Default::default()
            };
            let id = add_task(&db, &full, now).unwrap().id.to_string();
            let p =
                Patch { project: Some(clear), due: Some(clear), sprint: Some(clear), points: Some(clear), parent: Some(clear), recur: Some(clear), ..Default::default() };
            let t = update_task(&db, &id, &p, now).unwrap();
            assert_eq!((t.project, t.due_at, t.sprint_id, t.points, t.parent_id, t.recur), (None, None, None, None, None, None), "{clear:?}");
            // and when adding: "none" means not set, never an unknown project or a date that can't be read
            let n = NewTask {
                title: "Bare",
                project: Some(clear),
                due: Some(clear),
                sprint: Some(clear),
                points: Some(clear),
                parent: Some(clear),
                recur: Some(clear),
                ..Default::default()
            };
            let t = add_task(&db, &n, now).unwrap();
            assert_eq!((t.project, t.due_at, t.sprint_id), (None, None, None), "{clear:?}");
        }
        assert!(add_project(&db, "none", "/none", false).unwrap_err().0.contains("can't be a project slug"));
        // a project filter of "none" is still a slug, not "every project"
        assert!(list_tasks(&db, &Filter { project: Some("none"), ..Default::default() }, now).is_err());
    }

    #[test]
    fn printable_drops_control_characters_and_exports_use_it() {
        assert_eq!(printable("a\u{1b}[2Jb\u{7}\r\n\tc\u{9b}d", false), "a[2Jb cd");
        assert_eq!(printable("a\u{1b}[2Jb\r\n\tc\u{0}", true), "a[2Jb\n\tc");
        let db = db();
        add_project(&db, "web", "/web", false).unwrap();
        let evil = "Evil\u{1b}]0;pwned\u{7}\u{1b}[2J title";
        add_task(
            &db,
            &NewTask { title: evil, project: Some("web"), description: Some("line one\u{1b}[31m\nline two\r"), tags: Some("x\u{1b}y"), ..Default::default() },
            1,
        )
        .unwrap();
        add_task(&db, &NewTask { title: "Stuck", status: Some("blocked"), blocked_reason: Some("no\u{1b}[5m keys"), ..Default::default() }, 1).unwrap();
        add_sprint(&db, "S\u{1b}[1m1", None, None, None, Some("goal\u{7}"), 1).unwrap();
        let md = export_md(&db, 2).unwrap();
        let csv = export_csv(&db).unwrap();
        for (what, text) in [("md", &md), ("csv", &csv)] {
            assert!(!text.chars().any(|c| c.is_control() && c != '\n' && c != '\r'), "{what}: {text:?}");
        }
        assert!(md.contains("Evil]0;pwned[2J title") && md.contains("blocked: no[5m keys") && md.contains("S[1m1"), "{md}");
        assert!(csv.contains("\"line one[31m\nline two\""), "{csv}"); // a CSV cell keeps its line break
    }

    #[test]
    fn a_reason_is_kept_only_for_a_blocked_task() {
        let db = db();
        let e = add_task(&db, &NewTask { title: "x", status: Some("doing"), blocked_reason: Some("why"), ..Default::default() }, 1).unwrap_err().0;
        assert!(e.contains("only kept for a blocked task") && e.contains("doing"), "{e}");
        add_task(&db, &NewTask { title: "x", ..Default::default() }, 1).unwrap();
        let e = update_task(&db, "1", &Patch { blocked_reason: Some("waiting"), ..Default::default() }, 2).unwrap_err().0;
        assert!(e.contains("#1 would be todo"), "{e}");
        let e = update_task(&db, "1", &Patch { status: Some("review"), blocked_reason: Some("waiting"), ..Default::default() }, 2).unwrap_err().0;
        assert!(e.contains("would be review"), "{e}");
        assert_eq!(get_task(&db, 1).unwrap().blocked_reason, None);
        // blocked with a reason, then a new reason while it stays blocked, then unblocked: the reason goes
        update_task(&db, "1", &Patch { status: Some("blocked"), blocked_reason: Some("waiting"), ..Default::default() }, 3).unwrap();
        assert_eq!(
            update_task(&db, "1", &Patch { blocked_reason: Some("still waiting"), ..Default::default() }, 4).unwrap().blocked_reason.as_deref(),
            Some("still waiting")
        );
        assert_eq!(update_task(&db, "1", &Patch { status: Some("doing"), ..Default::default() }, 5).unwrap().blocked_reason, None);
        // an empty reason is no reason at all
        assert!(update_task(&db, "1", &Patch { status: Some("todo"), blocked_reason: Some(" "), ..Default::default() }, 6).is_ok());
    }

    #[test]
    fn finishing_a_repeating_task_makes_the_next_one() {
        let db = db();
        let fri = at("2026-10-30T10:00");
        let t =
            add_task(&db, &NewTask { title: "Weekly sync notes", recur: Some("weekly"), due: Some("2026-10-30T09:00"), tags: Some("ritual"), ..Default::default() }, fri)
                .unwrap();
        let done = update_task(&db, &t.id.to_string(), &Patch { status: Some("done"), ..Default::default() }, fri).unwrap();
        let next = get_task(&db, done.next.unwrap()).unwrap();
        assert_eq!(
            (next.status.as_str(), next.due_at, next.recur.as_deref(), next.tags.clone()),
            ("todo", Some(at("2026-11-06T09:00")), Some("weekly"), vec!["ritual".to_string()])
        );
        assert_eq!(next_due("weekdays", at("2026-10-30T18:00"), fri, None), at("2026-11-02T18:00")); // Friday → Monday
        assert_eq!(next_due("monthly", at("2026-10-31T18:00"), fri, None), at("2026-11-30T18:00"));
        assert_eq!(next_due("daily", at("2026-10-20T18:00"), fri, None), at("2026-10-30T18:00")); // done late: next lands after now
        assert!(add_task(&db, &NewTask { title: "x", recur: Some("hourly"), ..Default::default() }, fri).is_err());
    }

    #[test]
    fn sprints_track_progress_and_burn_down() {
        let db = db();
        let h = 3_600_000;
        let mon = at("2026-10-26T09:00");
        let s = add_sprint(&db, "Sprint 1", None, Some("2026-10-26"), Some("2026-10-30"), Some("Ship checkout"), mon).unwrap();
        assert_eq!((s["id"].as_str(), s["state"].as_str(), s["ends"].as_str()), (Some("#1"), Some("running"), Some("Fri 30 Oct")));
        for (title, pts) in [("A", "3"), ("B", "5"), ("C", "2")] {
            add_task(&db, &NewTask { title, points: Some(pts), sprint: Some("current"), ..Default::default() }, mon).unwrap();
        }
        update_task(&db, "1", &Patch { status: Some("done"), ..Default::default() }, mon + 5 * h).unwrap();
        update_task(&db, "3", &Patch { status: Some("done"), ..Default::default() }, mon + 30 * h).unwrap();
        let d = sprint_detail(&db, "current", mon + 50 * h).unwrap(); // Wed
        assert_eq!((d["done"].as_i64(), d["scope"].as_i64(), d["unit"].as_str()), (Some(5), Some(10), Some("points")));
        let left: Vec<i64> = d["burndown"].as_array().unwrap().iter().map(|x| x["remaining"].as_i64().unwrap()).collect();
        assert_eq!(left, [7, 5, 5]); // Mon, Tue, Wed
        assert_eq!(d["days_left"], 3);
        assert_eq!(list_tasks(&db, &Filter { sprint: Some("1"), ..Default::default() }, mon).unwrap().len(), 1);
        let closed = close_sprint(&db, "1", None, mon + 60 * h).unwrap();
        assert_eq!((closed["state"].as_str(), closed["unfinished"].as_array().unwrap().len()), (Some("closed"), 1));
        assert!(list_sprints(&db, false, mon).unwrap().is_empty());
        assert_eq!(list_sprints(&db, true, mon).unwrap().len(), 1);
        assert!(sprint_ref(&db, "current", None, mon + 60 * h).is_err());
        assert!(add_sprint(&db, "Backwards", None, Some("2026-10-30"), Some("2026-10-20"), None, mon).is_err());
    }

    #[test]
    fn timers_track_time_and_one_runs_at_a_time() {
        let db = db();
        let h = 3_600_000;
        let t0 = at("2026-10-28T09:00");
        add(&db, "Write docs", None, None, t0);
        add(&db, "Fix bug", None, None, t0);
        let started = start_timer(&db, "1", t0).unwrap();
        assert_eq!(started["started"]["status"], "doing");
        let switched = start_timer(&db, "2", t0 + 2 * h).unwrap(); // stops the first
        assert_eq!(switched["stopped"]["this_time"], "2h00");
        let stopped = stop_timer(&db, t0 + 2 * h + 30 * 60_000).unwrap();
        assert_eq!((stopped["id"].as_str(), stopped["this_time"].as_str()), (Some("#2"), Some("30m")));
        assert!(stop_timer(&db, t0 + 3 * h).is_err());
        assert_eq!(get_task(&db, 1).unwrap().spent, 2 * h);
        let r = report(&db, "today", t0 + 4 * h).unwrap();
        assert_eq!((r["time"]["total"].as_str(), r["time"]["tasks"][0]["title"].as_str()), (Some("2h30"), Some("Write docs")));
        update_task(&db, "1", &Patch { status: Some("done"), ..Default::default() }, t0 + 5 * h).unwrap();
        assert!(start_timer(&db, "1", t0 + 6 * h).is_err());
    }

    #[test]
    fn time_can_be_logged_fixed_discarded_and_a_forgotten_timer_is_capped() {
        let db = db();
        let (t0, h) = (at("2026-10-28T09:00"), 3_600_000);
        add(&db, "Write docs", None, None, t0);
        assert_eq!(parse_span("1h30").unwrap(), 90 * 60_000);
        assert_eq!(parse_span("45").unwrap(), parse_span("45m").unwrap());
        for bad in ["", "0", "25h", "1x", "h"] {
            assert!(parse_span(bad).is_err(), "{bad}");
        }
        // 9:00-10:30 logged after the fact, then a timer from 11:30 left running all night
        let log = |task, entry, spent, at, discard| log_time(&db, &TimeLog { task, entry, spent, at, discard }, t0 + 30 * h);
        log(Some("1"), None, Some("1h30"), Some("2026-10-28T09:00"), false).unwrap();
        assert!(log(Some("1"), None, Some("2h"), Some("2026-10-30T09:00"), false).unwrap_err().0.contains("future"));
        assert!(log(Some("1"), Some(1), Some("1h"), None, false).unwrap_err().0.contains("not both"));
        start_timer(&db, "1", t0 + 2 * h + h / 2).unwrap();
        let stopped = stop_timer(&db, t0 + 24 * h).unwrap();
        assert_eq!(stopped["this_time"], "8h00");
        assert!(stopped["capped"].as_str().unwrap().contains("timer_cap_hours"));
        let r = report(&db, "today", t0 + 14 * h).unwrap();
        assert_eq!(r["time"]["gaps"], json!([{ "from": "Wed 28 Oct, 10:30", "to": "Wed 28 Oct, 11:30", "untracked": "1h00" }]));
        // the capped entry fixed to 3h, the logged one discarded
        let entries = task_detail(&db, "1", t0 + 30 * h).unwrap()["time_entries"].clone();
        assert_eq!(entries[0]["entry"], 2);
        assert_eq!(log(None, Some(2), Some("3h"), None, false).unwrap()["time_spent"], "4h30");
        assert_eq!(log(None, Some(1), None, None, true).unwrap()["time_spent"], "3h00");
        assert!(log(None, Some(9), None, None, true).unwrap_err().0.contains("no time entry 9"));
    }

    #[test]
    fn a_range_or_month_report_compares_with_the_period_before() {
        let db = db();
        let h = 3_600_000;
        // two done in the first week of November, three in the second
        for (i, day) in ["2026-11-02", "2026-11-03", "2026-11-09", "2026-11-10", "2026-11-11"].iter().enumerate() {
            let t = at(&format!("{day}T10:00"));
            add(&db, &format!("Task {i}"), None, None, t);
            update_task(&db, &(i + 1).to_string(), &Patch { status: Some("done"), ..Default::default() }, t + h).unwrap();
        }
        let now = at("2026-12-01T09:00");
        let r = report(&db, "2026-11-09..2026-11-15", now).unwrap();
        assert_eq!((r["totals"]["done"].as_i64(), r["window"]["label"].as_str()), (Some(3), Some("Mon 9 Nov – Sun 15 Nov")));
        assert_eq!(r["previous"]["window"]["label"], "Mon 2 Nov – Sun 8 Nov");
        assert_eq!((r["previous"]["done"].as_i64(), r["previous"]["change"]["done"].as_i64()), (Some(2), Some(1)));
        assert_eq!(report(&db, "month", now).unwrap()["totals"]["done"], 5); // the last 30 days: 2 Nov to 1 Dec
        assert!(report(&db, "2026-11-15..2026-11-09", now).unwrap_err().0.contains("runs forward"));
        assert!(report(&db, "2026-12-05..2026-12-09", now).is_err()); // all in the future
    }

    /// NFR-PERF-1 and NFR-PERF-3: the slowest calls on a 1,000-task board, and search on 5,000, each under 200 ms.
    /// Run in release: cargo test --release -- --ignored speed
    #[test]
    #[ignore]
    fn speed_on_a_big_board() {
        let db = db();
        let (t0, h) = (at("2026-10-01T09:00"), 3_600_000);
        add_project(&db, "web", "/nowhere", false).unwrap();
        add_sprint(&db, "Sprint 1", None, Some("2026-10-01"), Some("+60d"), None, t0).unwrap();
        let fill = |from: usize, to: usize| {
            for i in from..to {
                let at = t0 + i as i64 * h / 10;
                let nt = NewTask { title: &format!("Task {i} about checkout"), project: Some("web"), sprint: Some("1"), points: Some("3"), ..Default::default() };
                add_task(&db, &nt, at).unwrap();
                let to = ["doing", "review", "done", "blocked", "todo"][i % 5];
                let p = Patch { status: Some(to), blocked_reason: (to == "blocked").then_some("waiting"), ..Default::default() };
                update_task(&db, &(i + 1).to_string(), &p, at + h).unwrap();
            }
        };
        fill(0, 1000);
        let now = t0 + 200 * h;
        let none = CommitLog::default();
        let time = |what: &str, f: &dyn Fn()| {
            let start = Instant::now();
            f();
            let ms = start.elapsed().as_millis();
            println!("{what}: {ms} ms");
            assert!(ms < 200, "{what} took {ms} ms");
        };
        time("list_tasks (all open)", &|| drop(list_tasks(&db, &Filter { limit: Some(-1), ..Default::default() }, now).unwrap()));
        time("facts week", &|| drop(facts_from(&db, "week", now, &none).unwrap()));
        time("report month", &|| drop(report(&db, "month", now).unwrap()));
        time("next_task", &|| drop(next_task(&db, None, None, 10, now).unwrap()));
        time("sprint", &|| drop(sprint_detail(&db, "1", now).unwrap()));
        time("board summary", &|| drop(board_summary(&db, now).unwrap()));
        time("terminal board", &|| drop(crate::tui::load(&db, now, true).unwrap()));
        fill(1000, 5000);
        time("search on 5,000", &|| drop(list_tasks(&db, &Filter { status: Some("all"), query: Some("checkout"), limit: Some(-1), ..Default::default() }, now).unwrap()));
        time("terminal board on 5,000", &|| drop(crate::tui::load(&db, now, true).unwrap()));
    }

    #[test]
    fn finishing_or_deleting_a_task_stops_its_timer() {
        let db = db();
        let (t0, h) = (at("2026-10-28T09:00"), 3_600_000);
        add(&db, "Finish me", None, None, t0);
        add(&db, "Delete me", None, None, t0);
        start_timer(&db, "1", t0).unwrap();
        update_task(&db, "1", &Patch { status: Some("done"), ..Default::default() }, t0 + h).unwrap();
        assert!(running_timer(&db).unwrap().is_none());
        assert_eq!(get_task(&db, 1).unwrap().spent, h); // not still counting
        start_timer(&db, "2", t0 + 2 * h).unwrap();
        update_task(&db, "2", &Patch { delete: true, ..Default::default() }, t0 + 3 * h).unwrap();
        assert!(running_timer(&db).unwrap().is_none());
        assert_eq!(report(&db, "today", t0 + 4 * h).unwrap()["time"]["total"], "1h00"); // the deleted task's hour is gone
    }

    #[test]
    fn current_sprint_prefers_the_global_one_and_refuses_to_guess() {
        let db = db();
        let mon = at("2026-10-26T09:00");
        add_project(&db, "web", "/tmp/web", false).unwrap();
        add_project(&db, "api", "/tmp/api", false).unwrap();
        add_sprint(&db, "Web sprint", Some("web"), None, None, None, mon).unwrap(); // #1
        add_sprint(&db, "Team sprint", None, None, None, None, mon).unwrap(); // #2
        let web = project_id(&db, Some("web")).unwrap();
        assert_eq!(sprint_ref(&db, "current", None, mon).unwrap(), Some(2));
        assert_eq!(sprint_ref(&db, "current", web, mon).unwrap(), Some(1));
        close_sprint(&db, "2", None, mon).unwrap();
        add_sprint(&db, "Api sprint", Some("api"), None, None, None, mon).unwrap(); // #3
        let e = sprint_ref(&db, "current", None, mon).unwrap_err().0;
        assert!(e.contains("#1") && e.contains("#3"), "{e}");
    }

    #[test]
    fn stopping_closes_every_open_timer() {
        let db = db();
        let t0 = at("2026-10-28T09:00");
        add(&db, "A", None, None, t0);
        add(&db, "B", None, None, t0);
        // two sessions started a timer at the same moment
        db.execute("INSERT INTO time_entries (task_id, started_at) VALUES (1, ?1), (2, ?1)", [t0]).unwrap();
        stop_timer(&db, t0 + 60_000).unwrap();
        assert!(running_timer(&db).unwrap().is_none());
    }

    #[test]
    fn report_measures_cycle_time_blocked_time_streak_and_what_sits_still() {
        let db = db();
        let h = 3_600_000;
        let mon = at("2026-10-26T10:00");
        let (tue, wed) = (mon + 24 * h, mon + 48 * h);
        let to = |id: &str, status, reason, at| update_task(&db, id, &Patch { status: Some(status), blocked_reason: reason, ..Default::default() }, at).unwrap();
        add(&db, "A", None, None, mon);
        to("1", "doing", None, tue);
        to("1", "done", None, wed);
        add(&db, "B", Some("doing"), None, mon);
        to("2", "done", None, mon + 6 * h);
        add(&db, "C", None, None, mon);
        to("3", "blocked", Some("keys"), tue + 2 * h);
        to("3", "doing", None, tue + 4 * h);
        add(&db, "D", None, None, mon);
        to("4", "blocked", Some("design"), wed - h);

        let r = report(&db, "week", wed + 2 * h).unwrap();
        assert_eq!(r["totals"]["done"], 2);
        assert_eq!(r["cycle_time_hours"]["median"], 15.0); // 6 h and 24 h
        assert_eq!(r["blocked_hours"], json!({ "total": 5.0, "tasks": 2 })); // C for 2 h, D for 3 h so far
        assert_eq!(r["streak_days"], 1); // done Wed, nothing Tue
        assert_eq!(r["sitting_still"][0]["title"], "C");
        assert_eq!(r["carry_over"].as_array().unwrap().len(), 1); // C, in doing
        assert!(report(&db, "year", wed).is_err());
    }

    #[test]
    fn facts_yesterday_is_the_last_day_with_activity_today_has_doing_due_overdue_blocked() {
        let db = db();
        let mon = at("2026-10-26T10:00");
        let wed = at("2026-10-28T09:00");
        add(&db, "Ship login", Some("doing"), None, mon);
        update_task(&db, "#1", &Patch { status: Some("done"), ..Default::default() }, mon + 3_600_000).unwrap();
        add(&db, "Fix crash", Some("doing"), None, mon);
        add(&db, "Old thing", None, Some("2026-10-27"), mon);
        add(&db, "Due today", None, Some("today"), wed);
        add(&db, "Stuck", Some("todo"), None, mon);
        update_task(&db, "#5", &Patch { status: Some("blocked"), blocked_reason: Some("no access"), ..Default::default() }, mon).unwrap();
        add_note(&db, "Mon: login shipped", Some("report"), None, None, mon + 7_200_000).unwrap();

        let titles = |v: &Value| v.as_array().unwrap().iter().map(|t| t["title"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        let y = facts(&db, "last_workday", wed).unwrap();
        assert_eq!(y["window"]["from"], iso_local(start_of_day(mon))); // Tuesday was quiet, so Monday
        let from = y["window"]["from"].as_str().unwrap();
        assert!(from.starts_with("2026-10-26T00:00:00.000") && !from.ends_with('Z'), "{from}"); // local, with its offset
        assert_eq!(titles(&y["done"]), ["Ship login"]);

        let t = facts(&db, "today", wed).unwrap();
        assert_eq!(titles(&t["doing"]), ["Fix crash"]);
        assert_eq!(titles(&t["overdue"]), ["Old thing"]);
        assert_eq!(titles(&t["due_today"]), ["Due today"]);
        assert_eq!(t["blocked"][0]["blocked_reason"], "no access");
        assert_eq!(t["last_report"]["text"], "Mon: login shipped");
    }

    #[test]
    fn migration_3_upgrades_a_version_2_board_in_place() {
        let file = env::temp_dir().join(format!("huddle-upgrade3-{}.db", std::process::id()));
        let _ = fs::remove_file(&file);
        {
            let old = Connection::open(&file).unwrap();
            old.execute_batch(&format!("{}\n{}\nPRAGMA user_version = 2;", MIGRATIONS[0], MIGRATIONS[1])).unwrap();
            old.execute("INSERT INTO tasks (title, created_at, updated_at, recur, due_at) VALUES ('Pay rent', 1, 1, 'monthly', ?1)", [at("2026-01-31T18:00")]).unwrap();
        }
        let db = open_db(&file.to_string_lossy()).unwrap();
        assert_eq!(db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0)).unwrap(), MIGRATIONS.len() as i64);
        // an old repeating task has no anchor day yet; it falls back to its due date's day
        let t = update_task(&db, "1", &Patch { status: Some("done"), ..Default::default() }, at("2026-01-31T19:00")).unwrap();
        let next = get_task(&db, t.next.unwrap()).unwrap();
        assert_eq!(next.due_at, Some(at("2026-02-28T18:00")));
        let (of, day): (Option<i64>, Option<i64>) =
            db.query_row("SELECT repeat_of, recur_day FROM tasks WHERE id = ?1", [next.id], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!((of, day), (Some(1), Some(31)));
        drop(db);
        for ext in ["", "-wal", "-shm"] {
            let _ = fs::remove_file(format!("{}{ext}", file.to_string_lossy()));
        }
    }

    fn remove_board(file: &Path) {
        for ext in ["", "-wal", "-shm"] {
            let _ = fs::remove_file(format!("{}{ext}", file.to_string_lossy()));
        }
    }

    /// Opens `file` from `n` threads at the same moment, each with its own connection, as several sessions would.
    fn open_at_once(file: &Path, n: usize) -> Vec<Result<i64>> {
        let start = std::sync::Arc::new(std::sync::Barrier::new(n));
        let handles: Vec<_> = (0..n)
            .map(|_| {
                let (start, file) = (start.clone(), file.to_string_lossy().into_owned());
                std::thread::spawn(move || {
                    start.wait();
                    let db = open_db(&file)?;
                    Ok(db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))?)
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    }

    #[test]
    fn many_sessions_opening_a_new_or_older_board_at_once_all_succeed() {
        let known = MIGRATIONS.len() as i64;
        for round in 0..10 {
            let file = env::temp_dir().join(format!("huddle-race-{}-{round}.db", std::process::id()));
            remove_board(&file);
            if round % 2 == 1 {
                // an older board: only migration 1, as huddle 0.6 left it
                let old = Connection::open(&file).unwrap();
                old.execute_batch(&format!("{}\nPRAGMA user_version = 1;", MIGRATIONS[0])).unwrap();
            }
            for r in open_at_once(&file, 8) {
                assert_eq!(r.map_err(|e| e.0).unwrap(), known, "round {round}");
            }
            remove_board(&file);
        }
    }

    #[test]
    fn a_board_from_a_newer_huddle_is_refused_untouched() {
        let file = env::temp_dir().join(format!("huddle-newer-{}.db", std::process::id()));
        remove_board(&file);
        let newer = MIGRATIONS.len() as i64 + 1;
        {
            let db = open_db(&file.to_string_lossy()).unwrap();
            db.execute_batch(&format!("PRAGMA user_version = {newer};")).unwrap();
        }
        let e = open_db(&file.to_string_lossy()).unwrap_err().0;
        assert!(e.contains(&format!("newer huddle (schema {newer}")) && e.contains("upgrade huddle"), "{e}");
        let check = Connection::open(&file).unwrap();
        assert_eq!(check.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0)).unwrap(), newer);
        drop(check);
        remove_board(&file);
    }

    #[test]
    fn a_failed_commit_rolls_back() {
        let db = db();
        db.execute_batch("CREATE TABLE a (id INTEGER PRIMARY KEY); CREATE TABLE b (a_id INTEGER REFERENCES a(id) DEFERRABLE INITIALLY DEFERRED);").unwrap();
        // a deferred foreign key is only checked at COMMIT, so the COMMIT itself fails
        assert!(tx(&db, || Ok(db.execute("INSERT INTO b VALUES (99)", [])?)).is_err());
        assert!(db.is_autocommit()); // not left inside the failed transaction
        add(&db, "Still works", None, None, 1);
    }

    #[test]
    fn no_home_is_an_error_not_a_relative_path() {
        use std::ffi::OsString;
        let with_config = |vars: &'static [(&'static str, &'static str)], config: Option<&str>| {
            db_file_from(move |k| vars.iter().find(|v| v.0 == k).map(|v| OsString::from(v.1)), config, false).map(|(f, _)| f)
        };
        let with = |vars| with_config(vars, None);
        assert!(with(&[]).unwrap_err().0.contains("HOME"));
        assert!(with(&[("HOME", "")]).is_err());
        assert!(with(&[("XDG_DATA_HOME", "relative/data")]).is_err()); // a relative XDG_DATA_HOME doesn't count
        let home = with(&[("USERPROFILE", "/u/me")]).unwrap();
        assert!(Path::new(&home).starts_with("/u/me") && home.ends_with("scrum.db"), "{home}");
    }

    #[test]
    fn the_config_file_chooses_the_board_unless_scrum_db_is_set() {
        use std::ffi::OsString;
        let with = |vars: &'static [(&'static str, &'static str)], config: Option<&str>| {
            db_file_from(move |k| vars.iter().find(|v| v.0 == k).map(|v| OsString::from(v.1)), config, false)
        };
        assert_eq!(with(&[("HOME", "/u/me")], Some("/b/mine.db")).unwrap(), ("/b/mine.db".to_string(), "config"));
        assert_eq!(with(&[], Some("/b/mine.db")).unwrap(), ("/b/mine.db".to_string(), "config")); // no HOME needed
        assert_eq!(with(&[("SCRUM_DB", "/b/env.db")], Some("/b/mine.db")).unwrap(), ("/b/env.db".to_string(), "SCRUM_DB"));
        assert_eq!(with(&[("HOME", "/u/me")], None).unwrap().1, "default");
    }

    #[test]
    fn scrum_db_must_be_absolute_like_the_config_files_db() {
        use std::ffi::OsString;
        let with = |vars: &'static [(&'static str, &'static str)], windows: bool| {
            db_file_from(move |k| vars.iter().find(|v| v.0 == k).map(|v| OsString::from(v.1)), None, windows).map(|(f, _)| f).map_err(|e| e.0)
        };
        // a relative SCRUM_DB would start a new board in every folder
        assert!(with(&[("SCRUM_DB", "board.db"), ("HOME", "/u/me")], false).unwrap_err().contains("SCRUM_DB must be an absolute path"));
        assert!(with(&[("SCRUM_DB", "boards/b.db")], true).unwrap_err().contains("absolute path"));
        assert_eq!(with(&[("SCRUM_DB", ":memory:")], false).unwrap(), ":memory:"); // tests use a board that lasts one run
        assert_eq!(with(&[("SCRUM_DB", "/b/env.db")], false).unwrap(), "/b/env.db");
        assert!(with(&[("SCRUM_DB", "~/b.db"), ("HOME", "/u/me")], false).unwrap().ends_with("b.db"));
        // on Windows: a drive letter or network path, a Git Bash path read as its drive, nothing on "the current drive"
        assert_eq!(with(&[("SCRUM_DB", r"C:\b\env.db")], true).unwrap(), r"C:\b\env.db");
        assert_eq!(with(&[("SCRUM_DB", "/c/hudtest/x.db")], true).unwrap(), r"C:\hudtest\x.db");
        assert!(with(&[("SCRUM_DB", r"\boards\env.db")], true).unwrap_err().contains("drive letter"));
    }

    #[test]
    fn facts_and_report_count_every_open_task() {
        let db = db();
        let now = at("2026-10-28T10:00");
        for i in 0..250 {
            add(&db, &format!("Task {i}"), None, Some("2026-10-27"), now);
        }
        let f = facts(&db, "today", now).unwrap();
        assert_eq!((f["todo_count"].as_u64(), f["overdue"].as_array().unwrap().len()), (Some(250), 250));
        let r = report(&db, "today", now).unwrap();
        assert_eq!((r["totals"]["open"].as_u64(), r["totals"]["overdue"].as_u64()), (Some(250), Some(250)));
        assert_eq!(r["carry_over"].as_array().unwrap().len(), 250);
    }

    #[test]
    fn cycle_time_leaves_out_tasks_never_seen_in_doing() {
        let db = db();
        let (mon, h) = (at("2026-10-26T10:00"), 3_600_000);
        add(&db, "Created done", Some("done"), None, mon);
        add(&db, "Straight to done", None, None, mon);
        update_task(&db, "2", &Patch { status: Some("done"), ..Default::default() }, mon + h).unwrap();
        add(&db, "Worked on", None, None, mon);
        update_task(&db, "3", &Patch { status: Some("doing"), ..Default::default() }, mon + h).unwrap();
        update_task(&db, "3", &Patch { status: Some("done"), ..Default::default() }, mon + 5 * h).unwrap();
        let r = report(&db, "today", mon + 6 * h).unwrap();
        assert_eq!(r["totals"]["done"], 3);
        assert_eq!(r["cycle_time_hours"], json!({ "tasks": 1, "median": 4.0, "average": 4.0 }));
    }

    #[test]
    fn search_reads_v2_q4_and_s3_as_text_and_escapes_wildcards() {
        let db = db();
        for t in ["Plan Q4", "Ship checkout v2", "Move to S3", "Cut 50% of cost", "rename user_id", "Plain"] {
            add(&db, t, None, None, 1);
        }
        let find = |q| list_tasks(&db, &Filter { query: Some(q), ..Default::default() }, 2).unwrap().into_iter().map(|t| t.title).collect::<Vec<_>>();
        assert_eq!(find("v2"), ["Ship checkout v2"]);
        assert_eq!(find("Q4"), ["Plan Q4"]);
        assert_eq!(find("s3"), ["Move to S3"]);
        assert_eq!(find("#2"), ["Ship checkout v2"]);
        assert_eq!(find("O-3"), ["Move to S3"]);
        assert_eq!(find("50%"), ["Cut 50% of cost"]);
        assert_eq!(find("%"), ["Cut 50% of cost"]);
        assert_eq!(find("r_i"), ["rename user_id"]);
        assert!(find("_").len() == 1 && find("\\").is_empty());
        for not_id in ["v2", "Q4", "S3"] {
            assert!(parse_id(not_id).is_err(), "{not_id}");
        }
    }

    #[test]
    fn sprint_none_lists_tasks_in_no_sprint() {
        let db = db();
        let mon = at("2026-10-26T09:00");
        add_sprint(&db, "Sprint 1", None, None, None, None, mon).unwrap();
        add_task(&db, &NewTask { title: "In sprint", sprint: Some("current"), ..Default::default() }, mon).unwrap();
        add(&db, "Loose", None, None, mon);
        let titles = list_tasks(&db, &Filter { sprint: Some("none"), ..Default::default() }, mon).unwrap().into_iter().map(|t| t.title).collect::<Vec<_>>();
        assert_eq!(titles, ["Loose"]);
    }

    #[test]
    fn week_windows_are_seven_calendar_days() {
        let db = db();
        let now = at("2026-11-04T10:00");
        let f = facts(&db, "week", now).unwrap();
        assert_eq!(f["window"]["from"], iso_local(at("2026-10-29T00:00")));
        let r = report(&db, "week", now).unwrap();
        assert_eq!(r["window"]["from"], iso_local(at("2026-10-29T00:00")));
    }

    #[test]
    fn monthly_repeats_keep_their_day_of_the_month() {
        let db = db();
        add_task(&db, &NewTask { title: "Pay rent", recur: Some("monthly"), due: Some("2027-01-31"), ..Default::default() }, at("2027-01-01T10:00")).unwrap();
        let mut id = 1;
        let mut dues = vec![];
        for done in ["2027-01-31T09:00", "2027-02-28T09:00", "2027-03-31T09:00"] {
            id = update_task(&db, &id.to_string(), &Patch { status: Some("done"), ..Default::default() }, at(done)).unwrap().next.unwrap();
            dues.push(get_task(&db, id).unwrap().due_at);
        }
        assert_eq!(dues, [Some(at("2027-02-28T18:00")), Some(at("2027-03-31T18:00")), Some(at("2027-04-30T18:00"))]);
        // moving one copy's due date keeps the day; setting the repeat again with it moves the day
        update_task(&db, &id.to_string(), &Patch { due: Some("2027-05-15"), ..Default::default() }, at("2027-04-01T09:00")).unwrap();
        let next = update_task(&db, &id.to_string(), &Patch { status: Some("done"), ..Default::default() }, at("2027-05-15T09:00")).unwrap().next.unwrap();
        assert_eq!(get_task(&db, next).unwrap().due_at, Some(at("2027-06-30T18:00")));
        update_task(&db, &next.to_string(), &Patch { due: Some("2027-06-15"), recur: Some("monthly"), ..Default::default() }, at("2027-06-01T09:00")).unwrap();
        let next = update_task(&db, &next.to_string(), &Patch { status: Some("done"), ..Default::default() }, at("2027-06-15T09:00")).unwrap().next.unwrap();
        assert_eq!(get_task(&db, next).unwrap().due_at, Some(at("2027-07-15T18:00")));
    }

    #[test]
    fn a_task_created_blocked_needs_a_reason() {
        let db = db();
        let e = add_task(&db, &NewTask { title: "Stuck", status: Some("blocked"), ..Default::default() }, 1).unwrap_err().0;
        assert!(e.contains("reason"), "{e}");
        let t = add_task(&db, &NewTask { title: "Stuck", status: Some("blocked"), blocked_reason: Some("no keys"), ..Default::default() }, 1).unwrap();
        assert_eq!(t.blocked_reason.as_deref(), Some("no keys"));
        // a reason on a task that isn't blocked is refused rather than dropped (IC-7)
        assert!(add_task(&db, &NewTask { title: "Fine", blocked_reason: Some("no keys"), ..Default::default() }, 1).is_err());
    }

    #[test]
    fn repeat_copies_keep_their_parent_and_sprint() {
        let db = db();
        let mon = at("2026-10-26T09:00");
        add_sprint(&db, "Sprint 1", None, Some("2026-10-26"), Some("2026-10-30"), None, mon).unwrap();
        add(&db, "Release", None, None, mon);
        add_task(&db, &NewTask { title: "Daily check", recur: Some("daily"), parent: Some("1"), sprint: Some("1"), ..Default::default() }, mon).unwrap();
        let copy = update_task(&db, "2", &Patch { status: Some("done"), ..Default::default() }, mon).unwrap().next.unwrap();
        let c = get_task(&db, copy).unwrap();
        assert_eq!((c.parent_id, c.sprint_id), (Some(1), Some(1)));
        // its sprint closed: the next copy goes in the sprint running now, or none
        close_sprint(&db, "1", None, mon + DAY).unwrap();
        let copy2 = update_task(&db, &copy.to_string(), &Patch { status: Some("done"), ..Default::default() }, mon + DAY).unwrap().next.unwrap();
        assert_eq!(get_task(&db, copy2).unwrap().sprint_id, None);
        add_sprint(&db, "Sprint 2", None, None, None, None, mon + DAY).unwrap();
        update_task(&db, &copy2.to_string(), &Patch { sprint: Some("1"), ..Default::default() }, mon + DAY).unwrap();
        let copy3 = update_task(&db, &copy2.to_string(), &Patch { status: Some("done"), ..Default::default() }, mon + 2 * DAY).unwrap().next.unwrap();
        assert_eq!(get_task(&db, copy3).unwrap().sprint_id, Some(2));
    }

    #[test]
    fn sprints_that_ended_unclosed_show_as_over() {
        let db = db();
        let mon = at("2026-10-26T09:00");
        add_sprint(&db, "Sprint 1", None, Some("2026-10-26"), Some("2026-10-30"), None, mon).unwrap();
        let next_mon = at("2026-11-02T09:00");
        for v in [facts(&db, "today", next_mon).unwrap(), report(&db, "today", next_mon).unwrap()] {
            assert_eq!((v["sprints"][0]["name"].as_str(), v["sprints"][0]["state"].as_str()), (Some("Sprint 1"), Some("over")));
        }
        assert_eq!(list_sprints(&db, false, next_mon).unwrap()[0]["state"], "over");
        let e = sprint_detail(&db, "current", next_mon).unwrap_err().0;
        assert!(e.contains("#1") && e.contains("isn't closed") && e.contains("sprint close 1"), "{e}");
        close_sprint(&db, "1", None, next_mon).unwrap();
        assert!(facts(&db, "today", next_mon).unwrap()["sprints"].as_array().unwrap().is_empty());
    }

    #[test]
    fn scope_added_mid_sprint_shows_from_the_day_it_came_in() {
        let db = db();
        let (mon, h) = (at("2026-10-26T09:00"), 3_600_000);
        add_sprint(&db, "Sprint 1", None, Some("2026-10-26"), Some("2026-10-30"), None, mon).unwrap();
        add_task(&db, &NewTask { title: "A", points: Some("3"), sprint: Some("current"), ..Default::default() }, mon).unwrap();
        add_task(&db, &NewTask { title: "B", points: Some("2"), ..Default::default() }, mon).unwrap();
        update_task(&db, "2", &Patch { sprint: Some("1"), ..Default::default() }, mon + 26 * h).unwrap(); // joins Tuesday
        update_task(&db, "1", &Patch { status: Some("done"), ..Default::default() }, mon + 27 * h).unwrap();
        let d = sprint_detail(&db, "1", mon + 50 * h).unwrap();
        assert_eq!((d["planned"].as_i64(), d["added"].as_i64(), d["scope"].as_i64()), (Some(3), Some(2), Some(5)));
        let day = |i: usize, k: &str| d["burndown"][i][k].as_i64().unwrap();
        assert_eq!((day(0, "scope"), day(1, "scope"), day(1, "done"), day(1, "remaining")), (3, 5, 3, 2));
        assert_eq!(d["burndown"][0]["ideal"], json!(2.4)); // the ideal line is drawn from what was planned
    }

    #[test]
    fn a_sprint_can_be_edited_reopened_and_rolled_into_the_next() {
        let db = db();
        let (mon, h) = (at("2026-10-26T09:00"), 3_600_000);
        add_sprint(&db, "Sprint 12", None, Some("2026-10-26"), Some("+14d"), Some("Ship"), mon).unwrap();
        for t in ["Done one", "Open one", "Open two"] {
            add_task(&db, &NewTask { title: t, points: Some("3"), sprint: Some("current"), ..Default::default() }, mon).unwrap();
        }
        update_task(&db, "1", &Patch { status: Some("done"), ..Default::default() }, mon + h).unwrap();
        let e = update_sprint(&db, "1", &SprintPatch { name: Some("Sprint 12b"), end: Some("+7d"), ..Default::default() }, mon).unwrap();
        assert_eq!((e["name"].as_str(), e["ends"].as_str()), (Some("Sprint 12b"), Some("Sun 1 Nov")));
        assert!(update_sprint(&db, "1", &SprintPatch { end: Some("2026-10-01"), ..Default::default() }, mon).unwrap_err().0.contains("end after"));
        assert!(update_sprint(&db, "1", &SprintPatch { reopen: true, ..Default::default() }, mon).unwrap_err().0.contains("isn't closed"));
        update_sprint(&db, "1", &SprintPatch { name: Some("Sprint 12"), ..Default::default() }, mon).unwrap();
        // closed after it ended: the next sprint starts today, as long as the last one, and the open work moves
        let c = close_sprint(&db, "1", Some("new"), at("2026-11-03T09:00")).unwrap();
        assert_eq!((c["moved"].as_array().unwrap().len(), c["into"]["name"].as_str()), (2, Some("Sprint 13")));
        assert_eq!((c["into"]["starts"].as_str(), c["into"]["ends"].as_str()), (Some("Tue 3 Nov"), Some("Mon 9 Nov")));
        assert_eq!(get_task(&db, 2).unwrap().sprint_id, Some(2));
        assert_eq!(get_task(&db, 1).unwrap().sprint_id, Some(1)); // done work stays
        // the new sprint's capacity comes from the closed one: 3 points done
        let d = sprint_detail(&db, "2", at("2026-11-03T10:00")).unwrap();
        assert_eq!(d["capacity"], json!({ "unit": "points", "average_done": 3.0, "from_sprints": 1, "done_each": [3] }));
        assert_eq!(d["planned"], 6); // rolled-over work was there from its first day
        // reopen, then roll into an open sprint by id; never into itself or a closed one
        update_sprint(&db, "1", &SprintPatch { reopen: true, ..Default::default() }, at("2026-11-03T11:00")).unwrap();
        assert!(close_sprint(&db, "1", Some("1"), at("2026-11-03T12:00")).unwrap_err().0.contains("same sprint"));
        close_sprint(&db, "2", None, at("2026-11-03T12:00")).unwrap();
        assert!(close_sprint(&db, "1", Some("2"), at("2026-11-03T12:00")).unwrap_err().0.contains("reopen it first"));
        assert_eq!(next_name("Checkout"), "Checkout 2");
        assert_eq!(next_name("Q4 sprint 9"), "Q4 sprint 10");
    }

    #[test]
    fn closing_a_closed_sprint_is_refused() {
        let db = db();
        let mon = at("2026-10-26T09:00");
        add_sprint(&db, "Sprint 1", None, None, None, None, mon).unwrap();
        close_sprint(&db, "1", None, mon).unwrap();
        let e = close_sprint(&db, "1", None, mon + DAY).unwrap_err().0;
        assert!(e.contains("already closed"), "{e}");
        let closed: i64 = db.query_row("SELECT closed_at FROM sprints WHERE id = 1", [], |r| r.get(0)).unwrap();
        assert_eq!(closed, mon); // not overwritten
    }

    #[test]
    fn streak_counts_workdays_only_and_has_no_cap() {
        let db = db();
        // something done every day, weekends too, for 100 days up to Wed 28 Oct
        let now = at("2026-10-28T20:00");
        let mut day = start_of_day(now);
        let mut workdays = 0;
        for _ in 0..100 {
            add(&db, "Win", Some("done"), None, day + 10 * 3_600_000);
            workdays += u64::from(crate::time::is_workday_in(day, &crate::config::get().workdays));
            day = start_of_day(day - 1);
        }
        assert_eq!(report(&db, "today", now).unwrap()["streak_days"], workdays);
        assert_eq!(workdays, 72);
    }

    #[test]
    fn sprint_end_given_as_a_length_is_that_many_days() {
        let db = db();
        let mon = at("2026-10-26T09:00");
        let s = add_sprint(&db, "Two weeks", None, Some("2026-10-26"), Some("+14d"), None, mon).unwrap();
        assert_eq!((s["starts"].as_str(), s["ends"].as_str()), (Some("Mon 26 Oct"), Some("Sun 8 Nov")));
        let s = add_sprint(&db, "Default", None, Some("2026-10-26"), None, None, mon).unwrap();
        assert_eq!(s["ends"], "Sun 8 Nov");
        let s = add_sprint(&db, "Date", None, Some("2026-10-26"), Some("2026-11-08"), None, mon).unwrap();
        assert_eq!(s["ends"], "Sun 8 Nov");
    }

    #[test]
    fn bad_values_give_errors_not_panics_or_1970() {
        let db = db();
        assert!(add_task(&db, &NewTask { title: "x", points: Some("1001"), ..Default::default() }, 1).unwrap_err().0.contains("0 to 1000"));
        assert!(add_task(&db, &NewTask { title: "x", points: Some("99999999999999999999"), ..Default::default() }, 1).is_err());
        assert!(add_task(&db, &NewTask { title: "x", due: Some("+999999999999d"), ..Default::default() }, 1).unwrap_err().0.contains("too far"));
        assert!(add_sprint(&db, "x", None, None, Some("+999999999999d"), None, 1).is_err());
        assert_eq!(add_task(&db, &NewTask { title: "x", points: Some("1000"), ..Default::default() }, 1).unwrap().points, Some(1000));
    }

    #[test]
    fn a_status_change_with_delete_or_restore_is_still_a_status_event() {
        let db = db();
        add(&db, "A", None, None, 1);
        update_task(&db, "1", &Patch { status: Some("doing"), delete: true, ..Default::default() }, 2).unwrap();
        update_task(&db, "1", &Patch { status: Some("done"), restore: true, ..Default::default() }, 3).unwrap();
        let kinds: Vec<(String, String)> = db
            .prepare("SELECT type, payload FROM events WHERE task_id = 1 ORDER BY id")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        let kinds: Vec<&str> = kinds.iter().map(|k| k.0.as_str()).collect();
        assert_eq!(kinds, ["task.add", "task.status", "task.delete", "task.status", "task.restore"]);
    }

    #[test]
    fn subtask_loops_and_deleted_parents_are_refused() {
        let db = db();
        for t in ["A", "B", "C", "Gone"] {
            add(&db, t, None, None, 1);
        }
        update_task(&db, "2", &Patch { parent: Some("1"), ..Default::default() }, 2).unwrap(); // B under A
        update_task(&db, "3", &Patch { parent: Some("2"), ..Default::default() }, 2).unwrap(); // C under B
        let e = update_task(&db, "1", &Patch { parent: Some("3"), ..Default::default() }, 2).unwrap_err().0; // A under C: a loop
        assert!(e.contains("subtask"), "{e}");
        assert!(update_task(&db, "1", &Patch { parent: Some("2"), ..Default::default() }, 2).is_err());
        assert!(update_task(&db, "1", &Patch { parent: Some("1"), ..Default::default() }, 2).is_err());
        update_task(&db, "4", &Patch { delete: true, ..Default::default() }, 2).unwrap();
        assert!(update_task(&db, "1", &Patch { parent: Some("4"), ..Default::default() }, 2).unwrap_err().0.contains("deleted"));
        assert!(add_task(&db, &NewTask { title: "D", parent: Some("4"), ..Default::default() }, 2).is_err());
        // keeping the parent it has is fine, even after that parent is deleted (an undo does this)
        update_task(&db, "2", &Patch { delete: true, ..Default::default() }, 3).unwrap();
        assert_eq!(update_task(&db, "3", &Patch { parent: Some("2"), title: Some("C2"), ..Default::default() }, 3).unwrap().parent_id, Some(2));
    }

    #[test]
    fn reopening_or_finishing_a_repeating_task_again_never_duplicates_it() {
        let db = db();
        let fri = at("2026-10-30T10:00");
        add_task(&db, &NewTask { title: "Weekly sync", recur: Some("weekly"), due: Some("2026-10-30T09:00"), ..Default::default() }, fri).unwrap();
        let open = || list_tasks(&db, &Filter::default(), fri).unwrap().into_iter().map(|t| t.id).collect::<Vec<_>>();
        let to = |status| update_task(&db, "1", &Patch { status: Some(status), ..Default::default() }, fri).unwrap();
        let copy = to("done").next.unwrap();
        assert_eq!(open(), [copy]);
        to("doing"); // reopened (an undo does this): the untouched copy goes away
        assert_eq!(open(), [1]);
        assert_eq!(to("done").next, Some(copy)); // finished again: the same copy comes back
        assert_eq!(open(), [copy]);
        // once someone has worked on the copy, reopening leaves it alone, and finishing again reuses it
        update_task(&db, &copy.to_string(), &Patch { priority: Some("high"), ..Default::default() }, fri).unwrap();
        to("todo");
        assert_eq!(open().len(), 2);
        assert_eq!(to("done").next, Some(copy));
        let total: i64 = db.query_row("SELECT COUNT(*) FROM tasks", [], |r| r.get(0)).unwrap();
        assert_eq!(total, 2);
    }

    #[test]
    fn finishing_again_rebuilds_the_copy_from_the_task_as_it_is_now() {
        let db = db();
        let fri = at("2026-10-30T10:00");
        add_task(&db, &NewTask { title: "Weekly sync", recur: Some("weekly"), due: Some("2026-10-30T09:00"), tags: Some("team"), ..Default::default() }, fri).unwrap();
        let copy = update_task(&db, "1", &Patch { status: Some("done"), ..Default::default() }, fri).unwrap().next.unwrap();
        assert_eq!(get_task(&db, copy).unwrap().due_at, Some(at("2026-11-06T09:00")));
        update_task(&db, "1", &Patch { status: Some("doing"), ..Default::default() }, fri).unwrap(); // the copy is withdrawn
        // a fortnight later the task has a new title, rule, sprint and tags, and the old copy's due date is past
        let later = at("2026-11-13T12:00");
        add_sprint(&db, "S1", None, Some("2026-11-09"), Some("+14d"), None, later).unwrap();
        let p = Patch { title: Some("Daily sync"), recur: Some("daily"), sprint: Some("1"), tags: Some("standup"), ..Default::default() };
        update_task(&db, "1", &p, later).unwrap();
        let again = update_task(&db, "1", &Patch { status: Some("done"), ..Default::default() }, later).unwrap().next.unwrap();
        assert_eq!(again, copy); // the same copy, not a second one
        let c = get_task(&db, copy).unwrap();
        assert_eq!((c.title.as_str(), c.recur.as_deref(), c.status.as_str(), c.deleted_at), ("Daily sync", Some("daily"), "todo", None));
        assert_eq!((c.sprint_id, c.tags.clone()), (get_task(&db, 1).unwrap().sprint_id, vec!["standup".to_string()]));
        assert_eq!(c.due_at, Some(at("2026-11-14T09:00"))); // the next turn of the new rule, after now
    }

    #[test]
    fn moving_a_monthly_copys_due_date_and_back_keeps_its_day() {
        let db = db();
        add_task(&db, &NewTask { title: "Pay rent", recur: Some("monthly"), due: Some("2027-01-31"), ..Default::default() }, at("2027-01-01T10:00")).unwrap();
        let copy = update_task(&db, "1", &Patch { status: Some("done"), ..Default::default() }, at("2027-01-31T09:00")).unwrap().next.unwrap();
        let feb28 = get_task(&db, copy).unwrap().due_at;
        assert_eq!(feb28, Some(at("2027-02-28T18:00")));
        let c = copy.to_string();
        update_task(&db, &c, &Patch { due: Some("2027-03-03"), ..Default::default() }, at("2027-02-01T09:00")).unwrap();
        update_task(&db, &c, &Patch { due: Some(&crate::time::fmt_local_iso(feb28.unwrap())), ..Default::default() }, at("2027-02-01T09:01")).unwrap(); // the undo
        let next = update_task(&db, &c, &Patch { status: Some("done"), ..Default::default() }, at("2027-02-28T09:00")).unwrap().next.unwrap();
        assert_eq!(get_task(&db, next).unwrap().due_at, Some(at("2027-03-31T18:00")));
    }

    #[test]
    fn a_configured_work_week_drives_weekday_repeats_and_the_streak() {
        let sun_to_thu = [true, true, true, true, false, false, true];
        let thu = at("2026-10-29T18:00");
        // a "weekdays" repeat done on Thursday comes back on Sunday, not Friday
        assert_eq!(next_due_in("weekdays", thu, thu, None, &sun_to_thu), at("2026-11-01T18:00"));
        assert_eq!(next_due_in("weekdays", thu, thu, None, &[true, true, true, true, true, false, false]), at("2026-10-30T18:00"));
        let only_sat = [false, false, false, false, false, true, false];
        assert_eq!(next_due_in("weekdays", thu, thu, None, &only_sat), at("2026-10-31T18:00"));
        // done Sun 25, Mon 26 and Wed 28 Oct; Tue 27 quiet. Today is Sat 31: Fri and Sat are days off.
        let db = db();
        for d in ["2026-10-25T10:00", "2026-10-26T10:00", "2026-10-28T10:00", "2026-10-29T10:00"] {
            add(&db, "Win", Some("done"), None, at(d));
        }
        let sat = at("2026-10-31T12:00");
        assert_eq!(streak_in(&db, sat, &sun_to_thu).unwrap(), 2); // Wed, Thu; the quiet Tuesday breaks it
        assert_eq!(streak_in(&db, sat, &[true; 7]).unwrap(), 0); // with every day a workday, quiet Friday breaks it
    }

    /// A board with one of everything: a project, a sprint, tags, a subtask whose parent came later, a repeat and its
    /// copy, notes, time, a deleted task, and the events all that left.
    fn full_board(now: i64) -> Connection {
        let db = db();
        let dir = env::temp_dir();
        add_project(&db, "web", &dir.to_string_lossy(), false).unwrap();
        add_sprint(&db, "Sprint 1", Some("web"), Some("2026-10-26"), Some("+14d"), Some("Ship, then rest"), now).unwrap();
        let child = add(&db, "Write tests", Some("todo"), Some("fri"), now);
        let t = |title, p: NewTask| add_task(&db, &NewTask { title, ..p }, now).unwrap();
        let parent =
            t("Checkout, \"v2\"", NewTask { project: Some("web"), sprint: Some("current"), points: Some("3"), tags: Some("pay,=sum(a1)"), ..Default::default() });
        update_task(&db, &child.id.to_string(), &Patch { parent: Some(&parent.id.to_string()), ..Default::default() }, now).unwrap();
        let daily = t("Stand-up", NewTask { recur: Some("daily"), due: Some("today 9:30"), ..Default::default() });
        update_task(&db, &daily.id.to_string(), &Patch { status: Some("done"), ..Default::default() }, now).unwrap(); // makes the copy
        let gone = add(&db, "Old idea", None, None, now);
        update_task(&db, &gone.id.to_string(), &Patch { delete: true, ..Default::default() }, now).unwrap();
        let child_id = child.id.to_string();
        let w = t(
            "Waiting",
            NewTask {
                status: Some("blocked"),
                blocked_reason: Some("design, then\nsign-off"),
                blocked_by: Some(&child_id),
                criteria: Some("Signed off\nLogged"),
                ..Default::default()
            },
        );
        update_task(&db, &w.id.to_string(), &Patch { check: Some("2"), ..Default::default() }, now).unwrap();
        add_note(&db, "Stripe, not Adyen", Some("decision"), Some(&parent.id.to_string()), Some("web"), now).unwrap();
        start_timer(&db, &parent.id.to_string(), now).unwrap();
        stop_timer(&db, now + 3_600_000).unwrap();
        db
    }

    /// An export without the moment it was made, for comparing two boards.
    fn dump(db: &Connection) -> Value {
        let mut v = export_json(db, 0).unwrap();
        v["events"] = json!(v["events"].as_array().unwrap().iter().filter(|e| e["type"] != "board.import").collect::<Vec<_>>());
        v
    }

    #[test]
    fn a_json_export_restores_into_an_empty_board_exactly() {
        let now = at("2026-10-28T10:00");
        let db = full_board(now);
        let v = export_json(&db, now).unwrap();
        assert_eq!((v["huddle_export"].as_i64(), v["schema"].as_i64()), (Some(EXPORT_VERSION), Some(MIGRATIONS.len() as i64)));
        assert_eq!(v["tasks"].as_array().unwrap().len(), 6); // the deleted one and the repeat's copy included
        assert_eq!(v["tasks"][1]["tags"], json!(["=sum(a1)", "pay"]));
        let fresh = open_db(":memory:").unwrap();
        // through text, as the CLI does
        let r = import(&fresh, &serde_json::from_str(&v.to_string()).unwrap(), false, false, now).unwrap();
        assert_eq!((r["imported"]["tasks"].as_i64(), r["ids_kept"].as_bool()), (Some(6), Some(true)));
        assert_eq!(dump(&fresh), dump(&db));
        assert_eq!(get_task(&fresh, 1).unwrap().parent_id, Some(2)); // a parent that came after its subtask
        // importing again is refused: the board isn't empty any more
        let again = import(&fresh, &v, false, false, now).unwrap_err().0;
        assert!(again.contains("isn't empty") && again.contains("--merge"), "{again}");
    }

    #[test]
    fn merging_adds_rows_with_new_ids_and_keeps_their_links() {
        let now = at("2026-10-28T10:00");
        let v = export_json(&full_board(now), now).unwrap();
        let db = db();
        add_project(&db, "web", &env::temp_dir().to_string_lossy(), false).unwrap();
        add(&db, "Already here", None, None, now);
        let r = import(&db, &v, true, false, now).unwrap();
        assert_eq!((r["merged"].as_bool(), r["ids_kept"].as_bool()), (Some(true), Some(false)));
        assert_eq!(list_projects(&db).unwrap().len(), 1); // "web" is the same project
        let tasks = list_tasks(&db, &Filter { status: Some("all"), limit: Some(100), ..Default::default() }, now).unwrap();
        let find = |title: &str| tasks.iter().find(|t| t.title == title).unwrap().clone();
        let (child, parent) = (find("Write tests"), find("Checkout, \"v2\""));
        assert_eq!((child.id, child.parent_id), (2, Some(parent.id))); // new ids, same link
        assert_eq!(parent.project.as_deref(), Some("web"));
        assert!(parent.sprint_id.is_some() && parent.tags == ["=sum(a1)", "pay"]);
        let standup = |status: &str| tasks.iter().find(|t| t.title == "Stand-up" && t.status == status).unwrap().id;
        let repeat_of: Option<i64> = db.query_row("SELECT repeat_of FROM tasks WHERE id = ?1", [standup("todo")], |r| r.get(0)).unwrap();
        assert_eq!(repeat_of, Some(standup("done"))); // the copy still knows which task it repeats
        let note: i64 = db.query_row("SELECT task_id FROM notes", [], |r| r.get(0)).unwrap();
        let spent: i64 = db.query_row("SELECT task_id FROM time_entries", [], |r| r.get(0)).unwrap();
        assert_eq!((note, spent), (parent.id, parent.id));
        assert_eq!(find("Waiting").blocked_by, [child.id]); // a dependency follows its task's new id
        assert_eq!(find("Waiting").criteria, [("Signed off".to_string(), false), ("Logged".to_string(), true)]);
    }

    #[test]
    fn a_task_with_criteria_not_met_cant_be_done() {
        let db = db();
        let now = at("2026-10-28T10:00");
        let t = add_task(&db, &NewTask { title: "Ship login", criteria: Some("Works on mobile\n\nDocs, updated"), ..Default::default() }, now).unwrap();
        assert_eq!(t.criteria, [("Works on mobile".to_string(), false), ("Docs, updated".to_string(), false)]);
        assert_eq!(t.view()["criteria"][1], json!({ "n": 2, "text": "Docs, updated", "met": false }));
        assert_eq!(t.brief()["criteria"], "0/2 met");
        let upd = |p: Patch| update_task(&db, "1", &p, now);
        let e = upd(Patch { status: Some("done"), ..Default::default() }).unwrap_err().0;
        assert!(e.contains("2 of its acceptance criteria aren't met") && e.contains("1. Works on mobile; 2. Docs, updated"), "{e}");
        assert_eq!(get_task(&db, 1).unwrap().status, "todo"); // nothing changed
        let t = upd(Patch { check: Some("2"), ..Default::default() }).unwrap();
        assert_eq!(t.met(), 1);
        assert_eq!(task_history(&db, 1, 1).unwrap()[0].2["fields"], json!(["criteria"]));
        assert!(upd(Patch { check: Some("3"), ..Default::default() }).unwrap_err().0.contains("1 to 2"));
        // replacing keeps what was met, by text
        let t = upd(Patch { criteria: Some("Docs, updated\nReviewed"), ..Default::default() }).unwrap();
        assert_eq!(t.criteria, [("Docs, updated".to_string(), true), ("Reviewed".to_string(), false)]);
        // checking and finishing in one call works
        let t = upd(Patch { check: Some("all"), status: Some("done"), ..Default::default() }).unwrap();
        assert_eq!(t.status, "done");
        let t = upd(Patch { status: Some("doing"), uncheck: Some("1"), ..Default::default() }).unwrap();
        assert_eq!(t.met(), 1);
        upd(Patch { criteria: Some("none"), ..Default::default() }).unwrap();
        assert!(upd(Patch { check: Some("1"), ..Default::default() }).unwrap_err().0.contains("no acceptance criteria"));
        assert_eq!(upd(Patch { status: Some("done"), ..Default::default() }).unwrap().status, "done");
        // a repeat's copy starts with the same criteria, none met
        let r = add_task(&db, &NewTask { title: "Weekly backup", recur: Some("weekly"), criteria: Some("Copied"), ..Default::default() }, now).unwrap();
        let done = update_task(&db, &r.id.to_string(), &Patch { check: Some("1"), status: Some("done"), ..Default::default() }, now).unwrap();
        assert_eq!(get_task(&db, done.next.unwrap()).unwrap().criteria, [("Copied".to_string(), false)]);
    }

    #[test]
    fn migration_6_adds_the_inbox_to_a_board_in_use_and_loses_nothing() {
        let file = env::temp_dir().join(format!("huddle-upgrade6-{}.db", std::process::id()));
        let _ = fs::remove_file(&file);
        {
            let old = Connection::open(&file).unwrap();
            old.execute_batch(&format!("{}\nPRAGMA user_version = 5;", MIGRATIONS[..5].join("\n"))).unwrap();
            old.execute_batch(
                "INSERT INTO tasks (title, created_at, updated_at) VALUES ('Old', 1, 1);
                 INSERT INTO tags VALUES (1, 'kept'); INSERT INTO time_entries (task_id, started_at, ended_at) VALUES (1, 1, 60001);",
            )
            .unwrap();
            assert!(old.execute("INSERT INTO tasks (title, status, created_at, updated_at) VALUES ('x', 'inbox', 1, 1)", []).is_err());
        }
        let other = Connection::open(&file).unwrap(); // a second process with the board open across the upgrade
        let db = open_db(&file.to_string_lossy()).unwrap();
        assert_eq!(db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0)).unwrap(), MIGRATIONS.len() as i64);
        let t = add(&db, "Idea from the shower", Some("inbox"), None, 2);
        assert_eq!(t.status, "inbox");
        let old = get_task(&db, 1).unwrap();
        assert_eq!((old.tags, old.spent), (vec!["kept".to_string()], 60_000));
        assert_eq!(db.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0)).unwrap(), "ok");
        other.execute("INSERT INTO tasks (title, status, created_at, updated_at) VALUES ('From the other', 'inbox', 3, 3)", []).unwrap();
        assert!(db.execute("UPDATE tasks SET status = 'someday' WHERE id = 1", []).is_err(), "the check still holds");
        drop((db, other));
        let _ = fs::remove_file(&file);
    }

    #[test]
    fn the_inbox_is_open_work_that_facts_list_and_next_task_skips() {
        let db = db();
        let now = at("2026-10-28T10:00");
        add(&db, "Look into Sentry", Some("inbox"), None, now);
        add(&db, "Write the docs", None, None, now);
        let f = facts(&db, "today", now).unwrap();
        assert_eq!(f["inbox"][0]["title"], "Look into Sentry");
        assert_eq!(list_tasks(&db, &Filter::default(), now).unwrap().len(), 2); // open, after todo
        assert_eq!(list_tasks(&db, &Filter::default(), now).unwrap()[1].status, "inbox");
        assert_eq!(next_task(&db, None, None, 5, now).unwrap()["ready"], 1); // not triaged yet
    }

    #[test]
    fn a_task_waits_for_others_and_never_in_a_loop() {
        let db = db();
        let now = at("2026-10-28T10:00");
        let (a, b, c) = (add(&db, "Design", None, None, now), add(&db, "Build", None, None, now), add(&db, "Ship", None, None, now));
        let upd = |id: i64, by: &str| update_task(&db, &id.to_string(), &Patch { blocked_by: Some(by), ..Default::default() }, now);
        let t = upd(b.id, "#1").unwrap();
        assert_eq!((t.blocked_by.clone(), t.waiting_on.clone()), (vec![1], vec![1]));
        assert_eq!(t.view()["waiting_on"], json!(["#1"]));
        upd(c.id, "2, #1").unwrap();
        assert!(upd(a.id, "3").unwrap_err().0.contains("already waits on #1"), "a loop through #2");
        assert!(upd(a.id, "1").unwrap_err().0.contains("itself"));
        assert!(upd(a.id, "99").unwrap_err().0.contains("no task #99"));
        // done: still listed, no longer waited on
        update_task(&db, "1", &Patch { status: Some("done"), ..Default::default() }, now).unwrap();
        let t = get_task(&db, b.id).unwrap();
        assert_eq!((t.blocked_by, t.waiting_on), (vec![1], vec![]));
        // a change is logged once, and setting the same list again is no change
        let before = task_history(&db, c.id, 50).unwrap().len();
        upd(c.id, "1,2").unwrap();
        assert_eq!(task_history(&db, c.id, 50).unwrap().len(), before);
        upd(c.id, "none").unwrap();
        assert!(get_task(&db, c.id).unwrap().blocked_by.is_empty());
        assert_eq!(task_history(&db, c.id, 1).unwrap()[0].2["fields"], json!(["blocked_by"]));
        // a deleted blocker doesn't hold anything up, and can't be added
        upd(c.id, "2").unwrap();
        update_task(&db, "2", &Patch { delete: true, ..Default::default() }, now).unwrap();
        assert!(get_task(&db, c.id).unwrap().waiting_on.is_empty());
        assert!(upd(a.id, "2").unwrap_err().0.contains("deleted"));
    }

    #[test]
    fn next_task_picks_the_most_urgent_ready_work_and_says_why() {
        let db = db();
        let now = at("2026-10-28T10:00");
        let t = |title, p: NewTask| add_task(&db, &NewTask { title, ..p }, now).unwrap();
        let low = t("Tidy the readme", NewTask { priority: Some("low"), ..Default::default() });
        let api = t("Build the API", NewTask { priority: Some("high"), ..Default::default() });
        let ui = t("Build the UI", NewTask { priority: Some("urgent"), blocked_by: Some("2"), ..Default::default() });
        let late = t("Send the invoice", NewTask { due: Some("2026-10-26"), ..Default::default() });
        t("Waiting on legal", NewTask { status: Some("blocked"), blocked_reason: Some("legal"), priority: Some("urgent"), ..Default::default() });
        let parent = t("Launch", NewTask { priority: Some("urgent"), ..Default::default() });
        t("Launch: tweet", NewTask { parent: Some("6"), ..Default::default() });
        let n = next_task(&db, None, None, 10, now).unwrap();
        assert_eq!(n["next"]["id"], fmt_id(late.id), "{n:#}"); // overdue beats priority
        assert!(n["next"]["why"][0].as_str().unwrap().starts_with("overdue since"), "{n:#}");
        let order: Vec<&str> = n["then"].as_array().unwrap().iter().map(|t| t["id"].as_str().unwrap()).collect();
        // the API holds up the UI, so it comes before the urgent subtask-less work; the UI waits; Launch has open subtasks
        assert_eq!(order, [fmt_id(api.id), "#7".into(), fmt_id(low.id)], "{n:#}");
        assert!(n["then"][0]["why"].as_array().unwrap().iter().any(|w| w == "1 task is waiting on it"), "{n:#}");
        assert_eq!(n["waiting"][0]["id"], fmt_id(ui.id));
        assert_eq!(n["ready"], 4);
        assert!(!order.contains(&fmt_id(parent.id).as_str()));
        // work already started comes first among equals
        update_task(&db, &low.id.to_string(), &Patch { status: Some("doing"), ..Default::default() }, now).unwrap();
        let n = next_task(&db, None, None, 10, now).unwrap();
        assert!(n["then"].as_array().unwrap().iter().any(|t| t["id"] == fmt_id(low.id) && t["why"].as_array().unwrap().iter().any(|w| w == "already started")));
        // nothing ready: no next, and the waiting still listed
        let empty = open_db(":memory:").unwrap();
        let n = next_task(&empty, None, None, 3, now).unwrap();
        assert!(n["next"].is_null() && n["then"] == json!([]));
    }

    #[test]
    fn merging_the_same_export_twice_is_refused_unless_forced() {
        let now = at("2026-10-28T10:00");
        let v = export_json(&full_board(now), now).unwrap();
        let db = db();
        add(&db, "Already here", None, None, now);
        import(&db, &v, true, false, now).unwrap();
        let count = || db.query_row("SELECT COUNT(*) FROM tasks", [], |r| r.get::<_, i64>(0)).unwrap();
        let after_one = count();
        let e = import(&db, &v, true, false, now).unwrap_err().0;
        assert!(e.contains("already imported") && e.contains("--force"), "{e}");
        assert_eq!(count(), after_one); // nothing added
        import(&db, &v, true, true, now).unwrap(); // asked for: done
        assert_eq!(count(), after_one * 2 - 1);
        // a board restored from the export already has it, so merging it in again is refused too
        let restored = db_with(&v, now);
        assert!(import(&restored, &v, true, false, now).unwrap_err().0.contains("already imported"));
    }

    fn db_with(v: &Value, now: i64) -> Connection {
        let db = db();
        import(&db, v, false, false, now).unwrap();
        db
    }

    #[test]
    fn a_merged_running_timer_stops_at_the_export_time_so_one_timer_runs() {
        let now = at("2026-10-28T10:00");
        let source = db();
        add(&source, "Theirs", None, None, now);
        start_timer(&source, "1", now).unwrap(); // still running when exported
        let taken = now + 3_600_000;
        let v = export_json(&source, taken).unwrap();
        let db = db();
        add(&db, "Mine", None, None, now);
        start_timer(&db, "1", now + 60_000).unwrap();
        import(&db, &v, true, false, now + 7_200_000).unwrap();
        let open: i64 = db.query_row("SELECT COUNT(*) FROM time_entries WHERE ended_at IS NULL", [], |r| r.get(0)).unwrap();
        assert_eq!(open, 1);
        assert_eq!(running_timer(&db).unwrap().map(|t| t.1), Some(1)); // the board's own timer keeps running
        let ended: i64 = db.query_row("SELECT ended_at FROM time_entries WHERE task_id = 2", [], |r| r.get(0)).unwrap();
        assert_eq!(ended, taken); // the merged one counts up to the export, not up to now
    }

    #[test]
    fn a_bad_export_is_refused_and_changes_nothing() {
        let now = at("2026-10-28T10:00");
        let db = db();
        let fails = |v: Value, with: &str| {
            let e = import(&db, &v, false, false, now).unwrap_err().0;
            assert!(e.contains(with), "{e}");
            assert!(board_is_empty(&db).unwrap(), "a failed import left rows behind");
        };
        fails(json!({ "tasks": [] }), "isn't a huddle JSON export");
        fails(json!({ "huddle_export": 2 }), "format 2");
        fails(json!({ "huddle_export": 1, "schema": 99 }), "newer huddle");
        let good = json!({ "id": 1, "title": "A", "created_at": 1, "updated_at": 1 });
        fails(json!({ "huddle_export": 1, "tasks": [good, { "id": 2, "title": "B", "created_at": 1, "updated_at": 1, "colour": "red" }] }), "no column \"colour\"");
        fails(json!({ "huddle_export": 1, "tasks": [good, { "id": 2, "title": "B", "status": "someday", "created_at": 1, "updated_at": 1 }] }), "CHECK");
        fails(json!({ "huddle_export": 1, "tasks": [{ "title": "No id" }] }), "has no id");
        fails(json!({ "huddle_export": 1, "notes": {} }), "must be a list");
    }

    #[test]
    fn csv_and_markdown_exports_read_well() {
        let now = at("2026-10-28T10:00");
        let db = full_board(now);
        let csv = export_csv(&db).unwrap();
        let lines: Vec<&str> = csv.trim_end().split("\r\n").collect(); // records end in CRLF; a line break inside a field is quoted
        assert_eq!(lines[0], "id,title,status,priority,project,sprint,parent,points,due,tags,repeats,created,done,blocked_reason,description");
        assert_eq!(lines.len(), 6); // the header and five live tasks; the deleted one is left out
        // tags are joined with a comma, which a tag can't contain, so the cell splits back exactly
        assert!(lines[2].starts_with("2,\"Checkout, \"\"v2\"\"\",doing,normal,web,Sprint 1,,3,,\"'=sum(a1),pay\","), "{}", lines[2]);
        update_task(&db, "1", &Patch { tags: Some("a;b, c"), ..Default::default() }, now).unwrap();
        let csv = export_csv(&db).unwrap();
        assert!(csv.split("\r\n").nth(1).unwrap().contains(",\"a;b,c\","), "{csv}");
        assert!(lines[1].starts_with("1,Write tests,todo,normal,,,2,,2026-10-30T18:00:00.000"), "{}", lines[1]);
        assert_eq!(csv_field("-1"), "'-1");
        assert_eq!(csv_field("a\nb"), "\"a\nb\"");
        let md = export_md(&db, now).unwrap();
        for part in [
            "# huddle board",
            "4 open, 1 done",
            "## Blocked (1)",
            "## Doing (1)",
            "## Todo (2)",
            "blocked: design, then sign-off",
            "- [ ] #2 Checkout, \"v2\" (web, sprint Sprint 1, 3 pt, `=sum(a1)`, `pay`)",
            "- [x] #3 Stand-up",
            "## Sprints",
            "- Sprint 1 (Mon 26 Oct to Sun 8 Nov): Ship, then rest",
            "## Projects",
            "- web: `",
        ] {
            assert!(md.contains(part), "missing {part:?} in\n{md}");
        }
        assert!(!md.contains("Old idea"));
    }

    #[test]
    fn backup_is_a_consistent_copy_that_never_overwrites() {
        let now = at("2026-10-28T10:00");
        let dir = env::temp_dir().join(format!("huddle-backup-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let board = dir.join("scrum.db");
        let db = open_db(&board.to_string_lossy()).unwrap();
        add(&db, "Keep me", None, None, now);
        let b = backup(&db, None, now).unwrap();
        let file = PathBuf::from(b["file"].as_str().unwrap());
        // next to the board, which SQLite names by its real path (/private/var on macOS for /var)
        assert_eq!(file.file_name().unwrap().to_string_lossy(), format!("scrum-backup-{}.db", crate::time::stamp(now)));
        assert_eq!(fs::canonicalize(file.parent().unwrap()).unwrap(), fs::canonicalize(&dir).unwrap());
        assert_eq!(b["tasks"], 1);
        assert_eq!(get_task(&open_db(&file.to_string_lossy()).unwrap(), 1).unwrap().title, "Keep me");
        // a second backup in the same second gets its own name instead of an error
        let second = backup(&db, None, now).unwrap();
        assert!(second["file"].as_str().unwrap().ends_with(&format!("scrum-backup-{}-2.db", crate::time::stamp(now))), "{second}");
        assert_eq!(second["tasks"], 1);
        let named = dir.join("sub").join("mine.db");
        assert_eq!(backup(&db, Some(&named.to_string_lossy()), now).unwrap()["tasks"], 1);
        assert!(backup(&db, Some(&named.to_string_lossy()), now).unwrap_err().0.contains("already exists")); // a name given is never overwritten
        assert!(backup(&open_db(":memory:").unwrap(), None, now).unwrap_err().0.contains("--out"));
        drop(db);
        let _ = fs::remove_dir_all(&dir);
    }
}
