// MCP server over stdio: the same board, as tools Claude calls directly. Newline-delimited JSON-RPC 2.0.
use crate::board::{self, Error, Filter, Kind, NewTask, NoteFilter, PERIODS, Patch, Result, STATUSES, Task, err};
use crate::time::now;
use rusqlite::Connection;
use serde_json::{Map, Value, json};
use std::io::{self, BufRead, Write};

/// The protocol versions this server speaks, newest first. A client asking for one of them gets it; any other gets
/// the newest one older than what it asked for, or the newest of all. 2025-03-26 isn't one: it requires JSON-RPC
/// batches, which this server doesn't take (2025-06-18 dropped them), so a client asking for it gets 2024-11-05.
pub const VERSIONS: [&str; 3] = ["2025-11-25", "2025-06-18", "2024-11-05"];
/// Tool results carry `structuredContent` from this version on.
const STRUCTURED_FROM: &str = "2025-06-18";
/// Tools whose answer can be a list, so they declare no outputSchema (structured content has to be an object).
const LIST_RESULTS: [&str; 3] = ["list_projects", "list_sprints", "remind"];
const DATES: &str = "2026-10-31, 2026-10-31T09:30, today, tomorrow 9:30, fri, next fri, eow, eom, +2h, +3d, +2w, +1mo. A date with no time means the end of the workday (18:00 unless the config file sets end_of_day).";
const INSTRUCTIONS: &str = "Huddle is the user's personal scrum board. Facts come from the board, words come from you: \
never invent a task, commit or blocker. When you start, finish, hand off for review or get blocked on work that matches \
a task on the board, move that task and say so in one line. Ask before creating or changing more than one task at a time.";

/// The skill is the one place the rituals are written; the prompts are its sections.
const SKILL: &str = include_str!("../skills/scrum/SKILL.md");
/// (prompt name, the start of its heading in SKILL.md, description)
const PROMPTS: [(&str, &str, &str); 7] = [
    ("standup", "Stand-up", "Yesterday, today and blockers, ready to paste into Teams or Slack"),
    ("plan_today", "Plan today", "Pick at most 5 tasks for today, then move them to doing once agreed"),
    ("end_of_day", "End of day", "What got done, what carries over, and save it as a report for tomorrow's stand-up"),
    ("weekly_review", "Weekly review", "Done, slipped and next for the week"),
    ("report", "Report", "A report for today, the week, the month or a range, with charts, from the board's numbers"),
    ("plan_sprint", "Sprint planning", "Propose a sprint: name, dates, goal and tasks, then start it once agreed"),
    ("sprint_review", "Sprint review", "How the sprint is going, and closing it"),
];

/// A ritual's section of SKILL.md: from its heading to the next heading.
fn ritual(heading: &str) -> Option<String> {
    let lines: Vec<&str> = SKILL.lines().collect();
    let start = lines.iter().position(|l| l.strip_prefix("### ").is_some_and(|h| h.starts_with(heading)))?;
    let end = lines[start + 1..].iter().position(|l| l.starts_with("## ") || l.starts_with("### ")).map_or(lines.len(), |n| start + 1 + n);
    Some(lines[start..end].join("\n").trim().to_string())
}

pub fn serve(db: &Connection) -> Result<()> {
    let mut session = Session::new(db);
    let mut out = io::stdout().lock();
    let mut input = io::stdin().lock();
    let mut buf = vec![];
    loop {
        buf.clear();
        if input.read_until(b'\n', &mut buf)? == 0 {
            return Ok(());
        }
        if let Some(reply) = session.handle_bytes(&buf) {
            writeln!(out, "{reply}")?;
            out.flush()?;
        }
    }
}

/// The version to answer `initialize` with: the client's when this server speaks it, else the newest one older than
/// it (a client knows the versions before its own), else the newest.
fn negotiate(asked: &str) -> &'static str {
    VERSIONS.iter().find(|v| **v == asked).or_else(|| VERSIONS.iter().find(|v| **v < asked)).copied().unwrap_or(VERSIONS[0])
}

fn error(id: Value, code: i64, message: impl Into<String>) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message.into() } })
}

/// One connection: the board and the protocol version agreed in `initialize`.
pub struct Session<'a> {
    db: &'a Connection,
    version: &'static str,
}

impl<'a> Session<'a> {
    pub fn new(db: &'a Connection) -> Self {
        Session { db, version: VERSIONS[0] }
    }

    /// One line as it was read: a line that isn't UTF-8 gets a parse error (-32700), and the server goes on.
    pub fn handle_bytes(&mut self, line: &[u8]) -> Option<Value> {
        let line = match std::str::from_utf8(line) {
            Ok(l) => l.trim(),
            Err(e) => return Some(error(Value::Null, -32700, format!("the message isn't valid UTF-8 ({e})"))),
        };
        if line.is_empty() { None } else { self.handle(line) }
    }

