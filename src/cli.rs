// The commands Claude runs. Each prints JSON (or the usage text).
use crate::board::{self, Error, Filter, NewTask, NoteFilter, Patch, Result, err};
use crate::time::now;
use rusqlite::Connection;
use serde_json::Value;
use std::collections::HashMap;

pub enum Out {
    Text(String),
    Json(Value),
    /// JSON on stdout and a note on stderr, such as "showing 50 of 73"
    JsonNote(Value, String),
}

pub fn usage() -> String {
    format!(
        r##"huddle [<command> [args]]   (prints JSON; board file: {})
  (no command, in a terminal)                 open the interactive board
  --help, -h, help | --version                this text | the version; neither opens the board
  mcp                                         serve these commands as MCP tools over stdio (Claude connects to it; no arguments)
  add "<title>" [--project p] [--due d] [--priority urgent|high|normal|low] [--status s] [--reason text] [--desc text]
      [--sprint id|current] [--points n] [--parent id] [--every daily|weekdays|weekly|monthly] [--tags a,b] [--blocked-by id,id]
      [--criteria "a; b"]
  move <id> <status> [--reason text]          statuses: {} (blocked needs --reason)
  update <id> [--title t] [--due d|none] [--priority p] [--project p] [--desc text] [--delete] [--restore]
      [--sprint id|current|none] [--points n|none] [--parent id|none] [--every rule|none] [--tags a,b] [--blocked-by id,id|none]
      [--criteria "a; b"|none] [--check n,n|all] [--uncheck n,n|all]
                               (--tags, --blocked-by and --criteria replace; "" clears. A task with criteria not
                               checked can't be done; config's definition_of_done adds criteria to every new task)
  list [--status s|open|all|deleted] [--all] [--deleted] [--project p] [--query words|id] [--due-before d]
      [--sprint id|current|none] [--tag t] [--parent id] [--limit n] [--offset n] [--with-total]
                               open tasks, most urgent first, 50 at a time (--limit up to 500); --all adds done ones,
                               --deleted lists the trash; --with-total prints {{tasks, total, offset, has_more}}
  show <id>                    one task in full: subtasks, notes, time entries, history (deleted ones too)
  next [--project p] [--sprint id|current] [--limit n]   the task to work on next, by urgency, with why, and the n after it
  sync                         read your pull requests with gh (needs github = true in the config): opened → review,
                               merged → done, for the task each names (#12, or a branch like 12-fix-login)
  issue <id>                   open a GitHub issue from a task in its project's repo, with gh (needs github = true)
                               (default 3); work waiting on an unfinished task isn't ready
  sprint add "<name>" [--project p] [--start d] [--end d|+14d] [--goal text]   (defaults: today, for two weeks)
  sprint list [--all] | sprint show <id|current> | sprint reopen <id>
  sprint edit <id|current> [--name n] [--goal text] [--start d] [--end d|+14d]
  sprint close <id|current> [--into id|current|new]   unfinished work moves on with --into ("new" starts the next
                               sprint, same length, named like "Sprint 13"); without it, it's listed to move by hand
  start <id>                   track time on a task (stops any running timer; inbox, backlog and todo move to doing)
  stop                         stop the running timer (it counts at most timer_cap_hours at a stretch)
  log <id> <spent> [--at when] log time after the fact: 1h30, 45m; it ends now, or starts --at
  remind <when> "<text>" [--task id]   a reminder; Claude Code shows it at the first session start once it's due
  reminders [--all]            reminders not dismissed (--all: dismissed too) | dismiss <n>   done with a reminder
  entry <n> [--spent d] [--at when] [--discard]   change or discard a time entry (show <id> lists them)
  note "<text>" [--kind note|decision|report] [--task id] [--project p]
  notes [--task id] [--project p] [--kind k] [--limit n] [--offset n] [--with-total]   notes, newest first
  project add <slug> [path] [--no-hook] [--replace]   (path defaults to the current folder; its repo's git commits feed the
                               stand-up, and a post-commit hook moves this project's tasks named in commits: "#12" starts it,
                               "fixes #12" finishes it; tasks with no project never move. --replace moves a slug to a new folder)
  project list
  standup                      your stand-up as text to paste, in your own format (standup_* in the config, or , on the board)
  facts last_workday|today|week
  report [today|week|month|a..b]  numbers for a report (done per day, streak, cycle time, time blocked, what sits
                               still, carry-overs), compared with the period before; a..b is 2026-11-01..2026-11-30
  export [--format json|csv|md] [--out file]   the whole board: json (everything, for import), csv (tasks), md (to read);
                               --out writes a new file instead of printing
  import <file.json> [--merge] [--force]   restore a json export into an empty board (ids kept); --merge adds it to a
                               board in use with new ids, matching projects by slug; the same export twice needs --force
  backup [--out file]          a consistent copy of the board file (default: next to it, named with the date and time)
  config                       the settings in force (board file, workdays, end of day, focus length, theme, colours, intro)
                               and where each came from; `config path` prints the config file, `config init` writes a
                               commented one if there is none; `config set <key> <value>` changes one (github true,
                               focus_minutes 50, workdays "mon, tue", definition_of_done "Tests pass; Docs updated",
                               standup_sections "yesterday: Done, today: Doing, blockers")
  upgrade [check]              install the latest release from GitHub (check: only say whether there is one)
Titles, names, note text and paths with spaces go in quotes ("Fix the login") or after -- (add --due fri -- Fix the login).
dates: 2026-10-31, 2026-10-31T09:30, today, tomorrow 9:30, fri, next fri, eow, eom, +2h, +3d, +2w, +1mo (no time means end_of_day, 18:00)"##,
        board::db_file().unwrap_or_else(|e| e.0),
        board::STATUSES.join(", ")
    )
}

const VALUES: [&str; 32] = [
    "format",
    "spent",
    "at",
    "out",
    "project",
    "due",
    "priority",
    "status",
    "desc",
    "reason",
    "title",
    "query",
    "due-before",
    "kind",
    "task",
    "sprint",
    "points",
    "parent",
    "every",
    "tags",
    "blocked-by",
    "criteria",
    "check",
    "uncheck",
    "tag",
    "start",
    "end",
    "goal",
    "name",
    "into",
    "limit",
    "offset",
];
const FLAGS: [&str; 11] = ["discard", "delete", "restore", "help", "no-hook", "all", "replace", "deleted", "with-total", "merge", "force"];

struct Args {
    /// words before `--`
    pos: Vec<String>,
    /// words after `--`, never read as options
    rest: Vec<String>,
    opt: HashMap<String, String>,
}

/// Splits argv into positionals, the words after `--`, and --options. A single-dash word like `-p` is refused
/// (options are spelled out), so it can't end up in a title; "-" alone is a word.
fn parse(args: &[String]) -> Result<Args> {
    let mut a = Args { pos: vec![], rest: vec![], opt: HashMap::new() };
    let mut it = args.iter();
    while let Some(w) = it.next() {
        let name = match w.strip_prefix("--") {
            Some(n) => n,
            None if w == "-h" => "help",
            None if w.len() > 1 && w.starts_with('-') => {
                return err(format!("unknown option {w}: options are spelled out, like --priority; put text that starts with - after --\n\n{}", usage()));
            }
            None => {
                a.pos.push(w.clone());
                continue;
            }
        };
        if name.is_empty() {
            a.rest.extend(it.by_ref().cloned());
            break;
        }
        let (name, inline) = name.split_once('=').map_or((name, None), |(n, v)| (n, Some(v.to_string())));
        if VALUES.contains(&name) {
            let v = inline.or_else(|| it.next().cloned()).ok_or_else(|| Error::invalid(format!("--{name} needs a value")))?;
            a.opt.insert(name.to_string(), v);
        } else if FLAGS.contains(&name) && inline.is_none() {
            a.opt.insert(name.to_string(), String::new());
        } else {
            return err(format!("unknown option --{name}\n\n{}", usage()));
        }
    }
    Ok(a)
}

/// What one command takes: how many command words (`sprint add` is 2), how many positionals after them, whether the
/// last one is free text (a title, name or note, which may also come after `--`), and which options.
struct Spec {
    words: usize,
    args: (usize, usize),
    text: bool,
    opts: &'static [&'static str],
}

