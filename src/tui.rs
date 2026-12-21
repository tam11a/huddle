// The interactive board: state, keys and the event loop. Drawing lives in ui.rs.
// Same file and rules as the commands, so stand-ups see every move made here.
use crate::board::{self, CommitLog, Filter, NewTask, Patch, ProjectStat, Result, STATUSES, Task, fmt_id};
use crate::config::{Kind, SPECS, Spec};
use crate::pick::{self, Offer, Pick, Typed};
use crate::time::{DAY, now, start_of_day};
use crate::ui;
use ratatui::crossterm::event::{
    self, DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton,
    MouseEventKind,
};
use ratatui::crossterm::execute;
use ratatui::crossterm::terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode};
use ratatui::layout::Rect;
use rusqlite::Connection;
use serde_json::Value;
use std::io::stdout;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};
use unicode_segmentation::UnicodeSegmentation;

const FLOW: [&str; 5] = ["backlog", "todo", "doing", "review", "done"]; // < and > step along this; blocked sits beside doing
pub const PRIORITY: [&str; 4] = ["urgent", "high", "normal", "low"];
const REFRESH: Duration = Duration::from_secs(2); // picks up what Claude changes while the board is open

pub struct Board {
    /// One list of tasks per status, in STATUSES order; done holds what was done today, or in the last 7 days.
    pub cols: Vec<Vec<Task>>,
    pub per_day: Vec<u64>,
    pub projects: Vec<ProjectStat>,
    /// sprints running now, and those past their end that nobody closed ("over"), with their progress
    pub sprints: Vec<Value>,
    /// the running timer, wherever it was started: (task, started at, title)
    pub timer: Option<(i64, i64, String)>,
}

impl Board {
    /// Tasks finished today, whichever stretch the done column shows.
    pub fn done_today(&self) -> usize {
        self.per_day.last().copied().unwrap_or(0) as usize
    }
}

/// The board with done showing today's work.
#[cfg(test)]
pub fn load_board(db: &Connection, now: i64) -> Result<Board> {
    load(db, now, false)
}

/// The board; `week` makes done show the last 7 days instead of today.
pub fn load(db: &Connection, now: i64, week: bool) -> Result<Board> {
    // every open task (and what's done since `since`): 5,000 load in about 0.1 s, measured in speed_on_a_big_board
    let since = if week { start_of_day(start_of_day(now) - 6 * DAY) } else { start_of_day(now) };
    let f = Filter { status: Some("all"), done_since: Some(since), limit: Some(-1), ..Default::default() };
    let tasks = board::list_tasks(db, &f, now)?;
    let timer = match board::running_timer(db)? {
        Some((_, id, at)) => Some((id, at, board::get_task(db, id)?.title)),
        None => None,
    };
    let mut sprints: Vec<Value> = board::list_sprints(db, false, now)?.into_iter().filter(|s| s["state"] == "running" || s["state"] == "over").collect();
    sprints.sort_by_key(|s| s["state"] != "running"); // a running sprint first, then any left open past its end
    Ok(Board {
        cols: STATUSES.iter().map(|s| tasks.iter().filter(|t| t.status == *s).cloned().collect()).collect(),
        per_day: board::done_per_day(db, 14, now)?,
        projects: board::project_stats(db, start_of_day(start_of_day(now) - 6 * DAY))?,
        sprints,
        timer,
    })
}

#[derive(Clone, Copy)]
pub enum Action {
    /// a new task, into the column the cursor was on when `a` was pressed (TB-1)
    Add(&'static str),
    /// one of `FIELDS`, picked from the task page's list
    Field(i64),
    /// a command picked from the palette
    Run,
    Status(i64),
    Priority(i64),
    Sprint(i64),
    Repeat(i64),
    Waits(i64),
    Parent(i64),
    /// a criterion picked to edit, or a new one typed
    Criteria(i64),
    /// the text of the criterion at this place
    Criterion(i64, usize),
    Search,
    /// which project the board shows
    Show,
    Block(i64),
    Title(i64),
    Description(i64),
    Project(i64),
    Points(i64),
    Tags(i64),
    Due(i64),
    Delete(i64),
    /// a setting from the settings screen, written to the config file
    Setting(&'static str),
    /// one line of a list setting: the one at this place, or a new one
    Item(&'static str, Option<usize>),
}

/// Where the settings screen is: the row, the switch picked on a row that has several, and the line picked while
/// a list is open for editing.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Settings {
    pub row: usize,
    pub at: usize,
    pub item: Option<usize>,
}

/// A setting's value as the settings screen shows it and its prompt starts from: lists joined the way they're typed.
pub fn setting_text(key: &str) -> String {
    let v = &crate::config::get().view(board::db_source())["settings"][key]["value"];
    match v {
        Value::Array(items) => {
            let words: Vec<&str> = items.iter().filter_map(Value::as_str).collect();
            words.join(if key == "definition_of_done" { "; " } else { ", " })
        }
        Value::String(t) => t.clone(),
        Value::Null => String::new(),
        v => v.to_string(),
    }
}

/// The lines of a list setting.
pub fn setting_items(key: &str) -> Vec<String> {
    let v = &crate::config::get().view(board::db_source())["settings"][key]["value"];
    v.as_array().map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect()).unwrap_or_default()
}

/// Saves a setting, written as TOML (or resets it, with none), and says when it takes effect: the board's own focus
/// length at once, its look at the next start, and what other processes (the MCP server, the hooks) read when they
/// next start.
fn save_setting(s: &mut State, spec: &Spec, value: Option<&str>) -> Result<()> {
    let c = match value {
        Some(v) => crate::config::set(spec.key, v)?,
        None => crate::config::reset(spec.key)?,
    };
    s.focus_length = Duration::from_secs(c.focus_minutes * 60);
    let when = match spec.key {
        "mcp_tools" => "when Claude Code restarts",
        "db" | "theme" | "background" | "colors" | "intro" => "the next time the board opens",
        _ => "now",
    };
    let shown = setting_text(spec.key);
    s.msg = format!("{}: {}{}, applies {when}", spec.name, if shown.is_empty() { "none" } else { &shown }, if value.is_none() { " (the default)" } else { "" });
    Ok(())
}

/// The next multiple of `size` up or down from `v`, inside the range.
fn step(v: i64, up: bool, size: i64, min: i64, max: i64) -> i64 {
    let next = if up { v.div_euclid(size) + 1 } else { (v - 1).div_euclid(size) };
    (next * size).clamp(min, max)
}

/// The value one step along from the one in force, as it would be typed; None for a setting without steps.
fn stepped(spec: &Spec, up: bool, big: bool) -> Option<String> {
    let v = setting_text(spec.key);
    match spec.kind {
        Kind::Switch => Some((v != "true").to_string()),
        Kind::Choice(all) => {
            let i = all.iter().position(|x| *x == v).unwrap_or(0) + if up { 1 } else { all.len() - 1 };
            Some(all[i % all.len()].into())
        }
        Kind::Number { min, max, step: small, big: large, .. } => Some(step(v.parse().unwrap_or(min), up, if big { large } else { small }, min, max).to_string()),
        Kind::Time => {
            let (h, m) = crate::config::hh_mm(&v).unwrap_or_default();
            let t = step((h * 60 + m) as i64, up, if big { 60 } else { 15 }, 0, 23 * 60 + 59);
            Some(format!("{:02}:{:02}", t / 60, t % 60))
        }
        Kind::Many(_) | Kind::List | Kind::Sections | Kind::Text | Kind::Path => None,
    }
}

/// Flips one of the switches on a row that has several, keeping them in their own order.
fn flip(s: &mut State, spec: &Spec, all: &[&'static str], i: usize) -> Result<()> {
    let on = setting_items(spec.key);
    let new = all.iter().enumerate().filter(|(n, x)| on.iter().any(|o| o == *x) != (*n == i)).map(|(_, x)| *x);
    save_setting(s, spec, Some(&crate::config::toml_list(new)))
}

/// A board file worth saving: not a folder, and not a file that is something else.
fn check_board_file(typed: &str) -> Result<()> {
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));
    let path = crate::config::board_path(typed, home.as_deref().map(std::path::Path::new), cfg!(windows), "the board file")?;
    let p = std::path::Path::new(&path);
    if p.is_dir() {
        return board::err(format!("{path} is a folder; name a file in it, like scrum.db"));
    }
    let mut head = [0; 15];
    if p.metadata().is_ok_and(|m| m.len() > 0) {
        use std::io::Read;
        std::fs::File::open(p)?.read_exact(&mut head).ok();
        if &head != b"SQLite format 3" {
            return board::err(format!("{path} is there already and isn't a huddle board"));
        }
    }
    Ok(())
}

/// One step back: the task as it was before the last change and which fields that change touched, or the task
/// the last add created.
#[expect(clippy::large_enum_variant, reason = "only one Undo is ever held, in State; boxing would add an allocation per edit for no saving")]
enum Undo {
    Changed(Task, Vec<&'static str>),
    Added(i64),
}

/// The fields a patch sets, so undo puts back only those and leaves what Claude changed since alone (T-4).
fn touched(p: &Patch) -> Vec<&'static str> {
    let set = [
        ("status", p.status.is_some() || p.blocked_reason.is_some()),
        ("title", p.title.is_some()),
        ("description", p.description.is_some()),
        ("priority", p.priority.is_some()),
        ("due", p.due.is_some()),
        ("project", p.project.is_some()),
        ("deleted", p.delete || p.restore),
        ("sprint", p.sprint.is_some()),
        ("points", p.points.is_some()),
        ("parent", p.parent.is_some()),
        ("recur", p.recur.is_some()),
        ("tags", p.tags.is_some()),
        ("blocked_by", p.blocked_by.is_some()),
        ("criteria", p.criteria.is_some()),
    ];
    set.iter().filter(|(_, on)| *on).map(|(f, _)| *f).collect()
}

pub struct Focus {
    pub id: i64,
    pub title: String,
    pub started: Instant,
    pub length: Duration,
}

pub struct Prompt {
    pub label: String,
    pub value: String,
    /// where typing goes, in grapheme clusters (what reads as one character: é as e and an accent, 👍🏽) from the
    /// start, so the cursor never lands inside one (TB-10)
    pub cursor: usize,
    pub confirm: bool,
    pub opened: Instant,
    pub action: Action,
    /// what there is to pick from, and which row of it is picked
    pub offer: Option<Offer>,
    pub row: usize,
}

impl Prompt {
    /// The rows on offer for what's typed so far.
    pub fn rows(&self, now: i64) -> Vec<Pick> {
        self.offer.as_ref().map(|o| o.rows(&self.value, self.byte(self.cursor), now)).unwrap_or_default()
    }

    /// Keys that work on the offer: moving in it, switching a row on or off, and finishing the word being typed.
    fn choose(&mut self, k: &str, now: i64) -> bool {
        let rows = self.rows(now);
        let words = matches!(self.offer, Some(Offer::Words { .. }));
        let picked = rows.get(self.row.min(rows.len().saturating_sub(1)));
        match k {
            "up" | "wheelup" if !rows.is_empty() => self.row = self.row.min(rows.len() - 1).saturating_sub(1),
            "down" | "wheeldown" if !rows.is_empty() => self.row = (self.row + 1).min(rows.len() - 1),
            "tab" | "return" if words => match picked {
                Some(p) if k == "tab" || self.row > 0 || pick::begun(&self.value, self.byte(self.cursor)) => {
                    let (text, to) = pick::complete(&self.value, self.byte(self.cursor), &p.value);
                    self.cursor = text[..to].graphemes(true).count();
                    self.value = text;
                    self.row = 0;
                }
                None if k == "tab" => {
                    // straight to the projects
                    let gap = self.value[..self.byte(self.cursor)].ends_with(|c: char| !c.is_whitespace());
                    self.insert(if gap { " @" } else { "@" });
                    self.row = 0;
                }
                _ => return false,
            },
            // a comma means a list typed out, spaces and all
            // and in a list of tasks a space is part of the title being looked for
            " " | "tab"
                if self.offer.as_ref().is_some_and(Offer::many)
                    && !self.value.contains(',')
                    && (k == "tab" || self.value.is_empty() || matches!(self.offer, Some(Offer::List { typed: Typed::New(_), .. }))) =>
            {
                if let Some(value) = picked.map(|p| p.value.clone()) {
                    self.flip(&value, None);
                    if !self.value.is_empty() {
                        (self.value, self.cursor, self.row) = (String::new(), 0, 0);
                    }
                }
            }
            _ => return false,
        }
        true
    }

    /// Switches one row of a list that takes several on or off, adding it when it's new.
    fn flip(&mut self, value: &str, to: Option<bool>) {
        let Some(Offer::List { all, .. }) = &mut self.offer else { return };
        match all.iter_mut().find(|p| p.value.eq_ignore_ascii_case(value)) {
            Some(p) => p.on = to.unwrap_or(!p.on),
            None => all.insert(0, Pick { on: true, ..Pick::new(value, value, "new") }),
        }
    }

    /// What enter saves: the picked row, every row that's on, or the text as it is.
    fn answer(&mut self, now: i64) -> String {
        let rows = self.rows(now);
        let picked = rows.get(self.row.min(rows.len().saturating_sub(1))).map(|p| p.value.clone());
        let typed = self.value.trim().to_string();
        match &self.offer {
            Some(Offer::List { many: true, .. }) => {
                if let Some(v) = picked.filter(|_| !typed.is_empty()) {
                    self.flip(&v, Some(true));
                }
                let Some(Offer::List { all, .. }) = &self.offer else { return typed };
                all.iter().filter(|p| p.on).map(|p| p.value.as_str()).collect::<Vec<_>>().join(", ")
            }
            Some(Offer::List { .. }) => picked.unwrap_or(typed),
            _ => typed,
        }
    }

    fn byte(&self, at: usize) -> usize {
        self.value.grapheme_indices(true).nth(at).map_or(self.value.len(), |(b, _)| b)
    }

    /// Puts text in at the cursor and moves the cursor past it. A combining mark or an emoji modifier joins the
    /// character before it, so the cursor is counted again rather than moved on by what was typed.
    pub fn insert(&mut self, text: &str) {
        let b = self.byte(self.cursor);
        self.value.insert_str(b, text);
        self.cursor = self.value[..b + text.len()].graphemes(true).count();
    }

    /// Cuts the grapheme clusters in [from, to).
    fn cut(&mut self, from: usize, to: usize) {
        let (a, b) = (self.byte(from), self.byte(to));
        self.value.replace_range(a..b, "");
        self.cursor = from;
    }

    /// Cursor movement and deletion; false when the key isn't one of them.
    fn edit(&mut self, k: &str) -> bool {
        let n = self.value.graphemes(true).count();
        let c = self.cursor.min(n);
        match k {
            "left" => self.cursor = c.saturating_sub(1),
            "right" => self.cursor = (c + 1).min(n),
            "home" => self.cursor = 0,
            "end" => self.cursor = n,
            "backspace" if c > 0 => self.cut(c - 1, c),
            "delete" if c < n => self.cut(c, c + 1),
            "ctrl-w" => {
                // the word before the cursor, and the spaces after it
                let space: Vec<bool> = self.value.graphemes(true).map(|g| g.chars().all(char::is_whitespace)).collect();
                let mut from = c;
                while from > 0 && space[from - 1] {
                    from -= 1;
                }
                while from > 0 && !space[from - 1] {
                    from -= 1;
                }
                self.cut(from, c);
            }
            "ctrl-u" => self.cut(0, n),
            "backspace" | "delete" => {}
            _ => return false,
        }
        true
    }
}

/// Everything the task page shows, read when it opens and again with each refresh.
pub struct TaskPage {
    pub task: Task,
    pub subtasks: Vec<Task>,
    /// newest first: (when, event type, payload)
    pub history: Vec<(i64, String, Value)>,
    /// newest first
    pub notes: Vec<board::Note>,
    pub timing: bool,
}

pub fn load_page(db: &Connection, id: i64, now: i64) -> Result<TaskPage> {
    let parent = id.to_string();
    Ok(TaskPage {
        task: board::get_task(db, id)?,
        subtasks: board::list_tasks(db, &Filter { status: Some("all"), parent: Some(&parent), ..Default::default() }, now)?,
        history: board::task_history(db, id, 30)?,
        notes: board::list_notes(db, &board::NoteFilter { task: Some(&parent), limit: Some(board::MAX_PAGE), ..Default::default() })?.items,
        timing: board::running_timer(db)?.is_some_and(|r| r.1 == id),
    })
}

/// How far the open screen is scrolled. Only one screen is open at a time, so one offset serves them all, and
/// opening a screen starts it at the top. Drawing clamps `top` to the content and records how many rows fit.
#[derive(Default, Clone, Copy)]
pub struct Scroll {
    pub top: usize,
    pub height: usize,
}

/// What a mouse click on a spot of the board picks.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Hit {
    Task(i64),
    Column(usize),
    /// what a key does, for the footer and the header's project filter
    Key(&'static str),
    /// a settings row, one of the choices, switches or arrows on it, or a line of an open list
    Setting(usize),
    Part(usize, usize),
    Item(usize),
    /// a row a prompt offers
    Offer(usize),
}

pub struct State {
    /// The selected task's id. The cursor positions below follow it, so a re-sort, a refresh or a change made
    /// by Claude never moves the selection onto another task.
    pub sel: Option<i64>,
    pub col: usize,
    pub rows: Vec<i64>,
    pub prompt: Option<Prompt>,
    pub standup: Option<(Value, Value)>,
    /// the stand-up while git reads the commits on another thread (T-9): the answer comes on this channel
    pub standup_wait: Option<Receiver<CommitLog>>,
    /// your stand-up as it is now, for the preview on the settings screen; its commits follow when git has read them
    pub preview: Option<(Value, Value)>,
    preview_wait: Option<Receiver<CommitLog>>,
    /// text to put on the clipboard, which the event loop writes to the terminal
    pub copy: Option<String>,
    pub report: Option<(Value, Instant)>,
    pub sprint_view: Option<(Value, Instant)>,
    pub task_page: Option<TaskPage>,
    pub help: bool,
    /// the settings screen, and what's picked on it
    pub settings: Option<Settings>,
    /// a newer huddle on GitHub, as the last daily check found
    pub update: Option<String>,
    /// install it once the board closes and the terminal is back
    pub upgrade: bool,
    pub scroll: Scroll,
    /// where each card, row and column was last drawn, for mouse clicks
    pub hits: Vec<(Rect, Hit)>,
    pub msg: String,
    pub err: bool,
    pub quit: bool,
    // what's shown: a text filter, a project filter, and the list view instead of columns
    pub filter: String,
    pub project: Option<String>,
    pub list: bool,
    pub list_row: i64,
    pub focus: Option<Focus>,
    /// how long a focus session lasts: focus_minutes in the config file, 25 by default
    pub focus_length: Duration,
    /// done shows the last 7 days instead of today
    pub done_week: bool,
    /// the last errors, oldest first, with when they happened: the toast fades, this stays (T-10)
    pub errors: Vec<(i64, String)>,
    /// said on the terminal after the board closes
    pub farewell: Option<String>,
    undo: Option<Undo>,
    // motion: when things happened, and the eased values the drawing chases
    pub started: Instant,
    pub intro: Option<Instant>,
    pub toast: Instant,
    pub flash: Option<(i64, Instant)>,
    pub gauge: f64,
    pub gauge_to: f64,
    pub grow: f64,
}

impl State {
    pub fn new() -> Self {
        let t = Instant::now();
        State {
            sel: None,
            col: board::col("doing"),
            rows: vec![0; STATUSES.len()],
            prompt: None,
            standup: None,
            standup_wait: None,
            preview: None,
            preview_wait: None,
            copy: None,
            report: None,
            sprint_view: None,
            task_page: None,
            help: false,
            settings: None,
            update: None,
            upgrade: false,
            scroll: Scroll::default(),
            hits: vec![],
            msg: String::new(),
            err: false,
            quit: false,
            filter: String::new(),
            project: None,
            list: false,
            list_row: 0,
            focus: None,
            focus_length: Duration::from_secs(crate::config::get().focus_minutes * 60),
            done_week: false,
            errors: vec![],
            farewell: None,
            undo: None,
            started: t,
            intro: None,
            toast: t,
            flash: None,
            gauge: 0.0,
            gauge_to: 0.0,
            grow: 0.0,
        }
    }
}

/// Clamps the cursor to the board and returns the selected task, if any.
pub fn pick<'b>(s: &mut State, cols: &'b [Vec<Task>]) -> Option<&'b Task> {
    for (r, col) in s.rows.iter_mut().zip(cols) {
        *r = (*r).min(col.len() as i64 - 1).max(0);
    }
    cols[s.col].get(s.rows[s.col] as usize)
}