    /// One JSON-RPC message in, at most one reply out: notifications and responses get none.
    pub fn handle(&mut self, line: &str) -> Option<Value> {
        let msg: Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(e) => return Some(error(Value::Null, -32700, e.to_string())),
        };
        // one object per line: batches were dropped from MCP in 2025-06-18, and bare values aren't messages
        let Value::Object(msg) = msg else {
            return Some(error(Value::Null, -32600, "a message must be one JSON-RPC object; batches are not supported"));
        };
        let method = msg.get("method");
        let Some(id) = msg.get("id") else {
            return None; // a notification (or a response with no id): nothing to answer
        };
        if !(id.is_string() || id.is_i64() || id.is_u64()) {
            return Some(error(Value::Null, -32600, "a request id must be a string or an integer, not null"));
        }
        let id = id.clone();
        let Some(method) = method else {
            // a client's answer to a request: this server sends none, so there is nothing to do
            if msg.contains_key("result") || msg.contains_key("error") {
                return None;
            }
            return Some(error(id, -32600, "a request needs a method"));
        };
        let Some(method) = method.as_str() else { return Some(error(id, -32600, "method must be a string")) };
        if msg.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
            return Some(error(id, -32600, "jsonrpc must be \"2.0\""));
        }
        let empty = Value::Object(Map::new());
        let params = match msg.get("params") {
            None | Some(Value::Null) => &empty,
            Some(p @ Value::Object(_)) => p,
            Some(_) => return Some(error(id, -32602, "params must be an object")),
        };
        let result = match method {
            "initialize" => {
                let asked = params["protocolVersion"].as_str().unwrap_or("");
                self.version = negotiate(asked);
                json!({
                    "protocolVersion": self.version,
                    "capabilities": { "tools": { "listChanged": false }, "prompts": { "listChanged": false }, "resources": { "listChanged": false } },
                    "serverInfo": { "name": "huddle", "version": env!("CARGO_PKG_VERSION") },
                    "instructions": INSTRUCTIONS,
                })
            }
            "ping" => json!({}),
            "tools/list" => {
                let mut tools = offered();
                // every other tool always answers with an object, which comes back as structuredContent too
                if self.version >= STRUCTURED_FROM {
                    for t in tools.as_array_mut().into_iter().flatten().filter(|t| !LIST_RESULTS.iter().any(|l| t["name"] == *l)) {
                        t["outputSchema"] = json!({ "type": "object" });
                    }
                }
                json!({ "tools": tools })
            }
            "tools/call" => match self.call_tool(params) {
                Ok(r) => r,
                Err((code, message)) => return Some(error(id, code, message)),
            },
            "prompts/list" => json!({ "prompts": prompts() }),
            "resources/list" => json!({ "resources": [{
                "uri": BOARD_URI,
                "name": "board",
                "title": "The huddle board",
                "description": "The board at a glance: open tasks per status, doing, blocked, review, the inbox, overdue, due today, the task to do next, sprints and any running timer",
                "mimeType": "application/json",
            }] }),
            "resources/templates/list" => json!({ "resourceTemplates": [] }),
            "resources/read" => match params["uri"].as_str() {
                Some(BOARD_URI) => match board::board_summary(self.db, now()) {
                    Ok(v) => json!({ "contents": [{ "uri": BOARD_URI, "mimeType": "application/json", "text": v.to_string() }] }),
                    Err(e) => return Some(error(id, -32603, e.0)),
                },
                Some(u) => return Some(error(id, -32002, format!("Resource not found: {u}"))),
                None => return Some(error(id, -32602, "resources/read needs a uri")),
            },
            "prompts/get" => match get_prompt(params) {
                Ok(r) => r,
                Err(message) => return Some(error(id, -32602, message)),
            },
            m => return Some(error(id, -32601, format!("unknown method {m}"))),
        };
        Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
    }

    /// A tool's answer. A request that names no known tool or sends arguments that aren't an object is a protocol
    /// error (-32602); bad values inside the arguments come back as a tool error Claude can read and fix, as the
    /// spec asks; the board failing is an internal error (-32603).
    fn call_tool(&self, params: &Value) -> std::result::Result<Value, (i64, String)> {
        let Some(name) = params["name"].as_str() else { return Err((-32602, "tools/call needs a tool name".into())) };
        if !TOOLS.contains(&name) {
            return Err((-32602, format!("Unknown tool: {name}")));
        }
        if !offers(name) {
            return Err((-32602, format!("{name} isn't offered: the config file sets mcp_tools = \"lean\"; set it to \"all\", or run `huddle` on the command line")));
        }
        let empty = Value::Object(Map::new());
        let args = match &params["arguments"] {
            Value::Null => &empty,
            a @ Value::Object(_) => a,
            _ => return Err((-32602, "arguments must be an object".into())),
        };
        if let Err(message) = check_args(name, args) {
            return Ok(json!({ "content": [{ "type": "text", "text": message }], "isError": true }));
        }
        match call(self.db, name, args) {
            Ok(v) => {
                let mut r = json!({ "content": [{ "type": "text", "text": v.to_string() }] });
                // structured content has to be an object, so lists of projects or sprints stay text only
                if v.is_object() && self.version >= STRUCTURED_FROM {
                    r["structuredContent"] = v;
                }
                Ok(r)
            }
            Err(e) if e.1 == Kind::Invalid => Ok(json!({ "content": [{ "type": "text", "text": e.0 }], "isError": true })),
            Err(e) => Err((-32603, e.0)),
        }
    }
}

/// One JSON-RPC message, answered on a fresh session (the newest protocol version).
#[cfg(test)]
pub fn handle(db: &Connection, line: &str) -> Option<Value> {
    Session::new(db).handle(line)
}

fn prompts() -> Value {
    PROMPTS
        .iter()
        .map(|(name, heading, description)| {
            json!({
                "name": name,
                "title": heading,
                "description": description,
                "arguments": [{ "name": "extra", "description": "Anything to add, like \"also mention the outage\"", "required": false }],
            })
        })
        .collect()
}

fn get_prompt(params: &Value) -> std::result::Result<Value, String> {
    let name = params["name"].as_str().ok_or("prompts/get needs a prompt name")?;
    let (_, heading, description) = PROMPTS.iter().find(|p| p.0 == name).ok_or_else(|| format!("Unknown prompt: {name}"))?;
    let section = ritual(heading).ok_or_else(|| format!("the {name} ritual is missing from the skill"))?;
    let mut text = format!("Run this huddle ritual now with the huddle tools. Facts come from the board, words come from you.\n\n{section}");
    match &params["arguments"]["extra"] {
        Value::String(x) if !x.trim().is_empty() => text.push_str(&format!("\n\nThe user adds: {}", x.trim())),
        Value::Null | Value::String(_) => {}
        _ => return Err("the extra argument must be a string".into()),
    }
    Ok(json!({ "description": description, "messages": [{ "role": "user", "content": { "type": "text", "text": text } }] }))
}

/// A tool's arguments, read strictly: a value of the wrong type is an error, not quietly ignored.
struct Args<'a>(&'a Value);

impl Args<'_> {
    /// Strings and numbers are taken as their text; booleans, arrays and objects are refused.
    fn s(&self, k: &str) -> Result<Option<String>> {
        match &self.0[k] {
            Value::Null => Ok(None),
            Value::String(s) => Ok(Some(s.clone())),
            Value::Number(n) => Ok(Some(n.to_string())),
            _ => err(format!("{k} must be a string")),
        }
    }
    fn need(&self, k: &str) -> Result<String> {
        self.s(k)?.filter(|v| !v.trim().is_empty()).ok_or_else(|| Error::invalid(format!("missing {k}")))
    }
    /// true or false, also as the strings "true" and "false".
    fn flag(&self, k: &str) -> Result<Option<bool>> {
        match &self.0[k] {
            Value::Null => Ok(None),
            Value::Bool(b) => Ok(Some(*b)),
            Value::String(s) if s.trim().eq_ignore_ascii_case("true") => Ok(Some(true)),
            Value::String(s) if s.trim().eq_ignore_ascii_case("false") => Ok(Some(false)),
            v => err(format!("{k} must be true or false, got {v}")),
        }
    }
    /// ["a", "b"] (each one line) or a string with one per line: for criteria, whose text may hold commas.
    fn lines(&self, k: &str) -> Result<Option<String>> {
        match &self.0[k] {
            Value::Array(t) => {
                let mut items = vec![];
                for x in t {
                    match x.as_str() {
                        Some(s) if s.contains('\n') => return err(format!("an item of {k} is one line; give each on its own")),
                        Some(s) => items.push(s),
                        None => return err(format!("{k} must be strings, got {x}")),
                    }
                }
                Ok(Some(items.join("\n")))
            }
            _ => self.s(k),
        }
    }

    /// ["a", "b"] or "a, b". In a list, every item must be a string (or, for ids, a number) without a comma (a comma
    /// separates them).
    fn list(&self, k: &str) -> Result<Option<String>> {
        match &self.0[k] {
            Value::Array(t) => {
                let mut items = vec![];
                for x in t {
                    match x {
                        Value::String(s) if s.contains(',') => return err(format!("an item of {k} can't contain a comma: \"{s}\"; give each on its own")),
                        Value::String(s) => items.push(s.clone()),
                        Value::Number(n) if k != "tags" => items.push(n.to_string()),
                        _ => return err(format!("{k} must be strings, got {x}")),
                    }
                }
                Ok(Some(items.join(",")))
            }
            _ => self.s(k),
        }
    }
}