const TASK_OPTS: [&str; 13] = ["project", "due", "priority", "status", "reason", "desc", "sprint", "points", "parent", "every", "tags", "blocked-by", "criteria"];

fn spec(cmd: Option<&str>, sub: Option<&str>) -> Option<Spec> {
    let s = |words, args, text, opts| Some(Spec { words, args, text, opts });
    match (cmd?, sub) {
        ("add", _) => s(1, (1, 1), true, &TASK_OPTS),
        ("move", _) => s(1, (2, 2), false, &["reason"]),
        ("update", _) => s(
            1,
            (1, 1),
            false,
            &[
                "title",
                "due",
                "priority",
                "project",
                "status",
                "reason",
                "desc",
                "delete",
                "restore",
                "sprint",
                "points",
                "parent",
                "every",
                "tags",
                "blocked-by",
                "criteria",
                "check",
                "uncheck",
            ],
        ),
        ("list", _) => s(1, (0, 0), false, &["status", "all", "deleted", "project", "query", "due-before", "sprint", "tag", "parent", "limit", "offset", "with-total"]),
        ("show", _) => s(1, (1, 1), false, &[]),
        ("next", _) => s(1, (0, 0), false, &["project", "sprint", "limit"]),
        ("sync", _) => s(1, (0, 0), false, &[]),
        ("issue", _) => s(1, (1, 1), false, &[]),
        ("upgrade", _) => s(1, (0, 1), false, &[]),
        ("note", _) => s(1, (1, 1), true, &["kind", "task", "project"]),
        ("notes", _) => s(1, (0, 0), false, &["task", "project", "kind", "limit", "offset", "with-total"]),
        ("project", Some("add")) => s(2, (1, 2), false, &["no-hook", "replace"]),
        ("project", Some("list")) => s(2, (0, 0), false, &[]),
        ("sprint", Some("add")) => s(2, (1, 1), true, &["project", "start", "end", "goal"]),
        ("sprint", Some("list")) => s(2, (0, 0), false, &["all"]),
        ("sprint", Some("show")) => s(2, (0, 1), false, &[]),
        ("sprint", Some("close")) => s(2, (1, 1), false, &["into"]),
        ("sprint", Some("edit")) => s(2, (1, 1), false, &["name", "goal", "start", "end"]),
        ("sprint", Some("reopen")) => s(2, (1, 1), false, &[]),
        ("start", _) => s(1, (1, 1), false, &[]),
        ("stop", _) => s(1, (0, 0), false, &[]),
        ("log", _) => s(1, (2, 2), false, &["at"]),
        ("remind", _) => s(1, (2, 2), false, &["task"]),
        ("reminders", _) => s(1, (0, 0), false, &["all"]),
        ("dismiss", _) => s(1, (1, 1), false, &[]),
        ("entry", _) => s(1, (1, 1), false, &["spent", "at", "discard"]),
        ("facts", _) => s(1, (1, 1), false, &[]),
        ("standup", _) => s(1, (0, 0), false, &[]),
        ("report", _) => s(1, (0, 1), false, &[]),
        ("hook", _) => s(1, (0, 2), false, &[]),
        ("export", _) => s(1, (0, 0), false, &["format", "out"]),
        ("import", _) => s(1, (1, 1), false, &["merge", "force"]),
        ("backup", _) => s(1, (0, 0), false, &["out"]),
        _ => None,
    }
}