/// The board's columns after the search and the project filter; while searching, what's being typed filters live.
pub fn shown(b: &Board, s: &State, now: i64) -> Vec<Vec<Task>> {
    let q = match &s.prompt {
        Some(p) if matches!(p.action, Action::Search) => pick::query(&p.value, now),
        _ => pick::query(&s.filter, now),
    };
    let keep = |t: &Task| s.project.as_ref().is_none_or(|p| t.project.as_deref().unwrap_or(pick::NONE) == p) && q.matches(t);
    b.cols.iter().map(|c| c.iter().filter(|t| keep(t)).cloned().collect()).collect()
}

/// Every shown task in one list, most urgent first: doing, blocked, review, todo, inbox, backlog, done.
pub fn listed(cols: &[Vec<Task>]) -> Vec<Task> {
    ["doing", "blocked", "review", "todo", "inbox", "backlog", "done"].iter().flat_map(|s| cols[board::col(s)].iter().cloned()).collect()
}

/// The selected task, in whichever view is showing. The cursor first moves to wherever the selected task is now;
/// when it's gone (deleted, filtered out, done on an earlier day) the task under the cursor becomes the selection.
pub fn selected(s: &mut State, cols: &[Vec<Task>]) -> Option<Task> {
    let found = s.sel.is_some_and(|id| place(s, cols, id));
    let t = at_cursor(s, cols);
    // while a search is being typed it may hide the selection for a moment: keep it, so esc brings it back
    let searching = s.prompt.as_ref().is_some_and(|p| matches!(p.action, Action::Search));
    if found || !searching {
        s.sel = t.as_ref().map(|t| t.id);
    }
    t
}

/// The task under the cursor, clamping the cursor to the board.
fn at_cursor(s: &mut State, cols: &[Vec<Task>]) -> Option<Task> {
    if s.list {
        let l = listed(cols);
        s.list_row = s.list_row.min(l.len() as i64 - 1).max(0);
        l.get(s.list_row as usize).cloned()
    } else {
        pick(s, cols).cloned()
    }
}

/// Moves both cursors (columns and list) onto a task; false when it isn't shown.
fn place(s: &mut State, cols: &[Vec<Task>], id: i64) -> bool {
    for (c, col) in cols.iter().enumerate() {
        if let Some(r) = col.iter().position(|t| t.id == id) {
            s.col = c;
            s.rows[c] = r as i64;
        }
    }
    let Some(r) = listed(cols).iter().position(|t| t.id == id) else { return false };
    s.list_row = r as i64;
    true
}

fn follow(s: &mut State, db: &Connection, id: i64, now: i64) -> Result<()> {
    s.sel = Some(id);
    place(s, &shown(&load(db, now, s.done_week)?, s, now), id);
    Ok(())
}

/// Reads the commits a stand-up needs. That runs git in every registered repo, which can be slow (up to
/// `GIT_TIMEOUT` a repo), so it runs on another thread; with no repos registered there is nothing to wait for.
fn read_commits(db: &Connection, now: i64) -> Result<Option<Receiver<CommitLog>>> {
    let repos = board::list_projects(db)?;
    if repos.is_empty() {
        return Ok(None);
    }
    let (tx, rx) = channel();
    let from = board::commit_span("last_workday", now);
    std::thread::spawn(move || {
        let _ = tx.send(board::git_commits(&repos, from, now, board::GIT_TIMEOUT));
    });
    Ok(Some(rx))
}

/// Opens the stand-up, or says it's loading while git reads the commits.
fn open_standup(s: &mut State, db: &Connection, now: i64) -> Result<()> {
    s.standup_wait = read_commits(db, now)?;
    if s.standup_wait.is_none() {
        s.standup = Some(board::standup(db, &CommitLog::default(), now)?);
    }
    Ok(())
}

/// Opens the settings, with today's stand-up to preview its format on: without commits at first.
fn open_settings(s: &mut State, db: &Connection, now: i64) -> Result<()> {
    s.settings = Some(Settings::default());
    s.preview = Some(board::standup(db, &CommitLog::default(), now)?);
    s.preview_wait = read_commits(db, now)?;
    Ok(())
}

/// What a commit reader has sent; None while it is still reading.
fn arrived(rx: &Option<Receiver<CommitLog>>) -> Option<CommitLog> {
    match rx.as_ref()?.try_recv() {
        Ok(log) => Some(log),
        Err(TryRecvError::Empty) => None,
        Err(TryRecvError::Disconnected) => Some(CommitLog { warnings: vec!["reading commits failed, so they are left out".into()], ..Default::default() }),
    }
}

/// Shows the stand-up, and the one the settings preview, once their commits have arrived.
fn take_standup(s: &mut State, db: &Connection, now: i64) {
    if let Some(log) = arrived(&s.preview_wait) {
        s.preview_wait = None;
        s.preview = board::standup(db, &log, now).ok().or(s.preview.take());
    }
    let Some(log) = arrived(&s.standup_wait) else { return };
    s.standup_wait = None;
    match board::standup(db, &log, now) {
        Ok(sd) => s.standup = Some(sd),
        Err(e) => fail(s, e.0, now),
    }
}

/// Ends the focus session when its time is up (stopping only its own task's timer), when its task is finished or
/// deleted, or when its timer was stopped or replaced elsewhere (TB-6); then the header shows whatever timer runs.
pub fn tick(s: &mut State, db: &Connection, t: Instant, now: i64) {
    take_standup(s, db, now);
    let Some(f) = &s.focus else { return };
    let closed = board::get_task(db, f.id).map_or(true, |task| task.status == "done" || task.deleted_at.is_some());
    // a timer that can't be read for a moment is taken to be still running: the next tick looks again
    let timing = board::running_timer(db).map_or(true, |r| r.is_some_and(|r| r.1 == f.id));
    let up = t.saturating_duration_since(f.started) >= f.length;
    if !(closed || up || !timing) {
        return;
    }
    let f = s.focus.take().unwrap();
    let _ = board::stop_timer_on(db, f.id, now); // a timer started elsewhere on another task keeps running
    s.msg = if closed {
        format!("focus ended: {} {} is closed", fmt_id(f.id), f.title)
    } else if !timing {
        format!("focus ended: the timer on {} {} was stopped elsewhere", fmt_id(f.id), f.title)
    } else {
        format!("focus done: {} min on {} {}", f.length.as_secs() / 60, fmt_id(f.id), f.title)
    };
    s.err = false;
    s.toast = t;
    s.flash = Some((f.id, t));
}

fn undo(s: &mut State, db: &Connection, now: i64) -> Result<()> {
    match s.undo.take() {
        None => s.msg = "nothing to undo".into(),
        Some(Undo::Added(id)) => {
            let t = board::update_task(db, &id.to_string(), &Patch { delete: true, ..Default::default() }, now)?;
            s.msg = format!("{} {}: add undone", fmt_id(t.id), t.title);
        }
        Some(Undo::Changed(p, fields)) => {
            let cur = board::get_task(db, p.id)?;
            let (priority, project) = (p.priority.to_string(), p.project.clone().unwrap_or_default());
            let due = p.due_at.map_or("none".into(), crate::time::fmt_local_iso);
            let or_none = |v: Option<String>| v.unwrap_or_else(|| "none".into());
            let (sprint, points) = (or_none(p.sprint_id.map(|i| i.to_string())), or_none(p.points.map(|n| n.to_string())));
            let (parent, recur, tags) = (or_none(p.parent_id.map(|i| i.to_string())), or_none(p.recur.clone()), p.tags.join(","));
            // only what the last change touched goes back; anything else changed since (by Claude, say) stays
            let on = |f: &str| fields.contains(&f);
            let back = |f: &str, v: &'_ str| -> Option<String> { on(f).then(|| v.to_string()) };
            let (status, title, description) = (back("status", &p.status), back("title", &p.title), back("description", &p.description));
            let (priority, due, project) = (back("priority", &priority), back("due", &due), back("project", &project));
            let (sprint, points, parent, recur, tags) =
                (back("sprint", &sprint), back("points", &points), back("parent", &parent), back("recur", &recur), back("tags", &tags));
            let ids = p.blocked_by.iter().map(i64::to_string).collect::<Vec<_>>().join(",");
            let blocked_by = back("blocked_by", if ids.is_empty() { "none" } else { &ids });
            let texts = p.criteria.iter().map(|c| c.0.as_str()).collect::<Vec<_>>().join("\n");
            let criteria = back("criteria", if texts.is_empty() { "none" } else { &texts });
            // a criterion that comes back is met again if it was
            let met: Vec<String> = p.criteria.iter().enumerate().filter(|(_, c)| c.1).map(|(i, _)| (i + 1).to_string()).collect();
            let check = back("criteria", &met.join(",")).filter(|m| !m.is_empty());
            let t = board::update_task(
                db,
                &p.id.to_string(),
                &Patch {
                    status: status.as_deref(),
                    blocked_reason: if on("status") && p.status == "blocked" { p.blocked_reason.as_deref() } else { None },
                    title: title.as_deref(),
                    description: description.as_deref(),
                    priority: priority.as_deref(),
                    due: due.as_deref(),
                    project: project.as_deref(),
                    restore: on("deleted") && cur.deleted_at.is_some() && p.deleted_at.is_none(),
                    delete: false,
                    sprint: sprint.as_deref(),
                    points: points.as_deref(),
                    parent: parent.as_deref(),
                    recur: recur.as_deref(),
                    tags: tags.as_deref(),
                    blocked_by: blocked_by.as_deref(),
                    criteria: criteria.as_deref(),
                    check: check.as_deref(),
                    uncheck: None,
                },
                now,
            )?;
            follow(s, db, t.id, now)?;
            s.msg = format!("{} {}: undone", fmt_id(t.id), t.title);
            s.flash = Some((t.id, Instant::now()));
        }
    }
    Ok(())
}

fn ask(s: &mut State, label: &str, value: &str, action: Action) {
    s.prompt = Some(Prompt {
        label: label.into(),
        value: value.into(),
        cursor: value.graphemes(true).count(),
        confirm: false,
        opened: Instant::now(),
        action,
        offer: None,
        row: 0,
    });
}

/// Asks with a list to pick from, on the row whose value is `now_is`.
fn offer(s: &mut State, label: &str, all: Vec<Pick>, now_is: &str, typed: Typed, action: Action) {
    ask(s, label, "", action);
    if let Some(p) = &mut s.prompt {
        p.row = all.iter().position(|x| x.value == now_is).unwrap_or(0);
        p.offer = Some(Offer::List { all, many: false, typed });
    }
}

/// Asks for text that understands the short forms !high @web #bug due:fri.
fn ask_words(s: &mut State, db: &Connection, b: &Board, label: &str, value: &str, action: Action) -> Result<()> {
    ask(s, label, value, action);
    let projects = b.projects.iter().map(|p| p.slug.clone()).chain([pick::NONE.to_string()]).collect();
    let tags = board::tags_in_use(db)?.into_iter().map(|t| t.0).collect();
    if let Some(p) = &mut s.prompt {
        p.offer = Some(Offer::Words { projects, tags });
    }
    Ok(())
}

/// The registered projects to pick from, with how much is open in each, and `none` for no project.
fn project_picks(b: &Board) -> Vec<Pick> {
    let mut all: Vec<Pick> = b.projects.iter().map(|p| Pick::new(&p.slug, &p.slug, format!("{} open", p.open))).collect();
    all.push(Pick::new(pick::NONE, "no project", if all.is_empty() { "none registered yet: huddle project add <slug> <folder>" } else { "" }));
    all
}

/// True while a screen (help, stand-up, report, sprint or a task page) covers the board.
pub fn screen_open(s: &State) -> bool {
    s.help || s.settings.is_some() || s.standup.is_some() || s.standup_wait.is_some() || s.report.is_some() || s.sprint_view.is_some() || s.task_page.is_some()
}

/// Keys on the settings screen: ↑↓ picks a row, and the rest acts by the setting's kind: ←→ steps a value (with
/// shift, further) or picks one of several switches, space or its number flips it, enter turns, types or opens it, r
/// goes back to the default. U installs a newer release after the board closes, c checks GitHub now.
fn settings_key(s: &mut State, at: Settings, k: &str, db: &Connection, now: i64) -> Result<()> {
    let spec = &SPECS[at.row];
    if let Some(i) = at.item {
        return if spec.kind == Kind::Sections { sections_key(s, spec, at, i, k) } else { list_key(s, spec, at, i, k) };
    }
    let (up, big) = (matches!(k, "right" | "l" | "shift-right" | "L"), matches!(k, "shift-left" | "shift-right" | "H" | "L"));
    match (k, spec.kind) {
        ("q" | "escape", _) => s.settings = None,
        ("up" | "k" | "wheelup", _) => s.settings = Some(Settings { row: at.row.saturating_sub(1), ..Default::default() }),
        ("down" | "j" | "wheeldown", _) => s.settings = Some(Settings { row: (at.row + 1).min(SPECS.len() - 1), ..Default::default() }),
        ("left" | "h" | "right" | "l", Kind::Many(all)) => {
            s.settings = Some(Settings { at: if up { (at.at + 1).min(all.len() - 1) } else { at.at.saturating_sub(1) }, ..at });
        }
        ("return" | " ", Kind::Many(all)) => flip(s, spec, all, at.at)?,
        (_, Kind::Many(all)) if k.parse().is_ok_and(|n: usize| (1..=all.len()).contains(&n)) => {
            let i = k.parse::<usize>().unwrap_or(1) - 1;
            s.settings = Some(Settings { at: i, ..at });
            flip(s, spec, all, i)?;
        }
        ("return" | " ", Kind::Switch | Kind::Choice(_)) | ("left" | "h" | "right" | "l" | "shift-left" | "shift-right" | "H" | "L", _) => {
            if let Some(v) = stepped(spec, up || matches!(k, "return" | " "), big) {
                save_setting(s, spec, Some(&crate::config::toml_value(spec.key, &v)))?;
            }
        }
        ("return" | " ", Kind::List | Kind::Sections) => s.settings = Some(Settings { item: Some(0), ..at }),
        ("return" | " ", _) => ask(s, spec.name, &setting_text(spec.key), Action::Setting(spec.key)),
        ("r", _) => save_setting(s, spec, None)?,
        _ => settings_update_key(s, k, db, now)?,
    }
    Ok(())
}

/// Keys while a list setting is open: a adds a line, e or enter edits the picked one, x removes it, J and K move it.
fn list_key(s: &mut State, spec: &Spec, at: Settings, i: usize, k: &str) -> Result<()> {
    let mut items = setting_items(spec.key);
    let last = items.len().saturating_sub(1);
    let mut go = |i: usize| s.settings = Some(Settings { item: Some(i), ..at });
    match k {
        "q" | "escape" => s.settings = Some(Settings { item: None, ..at }),
        "up" | "k" | "wheelup" => go(i.saturating_sub(1)),
        "down" | "j" | "wheeldown" => go((i + 1).min(last)),
        "a" => ask(s, &format!("Add to {}", spec.name), "", Action::Item(spec.key, None)),
        "e" | "return" if i < items.len() => ask(s, spec.name, &items[i], Action::Item(spec.key, Some(i))),
        "x" | "delete" if i < items.len() => {
            items.remove(i);
            go(i.min(items.len().saturating_sub(1)));
            save_items(s, spec, &items)?;
        }
        "J" | "K" | "shift-down" | "shift-up" if i < items.len() => {
            let to = if matches!(k, "J" | "shift-down") { (i + 1).min(last) } else { i.saturating_sub(1) };
            items.swap(i, to);
            go(to);
            save_items(s, spec, &items)?;
        }
        _ => {}
    }
    Ok(())
}

/// The stand-up's parts as the settings screen lists them: those shown, in order, then the rest. Each is its part,
/// its heading, and whether it shows.
pub fn section_rows() -> Vec<(&'static str, String, bool)> {
    let on = &crate::config::get().standup_sections;
    let off = crate::config::PARTS.iter().filter(|(p, _)| on.iter().all(|(o, _)| o != p));
    on.iter().map(|(p, h)| (*p, h.clone(), true)).chain(off.map(|(p, h)| (*p, h.to_string(), false))).collect()
}

/// Keys while the stand-up's sections are open: space shows or hides one, e or enter writes its heading, J and K move it.
fn sections_key(s: &mut State, spec: &Spec, at: Settings, i: usize, k: &str) -> Result<()> {
    let mut rows = section_rows();
    let i = i.min(rows.len() - 1);
    let part = rows[i].0;
    match k {
        " " | "x" => rows[i].2 = !rows[i].2,
        "e" | "return" if rows[i].2 => {
            ask(s, &format!("Heading for {part}"), &rows[i].1, Action::Item(spec.key, Some(i)));
            return Ok(());
        }
        "J" | "shift-down" if rows.get(i + 1).is_some_and(|r| r.2) && rows[i].2 => rows.swap(i, i + 1),
        "K" | "shift-up" if i > 0 && rows[i].2 => rows.swap(i, i - 1),
        "q" | "escape" | "up" | "k" | "wheelup" | "down" | "j" | "wheeldown" => {
            let item = match k {
                "q" | "escape" => None,
                "up" | "k" | "wheelup" => Some(i.saturating_sub(1)),
                _ => Some((i + 1).min(rows.len() - 1)),
            };
            s.settings = Some(Settings { item, ..at });
            return Ok(());
        }
        _ => return Ok(()),
    }
    let shown: Vec<String> = rows.iter().filter(|r| r.2).map(|(p, h, _)| format!("{p}: {h}")).collect();
    save_items(s, spec, &shown)?;
    // the cursor stays on the part it was on, wherever that went
    s.settings = Some(Settings { item: section_rows().iter().position(|r| r.0 == part), ..at });
    Ok(())
}

/// Saves a list setting's lines; none at all is the default.
fn save_items(s: &mut State, spec: &Spec, items: &[String]) -> Result<()> {
    save_setting(s, spec, Some(&crate::config::toml_list(items.iter().map(String::as_str))))
}

/// c and U on the settings screen: check GitHub for a newer huddle, and install it.
fn settings_update_key(s: &mut State, k: &str, db: &Connection, now: i64) -> Result<()> {
    match k {
        "c" => {
            let v = crate::update::check(db, now)?;
            s.update = crate::update::available(db);
            s.msg = if v["newer"] == true {
                format!("huddle {} is out: press U to install it", v["latest"].as_str().unwrap_or(""))
            } else {
                format!("huddle {} is the latest", crate::update::CURRENT)
            };
        }
        "U" => match &s.update {
            Some(v) => {
                s.farewell = Some(format!("installing huddle {v}…"));
                (s.upgrade, s.quit) = (true, true);
            }
            None => s.msg = "no newer release known: press c to check GitHub".into(),
        },
        _ => {}
    }
    Ok(())
}

/// Keys on an open screen: scroll it, or close it with q or esc. Anything else does nothing, so a stray key
/// can't close a long report you're reading. A task page also takes E (write the description), f (focus on the
/// task, or stop) and 1-9 (check or uncheck that acceptance criterion), the keys its hints name (TB-11).
fn screen_key(s: &mut State, k: &str, db: &Connection, now: i64) -> Result<()> {
    if let Some(at) = s.settings {
        return settings_key(s, at, k, db, now);
    }
    if let Some(t) = s.task_page.as_ref().map(|p| p.task.clone())
        && let Some(n) = k.parse::<usize>().ok().filter(|n| (1..=t.criteria.len().min(9)).contains(n))
    {
        let n_ = n.to_string();
        let met = t.criteria[n - 1].1;
        let patch = if met { Patch { uncheck: Some(&n_), ..Default::default() } } else { Patch { check: Some(&n_), ..Default::default() } };
        board::update_task(db, &t.id.to_string(), &patch, now)?;
        s.task_page = Some(load_page(db, t.id, now)?);
        s.msg = format!("{} criterion {n} {}", fmt_id(t.id), if met { "unchecked" } else { "met" });
        return Ok(());
    }
    if let Some(t) = s.task_page.as_ref().map(|p| p.task.clone()).filter(|_| matches!(k, "e" | "return" | "E" | "c" | "f")) {
        match k {
            "E" => edit_field(s, db, &t, "description", now)?,
            "c" => edit_field(s, db, &t, "criteria", now)?,
            "f" => toggle_focus(s, db, Some(&t), now)?,
            _ => edit_task(s, &t),
        }
        return Ok(());
    }
    if let (Some((y, t)), "y") = (&s.standup, k) {
        s.copy = Some(board::standup_text(y, t));
        s.msg = "stand-up copied; if your terminal blocks that, huddle standup prints it".into();
        return Ok(());
    }
    if s.standup.is_some() && k == "," {
        s.standup = None;
        open_settings(s, db, now)?;
        s.settings = SPECS.iter().position(|x| x.group == "Stand-up").map(|row| Settings { row, ..Default::default() });
        return Ok(());
    }
    let sc = &mut s.scroll;
    let page = sc.height.saturating_sub(1).max(1);
    match k {
        "q" | "escape" => {
            s.help = false;
            s.standup = None;
            s.standup_wait = None; // git finishes on its own; its answer is dropped
            s.report = None;
            s.sprint_view = None;
            s.task_page = None;
        }
        "up" | "k" => sc.top = sc.top.saturating_sub(1),
        "down" | "j" => sc.top += 1,
        "wheelup" => sc.top = sc.top.saturating_sub(3),
        "wheeldown" => sc.top += 3,
        "pageup" => sc.top = sc.top.saturating_sub(page),
        "pagedown" | " " => sc.top += page,
        "home" | "g" => sc.top = 0,
        "end" | "G" => sc.top = usize::MAX / 2, // drawing clamps it to the last screenful
        _ => {}
    }
    Ok(())
}