const BOARD_URI: &str = "huddle://board";

/// The tools a lean server offers (`mcp_tools = "lean"` in the config file): daily work, without sprints, timers,
/// projects or reports, which the CLI still covers.
const LEAN: [&str; 8] = ["add_task", "move_task", "update_task", "list_tasks", "get_task", "next_task", "add_note", "facts"];

fn offers(name: &str) -> bool {
    offers_in(crate::config::get().mcp_tools, name)
}

fn offers_in(mode: &str, name: &str) -> bool {
    mode != "lean" || LEAN.contains(&name)
}

/// The tools this server lists: all of them, or the lean set.
fn offered() -> Value {
    tools().as_array().into_iter().flatten().filter(|t| t["name"].as_str().is_some_and(offers)).cloned().collect()
}

pub const TOOLS: [&str; 21] = [
    "add_task",
    "move_task",
    "update_task",
    "list_tasks",
    "get_task",
    "next_task",
    "add_note",
    "list_notes",
    "add_project",
    "list_projects",
    "facts",
    "report",
    "add_sprint",
    "list_sprints",
    "sprint",
    "close_sprint",
    "update_sprint",
    "start_timer",
    "stop_timer",
    "remind",
    "log_time",
];

fn call(db: &Connection, name: &str, a: &Value) -> Result<Value> {
    let a = Args(a);
    let (project, due, priority, status, description) = (a.s("project")?, a.s("due")?, a.s("priority")?, a.s("status")?, a.s("description")?);
    let (sprint, points, parent, repeats, tags, reason) = (a.s("sprint")?, a.s("points")?, a.s("parent")?, a.s("repeats")?, a.list("tags")?, a.s("reason")?);
    let blocked_by = a.list("blocked_by")?;
    let criteria = a.lines("criteria")?;
    let (check, uncheck) = (a.list("check")?, a.list("uncheck")?);
    let n = now();
    Ok(match name {
        "add_task" => board::add_task(
            db,
            &NewTask {
                title: &a.need("title")?,
                project: project.as_deref(),
                due: due.as_deref(),
                priority: priority.as_deref(),
                status: status.as_deref(),
                blocked_reason: reason.as_deref(),
                description: description.as_deref(),
                sprint: sprint.as_deref(),
                points: points.as_deref(),
                parent: parent.as_deref(),
                recur: repeats.as_deref(),
                tags: tags.as_deref(),
                blocked_by: blocked_by.as_deref(),
                criteria: criteria.as_deref(),
            },
            n,
        )?
        .view(),
        "move_task" => {
            board::update_task(db, &a.need("id")?, &Patch { status: Some(&a.need("status")?), blocked_reason: reason.as_deref(), ..Default::default() }, n)?.view()
        }
        "update_task" => board::update_task(
            db,
            &a.need("id")?,
            &Patch {
                title: a.s("title")?.as_deref(),
                due: due.as_deref(),
                priority: priority.as_deref(),
                project: project.as_deref(),
                status: status.as_deref(),
                blocked_reason: reason.as_deref(),
                description: description.as_deref(),
                delete: a.flag("delete")?.unwrap_or(false),
                restore: a.flag("restore")?.unwrap_or(false),
                sprint: sprint.as_deref(),
                points: points.as_deref(),
                parent: parent.as_deref(),
                recur: repeats.as_deref(),
                tags: tags.as_deref(),
                blocked_by: blocked_by.as_deref(),
                criteria: criteria.as_deref(),
                check: check.as_deref(),
                uncheck: uncheck.as_deref(),
            },
            n,
        )?
        .view(),
        "list_tasks" => {
            let (limit, offset) = board::paging(a.s("limit")?.as_deref(), a.s("offset")?.as_deref(), board::PAGE)?;
            board::list_page(
                db,
                &Filter {
                    status: status.as_deref(),
                    project: project.as_deref(),
                    query: a.s("query")?.as_deref(),
                    due_before: a.s("due_before")?.as_deref(),
                    limit: Some(limit),
                    offset: Some(offset),
                    sprint: sprint.as_deref(),
                    tag: a.s("tag")?.as_deref(),
                    parent: parent.as_deref(),
                    ..Default::default()
                },
                n,
            )?
            .view("tasks", Task::view)
        }
        "get_task" => board::task_detail(db, &a.need("id")?, n)?,
        "next_task" => {
            let (limit, _) = board::paging(a.s("limit")?.as_deref().or(Some("3")), None, 3)?;
            board::next_task(db, project.as_deref(), sprint.as_deref(), limit, n)?
        }
        "add_note" => board::add_note(db, &a.need("content")?, a.s("kind")?.as_deref(), a.s("task")?.as_deref(), project.as_deref(), n)?,
        "list_notes" => {
            let (limit, offset) = board::paging(a.s("limit")?.as_deref(), a.s("offset")?.as_deref(), board::PAGE)?;
            let (task, kind) = (a.s("task")?, a.s("kind")?);
            let f = NoteFilter { task: task.as_deref(), project: project.as_deref(), kind: kind.as_deref(), limit: Some(limit), offset: Some(offset) };
            board::list_notes(db, &f)?.view("notes", board::Note::view)
        }
        "add_project" => {
            let path = match a.s("path")?.filter(|p| !p.is_empty()) {
                Some(p) => std::path::absolute(p)?,
                None => std::env::current_dir()?,
            };
            crate::hooks::add_project(db, &a.need("slug")?, &path, a.flag("hook")?.unwrap_or(true), a.flag("replace")?.unwrap_or(false))?
        }
        "list_projects" => board::list_projects(db)?.into_iter().map(|(slug, path)| json!({ "slug": slug, "path": path })).collect(),
        "facts" => board::facts(db, &a.need("period")?, n)?,
        "report" => board::report(db, a.s("period")?.as_deref().unwrap_or("today"), n)?,
        "add_sprint" => board::add_sprint(db, &a.need("name")?, project.as_deref(), a.s("start")?.as_deref(), a.s("end")?.as_deref(), a.s("goal")?.as_deref(), n)?,
        "list_sprints" => board::list_sprints(db, a.flag("all")?.unwrap_or(false), n)?.into(),
        "sprint" => board::sprint_detail(db, sprint.as_deref().unwrap_or("current"), n)?,
        "close_sprint" => board::close_sprint(db, &a.need("sprint")?, a.s("into")?.as_deref(), n)?,
        "update_sprint" => {
            let (name, goal, start, end) = (a.s("name")?, a.s("goal")?, a.s("start")?, a.s("end")?);
            let p = board::SprintPatch {
                name: name.as_deref(),
                goal: goal.as_deref(),
                start: start.as_deref(),
                end: end.as_deref(),
                reopen: a.flag("reopen")?.unwrap_or(false),
            };
            board::update_sprint(db, &a.need("sprint")?, &p, n)?
        }
        "start_timer" => board::start_timer(db, &a.need("id")?, n)?,
        "stop_timer" => board::stop_timer(db, n)?,
        "remind" => match (a.s("dismiss")?, a.flag("list")?.unwrap_or(false)) {
            (Some(d), _) => board::dismiss_reminder(db, d.parse().map_err(|_| Error::invalid("dismiss is a reminder's number"))?, n)?,
            (None, true) => json!(board::list_reminders(db, false)?),
            (None, false) => board::add_reminder(db, &a.need("text")?, &a.need("when")?, a.s("task")?.as_deref(), n)?,
        },
        "log_time" => {
            let (task, spent, at) = (a.s("id")?, a.s("spent")?, a.s("at")?);
            let entry = match a.s("entry")? {
                Some(e) => Some(e.trim_start_matches('#').parse().map_err(|_| Error::invalid("entry is a number from get_task's time_entries"))?),
                None => None,
            };
            let l = board::TimeLog { task: task.as_deref(), entry, spent: spent.as_deref(), at: at.as_deref(), discard: a.flag("discard")?.unwrap_or(false) };
            board::log_time(db, &l, n)?
        }
        _ => return err(format!("unknown tool {name}")),
    })
}