/// Checks the words and options against the command's spec and returns its arguments, the free text joined from
/// what came after `--`. A stray word is an error rather than part of a title.
fn check(a: &Args, sp: &Spec, what: &str) -> Result<Vec<String>> {
    if let Some(o) = a.opt.keys().find(|o| !sp.opts.contains(&o.as_str()) && *o != "help") {
        return err(format!("{what} doesn't take --{o}\n\n{}", usage()));
    }
    let mut args: Vec<String> = a.pos.get(sp.words..).unwrap_or_default().to_vec();
    if sp.text && !a.rest.is_empty() {
        if args.len() >= sp.args.1 {
            return err(format!("{what}: give the text once, either in quotes or after --"));
        }
        args.push(a.rest.join(" "));
    } else {
        args.extend(a.rest.iter().cloned());
    }
    if args.len() > sp.args.1 {
        let extra = &args[sp.args.1];
        let hint = if sp.text {
            format!("put the text in quotes (\"{}\") or after --", args[sp.args.1 - 1..].join(" "))
        } else if what == "project add" {
            format!("a path with spaces needs quotes (\"{}\")", args[1..].join(" "))
        } else {
            "check the quotes".to_string()
        };
        return err(format!("{what}: unexpected \"{extra}\"; {hint}\n\n{}", usage()));
    }
    Ok(args)
}