/// Text as base64, for the terminal's clipboard escape code.
fn base64(text: &str) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in text.as_bytes().chunks(3) {
        let n = c.iter().fold(0, |n, b| n << 8 | *b as usize) << (8 * (3 - c.len()));
        for i in 0..4 {
            out.push(if i <= c.len() { ABC[n >> (18 - 6 * i) & 63] as char } else { '=' });
        }
    }
    out
}

/// f: stops the focus session if one runs, or starts one on the task.
fn toggle_focus(s: &mut State, db: &Connection, t: Option<&Task>, now: i64) -> Result<()> {
    if let Some(f) = s.focus.take() {
        board::stop_timer_on(db, f.id, now)?;
        let spent = board::get_task(db, f.id).map(|t| board::fmt_minutes(t.spent)).unwrap_or_default();
        s.msg = format!("focus stopped after {} min on {} ({spent} in all)", f.started.elapsed().as_secs() / 60, fmt_id(f.id));
        return Ok(());
    }
    let Some(t) = t else { return Ok(()) };
    board::start_timer(db, &t.id.to_string(), now)?; // also moves inbox, backlog and todo to doing
    s.flash = Some((t.id, Instant::now()));
    s.focus = Some(Focus { id: t.id, title: t.title.clone(), started: Instant::now(), length: s.focus_length });
    s.msg = format!("focus: {} min on {} {}", s.focus_length.as_secs() / 60, fmt_id(t.id), t.title);
    Ok(())
}

/// Pasted text goes into the open prompt at the cursor; it never submits. Only the description keeps line breaks.
pub fn paste(s: &mut State, text: &str) {
    let Some(p) = s.prompt.as_mut().filter(|p| !p.confirm) else { return };
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let lines = matches!(p.action, Action::Description(_));
    let clean: String = text
        .chars()
        .filter_map(|c| match c {
            '\n' if lines => Some('\n'),
            '\n' | '\t' => Some(' '),
            c if c.is_control() => None,
            c => Some(c),
        })
        .collect();
    p.insert(&clean);
}

/// A left click: selects the card or list row under it, or the column. Ignored while a prompt or screen is up.
pub fn click(s: &mut State, x: u16, y: u16, db: &Connection, now: i64) {
    let spot = ratatui::layout::Position { x, y };
    // cards are recorded after their column, so the last match is the most specific
    let Some(&(_, hit)) = s.hits.iter().rev().find(|(r, _)| r.contains(spot)) else { return };
    let settings = |row, at| Some(Settings { row, at, item: None });
    match hit {
        Hit::Key(k) => return press(s, k, db, now),
        Hit::Offer(i) => {
            let Some(p) = &mut s.prompt else { return };
            p.row = i;
            // a list that takes several stays open for the next one; so does text with a word finished in it
            let stays = p.offer.as_ref().is_some_and(|o| o.many() || matches!(o, Offer::Words { .. }));
            return press(s, if stays { "tab" } else { "return" }, db, now);
        }
        // the first click picks a row, the next acts on it like enter
        Hit::Setting(row) if s.settings.is_some_and(|at| at.row == row && at.item.is_none()) => return press(s, "return", db, now),
        Hit::Setting(row) => {
            s.settings = settings(row, 0);
            return;
        }
        Hit::Item(i) => {
            let Some(at) = s.settings else { return };
            s.settings = Some(Settings { item: Some(i), ..at });
            if at.item == Some(i) {
                press(s, if SPECS[at.row].kind == Kind::Sections { " " } else { "return" }, db, now);
            }
            return;
        }
        Hit::Part(row, i) => {
            s.settings = settings(row, 0);
            let k = match SPECS[row].kind {
                Kind::Many(_) => (i + 1).to_string(),
                Kind::Number { .. } | Kind::Time => if i == 0 { "left" } else { "right" }.into(),
                Kind::Switch | Kind::Choice(_) => {
                    // the choice clicked, not the next one along
                    let v = if let Kind::Choice(all) = SPECS[row].kind { all[i] } else { ["true", "false"][i] };
                    if setting_text(SPECS[row].key) != v
                        && let Err(e) = save_setting(s, &SPECS[row], Some(&crate::config::toml_value(SPECS[row].key, v)))
                    {
                        return fail(s, e.0, now);
                    }
                    (s.err, s.toast) = (false, Instant::now());
                    return;
                }
                _ => "return".into(),
            };
            return press(s, &k, db, now);
        }
        Hit::Task(_) | Hit::Column(_) => {}
    }
    let Ok(b) = load(db, now, s.done_week) else { return };
    let cols = shown(&b, s, now);
    match hit {
        Hit::Task(id) => {
            s.sel = Some(id);
            place(s, &cols, id);
        }
        Hit::Column(c) => {
            s.col = c;
            s.sel = at_cursor(s, &cols).map(|t| t.id);
        }
        _ => {}
    }
}

fn change(s: &mut State, db: &Connection, id: i64, p: &Patch, what: &str, go: bool, now: i64) -> Result<()> {
    let before = board::get_task(db, id)?;
    let t = board::update_task(db, &id.to_string(), p, now)?;
    s.undo = Some(Undo::Changed(before, touched(p)));
    if go {
        follow(s, db, t.id, now)?;
    }
    s.msg = format!("{} {}: {what}", fmt_id(t.id), t.title);
    s.flash = Some((t.id, Instant::now()));
    Ok(())
}

/// Everything about a task that can be edited, in the order the task page lists it.
const FIELDS: [&str; 13] = ["title", "description", "status", "priority", "due", "project", "tags", "points", "sprint", "repeats", "waits for", "parent", "criteria"];

/// Everything the board can do, for the command palette: what to press (or `edit:` and a field that has no key of its
/// own), how that key reads, and what it does.
const COMMANDS: [(&str, &str, &str); 34] = [
    ("a", "a", "add a task"),
    ("return", "enter", "open the task"),
    ("d", "d", "mark it done"),
    (">", ">", "move it forward"),
    ("<", "<", "move it back"),
    ("b", "b", "block it, or unblock it"),
    ("e", "e", "edit the title"),
    ("E", "E", "edit the description"),
    ("t", "t", "set the due date"),
    ("o", "o", "set the project"),
    ("g", "g", "set tags"),
    ("n", "n", "set story points"),
    ("p", "p +", "raise the priority"),
    ("-", "-", "lower the priority"),
    ("edit:status", "", "set the status"),
    ("edit:sprint", "", "set the sprint"),
    ("edit:repeats", "", "repeat the task"),
    ("edit:waits for", "", "wait for other tasks"),
    ("edit:parent", "", "make it a subtask"),
    ("edit:criteria", "", "edit acceptance criteria"),
    ("f", "f", "start or stop a focus session"),
    ("x", "x", "delete the task"),
    ("u", "u", "undo the last change"),
    ("/", "/", "search and filter"),
    ("P", "P", "filter by project"),
    ("escape", "esc", "clear the filters"),
    ("tab", "tab", "switch between columns and a list"),
    ("D", "D", "show done: today, or the last 7 days"),
    ("s", "s", "stand-up"),
    ("r", "r", "report on the week"),
    ("S", "S", "sprint progress"),
    (",", ",", "settings"),
    ("?", "?", "help and recent errors"),
    ("q", "q", "quit"),
];

/// Lists a task's fields with what each holds now; picking one opens its own editor.
fn edit_task(s: &mut State, t: &Task) {
    let none = || "none".to_string();
    let ids = |v: &[i64]| if v.is_empty() { none() } else { v.iter().map(|i| fmt_id(*i)).collect::<Vec<_>>().join(", ") };
    let holds = |f: &str| match f {
        "title" => t.title.clone(),
        "description" => t.description.lines().next().map_or_else(none, String::from),
        "status" => t.status.clone(),
        "priority" => PRIORITY[t.priority as usize].into(),
        "due" => t.due_at.map_or_else(none, crate::time::fmt_when),
        "project" => t.project.clone().unwrap_or_else(none),
        "tags" if !t.tags.is_empty() => t.tags.join(", "),
        "points" => t.points.map_or_else(none, |p| p.to_string()),
        "sprint" => t.sprint.clone().unwrap_or_else(none),
        "repeats" => t.recur.clone().unwrap_or_else(none),
        "waits for" => ids(&t.blocked_by),
        "parent" => t.parent_id.map_or_else(none, fmt_id),
        "criteria" if !t.criteria.is_empty() => format!("{}/{} met", t.met(), t.criteria.len()),
        _ => none(),
    };
    let all = FIELDS.iter().map(|f| Pick::new(*f, *f, holds(f))).collect();
    offer(s, &format!("Edit {}", fmt_id(t.id)), all, "", Typed::No, Action::Field(t.id));
}

/// Open tasks to pick from, by id and title, without the task itself.
fn task_picks(b: &Board, but: i64) -> Vec<Pick> {
    let mut open: Vec<&Task> = b.cols.iter().flatten().filter(|t| t.status != "done" && t.id != but).collect();
    open.sort_by_key(|t| t.id);
    open.into_iter().map(|t| Pick::new(fmt_id(t.id), format!("{} {}", fmt_id(t.id), t.title), t.project.clone().unwrap_or_default())).collect()
}

/// Opens the editor that fits one field: a list where there is something to pick, a line of text otherwise.
fn edit_field(s: &mut State, db: &Connection, t: &Task, field: &str, now: i64) -> Result<()> {
    let none = |what: &str| Pick::new("none", "none", what);
    let several = |s: &mut State, label: &str, mut all: Vec<Pick>, typed: Typed, action: Action| {
        all.sort_by_key(|p| !p.on);
        ask(s, label, "", action);
        if let Some(p) = &mut s.prompt {
            p.offer = Some(Offer::List { all, many: true, typed });
        }
    };
    match field {
        "title" => ask(s, "Title", &t.title, Action::Title(t.id)),
        "description" => ask(s, "Description", &t.description, Action::Description(t.id)),
        "status" => {
            let all = STATUSES.map(|x| Pick::new(x, x, "")).to_vec();
            offer(s, "Status", all, &t.status, Typed::No, Action::Status(t.id));
        }
        "priority" => {
            let all = PRIORITY.map(|x| Pick::new(x, x, "")).to_vec();
            offer(s, "Priority", all, PRIORITY[t.priority as usize], Typed::No, Action::Priority(t.id));
        }
        "project" => {
            let all = project_picks(&load(db, now, false)?);
            offer(s, "Project", all, t.project.as_deref().unwrap_or(pick::NONE), Typed::No, Action::Project(t.id));
        }
        "points" => {
            let on = t.points.map_or("none".into(), |p| p.to_string());
            let mut all: Vec<Pick> = ["1", "2", "3", "5", "8", "13"].map(|p| Pick::new(p, p, "")).to_vec();
            if t.points.is_some() && all.iter().all(|p| p.value != on) {
                all.insert(0, Pick::new(&on, &on, "as it is"));
            }
            all.push(none("no points"));
            offer(s, "Points", all, &on, Typed::Number, Action::Points(t.id));
        }
        "tags" => {
            let count = |n: i64| if n == 1 { "1 task".into() } else { format!("{n} tasks") };
            let all = board::tags_in_use(db)?.into_iter().map(|(g, n)| Pick { on: t.tags.contains(&g), ..Pick::new(&g, &g, count(n)) }).collect();
            several(s, "Tags", all, Typed::New("new tag"), Action::Tags(t.id));
        }
        "due" => {
            let mut all = pick::dates(now);
            if let Some(d) = t.due_at {
                // first, so enter alone changes nothing
                all.insert(0, Pick::new("", crate::time::fmt_when(d), "as it is"));
                all.push(none("no due date"));
            }
            offer(s, "Due", all, "", Typed::Date, Action::Due(t.id));
        }
        "sprint" => {
            let text = |v: &Value, k: &str| v[k].as_str().unwrap_or("").to_string();
            let mut all: Vec<Pick> = board::list_sprints(db, false, now)?
                .iter()
                .map(|x| Pick::new(text(x, "id"), text(x, "name"), format!("{} · ends {}", text(x, "state"), text(x, "ends"))))
                .collect();
            all.push(none(if all.is_empty() { "no open sprint: huddle sprint add <name>" } else { "no sprint" }));
            offer(s, "Sprint", all, &t.sprint_id.map_or("none".into(), fmt_id), Typed::No, Action::Sprint(t.id));
        }
        "repeats" => {
            let mut all = board::RECUR.map(|r| Pick::new(r, r, "")).to_vec();
            all.push(none("doesn't repeat"));
            offer(s, "Repeats", all, t.recur.as_deref().unwrap_or("none"), Typed::No, Action::Repeat(t.id));
        }
        "waits for" => {
            let mut all = task_picks(&load(db, now, false)?, t.id);
            for id in &t.blocked_by {
                match all.iter_mut().find(|p| p.value == fmt_id(*id)) {
                    Some(p) => p.on = true,
                    // one it waited for that is done now
                    None => {
                        let b = board::get_task(db, *id)?;
                        all.push(Pick { on: b.deleted_at.is_none(), ..Pick::new(fmt_id(b.id), format!("{} {}", fmt_id(b.id), b.title), b.status) });
                    }
                }
            }
            several(s, "Waits for", all, Typed::No, Action::Waits(t.id));
        }
        "parent" => {
            let mut all = task_picks(&load(db, now, false)?, t.id);
            if let Some(id) = t.parent_id.filter(|id| all.iter().all(|p| p.value != fmt_id(*id))) {
                let b = board::get_task(db, id)?;
                all.push(Pick::new(fmt_id(id), format!("{} {}", fmt_id(id), b.title), b.status));
            }
            all.insert(0, none("not a subtask"));
            offer(s, "Parent", all, &t.parent_id.map_or("none".into(), fmt_id), Typed::No, Action::Parent(t.id));
        }
        _ => {
            let all = t.criteria.iter().map(|(text, met)| Pick::new(text, text, if *met { "met" } else { "" })).collect();
            offer(s, "Acceptance criteria", all, "", Typed::New("new criterion"), Action::Criteria(t.id));
        }
    }
    Ok(())
}

/// Saves a task's criteria and goes back to their list, for the next one.
fn save_criteria(s: &mut State, db: &Connection, id: i64, texts: &[String], what: &str, now: i64) -> Result<()> {
    let list = if texts.is_empty() { "none".into() } else { texts.join("\n") };
    change(s, db, id, &Patch { criteria: Some(&list), ..Default::default() }, what, false, now)?;
    edit_field(s, db, &board::get_task(db, id)?, "criteria", now)
}

/// Applies one key ("left", "return", "a", "\x03", …) to the state and the board. Errors become the toast.
pub fn press(s: &mut State, k: &str, db: &Connection, now: i64) {
    if k == "\x03" {
        s.quit = true;
        return;
    }
    let k = if s.settings.is_none() { k.strip_prefix("shift-").unwrap_or(k) } else { k }; // elsewhere shift changes nothing
    s.hits.clear(); // what was drawn may have moved: nothing to click until the next frame
    // the message is taken out, so any message this key gives, even the same text again, restarts the toast (TB-5)
    let before = std::mem::take(&mut s.msg);
    let r = if s.prompt.is_some() {
        type_into(s, k, db, now)
    } else if screen_open(s) {
        screen_key(s, k, db, now)
    } else {
        board_key(s, k, db, now)
    };
    match r {
        Err(e) => fail(s, e.0, now),
        // a key that says nothing leaves the toast as it is: an error stays red until it fades (T-11)
        Ok(()) if s.msg.is_empty() => s.msg = before,
        Ok(()) => {
            s.err = false;
            s.toast = Instant::now();
        }
    }
    // the task page shows what a key changed at once, not at the next refresh
    if let Some(Ok(p)) = s.task_page.as_ref().map(|p| load_page(db, p.task.id, now)) {
        s.task_page = Some(p);
    }
}

/// How many errors the help screen keeps.
const ERRORS: usize = 20;

/// Shows an error as a red toast and keeps it in the error log, which holds the last `ERRORS` (TB-14).
fn fail(s: &mut State, e: String, now: i64) {
    s.errors.push((now, e.clone()));
    if s.errors.len() > ERRORS {
        s.errors.remove(0);
    }
    s.msg = e;
    s.err = true;
    s.toast = Instant::now();
}

/// Reads the board again. When that fails (the file locked or broken for a moment) the board keeps what it last
/// showed and says why, instead of closing (TB-14).
fn reload(s: &mut State, db: &Connection, b: &mut Board, now: i64) {
    s.update = crate::update::available(db);
    match load(db, now, s.done_week) {
        Ok(fresh) => *b = fresh,
        Err(e) => {
            let e = format!("couldn't read the board, showing it as it was: {}", e.0);
            // a refresh fails again every 2 s while the trouble lasts: log it once, keep the toast up
            if s.errors.last().is_some_and(|(_, last)| *last == e) {
                (s.msg, s.err, s.toast) = (e, true, Instant::now());
            } else {
                fail(s, e, now);
            }
        }
    }
}

fn type_into(s: &mut State, k: &str, db: &Connection, now: i64) -> Result<()> {
    let Some(p) = s.prompt.as_mut() else { return Ok(()) };
    match k {
        // only y deletes, and only n, esc or enter keep it: the mouse wheel or a stray key decides nothing (TB-13)
        _ if p.confirm => match k {
            "y" => {
                let p = s.prompt.take().unwrap();
                submit(s, p.action, "", db, now)?;
            }
            "n" | "escape" | "return" => s.prompt = None,
            _ => {}
        },
        "escape" => {
            if matches!(p.action, Action::Search) {
                s.filter.clear();
            }
            s.prompt = None;
        }
        _ if p.choose(k, now) => {}
        "return" => {
            let mut p = s.prompt.take().unwrap();
            let v = p.answer(now);
            if let Err(e) = submit(s, p.action, &v, db, now) {
                // the prompt stays open with what was typed, so a bad date can be fixed rather than typed again (TB-14)
                s.prompt = Some(p);
                return Err(e);
            }
        }
        _ if p.edit(k) => p.row = 0,
        _ if k.chars().count() == 1 && k >= " " => {
            p.insert(k);
            p.row = 0; // the best match of what's typed now
        }
        _ => {}
    }
    Ok(())
}