/// Refuses an argument the tool's schema doesn't list, naming it and the ones it takes, so a typo (`state` for
/// `status`) or an argument meant for another tool fails instead of changing nothing and saying it worked.
fn check_args(name: &str, args: &Value) -> std::result::Result<(), String> {
    let tools = tools();
    let Some(props) = tools.as_array().and_then(|ts| ts.iter().find(|t| t["name"] == name)).and_then(|t| t["inputSchema"]["properties"].as_object()) else {
        return Ok(());
    };
    let unknown: Vec<String> = args.as_object().into_iter().flat_map(Map::keys).filter(|k| !props.contains_key(*k)).map(|k| format!("\"{k}\"")).collect();
    if unknown.is_empty() {
        return Ok(());
    }
    let takes = if props.is_empty() { "no arguments".to_string() } else { props.keys().map(String::as_str).collect::<Vec<_>>().join(", ") };
    Err(format!(
        "invalid params: {name} doesn't take {} {}; it takes {takes}. Nothing was changed",
        if unknown.len() == 1 { "the argument" } else { "the arguments" },
        unknown.join(", ")
    ))
}

fn tools() -> Value {
    let text = |d: &str| json!({ "type": "string", "description": d });
    let priority = json!({ "type": "string", "enum": ["urgent", "high", "normal", "low"] });
    let id = text("Task id: #12, 12 or O-12");
    let read_only = json!({ "readOnlyHint": true });
    let list_status = [STATUSES.as_slice(), &["open", "all", "deleted"]].concat();
    let limit = json!({ "type": ["integer", "string"], "description": "How many to return, 1-500; defaults to 50" });
    let offset = json!({ "type": ["integer", "string"], "description": "How many to skip, for the next page; defaults to 0" });
    let sprint = text("A sprint id (#3) or \"current\" for the one running now");
    let points = json!({ "type": ["integer", "string"], "description": "Story points, a whole number; \"none\" or \"\" clears" });
    let parent = text("The parent task's id, which makes this a subtask; \"none\" or \"\" clears");
    let repeats = json!({ "type": "string", "enum": ["daily", "weekdays", "weekly", "monthly", "none", ""], "description": "Finishing it makes the next copy, due at the next turn; \"none\" or \"\" clears" });
    let tags = json!({ "type": "array", "items": { "type": "string" }, "description": "Tags, like [\"frontend\", \"bug\"]. A tag can't contain a comma" });
    let criteria = json!({ "type": "array", "items": { "type": "string" }, "description": "Acceptance criteria, like [\"Login works on mobile\", \"Docs updated\"]: the task can't be done until each is checked. Replaces the list, keeping which were met; [] clears it" });
    let check = |met: &str| json!({ "type": ["array", "string"], "items": { "type": ["integer", "string"] }, "description": format!("Criteria to mark {met}, by number from 1 (as in criteria[].n), like [1, 3], or \"all\"") });
    let blocked_by = json!({ "type": "array", "items": { "type": ["string", "integer"] }, "description": "The tasks this one waits for, like [\"#3\", \"#4\"]: it isn't ready until they are done. Replaces the list; [] clears it" });
    let mut tools = json!([
        {
            "name": "add_task",
            "description": "Create a task on the board. Returns it with its id (#12). Set project when the work belongs to a registered repo: only then do commits there naming #12 move it.",
            "inputSchema": { "type": "object", "required": ["title"], "properties": {
                "title": text("Short, starts with a verb"),
                "project": text("A registered project slug; set it when working in a registered repo"),
                "due": text(DATES),
                "priority": priority,
                "status": { "type": "string", "enum": STATUSES, "description": "Defaults to todo" },
                "reason": text("Why it is blocked: required when status is blocked, refused with any other status"),
                "description": text("Longer notes"),
                "sprint": sprint,
                "points": points,
                "parent": parent,
                "repeats": repeats,
                "tags": tags,
                "blocked_by": blocked_by,
                "criteria": criteria,
            }},
        },
        {
            "name": "move_task",
            "description": "Move a task to another status: when work on it starts (doing), goes to review, gets blocked (needs a reason) or is finished (done). A task with acceptance criteria not yet checked can't be done: check them with update_task first.",
            "inputSchema": { "type": "object", "required": ["id", "status"], "properties": {
                "id": id,
                "status": { "type": "string", "enum": STATUSES },
                "reason": text("Why it is blocked: required when status is blocked, refused with any other status"),
            }},
        },
        {
            "name": "update_task",
            "description": "Change a task's title, due date, priority, project, description, sprint, points, parent, repeat or tags, or delete or restore it. \"none\" or \"\" clears project, due, sprint, points, parent and repeats.",
            "inputSchema": { "type": "object", "required": ["id"], "properties": {
                "id": id,
                "title": text("New title"),
                "due": text(&format!("{DATES} \"none\" or \"\" clears it.")),
                "priority": priority,
                "project": text("A registered project slug; \"none\" or \"\" clears it"),
                "status": { "type": "string", "enum": STATUSES, "description": "Like move_task" },
                "reason": text("Why it is blocked: with status blocked, or alone while it is blocked; refused otherwise"),
                "description": text("Longer notes"),
                "delete": { "type": "boolean" },
                "restore": { "type": "boolean" },
                "sprint": text("A sprint id, \"current\", or \"none\" or \"\" to take it out of its sprint"),
                "points": points,
                "parent": parent,
                "repeats": repeats,
                "tags": { "type": "array", "items": { "type": "string" }, "description": "Replaces the tags; [] clears them" },
                "blocked_by": blocked_by,
                "criteria": criteria,
                "check": check("met"),
                "uncheck": check("not met"),
            }},
        },
        {
            "name": "list_tasks",
            "description": "Tasks on the board, most urgent first. Open tasks (everything not done) by default; \"all\" adds done ones, \"deleted\" lists the trash (restore with update_task). Returns {tasks, total, offset, has_more}: when has_more is true, ask again with offset to see the rest.",
            "annotations": read_only,
            "inputSchema": { "type": "object", "properties": {
                "status": { "type": "string", "enum": list_status },
                "limit": limit,
                "offset": offset,
                "project": text("A registered project slug"),
                "query": text("Words in the title or description, or a task id (#12, 12 or O-12)"),
                "due_before": text(DATES),
                "sprint": text("A sprint id, \"current\", or \"none\" for tasks in no sprint"),
                "tag": text("Only tasks with this tag"),
                "parent": text("Only the subtasks of this task"),
            }},
        },
        {
            "name": "get_task",
            "description": "One task in full, deleted or not: its details, subtasks, notes, time entries and latest changes.",
            "annotations": read_only,
            "inputSchema": { "type": "object", "required": ["id"], "properties": { "id": id } },
        },
        {
            "name": "next_task",
            "description": "What to work on next: the most urgent open task nothing holds up, with its urgency score and why (priority, due date, already started, tasks waiting on it, the running sprint, age), the next few after it, and the tasks waiting on unfinished work. Use it when the user asks what to do next.",
            "annotations": read_only,
            "inputSchema": { "type": "object", "properties": {
                "project": text("Only this project's tasks"),
                "sprint": text("Only this sprint's tasks: an id or \"current\""),
                "limit": json!({ "type": ["integer", "string"], "description": "How many to list after the next one, 1-20; defaults to 3" }),
            }},
        },
        {
            "name": "add_note",
            "description": "Save a note. Decisions show up in stand-ups; a report is an end-of-day or weekly summary that the next stand-up reads back.",
            "inputSchema": { "type": "object", "required": ["content"], "properties": {
                "content": text("The note"),
                "kind": { "type": "string", "enum": ["note", "decision", "report"], "description": "Defaults to note" },
                "task": id,
                "project": text("A registered project slug"),
            }},
        },
        {
            "name": "list_notes",
            "description": "Notes, decisions and reports, newest first. Returns {notes, total, offset, has_more}.",
            "annotations": read_only,
            "inputSchema": { "type": "object", "properties": {
                "task": text("Only the notes on this task"),
                "project": text("Only the notes in this project"),
                "kind": { "type": "string", "enum": ["note", "decision", "report"] },
                "limit": limit,
                "offset": offset,
            }},
        },
        {
            "name": "add_project",
            "description": "Register a git repo so the user's commits there show up in stand-ups. It also adds a post-commit hook: a commit naming #12 starts task 12, \"fixes #12\" finishes it, but only when task 12 belongs to this project; tasks with no project never move from commits, so GitHub issue numbers in other repos are safe. Fails if the slug is registered to another folder (unless replace) or the folder already has a slug.",
            "inputSchema": { "type": "object", "required": ["slug"], "properties": {
                "slug": text("Short name: a-z, 0-9, . _ -"),
                "path": text("The repo folder; defaults to the folder Claude is working in"),
                "hook": { "type": "boolean", "description": "Add the post-commit hook; defaults to true" },
                "replace": { "type": "boolean", "description": "Move an already registered slug to this folder; defaults to false" },
            }},
        },
        {
            "name": "list_projects",
            "description": "The registered projects and their folders.",
            "annotations": read_only,
            "inputSchema": { "type": "object", "properties": {} },
        },
        {
            "name": "facts",
            "description": "Everything a stand-up, plan, end-of-day or weekly review needs: done, moved, doing, review, blocked, due today, overdue, decisions, the user's commits, the last report, and sprints running or over (ended but not closed: say it needs closing). For last_workday, `formatted` is the whole stand-up written in the user's own format: give it word for word.",
            "annotations": read_only,
            "inputSchema": { "type": "object", "required": ["period"], "properties": {
                "period": { "type": "string", "enum": PERIODS, "description": "last_workday is the most recent day with any activity" },
            }},
        },
        {
            "name": "report",
            "description": "The numbers for a report with charts: totals, the same totals for the period before (previous, with change), tasks done on each of the last 14 days, workday streak, cycle time (doing → done), hours blocked, per-project counts, tasks sitting still in doing/review/blocked, what carries over, and time tracked with untracked gaps.",
            "annotations": read_only,
            "inputSchema": { "type": "object", "properties": {
                "period": text("today (the default), week (the last 7 days), month (the last 30), or a range of whole days like 2026-11-01..2026-11-30"),
            }},
        },
        {
            "name": "add_sprint",
            "description": "Start a sprint: a named, time-boxed set of tasks with a goal. Put tasks in it with add_task or update_task (sprint).",
            "inputSchema": { "type": "object", "required": ["name"], "properties": {
                "name": text("Like \"Sprint 12\" or \"Checkout v2\""),
                "project": text("A registered project slug"),
                "start": text(&format!("First day; defaults to today. {DATES}")),
                "end": text("Last day as a date, or a length from the start like +14d (14 days); defaults to two weeks"),
                "goal": text("What the sprint should achieve"),
            }},
        },
        {
            "name": "list_sprints",
            "description": "Open sprints (or all with all=true), with progress: done and scope (points, or tasks when nothing has points), days left, state (planned, running, or over: its end has passed but it isn't closed yet).",
            "annotations": read_only,
            "inputSchema": { "type": "object", "properties": { "all": { "type": "boolean" } } },
        },
        {
            "name": "sprint",
            "description": "One sprint in detail: progress, its open tasks, scope planned at the start and added since, capacity from past sprints (average_done of the last three closed ones), and a burndown (remaining, scope and done at the end of each day, with the ideal line). Good for sprint charts and reviews.",
            "annotations": read_only,
            "inputSchema": { "type": "object", "properties": { "sprint": text("A sprint id, or \"current\" (the default)") } },
        },
        {
            "name": "close_sprint",
            "description": "Close a sprint (a closed one can't be closed again). With into, its unfinished tasks move on: into a sprint (an id, or \"current\") or \"new\" (the next sprint, same length, named like \"Sprint 13\"); the answer lists them as moved. Without it, they're listed as unfinished, to move by hand.",
            "inputSchema": { "type": "object", "required": ["sprint"], "properties": {
                "sprint": sprint,
                "into": text("Where unfinished work goes: a sprint id, \"current\", or \"new\""),
            }},
        },
        {
            "name": "update_sprint",
            "description": "Change a sprint's name, goal or dates, or reopen a closed one (reopen: true).",
            "inputSchema": { "type": "object", "required": ["sprint"], "properties": {
                "sprint": sprint,
                "name": text("New name"),
                "goal": text("New goal"),
                "start": text(&format!("First day. {DATES}")),
                "end": text("Last day as a date, or a length from the start like +14d"),
                "reopen": { "type": "boolean", "description": "Reopen a closed sprint" },
            }},
        },
        {
            "name": "start_timer",
            "description": "Track time on a task (stops any running timer). A task in backlog or todo moves to doing. Use when the user starts focused work on a task.",
            "inputSchema": { "type": "object", "required": ["id"], "properties": { "id": id } },
        },
        {
            "name": "stop_timer",
            "description": "Stop the running timer; returns this session's time and the task's total. A timer counts at most timer_cap_hours (8 by default) at a stretch; past that the answer has capped, and log_time can fix it.",
            "inputSchema": { "type": "object", "properties": {} },
        },
        {
            "name": "remind",
            "description": "Set a reminder (text and when, optionally on a task); it comes up at the first Claude Code session start once due, and stays listed until dismissed. Or list reminders (list: true), or dismiss one (dismiss: its number).",
            "inputSchema": { "type": "object", "properties": {
                "text": text("What to remind about, one line"),
                "when": text(&format!("When. {DATES}")),
                "task": text("A task it's about: #12"),
                "list": { "type": "boolean", "description": "List reminders not dismissed" },
                "dismiss": { "type": ["integer", "string"], "description": "A reminder's number, to dismiss it" },
            }},
        },
        {
            "name": "log_time",
            "description": "Log time after the fact on a task (id + spent, ending now or starting at), or change or discard an entry (entry + spent, at or discard; get_task lists a task's time_entries with their entry numbers).",
            "inputSchema": { "type": "object", "properties": {
                "id": id,
                "entry": { "type": ["integer", "string"], "description": "A time entry's number, from get_task" },
                "spent": text("How long: 1h30, 45m, 2h"),
                "at": text(&format!("When it started. {DATES}")),
                "discard": { "type": "boolean", "description": "Delete the entry" },
            }},
        },
    ]);
    // every tool says it takes nothing beyond its properties, and check_args holds it to that
    for t in tools.as_array_mut().into_iter().flatten() {
        t["inputSchema"]["additionalProperties"] = false.into();
    }
    tools
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rpc(db: &Connection, method: &str, params: Value) -> Value {
        handle(db, &json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params }).to_string()).unwrap()
    }
    fn tool(db: &Connection, name: &str, args: Value) -> (bool, Value) {
        let r = rpc(db, "tools/call", json!({ "name": name, "arguments": args }))["result"].clone();
        let text = r["content"][0]["text"].as_str().unwrap().to_string();
        (r["isError"] != true, serde_json::from_str(&text).unwrap_or(Value::String(text)))
    }
    fn code(reply: Option<Value>) -> (Value, Value) {
        let r = reply.unwrap();
        (r["id"].clone(), r["error"]["code"].clone())
    }

    #[test]
    fn handshake_lists_tools_and_ignores_notifications() {
        let db = board::open_db(":memory:").unwrap();
        let init = rpc(&db, "initialize", json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "t" } }));
        assert_eq!(init["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(init["result"]["serverInfo"]["name"], "huddle");
        assert_eq!(handle(&db, r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#), None);
        let names: Vec<String> =
            rpc(&db, "tools/list", json!({}))["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap().to_string()).collect();
        assert_eq!(names, TOOLS);
        assert_eq!(rpc(&db, "nope", json!({}))["error"]["code"], -32601);
        assert_eq!(handle(&db, "{not json").unwrap()["error"]["code"], -32700);
    }

    #[test]
    fn the_version_is_the_clients_when_supported_else_the_newest() {
        let db = board::open_db(":memory:").unwrap();
        // 2025-03-26 requires batches, which this server doesn't take: its client gets the version before it (IC-8)
        for (asked, answer) in [
            ("2025-11-25", "2025-11-25"),
            ("2025-06-18", "2025-06-18"),
            ("2025-03-26", "2024-11-05"),
            ("2024-11-05", "2024-11-05"),
            ("2026-06-01", VERSIONS[0]),
            ("1999-01-01", VERSIONS[0]),
            ("", VERSIONS[0]),
        ] {
            let init = rpc(&db, "initialize", json!({ "protocolVersion": asked, "capabilities": {} }));
            assert_eq!(init["result"]["protocolVersion"], answer, "{asked}");
            assert_eq!(init["result"]["capabilities"]["prompts"], json!({ "listChanged": false }));
        }
    }

    #[test]
    fn malformed_messages_get_the_json_rpc_error_codes() {
        let db = board::open_db(":memory:").unwrap();
        // batches and bare values: invalid request, id null
        assert_eq!(code(handle(&db, r#"[{"jsonrpc":"2.0","id":1,"method":"ping"}]"#)), (Value::Null, json!(-32600)));
        assert_eq!(code(handle(&db, "42")), (Value::Null, json!(-32600)));
        // no method, or a null id
        assert_eq!(code(handle(&db, r#"{"jsonrpc":"2.0","id":7}"#)), (json!(7), json!(-32600)));
        assert_eq!(code(handle(&db, r#"{"jsonrpc":"2.0","id":null,"method":"ping"}"#)), (Value::Null, json!(-32600)));
        assert_eq!(code(handle(&db, r#"{"jsonrpc":"2.0","id":2,"method":"ping","params":[1]}"#)), (json!(2), json!(-32602)));
        // a response from the client needs no answer
        assert_eq!(handle(&db, r#"{"jsonrpc":"2.0","id":3,"result":{}}"#), None);
        // an unknown tool and arguments that aren't an object are invalid params
        assert_eq!(rpc(&db, "tools/call", json!({ "name": "fly", "arguments": {} }))["error"]["code"], -32602);
        assert_eq!(rpc(&db, "tools/call", json!({ "name": "add_task", "arguments": "Write docs" }))["error"]["code"], -32602);
        assert_eq!(rpc(&db, "tools/call", json!({ "arguments": {} }))["error"]["code"], -32602);
        assert_eq!(handle(&db, r#"{"jsonrpc":"2.0","id":"a","method":"ping"}"#).unwrap()["result"], json!({}));
    }

    #[test]
    fn tools_change_the_board_and_errors_come_back_as_tool_errors() {
        let db = board::open_db(":memory:").unwrap();
        let (ok, t) = tool(&db, "add_task", json!({ "title": "Write docs", "priority": "high", "due": "2026-11-02" }));
        assert!(ok);
        assert_eq!((t["id"].as_str(), t["priority"].as_i64(), t["priority_name"].as_str()), (Some("#1"), Some(1), Some("high")));
        assert!(t["due_iso"].as_str().unwrap().starts_with("2026-11-02T18:00:00.000"));
        let (ok, e) = tool(&db, "move_task", json!({ "id": 1, "status": "blocked" }));
        assert!(!ok && e.as_str().unwrap().contains("reason"));
        assert_eq!(tool(&db, "move_task", json!({ "id": "#1", "status": "blocked", "reason": "no keys" })).1["blocked_reason"], "no keys");
        assert_eq!(tool(&db, "list_tasks", json!({ "status": "blocked" })).1["tasks"].as_array().unwrap().len(), 1);
        assert!(tool(&db, "add_note", json!({ "content": "Use Postgres", "kind": "decision" })).0);
        std::thread::sleep(std::time::Duration::from_millis(2)); // facts' window ends just before now
        assert_eq!(tool(&db, "facts", json!({ "period": "today" })).1["decisions"][0], "Use Postgres");
        assert!(!tool(&db, "add_task", json!({})).0);
        assert!(!tool(&db, "add_task", json!({ "title": true })).0);
    }

    #[test]
    fn unknown_or_misplaced_arguments_are_refused_and_change_nothing() {
        let db = board::open_db(":memory:").unwrap();
        tool(&db, "add_task", json!({ "title": "Write docs" }));
        let (ok, e) = tool(&db, "update_task", json!({ "id": 1, "state": "done" }));
        assert!(!ok && e.as_str().unwrap().contains("update_task doesn't take the argument \"state\"; it takes id, title,"), "{e}");
        assert!(e.as_str().unwrap().contains("status") && e.as_str().unwrap().starts_with("invalid params"), "{e}");
        assert_eq!(board::get_task(&db, 1).unwrap().status, "todo");
        let (ok, e) = tool(&db, "add_task", json!({ "title": "x", "due_date": "fri", "prio": 1 }));
        assert!(!ok && e.as_str().unwrap().contains("the arguments \"due_date\", \"prio\""), "{e}");
        assert_eq!(board::list_tasks(&db, &Filter::default(), now()).unwrap().len(), 1);
        let (ok, e) = tool(&db, "stop_timer", json!({ "id": 1 }));
        assert!(!ok && e.as_str().unwrap().contains("it takes no arguments"), "{e}");
        // update_task takes status and reason as well, as the CLI's update does
        assert_eq!(tool(&db, "update_task", json!({ "id": 1, "status": "blocked", "reason": "keys" })).1["blocked_reason"], "keys");
        // every schema says so
        for t in tools().as_array().unwrap() {
            assert_eq!(t["inputSchema"]["additionalProperties"], false, "{}", t["name"]);
        }
    }

    #[test]
    fn the_skill_names_update_tasks_arguments_as_the_schema_does() {
        let row = SKILL.lines().find(|l| l.starts_with("| `update_task` |")).unwrap();
        let tools = tools();
        let schema = tools.as_array().unwrap().iter().find(|t| t["name"] == "update_task").unwrap();
        for p in schema["inputSchema"]["properties"].as_object().unwrap().keys() {
            assert!(row.contains(&format!("`{p}`")), "SKILL.md's update_task row doesn't name {p}");
        }
        assert!(SKILL.contains("`sprint close <id\\|current>`") || SKILL.contains("sprint close <id\\|current>"));
    }

    #[test]
    fn none_and_empty_clear_fields_through_the_tools() {
        let db = board::open_db(":memory:").unwrap();
        board::add_project(&db, "web", "/web", false).unwrap();
        tool(&db, "add_task", json!({ "title": "x", "project": "web", "due": "fri", "points": 3, "repeats": "weekly" }));
        for clear in ["none", ""] {
            let (ok, t) =
                tool(&db, "update_task", json!({ "id": 1, "project": clear, "due": clear, "points": clear, "repeats": clear, "sprint": clear, "parent": clear }));
            assert!(ok, "{t}");
            assert!(t.get("project").is_none() && t.get("due").is_none() && t.get("points").is_none() && t.get("repeats").is_none(), "{t}");
        }
        let (ok, e) = tool(&db, "update_task", json!({ "id": 1, "reason": "why" }));
        assert!(!ok && e.as_str().unwrap().contains("only kept for a blocked task"), "{e}");
    }

    #[test]
    fn a_line_that_isnt_utf8_gets_a_parse_error_and_the_session_goes_on() {
        let db = board::open_db(":memory:").unwrap();
        let mut s = Session::new(&db);
        assert_eq!(code(s.handle_bytes(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\",\"x\":\"\xff\"}\n")), (Value::Null, json!(-32700)));
        assert_eq!(s.handle_bytes(b"\r\n"), None);
        assert_eq!(s.handle_bytes(b"{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"ping\"}\r\n").unwrap()["result"], json!({}));
    }

    #[test]
    fn a_failing_board_is_an_internal_error_not_a_tool_error() {
        let db = board::open_db(":memory:").unwrap();
        db.execute_batch("DROP TABLE notes").unwrap();
        let r = rpc(&db, "tools/call", json!({ "name": "list_notes", "arguments": {} }));
        assert_eq!(r["error"]["code"], -32603);
        assert!(r["error"]["message"].as_str().unwrap().contains("notes"));
    }

    #[test]
    fn lists_page_and_say_how_many_there_are() {
        let db = board::open_db(":memory:").unwrap();
        for i in 0..60 {
            tool(&db, "add_task", json!({ "title": format!("Task {i}") }));
        }
        let first = tool(&db, "list_tasks", json!({})).1;
        assert_eq!((first["tasks"].as_array().unwrap().len(), first["total"].as_i64(), first["has_more"].as_bool()), (50, Some(60), Some(true)));
        let rest = tool(&db, "list_tasks", json!({ "limit": "20", "offset": 50 })).1;
        assert_eq!((rest["tasks"].as_array().unwrap().len(), rest["offset"].as_i64(), rest["has_more"].as_bool()), (10, Some(50), Some(false)));
        assert!(!tool(&db, "list_tasks", json!({ "limit": 501 })).0);
        assert!(!tool(&db, "list_tasks", json!({ "limit": 0 })).0);
        assert_eq!(tool(&db, "list_tasks", json!({ "limit": 500 })).1["tasks"].as_array().unwrap().len(), 60);
    }

    #[test]
    fn the_trash_lists_deleted_tasks_and_true_may_be_a_string() {
        let db = board::open_db(":memory:").unwrap();
        tool(&db, "add_task", json!({ "title": "Keep" }));
        tool(&db, "add_task", json!({ "title": "Toss" }));
        assert!(tool(&db, "update_task", json!({ "id": 2, "delete": "true" })).0);
        let trash = tool(&db, "list_tasks", json!({ "status": "deleted" })).1;
        assert_eq!((trash["total"].as_i64(), trash["tasks"][0]["title"].as_str()), (Some(1), Some("Toss")));
        assert!(trash["tasks"][0]["deleted_iso"].is_string());
        assert_eq!(tool(&db, "list_tasks", json!({})).1["total"], 1);
        assert!(tool(&db, "update_task", json!({ "id": 2, "restore": "TRUE" })).0);
        assert_eq!(tool(&db, "list_tasks", json!({ "status": "deleted" })).1["total"], 0);
        assert!(!tool(&db, "update_task", json!({ "id": 2, "delete": "yes" })).0);
        assert_eq!(tool(&db, "list_sprints", json!({ "all": "false" })).1, json!([]));
    }

    #[test]
    fn the_board_is_a_resource_and_the_lean_set_is_a_subset() {
        let db = board::open_db(":memory:").unwrap();
        tool(&db, "add_task", json!({ "title": "Write the docs", "status": "doing" }));
        tool(&db, "add_task", json!({ "title": "Idea", "status": "inbox" }));
        let init = rpc(&db, "initialize", json!({ "protocolVersion": "2025-11-25" }));
        assert_eq!(init["result"]["capabilities"]["resources"]["listChanged"], false);
        let list = rpc(&db, "resources/list", json!({}));
        assert_eq!(list["result"]["resources"][0]["uri"], "huddle://board");
        let read = rpc(&db, "resources/read", json!({ "uri": "huddle://board" }));
        let v: Value = serde_json::from_str(read["result"]["contents"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!((v["open"].as_i64(), v["counts"]["doing"].as_i64(), v["counts"]["inbox"].as_i64()), (Some(2), Some(1), Some(1)));
        assert_eq!(v["next"]["title"], "Write the docs");
        assert!(v["counts"].get("done").is_none() && v["timer"].is_null());
        assert_eq!(rpc(&db, "resources/read", json!({ "uri": "huddle://nope" }))["error"]["code"], -32002);
        assert_eq!(rpc(&db, "resources/templates/list", json!({}))["result"]["resourceTemplates"], json!([]));
        // lean: daily work only, every one a real tool
        assert!(LEAN.iter().all(|t| TOOLS.contains(t)));
        assert!(offers_in("lean", "next_task") && !offers_in("lean", "close_sprint") && offers_in("all", "close_sprint"));
        assert_eq!(offered().as_array().unwrap().len(), TOOLS.len()); // the default is all
    }

    #[test]
    fn criteria_and_dependencies_come_as_lists() {
        let db = board::open_db(":memory:").unwrap();
        let (ok, t) = tool(&db, "add_task", json!({ "title": "API", "criteria": ["Has tests, docs", "Deployed"] }));
        assert!(ok && t["criteria"][0]["text"] == "Has tests, docs", "{t}");
        let (ok, e) = tool(&db, "move_task", json!({ "id": 1, "status": "done" }));
        assert!(!ok && e.as_str().unwrap().contains("can't be done yet"), "{e}");
        let (ok, t) = tool(&db, "update_task", json!({ "id": 1, "check": [1, 2], "status": "done" }));
        assert!(ok && t["status"] == "done", "{t}");
        tool(&db, "add_task", json!({ "title": "UI", "blocked_by": [1, "#1"] }));
        let (_, n) = tool(&db, "next_task", json!({}));
        assert_eq!(n["next"]["id"], "#2"); // its blocker is done
        let (ok, e) = tool(&db, "add_task", json!({ "title": "x", "criteria": ["two\nlines"] }));
        assert!(!ok && e.as_str().unwrap().contains("one line"), "{e}");
    }

    #[test]
    fn tags_must_be_strings_without_commas() {
        let db = board::open_db(":memory:").unwrap();
        let (ok, e) = tool(&db, "add_task", json!({ "title": "x", "tags": ["ok", 3] }));
        assert!(!ok && e.as_str().unwrap().contains("tags must be strings"), "{e}");
        let (ok, e) = tool(&db, "add_task", json!({ "title": "x", "tags": ["a,b"] }));
        assert!(!ok && e.as_str().unwrap().contains("comma"), "{e}");
        assert_eq!(tool(&db, "add_task", json!({ "title": "x", "tags": "a, b" })).1["tags"], json!(["a", "b"]));
    }

    #[test]
    fn get_task_and_list_notes_show_the_whole_task() {
        let db = board::open_db(":memory:").unwrap();
        tool(&db, "add_task", json!({ "title": "Checkout" }));
        tool(&db, "add_task", json!({ "title": "Card form", "parent": 1 }));
        tool(&db, "add_note", json!({ "content": "Stripe, not Adyen", "kind": "decision", "task": 1 }));
        tool(&db, "add_note", json!({ "content": "Unrelated" }));
        tool(&db, "start_timer", json!({ "id": 1 }));
        let t = tool(&db, "get_task", json!({ "id": "#1" })).1;
        assert_eq!(t["task"]["title"], "Checkout");
        assert_eq!(t["subtasks"][0]["title"], "Card form");
        assert_eq!(t["notes"].as_array().unwrap().len(), 1);
        assert_eq!(t["notes"][0]["content"], "Stripe, not Adyen");
        assert_eq!(t["time_entries"][0]["running"], true);
        assert!(t["history"].as_array().unwrap().iter().any(|e| e["type"] == "task.add"));
        let notes = tool(&db, "list_notes", json!({})).1;
        assert_eq!((notes["total"].as_i64(), notes["notes"][0]["content"].as_str()), (Some(2), Some("Unrelated")));
        assert_eq!(tool(&db, "list_notes", json!({ "task": 1 })).1["total"], 1);
        assert_eq!(tool(&db, "list_notes", json!({ "kind": "decision" })).1["notes"][0]["task"], "#1");
        assert!(!tool(&db, "list_notes", json!({ "kind": "memo" })).0);
        assert!(!tool(&db, "get_task", json!({ "id": 9 })).0);
    }

    #[test]
    fn structured_content_comes_with_versions_that_have_it() {
        let db = board::open_db(":memory:").unwrap();
        let mut s = Session::new(&db);
        let call = |s: &mut Session, name: &str| {
            s.handle(&json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": name, "arguments": {} } }).to_string()).unwrap()["result"].clone()
        };
        s.handle(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}"#);
        let r = call(&mut s, "list_tasks");
        assert_eq!(r["structuredContent"], serde_json::from_str::<Value>(r["content"][0]["text"].as_str().unwrap()).unwrap());
        assert!(call(&mut s, "list_projects").get("structuredContent").is_none()); // a list isn't an object
        // a tool that declares an outputSchema answers with structured content that fits it
        let listed = s.handle(r#"{"jsonrpc":"2.0","id":3,"method":"tools/list"}"#).unwrap()["result"]["tools"].clone();
        for t in listed.as_array().unwrap() {
            let name = t["name"].as_str().unwrap();
            assert_eq!(t.get("outputSchema").is_some(), !LIST_RESULTS.contains(&name), "{name}");
        }
        for name in ["get_task", "next_task", "facts", "report", "sprint", "stop_timer", "add_note", "list_notes"] {
            let r = s.handle(&json!({ "jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": { "name": name, "arguments": {} } }).to_string()).unwrap()["result"]
                .clone();
            assert!(r["isError"] == true || r["structuredContent"].is_object(), "{name}: {r}");
        }
        s.handle(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05"}}"#);
        assert!(call(&mut s, "list_tasks").get("structuredContent").is_none());
        let old = s.handle(r#"{"jsonrpc":"2.0","id":3,"method":"tools/list"}"#).unwrap()["result"]["tools"].clone();
        assert!(old.as_array().unwrap().iter().all(|t| t.get("outputSchema").is_none()));
    }

    #[test]
    fn rituals_are_prompts_taken_from_the_skill() {
        let db = board::open_db(":memory:").unwrap();
        let list = rpc(&db, "prompts/list", json!({}))["result"]["prompts"].clone();
        let names: Vec<&str> = list.as_array().unwrap().iter().map(|p| p["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["standup", "plan_today", "end_of_day", "weekly_review", "report", "plan_sprint", "sprint_review"]);
        for name in names {
            let r = rpc(&db, "prompts/get", json!({ "name": name }));
            let text = r["result"]["messages"][0]["content"]["text"].as_str().unwrap_or_else(|| panic!("{name}: {r}"));
            assert_eq!(r["result"]["messages"][0]["role"], "user");
            // one ritual each: its own heading and steps, and no other ritual's
            assert!(text.contains("\n### ") && text.contains("1. ") && text.matches("### ").count() == 1, "{name}: {text}");
        }
        let standup = rpc(&db, "prompts/get", json!({ "name": "standup", "arguments": { "extra": "mention the outage" } }));
        let text = standup["result"]["messages"][0]["content"]["text"].as_str().unwrap();
        assert!(text.contains("`formatted`") && text.ends_with("The user adds: mention the outage"));
        assert_eq!(rpc(&db, "prompts/get", json!({ "name": "nope" }))["error"]["code"], -32602);
    }
}