fn need<'a>(v: Option<&'a str>, what: &str) -> Result<&'a str> {
    v.filter(|v| !v.trim().is_empty()).ok_or_else(|| Error::invalid(format!("missing {what}\n\n{}", usage())))
}

/// A page as a bare array (the default, so scripts keep working), with a note on stderr when there is more; or with
/// --with-total, the whole `{tasks, total, offset, has_more}` object.
fn paged(v: Value, name: &str, with_total: bool) -> Out {
    if with_total {
        return Out::Json(v);
    }
    let shown = v[name].as_array().map_or(0, Vec::len) as i64;
    let (total, offset) = (v["total"].as_i64().unwrap_or(0), v["offset"].as_i64().unwrap_or(0));
    let list = v[name].clone();
    if v["has_more"] == true {
        let next = offset + shown;
        Out::JsonNote(list, format!("huddle: showing {name} {}-{next} of {total}; add --offset {next} for more, or --with-total for the count as JSON", offset + 1))
    } else {
        Out::Json(list)
    }
}

/// Writes a new file; an existing one is never overwritten.
fn write_new(file: &str, text: &str) -> Result<()> {
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(file).map_err(|e| {
        if e.kind() == std::io::ErrorKind::AlreadyExists { Error::invalid(format!("{file} already exists; give another --out")) } else { Error::internal(e) }
    })?;
    f.write_all(text.as_bytes())?;
    Ok(())
}

/// `huddle config [path|init]`: needs no board, and works when the config file has a mistake in it (it says what).
pub fn config(args: &[String]) -> Result<Out> {
    let a = parse(args)?;
    if a.opt.contains_key("help") {
        return Ok(Out::Text(usage()));
    }
    let sub = a.pos.get(1).map(String::as_str);
    let words = if sub.is_some() { 2 } else { 1 };
    let what = a.pos[..words].join(" ");
    let n = if sub == Some("set") { (2, 2) } else { (0, 0) };
    check(&a, &Spec { words, args: n, text: false, opts: &[] }, &what)?;
    let (file, _) = crate::config::path_from(|k| std::env::var_os(k), cfg!(windows))?;
    match sub {
        None => {
            let c = crate::config::init()?;
            Ok(Out::Json(c.view(board::db_source())))
        }
        Some("path") => Ok(Out::Text(file.to_string_lossy().into())),
        Some("init") => {
            let created = crate::config::init_file(&file)?;
            let v = serde_json::json!({ "file": file.to_string_lossy(), "created": created });
            Ok(if created { Out::Json(v) } else { Out::JsonNote(v, format!("huddle: {} already exists; left it as it is", file.display())) })
        }
        Some("set") => {
            let (key, typed) = (a.pos[2].as_str(), a.pos[3].as_str());
            let c = crate::config::set(key, &crate::config::toml_value(key, typed))?;
            Ok(Out::Json(serde_json::json!({ "file": c.file.to_string_lossy(), "set": key, "value": c.view(board::db_source())["settings"][key]["value"] })))
        }
        Some(s) => err(format!("config: unknown \"{s}\"; use config, config path, config init or config set\n\n{}", usage())),
    }
}