fn submit(s: &mut State, a: Action, v: &str, db: &Connection, now: i64) -> Result<()> {
    match a {
        Action::Add(status) => {
            let slugs: Vec<String> = board::list_projects(db)?.into_iter().map(|p| p.0).chain([pick::NONE.to_string()]).collect();
            let q = pick::quick(v, &slugs, now);
            let new = NewTask {
                title: &q.title,
                status: Some(status),
                // a project filter gives the new task that project, unless it names its own
                project: q.project.as_deref().or(s.project.as_deref()),
                priority: q.priority,
                due: q.due.as_ref().map(|d| d.0.as_str()),
                tags: Some(&q.tags.join(",")),
                ..Default::default()
            };
            let t = board::add_task(db, &new, now)?;
            // a filter that would hide it goes: the search first, then the project
            let b = load(db, now, s.done_week)?;
            let hidden = |s: &State| !shown(&b, s, now).iter().flatten().any(|x| x.id == t.id);
            let mut note = "";
            if hidden(s) && !s.filter.is_empty() {
                s.filter.clear();
                note = "; search cleared to show it";
            }
            if hidden(s) && s.project.take().is_some() {
                note = "; showing all projects, to show it";
            }
            follow(s, db, t.id, now)?;
            s.msg = format!("{} {}: added{}{note}", fmt_id(t.id), t.title, t.project.as_ref().map(|p| format!(" to {p}")).unwrap_or_default());
            s.flash = Some((t.id, Instant::now()));
            s.undo = Some(Undo::Added(t.id));
            Ok(())
        }
        Action::Search => {
            s.filter = v.to_string();
            Ok(())
        }
        Action::Show => {
            s.project = (!v.is_empty()).then(|| v.to_string());
            s.msg = match v {
                "" => "showing all projects".into(),
                pick::NONE => "showing tasks with no project".into(),
                p => format!("showing project {p}"),
            };
            Ok(())
        }
        Action::Setting(key) => {
            let Some(spec) = SPECS.iter().find(|x| x.key == key) else { return Ok(()) };
            if v.is_empty() && spec.kind != Kind::Text {
                return Ok(()); // like an empty due date: keeps what's there; r goes back to the default
            }
            if spec.kind == Kind::Path {
                check_board_file(v)?;
            }
            save_setting(s, spec, Some(&crate::config::toml_value(key, v)))
        }
        Action::Item(key, place) => {
            let Some(spec) = SPECS.iter().find(|x| x.key == key) else { return Ok(()) };
            let mut items = setting_items(key);
            match place {
                _ if v.is_empty() => return Ok(()),
                Some(i) if i < items.len() && spec.kind == Kind::Sections => items[i] = format!("{}: {v}", section_rows()[i].0),
                Some(i) if i < items.len() => items[i] = v.into(),
                _ => items.push(v.into()),
            }
            let i = place.unwrap_or(items.len() - 1);
            s.settings = s.settings.map(|at| Settings { item: Some(i), ..at });
            save_items(s, spec, &items)
        }
        // like the due prompt, an empty answer keeps what's there; "none" clears (T-6)
        Action::Points(_) if v.is_empty() => Ok(()),
        Action::Points(id) => change(s, db, id, &Patch { points: Some(v), ..Default::default() }, if v == "none" { "points cleared" } else { "points set" }, false, now),
        Action::Tags(id) => change(s, db, id, &Patch { tags: Some(v), ..Default::default() }, if v.is_empty() { "tags cleared" } else { "tags set" }, false, now),
        Action::Description(id) => change(s, db, id, &Patch { description: Some(v), ..Default::default() }, "description saved", false, now),
        Action::Project(id) => {
            change(s, db, id, &Patch { project: Some(v), ..Default::default() }, if v == pick::NONE { "project cleared" } else { "project set" }, false, now)
        }
        Action::Block(id) => {
            change(s, db, id, &Patch { status: Some("blocked"), blocked_reason: Some(v), ..Default::default() }, "→ blocked", false, now)?;
            s.sel = None; // like done: keep the cursor in this column
            Ok(())
        }
        Action::Run if !COMMANDS.iter().any(|c| c.0 == v) => board::err(format!("no command matches \"{v}\"")),
        Action::Run => match v.strip_prefix("edit:") {
            None => board_key(s, v, db, now),
            Some(field) => {
                let cols = shown(&load(db, now, s.done_week)?, s, now);
                let t = selected(s, &cols).ok_or_else(|| board::Error::invalid("pick a task first"))?;
                edit_field(s, db, &t, field, now)
            }
        },
        Action::Field(id) => match FIELDS.iter().find(|f| **f == v) {
            Some(f) => edit_field(s, db, &board::get_task(db, id)?, f, now),
            None => board::err(format!("no field called \"{v}\"")),
        },
        Action::Status(id) if v == "blocked" => {
            ask(s, "Blocked on", "", Action::Block(id));
            Ok(())
        }
        Action::Status(id) => change(s, db, id, &Patch { status: Some(v), ..Default::default() }, &format!("→ {v}"), true, now),
        Action::Priority(id) => change(s, db, id, &Patch { priority: Some(v), ..Default::default() }, &format!("priority {v}"), false, now),
        Action::Sprint(id) => change(s, db, id, &Patch { sprint: Some(v), ..Default::default() }, if v == "none" { "sprint cleared" } else { "sprint set" }, false, now),
        Action::Repeat(id) => {
            change(s, db, id, &Patch { recur: Some(v), ..Default::default() }, &if v == "none" { "doesn't repeat".into() } else { format!("repeats {v}") }, false, now)
        }
        Action::Waits(id) => {
            let (list, what) = if v.is_empty() { ("none", "waits for nothing".into()) } else { (v, format!("waits for {v}")) };
            change(s, db, id, &Patch { blocked_by: Some(list), ..Default::default() }, &what, false, now)
        }
        Action::Parent(id) => {
            change(s, db, id, &Patch { parent: Some(v), ..Default::default() }, &if v == "none" { "not a subtask".into() } else { format!("subtask of {v}") }, false, now)
        }
        Action::Criteria(_) if v.is_empty() => Ok(()),
        Action::Criteria(id) => {
            let mut texts: Vec<String> = board::get_task(db, id)?.criteria.into_iter().map(|c| c.0).collect();
            if let Some(i) = texts.iter().position(|c| c.eq_ignore_ascii_case(v)) {
                ask(s, "Criterion (empty removes it)", &texts[i], Action::Criterion(id, i));
                return Ok(());
            }
            texts.push(v.into());
            save_criteria(s, db, id, &texts, "criterion added", now)
        }
        Action::Criterion(id, i) => {
            let mut texts: Vec<String> = board::get_task(db, id)?.criteria.into_iter().map(|c| c.0).collect();
            // Claude may have taken it out meanwhile
            if i >= texts.len() {
                return board::err("that criterion is gone; open the list again");
            }
            if v.is_empty() {
                texts.remove(i);
            } else {
                texts[i] = v.into();
            }
            save_criteria(s, db, id, &texts, if v.is_empty() { "criterion removed" } else { "criterion saved" }, now)
        }
        Action::Title(id) => change(s, db, id, &Patch { title: Some(v), ..Default::default() }, "renamed", false, now),
        Action::Due(_) if v.is_empty() => Ok(()),
        Action::Due(id) => change(s, db, id, &Patch { due: Some(v), ..Default::default() }, "due date set", false, now),
        Action::Delete(id) => change(s, db, id, &Patch { delete: true, ..Default::default() }, "deleted", false, now),
    }
}

fn board_key(s: &mut State, k: &str, db: &Connection, now: i64) -> Result<()> {
    let b = load(db, now, s.done_week)?;
    let cols = shown(&b, s, now);
    let t = selected(s, &cols);
    s.scroll.top = 0; // no screen is open, so the next one starts at its top
    match k {
        "left" | "h" if !s.list => s.col = s.col.saturating_sub(1),
        "right" | "l" if !s.list => s.col = (s.col + 1).min(STATUSES.len() - 1),
        "up" | "k" | "wheelup" if s.list => s.list_row -= 1,
        "down" | "j" | "wheeldown" if s.list => s.list_row += 1,
        "up" | "k" | "wheelup" => s.rows[s.col] -= 1,
        "down" | "j" | "wheeldown" => s.rows[s.col] += 1,
        "tab" => s.list = !s.list,
        "D" => {
            s.done_week = !s.done_week;
            s.msg = if s.done_week { "done shows the last 7 days".into() } else { "done shows today".into() };
        }
        "return" => {
            if let Some(t) = &t {
                s.task_page = Some(load_page(db, t.id, now)?);
            }
        }
        "q" => s.quit = true,
        "?" => s.help = true,
        ":" => {
            let all = COMMANDS.iter().map(|(run, key, what)| Pick::new(*run, *what, *key)).collect();
            offer(s, "Commands", all, "", Typed::No, Action::Run);
        }
        "," => open_settings(s, db, now)?,
        "s" => open_standup(s, db, now)?,
        "r" => s.report = Some((board::report(db, "week", now)?, Instant::now())),
        "S" => s.sprint_view = Some((board::sprint_detail(db, "current", now)?, Instant::now())),
        "a" => {
            // the column is fixed now, so a refresh or a change by Claude while typing can't move the new task (TB-1);
            // in the list view the column cursor is hidden, so a new task goes to todo there (T-8)
            let here = if s.list { "todo" } else { STATUSES[s.col] };
            let status = if here == "blocked" || here == "done" { "todo" } else { here };
            ask_words(s, db, &b, &format!("New task in {status}"), "", Action::Add(status))?;
        }
        "u" => undo(s, db, now)?,
        "/" => {
            let current = s.filter.clone();
            ask_words(s, db, &b, "Search", &current, Action::Search)?;
        }
        "P" => {
            let open = b.cols.iter().flatten().filter(|t| t.status != "done").count();
            let all = [vec![Pick::new("", "all projects", format!("{open} open"))], project_picks(&b)].concat();
            let on = s.project.clone().unwrap_or_default();
            offer(s, "Show project", all, &on, Typed::No, Action::Show);
        }
        "escape" if !s.filter.is_empty() || s.project.is_some() => {
            s.filter.clear();
            s.project = None;
            s.msg = "filters cleared".into();
        }
        "f" => toggle_focus(s, db, t.as_ref(), now)?,
        _ => {
            let Some(t) = t else { return Ok(()) }; // the rest act on the selected task
            let mut stay = false; // done, block and unblock move the task away: keep the cursor in this column
            let i = FLOW.iter().position(|f| *f == if t.status == "blocked" { "doing" } else { &t.status }).unwrap_or(0);
            let to = |st| Patch { status: Some(st), ..Default::default() };
            match k {
                "<" if i > 0 => change(s, db, t.id, &to(FLOW[i - 1]), &format!("→ {}", FLOW[i - 1]), true, now)?,
                ">" if i + 1 < FLOW.len() => change(s, db, t.id, &to(FLOW[i + 1]), &format!("→ {}", FLOW[i + 1]), true, now)?,
                "d" => {
                    change(s, db, t.id, &to("done"), "→ done", false, now)?;
                    stay = true;
                }
                "b" if t.status == "blocked" => {
                    change(s, db, t.id, &to("doing"), "unblocked", false, now)?;
                    stay = true;
                }
                "b" => ask(s, "Blocked on", "", Action::Block(t.id)),
                "e" => edit_field(s, db, &t, "title", now)?,
                "E" => edit_field(s, db, &t, "description", now)?,
                "o" => edit_field(s, db, &t, "project", now)?,
                "n" => edit_field(s, db, &t, "points", now)?,
                "g" => edit_field(s, db, &t, "tags", now)?,
                "t" => edit_field(s, db, &t, "due", now)?,
                // p and + raise, - lowers; they stop at urgent and low instead of wrapping round
                "p" | "+" | "-" => {
                    let p = if k == "-" { (t.priority + 1).min(3) } else { (t.priority - 1).max(0) };
                    if p == t.priority {
                        s.msg = format!("{} {}: already {}", fmt_id(t.id), t.title, PRIORITY[p as usize]);
                    } else {
                        change(s, db, t.id, &Patch { priority: Some(&p.to_string()), ..Default::default() }, &format!("priority {}", PRIORITY[p as usize]), false, now)?
                    }
                }
                "x" => {
                    s.prompt = Some(Prompt {
                        label: format!("Delete {} {}?", fmt_id(t.id), t.title),
                        value: String::new(),
                        cursor: 0,
                        confirm: true,
                        opened: Instant::now(),
                        action: Action::Delete(t.id),
                        offer: None,
                        row: 0,
                    })
                }
                _ => {}
            }
            if stay {
                s.sel = None; // the next task in this column comes up under the cursor
            }
        }
    }
    if matches!(k, "left" | "h" | "right" | "l" | "up" | "k" | "down" | "j" | "wheelup" | "wheeldown") {
        s.sel = at_cursor(s, &cols).map(|t| t.id); // the cursor moved: select what's under it now
    }
    Ok(())
}

/// The name press() understands for a key. Shift with an arrow is a bigger step on the settings screen. Ctrl-w and ctrl-u only mean something in a prompt (delete a word,
/// clear it), so they're passed through only while one is open.
fn key_name(e: &KeyEvent, prompt: bool) -> String {
    let shift = e.modifiers.contains(KeyModifiers::SHIFT) && !prompt;
    let (ctrl, alt) = (e.modifiers.contains(KeyModifiers::CONTROL), e.modifiers.contains(KeyModifiers::ALT));
    match e.code {
        // caps lock on Windows sends ctrl-c as 'C'
        KeyCode::Char('c' | 'C') if ctrl && !alt => "\x03".into(),
        // Windows reports AltGr as ctrl+alt: those are typed characters like @ or €. Elsewhere AltGr comes as the
        // character itself, so ctrl+alt+letter is a shortcut huddle doesn't have, ignored like ctrl or alt alone (TB-7)
        KeyCode::Char(c) if ctrl && alt && cfg!(windows) => c.into(),
        KeyCode::Char(c @ ('w' | 'u')) if ctrl && prompt => format!("ctrl-{c}"),
        // any other ctrl or alt letter would otherwise act as the plain key: ctrl-d marking a task done
        KeyCode::Char(_) if ctrl || alt => String::new(),
        KeyCode::Char(c) => c.into(),
        KeyCode::Left if shift => "shift-left".into(),
        KeyCode::Right if shift => "shift-right".into(),
        KeyCode::Up if shift => "shift-up".into(),
        KeyCode::Down if shift => "shift-down".into(),
        KeyCode::Left => "left".into(),
        KeyCode::Right => "right".into(),
        KeyCode::Up => "up".into(),
        KeyCode::Down => "down".into(),
        KeyCode::Home => "home".into(),
        KeyCode::End => "end".into(),
        KeyCode::PageUp => "pageup".into(),
        KeyCode::PageDown => "pagedown".into(),
        KeyCode::Enter => "return".into(),
        KeyCode::Esc => "escape".into(),
        KeyCode::Backspace => "backspace".into(),
        KeyCode::Delete => "delete".into(),
        KeyCode::Tab => "tab".into(),
        _ => String::new(),
    }
}

/// The terminal modes the board turns on, so that exactly those are turned off again: on quit, on an error,
/// and when setup fails partway (T-14). A panic restores everything through the hook set in main.
#[derive(Default)]
struct Modes {
    raw: bool,
    alt: bool,
    paste: bool,
    mouse: bool,
}

impl Modes {
    fn enable(&mut self, mouse: bool) -> std::io::Result<()> {
        enable_raw_mode()?;
        self.raw = true;
        execute!(stdout(), EnterAlternateScreen)?;
        self.alt = true;
        // the legacy Windows console can't do bracketed paste; there a paste arrives as plain keys
        self.paste = execute!(stdout(), EnableBracketedPaste).is_ok();
        if mouse {
            execute!(stdout(), EnableMouseCapture)?;
            self.mouse = true;
        }
        Ok(())
    }
}

impl Drop for Modes {
    fn drop(&mut self) {
        if self.mouse {
            let _ = execute!(stdout(), DisableMouseCapture);
        }
        if self.paste {
            let _ = execute!(stdout(), DisableBracketedPaste);
        }
        if self.alt {
            let _ = execute!(stdout(), LeaveAlternateScreen);
        }
        if self.raw {
            let _ = disable_raw_mode();
        }
    }
}

/// HUDDLE_NO_MOUSE=1 leaves the mouse to the terminal, so text can be selected and copied as usual.
fn mouse_wanted() -> bool {
    std::env::var_os("HUDDLE_NO_MOUSE").is_none_or(|v| v.is_empty() || v == "0")
}

pub fn main() -> Result<()> {
    let file = board::db_file()?;
    let db = board::open_db(&file)?;
    crate::update::check_in_background(file.clone());
    let mut s = State::new();
    s.intro = crate::config::get().intro.then(Instant::now);
    s.update = crate::update::available(&db);
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        // put the terminal back before the message prints, or it lands on the alternate screen in raw mode
        let _ = execute!(stdout(), DisableMouseCapture, DisableBracketedPaste, LeaveAlternateScreen);
        let _ = disable_raw_mode();
        hook(info);
    }));
    let mut modes = Modes::default();
    modes.enable(mouse_wanted())?; // on failure, dropping `modes` undoes what got turned on
    let mut term = ratatui::Terminal::new(ratatui::backend::CrosstermBackend::new(stdout()))?;
    term.clear()?;
    let out = run(&mut term, &db, &mut s, &file);
    leave(&mut s, &db, now());
    drop(modes);
    if let Some(m) = &s.farewell {
        eprintln!("{m}");
    }
    // U on the settings screen: the installer runs here, with the terminal back to normal so its output shows
    if s.upgrade && out.is_ok() {
        return crate::update::install(&db, now()).map(|m| eprintln!("{m}"));
    }
    out
}

/// Characters whose key is down. A release that brings a character no held key typed is Alt-numpad input
/// (Alt+0233 → é), which Windows delivers only on the Alt key's release (T-12).
#[derive(Default)]
struct Held(Vec<(char, Instant)>);

impl Held {
    /// Notes a key event; true when it is a release that carries a typed character.
    fn typed_on_release(&mut self, e: &KeyEvent, t: Instant) -> bool {
        let KeyCode::Char(c) = e.code else { return false };
        // held keys repeat, so an entry this old is a key whose release went to another window
        self.0.retain(|(_, at)| t.saturating_duration_since(*at) < Duration::from_secs(2));
        if e.kind != KeyEventKind::Release {
            self.0.retain(|(h, _)| *h != c);
            self.0.push((c, t));
            return false;
        }
        if self.0.is_empty() {
            return true;
        }
        // a held key coming up; with shift let go first it can bring another character, so never type it
        let i = self.0.iter().position(|(h, _)| *h == c).unwrap_or(0);
        self.0.remove(i);
        false
    }
}

/// A key from the terminal. The first one only skips the intro, except ctrl-c, which always quits (T-13).
fn on_key(s: &mut State, k: &str, db: &Connection, now: i64) {
    if s.intro.take().is_none() || k == "\x03" {
        press(s, k, db, now);
    }
}

/// On the way out: a focus session's timer stops with the board, and says so once the terminal is back.
fn leave(s: &mut State, db: &Connection, now: i64) {
    let Some(f) = s.focus.take() else { return };
    if board::stop_timer_on(db, f.id, now).unwrap_or(false) {
        s.farewell = Some(format!("huddle: stopped the focus timer on {} {} after {} min", fmt_id(f.id), f.title, f.started.elapsed().as_secs() / 60));
    }
}