pub fn run(args: &[String], db: &Connection) -> Result<Out> {
    let a = parse(args)?;
    let cmd = if a.opt.contains_key("help") { Some("help") } else { a.pos.first().map(String::as_str) };
    let sub = a.pos.get(1).map(String::as_str);
    let Some(sp) = spec(cmd, sub) else {
        return match (cmd, sub) {
            (Some("help") | None, _) => Ok(Out::Text(usage())),
            (Some("project"), _) => err(format!("project add|list\n\n{}", usage())),
            (Some("sprint"), _) => err(format!("sprint add|list|show|edit|close|reopen\n\n{}", usage())),
            (Some(c), _) => err(format!("unknown command \"{c}\"\n\n{}", usage())),
        };
    };
    let what = a.pos[..sp.words].join(" ");
    let p = check(&a, &sp, &what)?;
    let o = |k: &str| a.opt.get(k).map(String::as_str);
    let arg = |i: usize| p.get(i).map(String::as_str);
    let json = |v: Value| Ok(Out::Json(v));
    let task = |t: board::Task| json(t.view());
    // criteria are separated by ; on the command line, one per line on the board
    let criteria = o("criteria").map(|c| c.split(';').map(str::trim).collect::<Vec<_>>().join("\n"));

    match what.as_str() {
        "add" => task(board::add_task(
            db,
            &NewTask {
                title: need(arg(0), "title")?,
                project: o("project"),
                due: o("due"),
                priority: o("priority"),
                status: o("status"),
                blocked_reason: o("reason"),
                description: o("desc"),
                sprint: o("sprint"),
                points: o("points"),
                parent: o("parent"),
                recur: o("every"),
                tags: o("tags"),
                blocked_by: o("blocked-by"),
                criteria: criteria.as_deref(),
            },
            now(),
        )?),
        "move" => task(board::update_task(
            db,
            need(arg(0), "task id")?,
            &Patch { status: Some(need(arg(1), "status")?), blocked_reason: o("reason"), ..Default::default() },
            now(),
        )?),
        "update" => task(board::update_task(
            db,
            need(arg(0), "task id")?,
            &Patch {
                title: o("title"),
                due: o("due"),
                priority: o("priority"),
                project: o("project"),
                status: o("status"),
                blocked_reason: o("reason"),
                description: o("desc"),
                delete: o("delete").is_some(),
                restore: o("restore").is_some(),
                sprint: o("sprint"),
                points: o("points"),
                parent: o("parent"),
                recur: o("every"),
                tags: o("tags"),
                blocked_by: o("blocked-by"),
                criteria: criteria.as_deref(),
                check: o("check"),
                uncheck: o("uncheck"),
            },
            now(),
        )?),
        "list" => {
            let status = match (o("status"), o("all"), o("deleted")) {
                (s, None, None) => s,
                (None, Some(_), None) => Some("all"),
                (None, None, Some(_)) => Some("deleted"),
                _ => return err("give one of --status, --all and --deleted"),
            };
            let (limit, offset) = board::paging(o("limit"), o("offset"), board::PAGE)?;
            let f = Filter {
                status,
                project: o("project"),
                query: o("query"),
                due_before: o("due-before"),
                limit: Some(limit),
                offset: Some(offset),
                sprint: o("sprint"),
                tag: o("tag"),
                parent: o("parent"),
                ..Default::default()
            };
            Ok(paged(board::list_page(db, &f, now())?.view("tasks", board::Task::view), "tasks", o("with-total").is_some()))
        }
        "show" => json(board::task_detail(db, need(arg(0), "task id")?, now())?),
        "next" => {
            let (limit, _) = board::paging(o("limit").or(Some("3")), None, 3)?;
            json(board::next_task(db, o("project"), o("sprint"), limit, now())?)
        }
        "sync" => json(crate::github::sync(db, None, now())?),
        "upgrade" => match arg(0) {
            Some("check") => json(crate::update::check(db, now())?),
            None => Ok(Out::Text(crate::update::install(db, now())?)),
            Some(w) => err(format!("upgrade takes nothing, or check, not \"{w}\"")),
        },
        "issue" => json(crate::github::create_issue(db, need(arg(0), "task id")?, now())?),
        "note" => json(board::add_note(db, need(arg(0), "note text")?, o("kind"), o("task"), o("project"), now())?),
        "notes" => {
            let (limit, offset) = board::paging(o("limit"), o("offset"), board::PAGE)?;
            let f = NoteFilter { task: o("task"), project: o("project"), kind: o("kind"), limit: Some(limit), offset: Some(offset) };
            Ok(paged(board::list_notes(db, &f)?.view("notes", board::Note::view), "notes", o("with-total").is_some()))
        }
        "project add" => {
            let path = std::path::absolute(arg(1).unwrap_or("."))?;
            json(crate::hooks::add_project(db, need(arg(0), "project slug")?, &path, o("no-hook").is_none(), o("replace").is_some())?)
        }
        "project list" => json(board::list_projects(db)?.into_iter().map(|(slug, path)| serde_json::json!({ "slug": slug, "path": path })).collect()),
        "sprint add" => json(board::add_sprint(db, need(arg(0), "sprint name")?, o("project"), o("start"), o("end"), o("goal"), now())?),
        "sprint list" => json(board::list_sprints(db, o("all").is_some(), now())?.into()),
        "sprint show" => json(board::sprint_detail(db, arg(0).unwrap_or("current"), now())?),
        "sprint close" => json(board::close_sprint(db, need(arg(0), "sprint id")?, o("into"), now())?),
        "sprint edit" => {
            let p = board::SprintPatch { name: o("name"), goal: o("goal"), start: o("start"), end: o("end"), reopen: false };
            json(board::update_sprint(db, need(arg(0), "sprint id")?, &p, now())?)
        }
        "sprint reopen" => json(board::update_sprint(db, need(arg(0), "sprint id")?, &board::SprintPatch { reopen: true, ..Default::default() }, now())?),
        "start" => json(board::start_timer(db, need(arg(0), "task id")?, now())?),
        "remind" => json(board::add_reminder(db, need(arg(1), "reminder text")?, need(arg(0), "when")?, o("task"), now())?),
        "reminders" => json(board::list_reminders(db, o("all").is_some())?.into()),
        "dismiss" => {
            let id = need(arg(0), "reminder number")?.parse().map_err(|_| Error::invalid("a reminder is a number, from reminders"))?;
            json(board::dismiss_reminder(db, id, now())?)
        }
        "log" => {
            let l = board::TimeLog { task: arg(0), entry: None, spent: arg(1), at: o("at"), discard: false };
            json(board::log_time(db, &l, now())?)
        }
        "entry" => {
            let e = need(arg(0), "entry number")?.trim_start_matches('#').parse().map_err(|_| Error::invalid("an entry is a number, from show <task>"))?;
            let l = board::TimeLog { task: None, entry: Some(e), spent: o("spent"), at: o("at"), discard: o("discard").is_some() };
            json(board::log_time(db, &l, now())?)
        }
        "stop" => json(board::stop_timer(db, now())?),
        "facts" => json(board::facts(db, need(arg(0), "period")?, now())?),
        "standup" => {
            let f = board::facts(db, "last_workday", now())?;
            for w in f["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                eprintln!("huddle: {}", board::printable(w, false));
            }
            Ok(Out::Text(f["formatted"].as_str().unwrap_or("").into()))
        }
        "report" => json(board::report(db, arg(0).unwrap_or("today"), now())?),
        "hook" => Ok(Out::Text(crate::hooks::run(db, arg(0), arg(1), now())?)),
        "export" => {
            let format = o("format").unwrap_or("json");
            let text = match format {
                "json" => board::export_json(db, now())?.to_string(),
                "csv" => board::export_csv(db)?,
                "md" => board::export_md(db, now())?,
                _ => return err(format!("--format must be one of {}", board::EXPORT_FORMATS.join(", "))),
            };
            match o("out") {
                Some(f) => {
                    write_new(f, &text)?;
                    json(serde_json::json!({ "file": std::path::absolute(f)?.to_string_lossy(), "format": format, "bytes": text.len() }))
                }
                None if format == "json" => Ok(Out::Text(text)),
                None => Ok(Out::Text(text.trim_end().to_string())),
            }
        }
        "import" => {
            let file = need(arg(0), "the export file")?;
            let bytes = std::fs::read(file).map_err(|e| Error::invalid(format!("can't read {file}: {e}")))?;
            let text = decode_text(&bytes).map_err(|e| Error::invalid(format!("{file}: {e}")))?;
            let data: Value = serde_json::from_str(&text).map_err(|e| Error::invalid(format!("{file} isn't JSON ({e}); import reads `huddle export --format json`")))?;
            json(board::import(db, &data, o("merge").is_some(), o("force").is_some(), now())?)
        }
        "backup" => json(board::backup(db, o("out"), now())?),
        _ => err(format!("unknown command \"{what}\"\n\n{}", usage())),
    }
}