fn run(term: &mut ratatui::DefaultTerminal, db: &Connection, s: &mut State, file: &str) -> Result<()> {
    let mut b = load(db, now(), s.done_week)?; // the first read must work: there is no board to fall back on yet
    let mut loaded = Instant::now();
    let mut held = Held::default();
    while !s.quit {
        if loaded.elapsed() >= REFRESH {
            reload(s, db, &mut b, now());
            // the task page follows changes too; if the task can't be read for a moment it stays as it was
            if let Some(Ok(p)) = s.task_page.as_ref().map(|p| load_page(db, p.task.id, now())) {
                s.task_page = Some(p);
            }
            loaded = Instant::now();
        }
        let t = Instant::now();
        tick(s, db, t, now());
        term.draw(|f| ui::draw(f, s, &b, &ui::View { now: now(), t, file }))?;
        if let Some(text) = s.copy.take() {
            // OSC 52: the terminal puts it on the clipboard of the machine it runs on, over SSH too
            use std::io::Write;
            let mut out = stdout();
            write!(out, "\x1b]52;c;{}\x07", base64(&text))?;
            out.flush()?;
        }
        // ~30 fps while something moves, otherwise sleep until the next refresh or key
        if !event::poll(ui::next_frame(s, t).min(REFRESH.saturating_sub(loaded.elapsed())))? {
            continue;
        }
        let typing = s.prompt.is_some();
        match event::read()? {
            Event::Key(e) => {
                let k = match e.code {
                    // only Windows reports releases; most repeat a press, but an Alt-numpad character comes only this way
                    KeyCode::Char(c) if cfg!(windows) && held.typed_on_release(&e, Instant::now()) => c.to_string(),
                    _ if e.kind == KeyEventKind::Release => continue,
                    _ => key_name(&e, s.prompt.is_some()),
                };
                on_key(s, &k, db, now());
            }
            Event::Paste(text) if s.intro.is_none() => paste(s, &text),
            Event::Mouse(m) if s.intro.is_none() => match m.kind {
                MouseEventKind::ScrollUp => press(s, "wheelup", db, now()),
                MouseEventKind::ScrollDown => press(s, "wheeldown", db, now()),
                MouseEventKind::Down(MouseButton::Left) => click(s, m.column, m.row, db, now()),
                _ => continue, // moves and drags: nothing changed, so no reload or redraw
            },
            Event::Resize(..) => {}
            _ => continue,
        }
        // a key typed into a prompt that stays open changes nothing on the board, so the board isn't read again;
        // any other key reads it after press() has, to show what the key changed
        if !(typing && s.prompt.is_some()) {
            reload(s, db, &mut b, now());
            loaded = Instant::now();
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::time::at;
    use ratatui::{Terminal, backend::TestBackend};

    fn keys(s: &mut State, db: &Connection, ks: &[&str]) {
        for k in ks {
            press(s, k, db, now());
        }
    }
    fn typed(text: &str) -> Vec<String> {
        text.chars().map(String::from).collect()
    }
    fn screen(s: &mut State, b: &Board, now: i64) -> Vec<String> {
        sized(s, b, now, 120, 32)
    }
    fn sized(s: &mut State, b: &Board, now: i64, w: u16, h: u16) -> Vec<String> {
        let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
        term.draw(|f| ui::draw(f, s, b, &ui::View { now, t: Instant::now(), file: "" })).unwrap();
        let buf = term.backend().buffer();
        (0..h).map(|y| (0..w).map(|x| buf[(x, y)].symbol()).collect()).collect()
    }
    fn has(lines: &[String], text: &str) -> bool {
        lines.iter().any(|l| l.contains(text))
    }
    fn task(db: &Connection) -> Task {
        board::list_tasks(db, &Filter { status: Some("all"), ..Default::default() }, now()).unwrap().remove(0)
    }

    /// The landing page's board frames, drawn by the real board from a demo day and saved as SVG:
    /// `COLORTERM=truecolor HUDDLE_SITE_FRAMES=site/board-frames.js cargo test site_frames -- --ignored`
    #[test]
    #[ignore]
    fn site_frames() {
        let Some(out) = std::env::var_os("HUDDLE_SITE_FRAMES") else { return };
        let db = board::open_db(":memory:").unwrap();
        let t0 = at("2026-12-15T09:10");
        let now = at("2026-12-15T10:42");
        board::add_project(&db, "web", "/tmp/web", false).unwrap();
        board::add_project(&db, "api", "/tmp/api", false).unwrap();
        let add = |title, status, project, priority, due| {
            board::add_task(&db, &NewTask { title, status: Some(status), project: Some(project), priority, due, ..Default::default() }, t0).unwrap()
        };
        add("Rate-limit the public API", "backlog", "api", None, None);
        add("Dark mode for settings", "backlog", "web", Some("low"), None);
        add("Write the API docs", "todo", "api", None, Some("2026-12-18"));
        add("Empty state for search", "todo", "web", None, None);
        add("Payment webhook retries", "doing", "api", Some("high"), Some("2026-12-16"));
        add("Session timeout", "review", "web", None, None);
        add("Login page polish", "review", "web", None, None);
        board::add_task(
            &db,
            &NewTask { title: "Upload to S3", status: Some("blocked"), project: Some("api"), blocked_reason: Some("waiting for bucket access"), ..Default::default() },
            t0,
        )
        .unwrap();
        add("Fix the flaky signup test", "done", "web", None, None);
        add("Retry queue for emails", "todo", "api", Some("high"), Some("2026-12-17"));
        add("Onboarding checklist", "backlog", "web", None, None);
        add("Cache the pricing page", "review", "web", None, None);
        board::start_timer(&db, "#5", at("2026-12-15T09:30")).unwrap();
        // two weeks of finished work, so the chart and the report have something to show
        let past = [
            "Signup form validation",
            "Billing emails",
            "CSV export",
            "Fix timezone bug",
            "Invite flow",
            "Audit log",
            "Search ranking",
            "Password reset",
            "Webhook signatures",
            "Profile page",
            "Error pages",
            "Health check",
            "Release notes page",
            "Faster test suite",
            "Usage limits",
            "Team avatars",
            "Sort by due date",
        ];
        for (i, title) in past.iter().enumerate() {
            let day = 14 - (i * 13 / past.len()) as i64;
            let start = now - day * DAY - 3 * DAY / 24;
            let t =
                board::add_task(&db, &NewTask { title, status: Some("doing"), project: Some(if i % 2 == 0 { "web" } else { "api" }), ..Default::default() }, start - DAY)
                    .unwrap();
            board::update_task(&db, &format!("#{}", t.id), &Patch { status: Some("done"), ..Default::default() }, start + (i as i64 % 5) * DAY / 24).unwrap();
        }
        // Each frame becomes an SVG on a 9x18 cell grid: box lines and bars are drawn as shapes, and each run of text is
        // stretched to its cells, so it lines up in any font and the borders join up.
        let frame = |s: &mut State, b: &Board| {
            use ratatui::style::{Color, Modifier};
            let (w, h, cw, ch) = (128u16, 26u16, 9.0, 18.0);
            let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
            s.grow = 1.0; // the chart as it is once it has grown in
            term.draw(|f| ui::draw(f, s, b, &ui::View { now, t: Instant::now(), file: "" })).unwrap();
            let buf = term.backend().buffer();
            let hex = |c: Color, d: &str| match c {
                Color::Rgb(r, g, b) => format!("#{r:02x}{g:02x}{b:02x}"),
                _ => d.to_string(),
            };
            let esc = |t: &str| t.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
            let (mut bg, mut fg) = (String::new(), String::new());
            for y in 0..h {
                let (top, mid) = (y as f64 * ch, y as f64 * ch + ch / 2.0);
                let mut run: Option<(u16, String, String, bool)> = None; // start, text, colour, bold
                for x in 0..=w {
                    let cell = (x < w).then(|| &buf[(x, y)]);
                    let sym = cell.map_or("", |c| c.symbol());
                    let (left, cx) = (x as f64 * cw, x as f64 * cw + cw / 2.0);
                    let color = cell.map_or(String::new(), |c| hex(c.fg, "#cdd6f4"));
                    let bold = cell.is_some_and(|c| c.modifier.contains(Modifier::BOLD));
                    if let Some(c) = cell {
                        let back = hex(c.bg, "#0b0b10");
                        if back != "#0b0b10" {
                            bg += &format!("<rect x=\"{left}\" y=\"{top}\" width=\"{cw}\" height=\"{ch}\" fill=\"{back}\"/>");
                        }
                    }
                    let shape = match sym {
                        "─" => Some(format!("M{left} {mid}h{cw}")),
                        "│" => Some(format!("M{cx} {top}v{ch}")),
                        "╭" => Some(format!("M{} {mid}H{}Q{cx} {mid} {cx} {}V{}", left + cw, cx + 3.0, mid + 3.0, top + ch)),
                        "╮" => Some(format!("M{left} {mid}H{}Q{cx} {mid} {cx} {}V{}", cx - 3.0, mid + 3.0, top + ch)),
                        "╰" => Some(format!("M{cx} {top}V{}Q{cx} {mid} {} {mid}H{}", mid - 3.0, cx + 3.0, left + cw)),
                        "╯" => Some(format!("M{cx} {top}V{}Q{cx} {mid} {} {mid}H{left}", mid - 3.0, cx - 3.0)),
                        _ => None,
                    };
                    let block = match sym {
                        "█" => Some(cw),
                        "▌" => Some(cw / 2.0),
                        _ => None,
                    };
                    if let Some(d) = &shape {
                        fg += &format!("<path d=\"{d}\" stroke=\"{color}\" fill=\"none\"/>");
                    }
                    if let Some(bw) = block {
                        fg += &format!("<rect x=\"{left}\" y=\"{top}\" width=\"{bw}\" height=\"{ch}\" fill=\"{color}\" shape-rendering=\"crispEdges\"/>");
                    }
                    let plain = cell.is_some() && shape.is_none() && block.is_none();
                    let same = run.as_ref().is_some_and(|r| r.2 == color && r.3 == bold);
                    if !(plain && (same || sym == " ")) || run.is_none() && sym != " " {
                        if let Some((sx, text, c, b)) = run.take() {
                            let text = text.trim_end();
                            if !text.is_empty() {
                                let n = text.chars().count() as f64;
                                fg += &format!(
                                    "<text x=\"{}\" y=\"{}\" textLength=\"{}\" lengthAdjust=\"spacingAndGlyphs\" fill=\"{c}\"{}>{}</text>",
                                    sx as f64 * cw,
                                    top + 13.5,
                                    n * cw,
                                    if b { " font-weight=\"700\"" } else { "" },
                                    esc(text)
                                );
                            }
                        }
                        if plain && sym != " " {
                            run = Some((x, String::new(), color, bold));
                        }
                    }
                    if let Some(r) = run.as_mut() {
                        r.1 += if sym.is_empty() { " " } else { sym };
                    }
                }
            }
            let svg = format!(
                "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {} {}\" font-family=\"JetBrains Mono, Cascadia Code, SF Mono, Consolas, Menlo, monospace\" font-size=\"14.5\"><rect width=\"100%\" height=\"100%\" fill=\"#0b0b10\"/><g shape-rendering=\"crispEdges\">{bg}</g><g stroke-width=\"1.2\">{fg}</g></svg>",
                w as f64 * cw,
                h as f64 * ch
            );
            serde_json::to_string(&svg).unwrap()
        };
        let mut s = State::new();
        let mut b = load(&db, now, false).unwrap();
        let mut frames = vec![];
        // pick "Session timeout" in review, move it to done, then pick the task with the timer running
        s.sel = Some(6);
        s.col = board::col("review");
        frames.push(frame(&mut s, &b));
        press(&mut s, ">", &db, now);
        reload(&mut s, &db, &mut b, now);
        frames.push(frame(&mut s, &b));
        board::update_task(
            &db,
            "#5",
            &Patch {
                description: Some("Stripe retries a webhook for 3 days. Make the handler idempotent: store the event id, skip one we've seen, and answer 200 fast."),
                ..Default::default()
            },
            t0,
        )
        .unwrap();
        board::add_note(&db, "Decided: key on Stripe's event id, not ours", Some("decision"), Some("#5"), None, at("2026-12-15T10:05")).unwrap();
        reload(&mut s, &db, &mut b, now);
        s.sel = Some(5);
        s.col = board::col("doing");
        press(&mut s, "enter", &db, now);
        frames.push(frame(&mut s, &b));
        std::fs::write(out, format!("// Drawn by the real board: see site_frames in src/tui.rs.\nwindow.BOARD_FRAMES = [{}];\n", frames.join(",\n"))).unwrap();
    }

    #[test]
    fn board_has_a_column_per_status_and_done_shows_only_today() {
        let db = board::open_db(":memory:").unwrap();
        let mon = at("2026-10-26T10:00");
        let wed = at("2026-10-28T10:00");
        let add = |title, status, due, at| board::add_task(&db, &NewTask { title, status, due, ..Default::default() }, at).unwrap();
        add("Old win", Some("done"), None, mon);
        add("Fresh win", None, None, mon);
        board::update_task(&db, "#2", &Patch { status: Some("done"), ..Default::default() }, wed).unwrap();
        add("Late thing", None, Some("2026-10-27"), mon);

        let b = load_board(&db, wed).unwrap();
        assert_eq!(b.cols[board::col("done")].iter().map(|t| t.title.as_str()).collect::<Vec<_>>(), ["Fresh win"]);
        assert_eq!(b.per_day[13], 1);
        let lines = screen(&mut State::new(), &b, wed);
        assert!(has(&lines, "1 open") && has(&lines, "1 overdue") && has(&lines, "1 done today"), "{}", lines.join("\n"));
        for st in STATUSES.iter().filter(|s| **s != "inbox") {
            assert!(has(&lines, st), "column {st}");
        }
        assert!(!has(&lines, "inbox"), "an empty inbox takes no room");
        assert!(has(&lines, "#3 Late thing"));
        assert!(!has(&lines, "Old win"));
    }

    #[test]
    fn search_project_filter_list_view_undo_and_focus() {
        let db = board::open_db(":memory:").unwrap();
        board::add_project(&db, "web", "/tmp/web", false).unwrap();
        board::add_project(&db, "api", "/tmp/api", false).unwrap();
        let add = |title, status, project| board::add_task(&db, &NewTask { title, status: Some(status), project, ..Default::default() }, now()).unwrap();
        add("Write docs", "todo", Some("web"));
        add("Fix login", "doing", Some("api"));
        add("Deploy", "doing", None);
        let mut s = State::new();
        let count = |s: &State| shown(&load_board(&db, now()).unwrap(), s, now()).iter().flatten().count();
        let status = |id| board::get_task(&db, id).unwrap();

        keys(&mut s, &db, &["/"]);
        keys(&mut s, &db, &typed("login").iter().map(String::as_str).collect::<Vec<_>>());
        assert_eq!(count(&s), 1); // filters while typing
        keys(&mut s, &db, &["return"]);
        assert_eq!((s.filter.as_str(), count(&s)), ("login", 1));
        keys(&mut s, &db, &["escape"]);
        assert_eq!(count(&s), 3);

        keys(&mut s, &db, &["P", "a", "p", "i", "return"]);
        assert_eq!((s.project.as_deref(), count(&s)), (Some("api"), 1));
        keys(&mut s, &db, &["P", "up", "return"]);
        assert_eq!(s.project, None);

        keys(&mut s, &db, &["tab", "down", "d"]); // list: Fix login, Deploy, Write docs
        assert_eq!(status(3).status, "done");
        keys(&mut s, &db, &["u"]);
        assert_eq!(status(3).status, "doing");
        keys(&mut s, &db, &["x", "y"]);
        assert!(status(3).deleted_at.is_some());
        keys(&mut s, &db, &["u"]);
        assert!(status(3).deleted_at.is_none());
        keys(&mut s, &db, &["tab", "a", "T", "return", "u"]);
        assert!(status(4).deleted_at.is_some()); // undoing an add deletes it again
        assert_eq!(s.msg, "#4 T: add undone");

        keys(&mut s, &db, &["left", "f"]); // focus on Write docs, in todo: it moves to doing
        assert_eq!(status(1).status, "doing");
        assert!(has(&screen(&mut s, &load_board(&db, now()).unwrap(), now()), "focus #1"));
        s.focus.as_mut().unwrap().started -= Duration::from_secs(26 * 60);
        tick(&mut s, &db, Instant::now(), now());
        assert!(board::get_task(&db, 1).unwrap().spent > 0 || board::running_timer(&db).unwrap().is_none());
        assert!(s.focus.is_none() && s.msg.starts_with("focus done: 25 min on #1"));
    }

    #[test]
    fn undoing_done_on_a_repeating_task_leaves_one_open_task() {
        let db = board::open_db(":memory:").unwrap();
        board::add_task(&db, &NewTask { title: "Weekly sync", status: Some("doing"), recur: Some("weekly"), ..Default::default() }, now()).unwrap();
        let open = || board::list_tasks(&db, &Filter::default(), now()).unwrap().into_iter().map(|t| (t.id, t.status)).collect::<Vec<_>>();
        let mut s = State::new(); // starts on doing
        keys(&mut s, &db, &["d"]);
        assert_eq!(open(), [(2, "todo".to_string())]); // the next copy
        keys(&mut s, &db, &["u"]);
        assert_eq!(open(), [(1, "doing".to_string())]); // back to one task, not two
        keys(&mut s, &db, &["d"]);
        assert_eq!(open(), [(2, "todo".to_string())]); // the same copy, not a third task
        let total: i64 = db.query_row("SELECT COUNT(*) FROM tasks", [], |r| r.get(0)).unwrap();
        assert_eq!(total, 2);
    }

    #[test]
    fn sprint_screen_points_and_tags() {
        let db = board::open_db(":memory:").unwrap();
        board::add_sprint(&db, "Sprint 1", None, None, None, Some("Ship checkout"), now()).unwrap();
        board::add_task(&db, &NewTask { title: "Card form", status: Some("doing"), sprint: Some("current"), ..Default::default() }, now()).unwrap();
        let mut s = State::new();
        keys(&mut s, &db, &["n", "5", "return", "g"]);
        keys(&mut s, &db, &typed("ui, bug").iter().map(String::as_str).collect::<Vec<_>>());
        keys(&mut s, &db, &["return"]);
        let t = board::get_task(&db, 1).unwrap();
        assert_eq!((t.points, t.tags), (Some(5), vec!["bug".to_string(), "ui".to_string()]));
        keys(&mut s, &db, &["u"]); // undo brings the old tags back, and keeps the points and sprint
        let t = board::get_task(&db, 1).unwrap();
        assert_eq!((t.points, t.tags.len(), t.sprint_id), (Some(5), 0, Some(1)));
        keys(&mut s, &db, &["g", "b", "u", "g", ",", "u", "i", "return"]);
        let lines = screen(&mut s, &load_board(&db, now()).unwrap(), now());
        assert!(has(&lines, "5p") && has(&lines, "•bug") && has(&lines, "◆ Sprint 1 0/5 points"), "{}", lines.join("\n"));
        keys(&mut s, &db, &["S"]);
        let lines = screen(&mut s, &load_board(&db, now()).unwrap(), now());
        assert!(has(&lines, "burndown") && has(&lines, "Ship checkout") && has(&lines, "#1 Card form"));
        keys(&mut s, &db, &["q"]);
        assert!(s.sprint_view.is_none() && !s.quit);
    }

    #[test]
    fn ctrl_and_alt_letters_do_nothing_but_ctrl_c_quits() {
        let key = |c, m| key_name(&KeyEvent::new(KeyCode::Char(c), m), false);
        assert_eq!(key('d', KeyModifiers::CONTROL), "");
        assert_eq!(key('x', KeyModifiers::ALT), "");
        assert_eq!(key('c', KeyModifiers::CONTROL), "\x03");
        assert_eq!(key('C', KeyModifiers::CONTROL | KeyModifiers::SHIFT), "\x03"); // caps lock on Windows
        // AltGr on Windows; elsewhere ctrl+alt+letter is ignored like ctrl or alt alone (TB-7)
        let altgr = KeyModifiers::CONTROL | KeyModifiers::ALT;
        assert_eq!(key('@', altgr), if cfg!(windows) { "@" } else { "" });
        assert_eq!(key('d', altgr), if cfg!(windows) { "d" } else { "" });
        assert_eq!(key('D', KeyModifiers::SHIFT), "D");
    }

    #[test]
    fn a_reprioritised_task_keeps_the_cursor() {
        let db = board::open_db(":memory:").unwrap();
        let add = |title| board::add_task(&db, &NewTask { title, status: Some("doing"), ..Default::default() }, now()).unwrap();
        add("A");
        add("B");
        let mut s = State::new(); // doing column
        keys(&mut s, &db, &["down", "p", "p"]); // raising B re-sorts it above A
        let prio = |id| board::get_task(&db, id).unwrap().priority;
        assert_eq!((prio(1), prio(2)), (2, 0));
    }

    #[test]
    fn a_task_added_elsewhere_does_not_steal_the_cursor() {
        let db = board::open_db(":memory:").unwrap();
        let add = |title, priority| board::add_task(&db, &NewTask { title, status: Some("doing"), priority, ..Default::default() }, now()).unwrap();
        add("A", None);
        add("B", None);
        let mut s = State::new();
        keys(&mut s, &db, &["down"]); // B, as last drawn
        screen(&mut s, &load_board(&db, now()).unwrap(), now());
        add("Urgent from Claude", Some("urgent")); // lands above B before the next key
        keys(&mut s, &db, &["d"]);
        let status = |id| board::get_task(&db, id).unwrap().status;
        assert_eq!((status(2).as_str(), status(3).as_str()), ("done", "doing"));
    }

    #[test]
    fn a_search_that_hides_the_selection_gives_it_back_on_escape() {
        let db = board::open_db(":memory:").unwrap();
        let add = |title| board::add_task(&db, &NewTask { title, status: Some("doing"), ..Default::default() }, now()).unwrap();
        add("Alpha");
        add("Beta");
        let mut s = State::new();
        keys(&mut s, &db, &["down"]); // Beta
        keys(&mut s, &db, &["/", "A", "l"]);
        screen(&mut s, &load_board(&db, now()).unwrap(), now()); // drawn while only Alpha shows
        keys(&mut s, &db, &["escape", "d"]);
        let status = |id| board::get_task(&db, id).unwrap().status;
        assert_eq!((status(1).as_str(), status(2).as_str()), ("doing", "done"));
    }

    #[test]
    fn tab_keeps_the_same_task_selected() {
        let db = board::open_db(":memory:").unwrap();
        board::add_task(&db, &NewTask { title: "Doing thing", status: Some("doing"), ..Default::default() }, now()).unwrap();
        board::add_task(&db, &NewTask { title: "Todo thing", status: Some("todo"), ..Default::default() }, now()).unwrap();
        let mut s = State::new();
        keys(&mut s, &db, &["left", "tab", "d"]); // select the todo task, switch to the list, mark done
        assert_eq!(board::get_task(&db, 2).unwrap().status, "done");
        assert_eq!(board::get_task(&db, 1).unwrap().status, "doing");
    }

    #[test]
    fn focus_lasts_the_configured_length() {
        let db = board::open_db(":memory:").unwrap();
        board::add_task(&db, &NewTask { title: "Deep work", status: Some("doing"), ..Default::default() }, now()).unwrap();
        let mut s = State::new();
        assert_eq!(s.focus_length, Duration::from_secs(25 * 60)); // the default
        s.focus_length = Duration::from_secs(50 * 60); // focus_minutes = 50
        keys(&mut s, &db, &["f"]);
        assert!(s.msg.starts_with("focus: 50 min on #1"), "{}", s.msg);
        s.focus.as_mut().unwrap().started -= Duration::from_secs(30 * 60);
        tick(&mut s, &db, Instant::now(), now());
        assert!(s.focus.is_some()); // 30 minutes in: still going
        s.focus.as_mut().unwrap().started -= Duration::from_secs(21 * 60);
        tick(&mut s, &db, Instant::now(), now());
        assert!(s.focus.is_none() && s.msg.starts_with("focus done: 50 min on #1"), "{}", s.msg);
    }

    #[test]
    fn focus_only_stops_its_own_timer_and_ends_when_its_task_is_done() {
        let db = board::open_db(":memory:").unwrap();
        let add = |title| board::add_task(&db, &NewTask { title, status: Some("doing"), ..Default::default() }, now()).unwrap();
        add("Focus here");
        add("Started elsewhere");
        let mut s = State::new();
        keys(&mut s, &db, &["f"]); // focus on #1
        board::start_timer(&db, "2", now()).unwrap(); // Claude starts #2, which stops #1
        s.focus.as_mut().unwrap().started -= Duration::from_secs(26 * 60);
        tick(&mut s, &db, Instant::now(), now());
        assert_eq!(board::running_timer(&db).unwrap().map(|r| r.1), Some(2)); // #2 keeps running

        board::stop_timer(&db, now()).unwrap();
        keys(&mut s, &db, &["f"]); // focus on #1 again
        board::update_task(&db, "1", &Patch { status: Some("done"), ..Default::default() }, now()).unwrap();
        tick(&mut s, &db, Instant::now(), now());
        assert!(s.focus.is_none(), "focus should end when its task is done");
    }

    #[test]
    fn intro_greets_then_gets_out_of_the_way() {
        let db = board::open_db(":memory:").unwrap();
        let b = load_board(&db, now()).unwrap();
        let mut s = State::new();
        s.intro = Some(Instant::now());
        assert!(has(&screen(&mut s, &b, now()), "huddle"));
        assert!(s.intro.is_some());
        s.intro = Some(Instant::now() - Duration::from_secs(5));
        assert!(has(&screen(&mut s, &b, now()), "backlog"));
        assert!(s.intro.is_none());
    }

    #[test]
    fn the_settings_screen_has_an_editor_for_every_kind_of_setting() {
        let db = board::open_db(":memory:").unwrap();
        let mut s = State::new();
        let row = |key: &str| Some(Settings { row: SPECS.iter().position(|x| x.key == key).unwrap(), ..Default::default() });
        let c = crate::config::get;
        keys(&mut s, &db, &[","]);
        assert_eq!(s.settings, row("github"));
        assert!(screen_open(&s));
        // a switch, by enter, space or the arrows; r puts back the default
        keys(&mut s, &db, &["return"]);
        assert!(c().github && s.msg == "Pull requests: true, applies now", "{}", s.msg);
        keys(&mut s, &db, &["right"]);
        assert!(!c().github && c().set == ["github"]);
        keys(&mut s, &db, &["r"]);
        assert!(c().set.is_empty() && s.msg.contains("(the default)"));
        // a choice, both ways round
        s.settings = row("theme");
        keys(&mut s, &db, &["right"]);
        assert_eq!(c().theme, "light");
        keys(&mut s, &db, &["left", "left"]);
        assert_eq!(c().theme, "mono");
        // a number: small steps, big ones with shift, and it stops at the ends
        s.settings = row("focus_minutes");
        keys(&mut s, &db, &["right"]);
        assert_eq!((c().focus_minutes, s.focus_length), (30, Duration::from_secs(1800)));
        keys(&mut s, &db, &["shift-right", "left"]);
        assert_eq!(c().focus_minutes, 40);
        keys(&mut s, &db, &["shift-left", "H", "H", "left", "left"]);
        assert_eq!(c().focus_minutes, 1);
        keys(&mut s, &db, &["right"]);
        assert_eq!(c().focus_minutes, 5);
        // and typed, for one between the steps
        keys(&mut s, &db, &["return", "ctrl-u", "5", "2", "return"]);
        assert_eq!(c().focus_minutes, 52);
        // a time
        s.settings = row("end_of_day");
        keys(&mut s, &db, &["left", "shift-left"]);
        assert_eq!(c().end_of_day, (17, 0));
        // seven days: numbers, or the arrows and space; the last one can't go
        s.settings = row("workdays");
        keys(&mut s, &db, &["6", "right", " ", "1"]);
        assert_eq!(c().workday_names(), ["tue", "wed", "thu", "fri", "sat", "sun"]);
        keys(&mut s, &db, &["2", "3", "4", "5", "6", "7"]);
        assert!(s.err && s.msg.contains("at least one day"), "{}", s.msg);
        assert_eq!(c().workday_names(), ["sun"]);
        // a list: add, edit, reorder, remove, one line at a time
        s.settings = row("definition_of_done");
        keys(&mut s, &db, &["return", "a", "A", ";", "b", "return", "a", "C", "return"]);
        assert_eq!(c().definition_of_done, ["A;b", "C"]);
        keys(&mut s, &db, &["K", "e", "!", "return"]);
        assert_eq!(c().definition_of_done, ["C!", "A;b"]);
        keys(&mut s, &db, &["x", "escape"]);
        assert_eq!((c().definition_of_done.as_slice(), s.settings), (&["A;b".to_string()][..], row("definition_of_done")));
        // a path that can't be a board is refused with the prompt still open
        s.settings = row("db");
        keys(&mut s, &db, &["return", "ctrl-u"]);
        paste(&mut s, &std::env::temp_dir().to_string_lossy());
        keys(&mut s, &db, &["return"]);
        assert!(s.err && s.prompt.is_some() && s.msg.contains("is a folder"), "{}", s.msg);
        // the stand-up's sections: order, headings, and which show, with the preview following
        keys(&mut s, &db, &["escape"]);
        s.settings = row("standup_sections");
        keys(&mut s, &db, &["return", "down", "down", "K", "K", "e", "ctrl-u", "S", "t", "u", "c", "k", "return", "down", " "]);
        assert_eq!(c().standup_sections, [("blockers", "Stuck".to_string()), ("today", "Today".to_string())]);
        assert_eq!(s.settings.unwrap().item, Some(2)); // yesterday, now last and off
        let lines = screen(&mut s, &board_now(&db), now());
        assert!(has(&lines, "☐ yesterday") && has(&lines, "**Stuck**") && !has(&lines, "**Yesterday**"), "{}", lines.join("\n"));
        keys(&mut s, &db, &["U"]); // means nothing while the list is open
        assert!(!s.upgrade);
        s.settings = row("standup_empty");
        keys(&mut s, &db, &["return", "ctrl-u", "-", "return"]);
        assert_eq!(c().standup_empty, "-");
        keys(&mut s, &db, &["U"]); // nothing known to install
        assert!(!s.upgrade && s.msg.contains("press c"));
        s.update = Some("99.0.0".into());
        keys(&mut s, &db, &["U"]);
        assert!(s.upgrade && s.quit);
    }

    #[test]
    fn the_settings_screen_fits_80_columns_and_keeps_the_picked_row_in_view() {
        let db = board::open_db(":memory:").unwrap();
        let mut s = State::new();
        s.update = Some("99.0.0".into());
        let b = load(&db, now(), false).unwrap();
        keys(&mut s, &db, &[","]);
        let lines = sized(&mut s, &b, now(), 120, 50);
        assert!(has(&lines, "⬆ 99.0.0 is out: press U to install it") && has(&lines, "⬆ 99.0.0 is out: , then U"), "{}", lines.join("\n"));
        assert!(has(&lines, "▶ Pull requests") && has(&lines, "Read your pull requests") && has(&lines, "○ on  ● off"));
        for spec in &SPECS {
            assert!(has(&lines, spec.name) && has(&lines, spec.group), "{}", spec.name);
        }
        for _ in &SPECS {
            let lines = sized(&mut s, &b, now(), 80, 24);
            let spec = &SPECS[s.settings.unwrap().row];
            let n = lines.iter().filter(|l| l.contains("▶")).count();
            assert!(n == 1 && has(&lines, &format!("▶ {}", spec.name)), "{}", lines.join("\n"));
            // one line a setting: nothing wraps, so each row starts with a name, a group or nothing
            keys(&mut s, &db, &["down"]);
        }
        // the stand-up's rows show it as they make it, reached with , from the stand-up itself
        board::add_task(&db, &NewTask { title: "Ship it", status: Some("doing"), ..Default::default() }, now()).unwrap();
        keys(&mut s, &db, &["q", "s", ","]);
        let lines = sized(&mut s, &b, now(), 80, 24);
        assert!(has(&lines, "▶ Sections") && has(&lines, "Your stand-up now:") && has(&lines, "**Yesterday**"), "{}", lines.join("\n"));
        if std::env::var_os("SHOW_SCREEN").is_some() {
            println!("{}", lines.join("\n"));
            println!("{}", sized(&mut s, &b, now(), 120, 40).join("\n"));
        }
    }

    #[test]
    fn keys_add_move_block_unblock_edit_delete_and_overlays() {
        let db = board::open_db(":memory:").unwrap();
        let mut s = State::new(); // starts on doing
        let run = |s: &mut State, ks: Vec<String>| keys(s, &db, &ks.iter().map(String::as_str).collect::<Vec<_>>());

        run(&mut s, [vec!["a".into()], typed("Write docs"), vec!["return".into()]].concat());
        assert_eq!(task(&db).status, "doing");
        assert!(s.flash.is_some_and(|(id, _)| id == 1));
        keys(&mut s, &db, &[">"]);
        assert_eq!(task(&db).status, "review");
        assert_eq!(STATUSES[s.col], "review"); // the cursor follows the task

        keys(&mut s, &db, &["b", "return"]);
        assert!(s.err && s.msg.contains("reason") && s.prompt.is_some()); // the prompt stays open (TB-14)
        keys(&mut s, &db, &["escape"]);
        run(&mut s, [vec!["b".into()], typed("no keys"), vec!["return".into()]].concat());
        assert_eq!(task(&db).blocked_reason.as_deref(), Some("no keys"));
        keys(&mut s, &db, &["right", "b"]);
        assert_eq!(task(&db).status, "doing");

        run(&mut s, [vec!["left".into(), "left".into(), "e".into()], vec!["backspace".into(); 4], typed("tests"), vec!["return".into(), "p".into()]].concat());
        assert_eq!(task(&db).title, "Write tests");
        assert_eq!(task(&db).priority, 1);
        assert!(has(&screen(&mut s, &load_board(&db, now()).unwrap(), now()), "doing 1"));

        keys(&mut s, &db, &["x"]);
        assert!(has(&screen(&mut s, &load_board(&db, now()).unwrap(), now()), "Delete #1 Write tests?"));
        keys(&mut s, &db, &["n"]);
        assert_eq!(board::list_tasks(&db, &Filter::default(), now()).unwrap().len(), 1);
        keys(&mut s, &db, &["x", "y"]);
        assert_eq!(board::list_tasks(&db, &Filter::default(), now()).unwrap().len(), 0);

        let b = load_board(&db, now()).unwrap();
        keys(&mut s, &db, &["?"]);
        let lines = screen(&mut s, &b, now());
        // the toast is long gone; the error log keeps it (T-10)
        assert!(has(&lines, "recent errors (1)") && has(&lines, "blocking a task needs a reason"), "{}", lines.join("\n"));
        keys(&mut s, &db, &["s"]); // other keys leave help open, and do nothing else
        assert!(s.help && s.standup.is_none());
        keys(&mut s, &db, &["q"]);
        assert!(!s.help && !s.quit);
        keys(&mut s, &db, &["s"]);
        assert!(has(&screen(&mut s, &b, now()), "Blockers"));
        keys(&mut s, &db, &["q", "r"]);
        let lines = screen(&mut s, &b, now());
        assert!(has(&lines, "cycle time") && has(&lines, "sitting still") && has(&lines, "carries over"));
        keys(&mut s, &db, &["q"]);
        assert!(s.standup.is_none() && s.report.is_none() && !s.quit);
        keys(&mut s, &db, &["q"]);
        assert!(s.quit);
    }

    fn add_in(db: &Connection, title: &str, status: &str) -> Task {
        board::add_task(db, &NewTask { title, status: Some(status), ..Default::default() }, now()).unwrap()
    }
    fn board_now(db: &Connection) -> Board {
        load_board(db, now()).unwrap()
    }

    #[test]
    fn the_stand_up_reads_commits_off_the_ui_thread() {
        let db = board::open_db(":memory:").unwrap();
        add_in(&db, "Ship it", "doing");
        let gone = std::env::temp_dir().join(format!("huddle-no-repo-{}", std::process::id()));
        board::add_project(&db, "gone", &gone.to_string_lossy(), false).unwrap();
        let mut s = State::new();
        keys(&mut s, &db, &["s"]);
        // the key returns at once; the screen says it's loading until git answers
        assert!(s.standup.is_none() && s.standup_wait.is_some() && screen_open(&s));
        assert!(has(&screen(&mut s, &board_now(&db), now()), "reading your commits"));
        let t = Instant::now();
        while s.standup.is_none() && t.elapsed() < Duration::from_secs(20) {
            std::thread::sleep(Duration::from_millis(10));
            tick(&mut s, &db, Instant::now(), now());
        }
        assert!(s.standup.is_some() && s.standup_wait.is_none());
        assert!(has(&screen(&mut s, &board_now(&db), now()), "- Ship it"));
        // shown as it will be pasted, and y copies exactly that
        keys(&mut s, &db, &["y"]);
        assert!(s.copy.take().unwrap().starts_with("**Yesterday**\n- ") && s.standup.is_some());
        assert_eq!(["", "M", "Ma", "Man", "• é"].map(base64), ["", "TQ==", "TWE=", "TWFu", "4oCiIMOp"]);
        keys(&mut s, &db, &["escape", "s", "q"]); // closing while it loads drops the answer
        assert!(!screen_open(&s) && !s.quit);
        tick(&mut s, &db, Instant::now(), now());
        assert!(s.standup.is_none());
    }

    #[test]
    fn screens_scroll_and_close_only_on_q_or_esc() {
        let db = board::open_db(":memory:").unwrap();
        for i in 0..30 {
            add_in(&db, &format!("Task {i:02}"), "doing");
        }
        let mut s = State::new();
        keys(&mut s, &db, &["s"]);
        let lines = sized(&mut s, &board_now(&db), now(), 80, 24);
        assert!(has(&lines, "more") && !has(&lines, "Blockers"), "{}", lines.join("\n"));
        keys(&mut s, &db, &["j", "down"]);
        assert_eq!(s.scroll.top, 2);
        keys(&mut s, &db, &["x", "d", "a", "return", "tab"]); // none of these close it or touch the board
        assert!(s.standup.is_some() && s.prompt.is_none() && !s.list);
        assert_eq!(board::list_tasks(&db, &Filter { status: Some("doing"), ..Default::default() }, now()).unwrap().len(), 30);
        keys(&mut s, &db, &["G"]);
        let lines = sized(&mut s, &board_now(&db), now(), 80, 24);
        assert!(has(&lines, "Blockers") && !has(&lines, "more"), "{}", lines.join("\n"));
        keys(&mut s, &db, &["pageup", "home"]);
        assert_eq!(s.scroll.top, 0);
        keys(&mut s, &db, &["wheeldown"]);
        assert_eq!(s.scroll.top, 3);
        keys(&mut s, &db, &["escape"]);
        assert!(s.standup.is_none() && !s.quit);
        keys(&mut s, &db, &["s"]); // opens at the top again
        assert_eq!(s.scroll.top, 0);
    }

    #[test]
    fn help_scrolls_at_80_by_24() {
        let db = board::open_db(":memory:").unwrap();
        let mut s = State::new();
        keys(&mut s, &db, &["?"]);
        let lines = sized(&mut s, &board_now(&db), now(), 80, 24);
        assert!(has(&lines, "pick a task") && has(&lines, "more") && !has(&lines, "click a task, a key below"), "{}", lines.join("\n"));
        keys(&mut s, &db, &["end"]);
        let lines = sized(&mut s, &board_now(&db), now(), 80, 24);
        assert!(has(&lines, "click a task, a key below"), "{}", lines.join("\n"));
    }

    /// Every title from 0 to n-1 shows on some screenful between the top and the end.
    fn all_seen(s: &mut State, db: &Connection, n: usize) -> bool {
        let mut seen = String::new();
        let first = sized(s, &board_now(db), now(), 80, 24).join("\n");
        assert!(first.contains("more"), "{first}");
        seen.push_str(&first);
        for _ in 0..n {
            keys(s, db, &["j"]);
            seen.push_str(&sized(s, &board_now(db), now(), 80, 24).join("\n"));
        }
        (0..n).all(|i| seen.contains(&format!("Task {i:02}")))
    }

    #[test]
    fn report_and_sprint_lists_scroll_instead_of_cutting() {
        let db = board::open_db(":memory:").unwrap();
        board::add_sprint(&db, "Sprint 1", None, None, None, None, now()).unwrap();
        for i in 0..20 {
            board::add_task(&db, &NewTask { title: &format!("Task {i:02}"), status: Some("doing"), sprint: Some("current"), ..Default::default() }, now()).unwrap();
        }
        let mut s = State::new();
        keys(&mut s, &db, &["r"]);
        assert!(all_seen(&mut s, &db, 20), "sitting still lost some tasks");
        keys(&mut s, &db, &["q", "S"]);
        assert!(all_seen(&mut s, &db, 20), "still open lost some tasks");
    }

    #[test]
    fn enter_opens_the_whole_task() {
        let db = board::open_db(":memory:").unwrap();
        let t = add_in(&db, "Ship it", "todo");
        let long = (1..=30).map(|i| format!("line {i}")).collect::<Vec<_>>().join("\n");
        board::update_task(&db, "1", &Patch { description: Some(&long), ..Default::default() }, now()).unwrap();
        board::add_task(&db, &NewTask { title: "Write notes", parent: Some("1"), ..Default::default() }, now()).unwrap();
        board::start_timer(&db, "1", now()).unwrap(); // todo → doing
        board::add_note(&db, "Use Stripe", Some("decision"), Some("1"), None, now()).unwrap();
        board::add_note(
            &db,
            "Card first,
then the receipt",
            None,
            Some("1"),
            None,
            now(),
        )
        .unwrap();
        board::add_note(&db, "Not this task's", None, None, None, now()).unwrap();
        let mut s = State::new(); // doing
        let lines = screen(&mut s, &board_now(&db), now());
        assert!(has(&lines, "enter shows all"), "the detail panel says it's cut: {}", lines.join("\n"));
        keys(&mut s, &db, &["return"]);
        assert_eq!(s.task_page.as_ref().map(|p| p.task.id), Some(t.id));
        let lines = screen(&mut s, &board_now(&db), now());
        assert!(has(&lines, "line 1") && has(&lines, "line 25"), "{}", lines.join("\n"));
        keys(&mut s, &db, &["d", "G"]); // d doesn't mark it done from the page
        assert_eq!(board::get_task(&db, 1).unwrap().status, "doing");
        let lines = screen(&mut s, &board_now(&db), now());
        for text in [
            "Subtasks 0/1",
            "#2 Write notes",
            "timer running",
            "Notes 2",
            "decision · Use Stripe",
            "Card first",
            "History",
            "moved todo → doing",
            "changed description",
            "added to todo",
        ] {
            assert!(has(&lines, text), "{text}: {}", lines.join("\n"));
        }
        assert!(!has(&lines, "Not this task's"));
        keys(&mut s, &db, &["escape"]);
        assert!(s.task_page.is_none() && !s.quit);
    }

    #[test]
    fn projects_panel_says_what_it_cuts() {
        let db = board::open_db(":memory:").unwrap();
        for i in 0..12 {
            board::add_project(&db, &format!("proj{i:02}"), &format!("/tmp/p{i}"), false).unwrap();
        }
        let lines = screen(&mut State::new(), &board_now(&db), now());
        assert!(has(&lines, "proj00") && has(&lines, "↓ 5 more"), "{}", lines.join("\n"));
    }

    #[test]
    fn narrow_screens_fold_columns_but_keep_the_selected_one() {
        let db = board::open_db(":memory:").unwrap();
        add_in(&db, "Write the docs", "doing");
        add_in(&db, "Plan the week", "todo");
        add_in(&db, "Someday maybe", "backlog");
        let mut s = State::new(); // doing
        for (w, h) in [(80, 24), (60, 20)] {
            let lines = sized(&mut s, &board_now(&db), now(), w, h);
            assert!(has(&lines, "Write the") && has(&lines, "Plan the") && has(&lines, "doing"), "{w}x{h}\n{}", lines.join("\n"));
            assert!(!has(&lines, "Someday"), "backlog folds to its count: {}", lines.join("\n"));
        }
        keys(&mut s, &db, &["right"]); // review is empty, but selected, so it opens up
        let lines = sized(&mut s, &board_now(&db), now(), 60, 20);
        assert!(has(&lines, "review 0"), "{}", lines.join("\n"));
        keys(&mut s, &db, &["left", "left", "left"]); // backlog
        let lines = sized(&mut s, &board_now(&db), now(), 60, 20);
        assert!(has(&lines, "Someda"), "{}", lines.join("\n"));
        let lines = sized(&mut s, &board_now(&db), now(), 120, 32);
        assert!(has(&lines, "review") && has(&lines, "blocked"), "wide screens show every column");
    }

    #[test]
    fn prompts_edit_at_the_cursor() {
        let db = board::open_db(":memory:").unwrap();
        add_in(&db, "Write docs", "doing");
        let mut s = State::new();
        let value = |s: &State| s.prompt.as_ref().map(|p| p.value.clone()).unwrap_or_default();
        keys(&mut s, &db, &["e", "home", "right", "right", "right", "right", "right", "right", "t", "h", "e", " "]);
        assert_eq!(value(&s), "Write the docs");
        keys(&mut s, &db, &["end", "ctrl-w"]);
        assert_eq!(value(&s), "Write the ");
        keys(&mut s, &db, &["home", "delete", "W", "left", "backspace", "end", "left", "backspace"]);
        assert_eq!(value(&s), "Write th ");
        keys(&mut s, &db, &["ctrl-u", "D", "o", "n", "e", "return"]);
        assert_eq!(board::get_task(&db, 1).unwrap().title, "Done");
    }

    #[test]
    fn paste_never_submits_and_descriptions_keep_lines() {
        let db = board::open_db(":memory:").unwrap();
        let mut s = State::new();
        keys(&mut s, &db, &["a"]);
        paste(&mut s, "one\ntwo");
        assert_eq!(s.prompt.as_ref().map(|p| p.value.as_str()), Some("one two"));
        keys(&mut s, &db, &["return"]);
        assert_eq!(task(&db).title, "one two");
        keys(&mut s, &db, &["E"]);
        paste(&mut s, "line1\r\nline2\twith a tab");
        let lines = screen(&mut s, &board_now(&db), now());
        assert!(has(&lines, "❯ line1") && has(&lines, "line2 with a tab"), "{}", lines.join("\n"));
        keys(&mut s, &db, &["return"]);
        assert_eq!(task(&db).description, "line1\nline2 with a tab");
        paste(&mut s, "x"); // no prompt: ignored
        assert!(s.prompt.is_none());
    }

    #[test]
    fn prompt_keys_pass_through_only_in_a_prompt() {
        let key = |code, m, prompt| key_name(&KeyEvent::new(code, m), prompt);
        assert_eq!(key(KeyCode::Char('w'), KeyModifiers::CONTROL, true), "ctrl-w");
        assert_eq!(key(KeyCode::Char('u'), KeyModifiers::CONTROL, true), "ctrl-u");
        assert_eq!(key(KeyCode::Char('u'), KeyModifiers::CONTROL, false), "");
        assert_eq!(key(KeyCode::Char('d'), KeyModifiers::CONTROL, true), "");
        for (code, name) in [(KeyCode::Delete, "delete"), (KeyCode::Home, "home"), (KeyCode::End, "end"), (KeyCode::PageUp, "pageup"), (KeyCode::PageDown, "pagedown")] {
            assert_eq!(key(code, KeyModifiers::NONE, false), name);
        }
    }

    #[test]
    fn a_click_picks_the_card_or_column_under_it() {
        let db = board::open_db(":memory:").unwrap();
        add_in(&db, "A", "doing");
        add_in(&db, "B", "doing");
        add_in(&db, "C", "todo");
        let mut s = State::new();
        screen(&mut s, &board_now(&db), now());
        let spot = |s: &State, hit| s.hits.iter().find(|(_, h)| *h == hit).map(|(r, _)| (r.x + 1, r.y)).unwrap();
        let (x, y) = spot(&s, Hit::Task(2));
        click(&mut s, x, y, &db, now());
        keys(&mut s, &db, &["d"]);
        assert_eq!(board::get_task(&db, 2).unwrap().status, "done");
        screen(&mut s, &board_now(&db), now());
        let (x, y) = spot(&s, Hit::Column(board::col("backlog")));
        click(&mut s, x, y + 5, &db, now()); // the empty backlog column
        assert_eq!(s.col, board::col("backlog"));
        keys(&mut s, &db, &["tab"]);
        screen(&mut s, &board_now(&db), now());
        let (x, y) = spot(&s, Hit::Task(3));
        click(&mut s, x, y, &db, now());
        assert_eq!(s.sel, Some(3));
        keys(&mut s, &db, &["?"]);
        click(&mut s, x, y - 1, &db, now()); // ignored under a screen
        assert_eq!(s.sel, Some(3));
    }

    #[test]
    fn undo_puts_back_only_what_the_last_change_touched() {
        let db = board::open_db(":memory:").unwrap();
        add_in(&db, "Old title", "doing");
        let mut s = State::new();
        keys(&mut s, &db, &["e", "ctrl-u", "N", "e", "w", "return"]);
        // Claude changes other fields before the undo
        board::update_task(&db, "1", &Patch { priority: Some("urgent"), description: Some("from Claude"), ..Default::default() }, now()).unwrap();
        keys(&mut s, &db, &["u"]);
        let t = board::get_task(&db, 1).unwrap();
        assert_eq!((t.title.as_str(), t.priority, t.description.as_str()), ("Old title", 0, "from Claude"));
    }

    #[test]
    fn an_empty_points_prompt_keeps_the_points_and_none_clears_them() {
        let db = board::open_db(":memory:").unwrap();
        board::add_task(&db, &NewTask { title: "Card", status: Some("doing"), points: Some("5"), ..Default::default() }, now()).unwrap();
        let mut s = State::new();
        keys(&mut s, &db, &["n", "return"]);
        assert_eq!(board::get_task(&db, 1).unwrap().points, Some(5));
        keys(&mut s, &db, &["n", "n", "o", "n", "e", "return"]);
        assert_eq!(board::get_task(&db, 1).unwrap().points, None);
    }

    #[test]
    fn a_project_is_picked_while_adding_searching_and_for_the_board() {
        let db = board::open_db(":memory:").unwrap();
        for p in ["api", "web"] {
            board::add_project(&db, p, &format!("/tmp/{p}"), false).unwrap();
        }
        add_in(&db, "Loose end", "doing");
        let mut s = State::new();
        let look = |s: &mut State| screen(s, &board_now(&db), now());
        // adding: tab offers the projects, the short forms are read, and what they mean shows before enter
        keys(&mut s, &db, &["a"]);
        type_text(&mut s, &db, "Fix login !high #bug");
        assert!(has(&look(&mut s), "→ doing · no project · high · #bug"), "{}", look(&mut s).join("\n"));
        keys(&mut s, &db, &["tab"]);
        assert!(has(&look(&mut s), "▶ @api") && has(&look(&mut s), "  @web"), "{}", look(&mut s).join("\n"));
        if std::env::var_os("SHOW_SCREEN").is_some() {
            println!("{}", look(&mut s).join("\n"));
        }
        keys(&mut s, &db, &["down", "return"]);
        assert_eq!(s.prompt.as_ref().unwrap().value, "Fix login !high #bug @web ");
        keys(&mut s, &db, &["return"]);
        let t = board::get_task(&db, 2).unwrap();
        assert_eq!((t.title.as_str(), t.project.as_deref(), t.priority, t.tags), ("Fix login", Some("web"), 1, vec!["bug".to_string()]));
        assert!(s.msg.contains("added to web"), "{}", s.msg);
        // a title ending in a mark is just a title
        keys(&mut s, &db, &["a"]);
        type_text(&mut s, &db, "Ship it !");
        keys(&mut s, &db, &["return"]);
        assert_eq!(board::get_task(&db, 3).unwrap().title, "Ship it !");
        // searching narrows by project and tag as it is typed
        let count = |s: &State| shown(&board_now(&db), s, now()).iter().flatten().count();
        keys(&mut s, &db, &["/", "@", "w"]);
        assert_eq!(count(&s), 1);
        keys(&mut s, &db, &["return", "#", "b", "u", "g", "return"]);
        assert_eq!((s.filter.as_str(), count(&s)), ("@web #bug", 1));
        assert!(has(&look(&mut s), "/ @web #bug"));
        keys(&mut s, &db, &["escape"]);
        // the board: a list of projects, and tasks with none
        keys(&mut s, &db, &["P"]);
        assert!(has(&look(&mut s), "▶ all projects") && has(&look(&mut s), "1 open"), "{}", look(&mut s).join("\n"));
        keys(&mut s, &db, &["down", "down", "return"]);
        assert_eq!((s.project.as_deref(), count(&s)), (Some("web"), 1));
        assert!(has(&look(&mut s), "@web"));
        // a task added for another project shows, whatever the filter was
        keys(&mut s, &db, &["a"]);
        type_text(&mut s, &db, "Route @api");
        keys(&mut s, &db, &["return", "return"]); // the first enter goes nowhere: the name is complete
        assert_eq!((board::get_task(&db, 4).unwrap().project.as_deref(), s.project.as_deref()), (Some("api"), None));
        keys(&mut s, &db, &["escape", "P", "n", "o", " ", "return"]);
        assert_eq!((s.project.as_deref(), count(&s)), (Some("none"), 2));
    }

    #[test]
    fn the_palette_finds_every_command_by_name() {
        let db = board::open_db(":memory:").unwrap();
        add_in(&db, "Card", "doing");
        let mut s = State::new();
        keys(&mut s, &db, &[":"]);
        let lines = screen(&mut s, &board_now(&db), now());
        assert!(has(&lines, "▶ add a task") && has(&lines, "↓ 26 more"), "{}", lines.join("\n"));
        type_text(&mut s, &db, "done");
        keys(&mut s, &db, &["return"]);
        assert_eq!(board::get_task(&db, 1).unwrap().status, "done", "{}", s.msg);
        keys(&mut s, &db, &["u", ":"]);
        type_text(&mut s, &db, "sprint");
        keys(&mut s, &db, &["down", "return"]); // sprint progress starts with it, set the sprint only holds it
        assert!(s.prompt.as_ref().is_some_and(|p| p.label == "Sprint"), "{}", s.msg);
        keys(&mut s, &db, &["escape", ":", "z", "z", "return"]);
        assert!(s.err && s.msg.contains("no command matches"), "{}", s.msg);
        // each one does something: a message, a prompt, a screen, a filter, or it quits
        for (run, _, what) in COMMANDS {
            let db = board::open_db(":memory:").unwrap();
            add_in(&db, "Card", "doing");
            board::add_sprint(&db, "Now", None, None, None, None, now()).unwrap();
            let mut s = State::new();
            keys(&mut s, &db, &[":"]);
            type_text(&mut s, &db, what);
            keys(&mut s, &db, &["return"]);
            assert!(!s.err, "{what}: {}", s.msg);
            assert!(!s.msg.is_empty() || s.prompt.is_some() || screen_open(&s) || s.list || s.quit || run == "escape", "{what}");
        }
    }

    #[test]
    fn a_click_does_what_the_key_does() {
        let db = board::open_db(":memory:").unwrap();
        for p in ["api", "web"] {
            board::add_project(&db, p, &format!("/tmp/{p}"), false).unwrap();
        }
        add_in(&db, "Card", "doing");
        let mut s = State::new();
        // draws, then clicks the middle of the last text like this on the screen
        let tap = |s: &mut State, text: &str| {
            let lines = sized(s, &board_now(&db), now(), 160, 50);
            let (y, x) = lines
                .iter()
                .enumerate()
                .rev()
                .find_map(|(y, l)| Some((y, l[..l.find(text)?].chars().count())))
                .unwrap_or_else(|| panic!("no {text}\n{}", lines.join("\n")));
            click(s, (x + text.chars().count() / 2) as u16, y as u16, &db, now());
            assert!(!s.err, "{text}: {}", s.msg);
        };
        let c = crate::config::get;
        tap(&mut s, "P all projects");
        tap(&mut s, "web  ");
        assert_eq!(s.project.as_deref(), Some("web"));
        tap(&mut s, "@web");
        tap(&mut s, "all projects");
        assert_eq!(s.project, None);
        tap(&mut s, "a add");
        tap(&mut s, "❯"); // the text itself: nothing to pick
        keys(&mut s, &db, &["X", "tab"]);
        tap(&mut s, "@api");
        assert_eq!(s.prompt.as_ref().unwrap().value, "X @api ");
        keys(&mut s, &db, &["escape"]);
        // under a screen the board takes no clicks
        tap(&mut s, ", settings");
        assert!(s.settings.is_some());
        let sel = s.sel;
        click(&mut s, 2, 5, &db, now());
        assert_eq!((s.sel, s.settings.is_some()), (sel, true));
        tap(&mut s, "○ slack");
        assert_eq!(c().standup_style, "slack");
        tap(&mut s, "☐ids");
        assert!(c().standup_include.contains(&"ids"));
        tap(&mut s, "Focus length");
        tap(&mut s, " ›");
        assert_eq!(c().focus_minutes, 30);
        tap(&mut s, "Sections");
        tap(&mut s, "Sections"); // picked already: opens it
        tap(&mut s, "☑ today");
        tap(&mut s, "☑ today");
        assert_eq!(c().standup_sections.len(), 2);
        keys(&mut s, &db, &["escape", "escape"]);
        tap(&mut s, "> move");
        assert_eq!(board::get_task(&db, 1).unwrap().status, "review");
    }

    #[test]
    fn the_footer_drops_whole_keys_and_keeps_the_way_to_the_rest() {
        let db = board::open_db(":memory:").unwrap();
        let mut s = State::new();
        let foot = |s: &mut State, w: u16| sized(s, &board_now(&db), now(), w, 30).pop().unwrap().trim().to_string();
        assert!(foot(&mut s, 200).contains("S sprint") && foot(&mut s, 200).ends_with("q quit"));
        for w in 20..200 {
            let line = foot(&mut s, w);
            assert!(line.starts_with("? help") && line.contains(": commands"), "{w}: {line}");
            let last = line.split_whitespace().last().unwrap();
            let whole = ["help", "commands", "add", "search", "quit", "open", "done", "project", "move", "block", "undo", "stand-up", "settings"];
            assert!(whole.contains(&last), "{w}: {line}");
        }
    }

    #[test]
    fn every_field_is_edited_from_the_task_page() {
        let db = board::open_db(":memory:").unwrap();
        add_in(&db, "Card", "doing");
        add_in(&db, "Set up login", "todo");
        add_in(&db, "Epic", "todo");
        board::add_sprint(&db, "Payments", None, None, None, None, now()).unwrap();
        let mut s = State::new();
        let get = || board::get_task(&db, 1).unwrap();
        let edit = |s: &mut State, field: &str, ks: &[&str]| {
            keys(s, &db, &["e"]);
            type_text(s, &db, field);
            keys(s, &db, &["return"]);
            assert!(s.prompt.as_ref().is_some_and(|p| !matches!(p.action, Action::Field(_))), "{field}: {}", s.msg);
            keys(s, &db, ks);
            assert!(!s.err, "{field}: {}", s.msg);
        };
        keys(&mut s, &db, &["return", "return"]);
        let lines = screen(&mut s, &board_now(&db), now());
        assert!(has(&lines, "Edit #1") && has(&lines, "▶ title") && has(&lines, "priority     normal"), "{}", lines.join("\n"));
        keys(&mut s, &db, &["escape"]);
        edit(&mut s, "sprint", &["up", "return"]);
        assert_eq!(get().sprint.as_deref(), Some("Payments"));
        edit(&mut s, "repeats", &["w", "e", "e", "k", "l", "y", "return"]);
        assert_eq!(get().recur.as_deref(), Some("weekly"));
        // a space is part of the title looked for; tab switches it on
        edit(&mut s, "waits", &["s", "e", "t", " ", "u", "p", "tab", "return"]);
        assert_eq!(get().blocked_by, [2]);
        edit(&mut s, "parent", &["e", "p", "i", "return"]);
        assert_eq!(get().parent_id, Some(3));
        edit(&mut s, "priority", &["up", "return"]);
        assert_eq!(get().priority, 1);
        edit(&mut s, "status", &["r", "e", "v", "return"]);
        assert_eq!(get().status, "review");
        assert!(s.task_page.is_some() && s.prompt.is_none());
        // criteria: add two in a row, reword one, remove one, and undo brings it back, met as it was
        keys(&mut s, &db, &["c"]);
        for text in ["Tested, twice", "Documented"] {
            type_text(&mut s, &db, text);
            keys(&mut s, &db, &["return"]);
        }
        keys(&mut s, &db, &["down", "return", "!", "return", "escape", "1"]);
        assert_eq!(get().criteria, [("Tested, twice".to_string(), true), ("Documented!".to_string(), false)]);
        keys(&mut s, &db, &["c", "return", "ctrl-u", "return", "escape"]);
        assert_eq!(get().criteria.len(), 1);
        keys(&mut s, &db, &["q", "u"]);
        assert_eq!(get().criteria, [("Tested, twice".to_string(), true), ("Documented!".to_string(), false)]);
        // undo covers what it waits for too
        keys(&mut s, &db, &["return"]);
        edit(&mut s, "waits", &[" ", "return"]);
        assert!(get().blocked_by.is_empty());
        keys(&mut s, &db, &["q", "u"]);
        assert_eq!(get().blocked_by, [2]);
    }

    #[test]
    fn task_prompts_offer_what_there_is() {
        let db = board::open_db(":memory:").unwrap();
        board::add_project(&db, "web", "/tmp/web", false).unwrap();
        board::add_task(&db, &NewTask { title: "Other", status: Some("todo"), tags: Some("ui"), ..Default::default() }, now()).unwrap();
        board::add_task(&db, &NewTask { title: "Card", status: Some("doing"), tags: Some("bug"), due: Some("2027-03-01"), ..Default::default() }, now()).unwrap();
        let mut s = State::new();
        let get = || board::get_task(&db, 2).unwrap();
        // tags: on ones first, space switches, a new one is typed
        keys(&mut s, &db, &["g", "down", " ", "n", "e", "w", " ", "return"]);
        assert_eq!(get().tags, ["bug", "new", "ui"]);
        keys(&mut s, &db, &["g", " ", "b", "u", "g", " ", "return"]); // ui, on two tasks, comes first
        assert_eq!(get().tags, ["new"]);
        // project: picked, then cleared
        keys(&mut s, &db, &["o", "up", "return"]);
        assert_eq!(get().project.as_deref(), Some("web"));
        keys(&mut s, &db, &["o", "down", "return"]);
        assert_eq!(get().project, None);
        // due: enter alone keeps it, a typed date shows what it means
        let due = get().due_at;
        keys(&mut s, &db, &["t", "return"]);
        assert_eq!(get().due_at, due);
        keys(&mut s, &db, &["t"]);
        type_text(&mut s, &db, "2027-05-04");
        let lines = screen(&mut s, &board_now(&db), now());
        assert!(has(&lines, "→ Tue 4 May"), "{}", lines.join("\n"));
        keys(&mut s, &db, &["return", "t", "up", "n", "o", "n", "e", "return"]);
        assert_eq!(get().due_at, None);
        keys(&mut s, &db, &["n", "8", "return"]);
        assert_eq!(get().points, Some(8));
        // a small terminal still shows the text and the picked row
        keys(&mut s, &db, &["n"]);
        let lines = sized(&mut s, &board_now(&db), now(), 60, 14);
        assert!(has(&lines, "❯") && has(&lines, "▶ 8"), "{}", lines.join("\n"));
    }

    #[test]
    fn a_new_task_stays_in_sight_under_filters_and_in_the_list() {
        let db = board::open_db(":memory:").unwrap();
        board::add_project(&db, "web", "/tmp/web", false).unwrap();
        add_in(&db, "Login page", "doing");
        let mut s = State::new();
        let run = |s: &mut State, ks: Vec<String>| keys(s, &db, &ks.iter().map(String::as_str).collect::<Vec<_>>());
        keys(&mut s, &db, &["P", "down", "return"]); // web
        run(&mut s, [vec!["a".into()], typed("Header"), vec!["return".into()]].concat());
        assert_eq!(board::get_task(&db, 2).unwrap().project.as_deref(), Some("web"));
        keys(&mut s, &db, &["escape", "/", "L", "o", "g", "return"]);
        run(&mut s, [vec!["a".into()], typed("Footer"), vec!["return".into()]].concat());
        assert!(s.filter.is_empty() && s.msg.contains("search cleared"), "{}", s.msg);
        keys(&mut s, &db, &["right", "right", "right", "tab"]); // done column, then the list
        run(&mut s, [vec!["a".into()], typed("Listed"), vec!["return".into()]].concat());
        assert_eq!(board::get_task(&db, 4).unwrap().status, "todo");
    }

    #[test]
    fn an_error_stays_red_until_it_fades_and_is_logged() {
        let db = board::open_db(":memory:").unwrap();
        add_in(&db, "A", "doing");
        add_in(&db, "B", "doing");
        let mut s = State::new();
        keys(&mut s, &db, &["b", "return"]);
        assert!(s.err);
        keys(&mut s, &db, &["escape", "down", "tab"]);
        assert!(s.err && s.msg.contains("reason"), "{}", s.msg);
        keys(&mut s, &db, &["d"]);
        assert!(!s.err);
        assert_eq!(s.errors.len(), 1);
        for _ in 0..25 {
            keys(&mut s, &db, &["b", "return", "escape"]);
        }
        assert_eq!(s.errors.len(), 20);
    }

    #[test]
    fn alt_numpad_characters_come_on_release_without_double_typing() {
        let t = Instant::now();
        let ev = |c, kind| KeyEvent::new_with_kind(KeyCode::Char(c), KeyModifiers::NONE, kind);
        let mut held = Held::default();
        assert!(!held.typed_on_release(&ev('a', KeyEventKind::Press), t));
        assert!(!held.typed_on_release(&ev('a', KeyEventKind::Release), t)); // an ordinary key coming up
        assert!(held.typed_on_release(&ev('é', KeyEventKind::Release), t)); // Alt+0233: nothing held
        assert!(!held.typed_on_release(&ev('2', KeyEventKind::Press), t)); // shift+é on a French keyboard
        assert!(!held.typed_on_release(&ev('é', KeyEventKind::Release), t)); // shift let go first: not typed again
        assert!(held.typed_on_release(&ev('ñ', KeyEventKind::Release), t));
        held.typed_on_release(&ev('x', KeyEventKind::Press), t);
        assert!(held.typed_on_release(&ev('ü', KeyEventKind::Release), t + Duration::from_secs(3))); // x's release went elsewhere
    }

    #[test]
    fn ctrl_c_during_the_intro_quits() {
        let db = board::open_db(":memory:").unwrap();
        let mut s = State::new();
        s.intro = Some(Instant::now());
        on_key(&mut s, "q", &db, now());
        assert!(s.intro.is_none() && !s.quit); // a key only skips the intro
        s.intro = Some(Instant::now());
        on_key(&mut s, "\x03", &db, now());
        assert!(s.quit);
    }

    #[test]
    fn priority_goes_up_and_down_and_stops_at_the_ends() {
        let db = board::open_db(":memory:").unwrap();
        add_in(&db, "A", "doing");
        let mut s = State::new();
        let prio = || board::get_task(&db, 1).unwrap().priority;
        keys(&mut s, &db, &["-", "-", "-"]);
        assert_eq!(prio(), 3);
        assert!(s.msg.contains("already low"));
        keys(&mut s, &db, &["+", "p", "p", "p", "p"]);
        assert_eq!(prio(), 0);
        assert!(s.msg.contains("already urgent"));
    }

    #[test]
    fn widths_count_cells_and_marks_need_no_colour() {
        let db = board::open_db(":memory:").unwrap();
        let due = now() - 3 * DAY;
        let iso = crate::time::fmt_local_iso(due);
        board::add_task(&db, &NewTask { title: &"日本語".repeat(12), status: Some("doing"), priority: Some("urgent"), due: Some(&iso), ..Default::default() }, now())
            .unwrap();
        board::add_task(&db, &NewTask { title: "Plain", status: Some("todo"), priority: Some("high"), due: Some(&iso), ..Default::default() }, now()).unwrap();
        let mut s = State::new();
        keys(&mut s, &db, &["tab"]);
        let lines = screen(&mut s, &board_now(&db), now());
        let when = format!("! {}", crate::time::fmt_when(due));
        let row = |id: &str| lines.iter().find(|l| l.contains(id)).cloned().unwrap_or_default();
        let (wide, plain) = (row("#1 "), row("#2 "));
        assert!(wide.contains(&when) && plain.contains(&when), "the due date fits after a wide title:\n{}", lines.join("\n"));
        assert!(wide.contains("U doing") && plain.contains("H todo"), "{wide}\n{plain}");
        // both dates start in the same cell
        let cell = |l: &str| l.split(&when).next().map(|p| p.chars().count()); // one symbol per cell in the test buffer
        assert_eq!(cell(&wide), cell(&plain));
    }

    #[test]
    fn the_header_shows_any_timer_and_an_unclosed_sprint() {
        let db = board::open_db(":memory:").unwrap();
        add_in(&db, "Started by Claude", "doing");
        board::start_timer(&db, "1", now()).unwrap();
        board::add_sprint(&db, "Old sprint", None, Some("2026-01-05"), Some("2026-01-16"), None, at("2026-01-05T09:00")).unwrap();
        let lines = screen(&mut State::new(), &board_now(&db), now());
        assert!(has(&lines, "on #1 Started by Claude") && has(&lines, "Old sprint") && has(&lines, "Old sprint 0/0 tasks · over"), "{}", lines.join("\n"));
    }

    #[test]
    fn quitting_during_focus_stops_its_timer_and_says_so() {
        let db = board::open_db(":memory:").unwrap();
        add_in(&db, "Deep work", "doing");
        let mut s = State::new();
        keys(&mut s, &db, &["f", "q"]);
        assert!(s.quit && board::running_timer(&db).unwrap().is_some());
        leave(&mut s, &db, now());
        assert!(board::running_timer(&db).unwrap().is_none());
        assert!(s.farewell.as_deref().is_some_and(|m| m.contains("stopped the focus timer on #1")));
    }

    #[test]
    fn done_shows_today_or_the_last_seven_days() {
        let db = board::open_db(":memory:").unwrap();
        add_in(&db, "Finished on Monday", "doing");
        board::update_task(&db, "1", &Patch { status: Some("done"), ..Default::default() }, now() - 3 * DAY).unwrap();
        let mut s = State::new();
        let b = load(&db, now(), s.done_week).unwrap();
        assert!(!has(&screen(&mut s, &b, now()), "Finished on"));
        keys(&mut s, &db, &["D"]);
        let b = load(&db, now(), s.done_week).unwrap();
        let lines = screen(&mut s, &b, now());
        assert!(has(&lines, "Finished on") && has(&lines, "done · 7 days") && has(&lines, "0 done today"), "{}", lines.join("\n"));
        keys(&mut s, &db, &["D"]);
        assert!(!s.done_week);
    }

    fn type_text(s: &mut State, db: &Connection, text: &str) {
        keys(s, db, &typed(text).iter().map(String::as_str).collect::<Vec<_>>());
    }

    #[test]
    fn a_new_task_goes_to_the_column_a_was_pressed_in() {
        let db = board::open_db(":memory:").unwrap();
        add_in(&db, "Moved by Claude", "doing");
        let mut s = State::new(); // doing, on #1
        keys(&mut s, &db, &["a"]);
        assert!(has(&screen(&mut s, &board_now(&db), now()), "New task in doing"));
        // while the title is typed, Claude moves the selected task on, and a redraw takes the cursor with it
        board::update_task(&db, "1", &Patch { status: Some("review"), ..Default::default() }, now()).unwrap();
        screen(&mut s, &board_now(&db), now());
        assert_eq!(STATUSES[s.col], "review");
        type_text(&mut s, &db, "Fresh");
        keys(&mut s, &db, &["return"]);
        assert_eq!(board::get_task(&db, 2).unwrap().status, "doing");
    }

    #[test]
    fn undoing_a_due_change_keeps_a_monthly_repeat_on_its_day() {
        let db = board::open_db(":memory:").unwrap();
        board::add_task(&db, &NewTask { title: "Pay rent", status: Some("doing"), recur: Some("monthly"), due: Some("2027-01-31"), ..Default::default() }, now())
            .unwrap();
        let day = |id| crate::time::fmt_local_iso(board::get_task(&db, id).unwrap().due_at.unwrap())[..10].to_string();
        let mut s = State::new(); // doing
        keys(&mut s, &db, &["d", "left"]); // the next copy, #2, in todo
        assert_eq!(day(2), "2027-02-28");
        keys(&mut s, &db, &["t"]);
        type_text(&mut s, &db, "2027-02-10");
        keys(&mut s, &db, &["return"]);
        assert_eq!(day(2), "2027-02-10");
        keys(&mut s, &db, &["u"]);
        assert_eq!(day(2), "2027-02-28");
        keys(&mut s, &db, &["d"]);
        assert_eq!(day(3), "2027-03-31"); // still the 31st, not the 28th
    }

    #[test]
    fn the_same_message_twice_shows_the_toast_again() {
        let db = board::open_db(":memory:").unwrap();
        add_in(&db, "A", "doing");
        let mut s = State::new();
        keys(&mut s, &db, &["-", "-"]);
        assert!(s.msg.contains("already low"), "{}", s.msg);
        s.toast = Instant::now() - Duration::from_secs(10); // the toast has faded
        assert!(!has(&screen(&mut s, &board_now(&db), now()), "already low"));
        keys(&mut s, &db, &["-"]);
        s.toast -= Duration::from_millis(300); // it slides in over 200 ms
        assert!(has(&screen(&mut s, &board_now(&db), now()), "already low"));
        keys(&mut s, &db, &["j"]); // a key that says nothing keeps the message
        assert!(s.msg.contains("already low"), "{}", s.msg);
    }

    #[test]
    fn focus_ends_when_its_timer_is_stopped_or_replaced_elsewhere() {
        let db = board::open_db(":memory:").unwrap();
        add_in(&db, "Focus here", "doing");
        add_in(&db, "Started elsewhere", "doing");
        let mut s = State::new();
        keys(&mut s, &db, &["f"]); // focus on #1
        board::stop_timer(&db, now()).unwrap(); // `huddle stop`
        tick(&mut s, &db, Instant::now(), now());
        assert!(s.focus.is_none() && s.msg.contains("stopped elsewhere"), "{}", s.msg);

        keys(&mut s, &db, &["f"]); // focus on #1 again
        board::start_timer(&db, "2", now()).unwrap(); // Claude starts #2, which stops #1
        let lines = screen(&mut s, &board_now(&db), now());
        assert!(has(&lines, "on #2 Started elsewhere") && !has(&lines, "focus #1"), "the header shows the real timer:\n{}", lines.join("\n"));
        tick(&mut s, &db, Instant::now(), now());
        assert!(s.focus.is_none());
        assert_eq!(board::running_timer(&db).unwrap().map(|r| r.1), Some(2));
    }

    #[test]
    fn only_y_n_esc_or_enter_answer_the_delete_question() {
        let db = board::open_db(":memory:").unwrap();
        add_in(&db, "Keep me", "doing");
        let mut s = State::new();
        keys(&mut s, &db, &["x", "wheeldown", "wheelup", "j", "d"]);
        assert!(has(&screen(&mut s, &board_now(&db), now()), "Delete #1 Keep me?"));
        assert_eq!(board::get_task(&db, 1).unwrap().status, "doing");
        for no in ["n", "escape", "return"] {
            keys(&mut s, &db, &[no]);
            assert!(s.prompt.is_none() && board::get_task(&db, 1).unwrap().deleted_at.is_none(), "{no}");
            keys(&mut s, &db, &["x"]);
        }
        keys(&mut s, &db, &["y"]);
        assert!(s.prompt.is_none() && board::get_task(&db, 1).unwrap().deleted_at.is_some());
    }

    #[test]
    fn a_bad_answer_keeps_the_prompt_and_what_was_typed() {
        let db = board::open_db(":memory:").unwrap();
        add_in(&db, "Ship it", "doing");
        let mut s = State::new();
        keys(&mut s, &db, &["t"]);
        type_text(&mut s, &db, "frobday");
        keys(&mut s, &db, &["return"]);
        assert!(s.err && s.prompt.as_ref().is_some_and(|p| p.value == "frobday"), "{}", s.msg);
        let lines = screen(&mut s, &board_now(&db), now());
        assert!(has(&lines, "❯ frobday"), "{}", lines.join("\n"));
        keys(&mut s, &db, &["ctrl-u"]);
        type_text(&mut s, &db, "2027-03-01");
        keys(&mut s, &db, &["return"]);
        assert!(s.prompt.is_none() && !s.err && board::get_task(&db, 1).unwrap().due_at.is_some());
    }

    #[test]
    fn a_failed_reload_keeps_the_board_and_says_why() {
        let db = board::open_db(":memory:").unwrap();
        add_in(&db, "Still here", "doing");
        let mut s = State::new();
        let mut b = board_now(&db);
        db.execute_batch("DROP TABLE tasks").unwrap();
        reload(&mut s, &db, &mut b, now());
        reload(&mut s, &db, &mut b, now()); // the next refresh fails too: logged once
        assert!(s.err && s.msg.contains("couldn't read the board") && s.errors.len() == 1, "{}", s.msg);
        s.toast -= Duration::from_millis(300); // it slides in over 200 ms
        let lines = screen(&mut s, &b, now());
        assert!(has(&lines, "Still here") && has(&lines, "couldn't read"), "{}", lines.join("\n"));
    }

    #[test]
    fn a_failed_stand_up_keeps_the_error_log_to_twenty() {
        let db = board::open_db(":memory:").unwrap();
        let gone = std::env::temp_dir().join(format!("huddle-no-repo-cap-{}", std::process::id()));
        board::add_project(&db, "gone", &gone.to_string_lossy(), false).unwrap();
        let mut s = State::new();
        s.errors = (0..ERRORS as i64).map(|i| (i, format!("old {i}"))).collect();
        keys(&mut s, &db, &["s"]);
        db.execute_batch("DROP TABLE tasks").unwrap();
        let t = Instant::now();
        while s.standup_wait.is_some() && t.elapsed() < Duration::from_secs(20) {
            std::thread::sleep(Duration::from_millis(10));
            tick(&mut s, &db, Instant::now(), now());
        }
        assert!(s.err && s.standup.is_none(), "{}", s.msg);
        assert_eq!(s.errors.len(), ERRORS);
        assert_eq!(s.errors[0].1, "old 1");
    }

    #[test]
    fn a_task_waiting_on_another_says_so_on_its_strip_and_page() {
        let db = board::open_db(":memory:").unwrap();
        add_in(&db, "Build the API", "todo");
        board::add_task(&db, &NewTask { title: "Build the UI", status: Some("doing"), blocked_by: Some("1"), ..Default::default() }, now()).unwrap();
        let mut s = State::new(); // the board opens on doing
        let lines = screen(&mut s, &board_now(&db), now());
        assert!(has(&lines, "⧗ waiting on #1"), "{}", lines.join("\n"));
        keys(&mut s, &db, &["return"]);
        let lines = screen(&mut s, &board_now(&db), now());
        assert!(s.task_page.is_some() && has(&lines, "Build the UI") && has(&lines, "⧗ waiting on #1   "), "{}", lines.join("\n"));
    }

    #[test]
    fn number_keys_check_criteria_on_the_task_page() {
        let db = board::open_db(":memory:").unwrap();
        board::add_task(&db, &NewTask { title: "Ship", status: Some("doing"), criteria: Some("Tested\nDocs"), ..Default::default() }, now()).unwrap();
        let mut s = State::new();
        screen(&mut s, &board_now(&db), now()); // the board picks its first task when drawn
        keys(&mut s, &db, &["return", "2"]);
        assert_eq!(board::get_task(&db, 1).unwrap().met(), 1);
        let lines = screen(&mut s, &board_now(&db), now());
        assert!(has(&lines, "Acceptance criteria 1/2") && has(&lines, "✔ 2. Docs") && has(&lines, "1-9 check"), "{}", lines.join("\n"));
        keys(&mut s, &db, &["2", "9"]); // unchecks; 9 is no criterion
        assert_eq!(board::get_task(&db, 1).unwrap().met(), 0);
        keys(&mut s, &db, &["escape", "d"]); // done is refused, and says why
        assert_eq!(board::get_task(&db, 1).unwrap().status, "doing");
        assert!(s.msg.contains("can't be done yet"), "{}", s.msg);
    }

    #[test]
    fn the_inbox_column_shows_when_it_has_tasks_or_is_picked() {
        let db = board::open_db(":memory:").unwrap();
        let mut s = State::new();
        screen(&mut s, &board_now(&db), now());
        keys(&mut s, &db, &["left", "left", "left"]); // doing → todo → backlog → inbox
        assert_eq!(STATUSES[s.col], "inbox");
        let lines = screen(&mut s, &board_now(&db), now());
        assert!(has(&lines, "inbox 0"), "{}", lines.join("\n"));
        keys(&mut s, &db, &["a"]);
        for k in typed("Call the bank") {
            press(&mut s, &k, &db, now());
        }
        keys(&mut s, &db, &["return", "right"]);
        assert_eq!(board::get_task(&db, 1).unwrap().status, "inbox");
        let lines = screen(&mut s, &board_now(&db), now());
        assert!(has(&lines, "inbox 1") && has(&lines, "#1 Call the"), "{}", lines.join("\n"));
    }

    #[test]
    fn the_list_keeps_a_readable_title_on_narrow_screens() {
        let db = board::open_db(":memory:").unwrap();
        board::add_project(&db, "web", "/tmp/web", false).unwrap();
        let due = crate::time::fmt_local_iso(now() + 2 * DAY);
        board::add_task(&db, &NewTask { title: "Write the release notes", status: Some("doing"), project: Some("web"), due: Some(&due), ..Default::default() }, now())
            .unwrap();
        let mut s = State::new();
        keys(&mut s, &db, &["tab"]);
        let row = |lines: &[String]| lines.iter().find(|l| l.contains("#1 ")).cloned().unwrap_or_default();
        let when = crate::time::fmt_when(now() + 2 * DAY);
        let lines = sized(&mut s, &board_now(&db), now(), 80, 24);
        assert!(row(&lines).contains("Write the release notes") && row(&lines).contains("web") && row(&lines).contains(&when), "{}", lines.join("\n"));
        let lines = sized(&mut s, &board_now(&db), now(), 60, 20); // the project goes first
        assert!(row(&lines).contains("Write the relea") && !row(&lines).contains("web") && row(&lines).contains(&when), "{}", lines.join("\n"));
        let lines = sized(&mut s, &board_now(&db), now(), 50, 16); // then the due date
        assert!(row(&lines).contains("Write the release notes"), "{}", lines.join("\n"));
    }

    #[test]
    fn the_header_gauge_shrinks_so_the_counts_stay_whole() {
        let db = board::open_db(":memory:").unwrap();
        add_in(&db, "A", "doing");
        let mut s = State::new();
        let lines = sized(&mut s, &board_now(&db), now(), 80, 24);
        assert!(lines[1].contains("0 due today") && lines[1].contains("0 done today") && lines[1].contains("today 0/1"), "{}", lines[1]);
        for (w, h) in [(60, 20), (44, 16)] {
            let lines = sized(&mut s, &board_now(&db), now(), w, h);
            let head = &lines[1];
            assert!(head.contains("1 open") && head.contains("today 0/1"), "{w}: {head}");
            // a count shows whole or not at all
            assert!(!head.contains('✔') || head.contains("done today"), "{w}: {head}");
            assert!(!head.contains("   ● ") || head.contains("overdue"), "{w}: {head}");
        }
    }

    #[test]
    fn the_prompt_cursor_steps_over_accents_and_emoji_whole() {
        let db = board::open_db(":memory:").unwrap();
        let mut s = State::new();
        let value = |s: &State| s.prompt.as_ref().map(|p| p.value.clone()).unwrap_or_default();
        keys(&mut s, &db, &["a", "a", "b", "e", "\u{301}"]); // é typed as e and a combining accent
        assert_eq!(s.prompt.as_ref().map(|p| p.cursor), Some(3));
        keys(&mut s, &db, &["backspace"]); // takes the whole é
        assert_eq!(value(&s), "ab");
        keys(&mut s, &db, &["👍", "🏽", "left", "x"]); // thumbs up and its skin tone are one character
        assert_eq!(value(&s), "abx👍🏽");
        keys(&mut s, &db, &["right", "left"]);
        let lines = screen(&mut s, &board_now(&db), now());
        let line = lines.iter().find(|l| l.contains("❯")).cloned().unwrap_or_default();
        assert!(line.contains("❯ abx👍🏽"), "{line}");
        keys(&mut s, &db, &["delete", "end", "ctrl-w"]);
        assert_eq!(value(&s), "");
    }

    #[test]
    fn the_task_page_hints_name_keys_that_work_there() {
        let db = board::open_db(":memory:").unwrap();
        add_in(&db, "Ship it", "todo");
        let mut s = State::new();
        keys(&mut s, &db, &["left", "return"]);
        let lines = screen(&mut s, &board_now(&db), now());
        assert!(has(&lines, "E writes one") && has(&lines, "f starts a focus") && has(&lines, "e edit · c criteria · f focus"), "{}", lines.join("\n"));
        keys(&mut s, &db, &["E"]);
        type_text(&mut s, &db, "Card first");
        keys(&mut s, &db, &["return"]);
        assert_eq!(board::get_task(&db, 1).unwrap().description, "Card first");
        keys(&mut s, &db, &["f"]);
        assert_eq!(s.focus.as_ref().map(|f| f.id), Some(1));
        let lines = screen(&mut s, &board_now(&db), now());
        assert!(s.task_page.is_some() && has(&lines, "Card first") && has(&lines, "timer running"), "{}", lines.join("\n"));
        keys(&mut s, &db, &["f"]); // and stops it
        assert!(s.focus.is_none() && board::running_timer(&db).unwrap().is_none());
    }

    #[test]
    fn help_says_how_long_focus_lasts() {
        let db = board::open_db(":memory:").unwrap();
        let mut s = State::new();
        s.focus_length = Duration::from_secs(50 * 60); // focus_minutes = 50
        keys(&mut s, &db, &["?"]);
        let lines = screen(&mut s, &board_now(&db), now());
        assert!(has(&lines, "focus: 50 minutes on it") && !has(&lines, "25 minutes"), "{}", lines.join("\n"));
    }
}