/// A text file's bytes as a string: UTF-8 with or without a byte-order mark, or UTF-16 with one (what Windows
/// PowerShell 5.1's `>` and `Out-File` write).
fn decode_text(bytes: &[u8]) -> std::result::Result<String, String> {
    let utf16 = |rest: &[u8], unit: fn([u8; 2]) -> u16| {
        if !rest.len().is_multiple_of(2) {
            return Err("is cut off partway through a UTF-16 character".to_string());
        }
        String::from_utf16(&rest.as_chunks::<2>().0.iter().map(|c| unit(*c)).collect::<Vec<_>>()).map_err(|_| "isn't valid UTF-16 text".to_string())
    };
    match bytes {
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8(rest.to_vec()).map_err(|_| "isn't valid UTF-8 text".into()),
        [0xFF, 0xFE, rest @ ..] => utf16(rest, u16::from_le_bytes),
        [0xFE, 0xFF, rest @ ..] => utf16(rest, u16::from_be_bytes),
        _ => String::from_utf8(bytes.to_vec()).map_err(|_| {
            if bytes.iter().take(64).any(|b| *b == 0) {
                "looks like UTF-16 without a byte-order mark; save it as UTF-8 (in PowerShell: Out-File -Encoding utf8)".into()
            } else {
                "isn't UTF-8 text; save it as UTF-8".into()
            }
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_(db: &Connection, args: &[&str]) -> Result<Value> {
        match run(&args.iter().map(|a| a.to_string()).collect::<Vec<_>>(), db)? {
            Out::Json(v) | Out::JsonNote(v, _) => Ok(v),
            Out::Text(t) => Ok(Value::String(t)),
        }
    }
    fn fails(db: &Connection, args: &[&str], with: &str) {
        let e = run_(db, args).unwrap_err().0;
        assert!(e.contains(with), "{args:?}: {e}");
    }

    #[test]
    fn import_reads_utf8_with_a_bom_and_utf16() {
        let json = r#"{"huddle_export":1,"tasks":[{"id":1,"title":"Café ☕"}]}"#;
        let bom8 = [&[0xEF, 0xBB, 0xBF][..], json.as_bytes()].concat();
        let le: Vec<u8> = [0xFF, 0xFE].into_iter().chain(json.encode_utf16().flat_map(u16::to_le_bytes)).collect();
        let be: Vec<u8> = [0xFE, 0xFF].into_iter().chain(json.encode_utf16().flat_map(u16::to_be_bytes)).collect();
        for bytes in [json.as_bytes().to_vec(), bom8, le, be] {
            assert_eq!(decode_text(&bytes).unwrap(), json);
        }
        let bare16: Vec<u8> = json.encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert!(decode_text(&bare16).unwrap_err().contains("UTF-16 without a byte-order mark"));
        assert!(decode_text(&[0xFF, 0xFE, 0x41]).unwrap_err().contains("cut off"));
        // and through the command: a BOM no longer stops the import
        let file = std::env::temp_dir().join(format!("huddle-bom-{}.json", std::process::id()));
        let from = board::open_db(":memory:").unwrap();
        board::add_task(&from, &NewTask { title: "Café ☕", ..Default::default() }, 1).unwrap();
        let export = board::export_json(&from, 2).unwrap().to_string();
        std::fs::write(&file, [&[0xEF, 0xBB, 0xBF][..], export.as_bytes()].concat()).unwrap();
        let db = board::open_db(":memory:").unwrap();
        run_(&db, &["import", &file.to_string_lossy()]).unwrap();
        assert_eq!(board::get_task(&db, 1).unwrap().title, "Café ☕");
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn run_parses_commands() {
        let db = board::open_db(":memory:").unwrap();
        assert_eq!(run_(&db, &["add", "Write docs", "--priority", "low"]).unwrap()["title"], "Write docs");
        assert_eq!(run_(&db, &["move", "#1", "review"]).unwrap()["status"], "review");
        assert_eq!(run_(&db, &["list", "--status=review"]).unwrap().as_array().unwrap().len(), 1);
        assert!(run_(&db, &["move", "#1"]).unwrap_err().0.contains("missing status"));
        assert!(run_(&db, &["list", "--bogus"]).unwrap_err().0.contains("unknown option"));
        assert!(run_(&db, &["--help"]).unwrap().as_str().unwrap().starts_with("huddle"));
        assert!(run_(&db, &["add", "Stuck", "--status", "blocked"]).unwrap_err().0.contains("reason"));
        assert_eq!(run_(&db, &["add", "Stuck", "--status", "blocked", "--reason", "no keys"]).unwrap()["blocked_reason"], "no keys");
        assert_eq!(run_(&db, &["list", "--sprint", "none"]).unwrap().as_array().unwrap().len(), 2);
    }

    #[test]
    fn stray_words_and_short_options_are_refused_not_joined_into_the_title() {
        let db = board::open_db(":memory:").unwrap();
        fails(&db, &["add", "Fix x", "-p", "high"], "unknown option -p");
        fails(&db, &["add", "Fix", "the", "login"], "put the text in quotes (\"Fix the login\") or after --");
        fails(&db, &["note", "Use", "Postgres"], "unexpected \"Postgres\"");
        fails(&db, &["sprint", "add", "Sprint", "12"], "unexpected \"12\"");
        fails(&db, &["move", "1", "done", "now"], "unexpected \"now\"");
        fails(&db, &["project", "add", "web", "/tmp/My", "Folder"], "a path with spaces needs quotes (\"/tmp/My Folder\")");
        fails(&db, &["move", "1", "done", "--priority", "high"], "move doesn't take --priority");
        // after -- every word is text, even one that looks like an option
        assert_eq!(run_(&db, &["add", "--due", "fri", "--", "Fix", "-p", "flag"]).unwrap()["title"], "Fix -p flag");
        fails(&db, &["add", "Fix", "--", "it"], "give the text once");
        assert_eq!(run_(&db, &["note", "--kind", "decision", "--", "Use", "Postgres"]).unwrap()["kind"], "decision");
        assert_eq!(run_(&db, &["add", "-"]).unwrap()["title"], "-");
    }

    #[test]
    fn list_takes_all_deleted_and_pages() {
        let db = board::open_db(":memory:").unwrap();
        for i in 0..3 {
            run_(&db, &["add", &format!("T{i}")]).unwrap();
        }
        run_(&db, &["move", "1", "done"]).unwrap();
        run_(&db, &["update", "2", "--delete"]).unwrap();
        let titles = |args: &[&str]| run_(&db, args).unwrap().as_array().unwrap().iter().map(|t| t["title"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        assert_eq!(titles(&["list"]), ["T2"]);
        assert_eq!(titles(&["list", "--all"]), ["T2", "T0"]); // done comes after open work
        assert_eq!(titles(&["list", "--deleted"]), ["T1"]);
        fails(&db, &["list", "--all", "--status", "todo"], "one of --status, --all and --deleted");
        let page = run_(&db, &["list", "--all", "--limit", "1", "--with-total"]).unwrap();
        assert_eq!((page["tasks"].as_array().unwrap().len(), page["total"].as_i64(), page["has_more"].as_bool()), (1, Some(2), Some(true)));
        match run(&["list", "--all", "--limit", "1"].map(String::from), &db).unwrap() {
            Out::JsonNote(v, note) => assert!(v.is_array() && note.contains("showing tasks 1-1 of 2; add --offset 1"), "{note}"),
            _ => panic!("a cut-off list should say so"),
        }
        assert!(matches!(run(&["list", "--all"].map(String::from), &db).unwrap(), Out::Json(_)));
        fails(&db, &["list", "--limit", "501"], "limit must be");
    }

    #[test]
    fn the_skill_lists_every_option_and_tool() {
        let skill = include_str!("../skills/scrum/SKILL.md");
        for o in VALUES.iter().chain(&FLAGS).filter(|o| **o != "help") {
            assert!(skill.contains(&format!("--{o}")), "SKILL.md doesn't mention --{o}");
        }
        for t in crate::mcp::TOOLS {
            assert!(skill.contains(&format!("`{t}`")), "SKILL.md doesn't mention {t}");
        }
    }

    #[test]
    fn show_and_notes_read_a_task_and_its_notes() {
        let db = board::open_db(":memory:").unwrap();
        run_(&db, &["add", "Checkout"]).unwrap();
        run_(&db, &["note", "Stripe, not Adyen", "--kind", "decision", "--task", "1"]).unwrap();
        run_(&db, &["note", "Lunch at 1"]).unwrap();
        let t = run_(&db, &["show", "#1"]).unwrap();
        assert_eq!((t["task"]["title"].as_str(), t["notes"][0]["content"].as_str()), (Some("Checkout"), Some("Stripe, not Adyen")));
        assert_eq!(run_(&db, &["notes"]).unwrap().as_array().unwrap().len(), 2);
        assert_eq!(run_(&db, &["notes", "--task", "1"]).unwrap()[0]["kind"], "decision");
        assert_eq!(run_(&db, &["notes", "--kind", "note", "--with-total"]).unwrap()["total"], 1);
        fails(&db, &["show"], "missing task id");
    }
}
