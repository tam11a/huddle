// Settings from one small TOML file, read the same way by every entry point: the CLI, the MCP server, the hooks and
// the terminal board. Only flat `key = value` lines are needed, so a few dozen lines of parser replace a TOML crate.
use crate::board::{Error, Result, err};
use serde_json::{Value, json};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::RwLock;

pub const KEYS: [&str; 18] = [
    "db",
    "workdays",
    "end_of_day",
    "focus_minutes",
    "timer_cap_hours",
    "theme",
    "background",
    "colors",
    "intro",
    "definition_of_done",
    "mcp_tools",
    "github",
    "update_check",
    "standup_sections",
    "standup_style",
    "standup_include",
    "standup_empty",
    "standup_intro",
];
/// The parts of a stand-up, and the headings they have unless the user gives them others.
pub const PARTS: [(&str, &str); 3] = [("yesterday", "Yesterday"), ("today", "Today"), ("blockers", "Blockers")];
pub const STYLES: [&str; 4] = ["markdown", "slack", "teams", "plain"];
pub const INCLUDE: [&str; 5] = ["ids", "projects", "time", "commits", "pull_requests"];
pub const MCP_TOOLS: [&str; 2] = ["all", "lean"];
pub const DAYS: [&str; 7] = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];
pub const THEMES: [&str; 3] = ["dark", "light", "mono"];
/// The theme's own background, or whatever the terminal already shows.
pub const BACKGROUNDS: [&str; 2] = ["theme", "terminal"];
pub const COLORS: [&str; 4] = ["auto", "truecolor", "256", "16"];
/// The settings only the terminal board reads. A mistake in one of them doesn't stop the CLI, the MCP server or the
/// hooks: it is a warning on stderr there, and only the board refuses to open until it is fixed.
pub const TUI_KEYS: [&str; 5] = ["focus_minutes", "theme", "background", "colors", "intro"];

#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    /// The config file, whether or not it exists, and what chose it: "HUDDLE_CONFIG" or "default".
    pub file: PathBuf,
    pub file_from: &'static str,
    pub file_exists: bool,
    /// The board file named in the config file, `~` expanded; SCRUM_DB still wins over it.
    pub db: Option<String>,
    /// Monday first.
    pub workdays: [bool; 7],
    pub end_of_day: (u32, u32),
    pub focus_minutes: u64,
    /// the longest one stretch of a timer counts; a timer left running longer stops counting there
    pub timer_cap_hours: i64,
    pub theme: &'static str,
    pub background: &'static str,
    pub colors: &'static str,
    pub intro: bool,
    /// lets huddle run `gh` (the only network call it makes) to read pull requests; off unless set
    pub github: bool,
    /// ask GitHub once a day whether a newer huddle is out; on unless set false
    pub update_check: bool,
    /// Acceptance criteria every new task gets, so none is done until they are met.
    pub definition_of_done: Vec<String>,
    /// "all" tools over MCP, or the "lean" set for daily work.
    pub mcp_tools: &'static str,
    /// The stand-up's parts in order, each with its heading; one left out isn't shown.
    pub standup_sections: Vec<(&'static str, String)>,
    pub standup_style: &'static str,
    /// What a stand-up's lines carry; commits and pull requests left out are summed up in one line.
    pub standup_include: Vec<&'static str>,
    /// What an empty part says.
    pub standup_empty: String,
    /// A first line above the parts, if any.
    pub standup_intro: String,
    /// The keys the file set, for `huddle config`.
    pub set: Vec<&'static str>,
    /// Mistakes in settings only the terminal board reads (TUI_KEYS), as "line N: …"; those settings keep their defaults.
    pub warnings: Vec<String>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            file: PathBuf::new(),
            file_from: "default",
            file_exists: false,
            db: None,
            workdays: [true, true, true, true, true, false, false],
            end_of_day: (18, 0),
            focus_minutes: 25,
            timer_cap_hours: 8,
            theme: "dark",
            background: "theme",
            colors: "auto",
            intro: true,
            github: false,
            update_check: true,
            definition_of_done: vec![],
            mcp_tools: "all",
            standup_sections: PARTS.map(|(p, h)| (p, h.to_string())).to_vec(),
            standup_style: "markdown",
            standup_include: vec!["commits", "pull_requests"],
            standup_empty: "None".into(),
            standup_intro: String::new(),
            set: vec![],
            warnings: vec![],
        }
    }
}

/// The settings in force. A reload (after the settings screen saves one) leaks the old copy, a few hundred bytes a
/// change, so everyone can keep holding a plain `&'static Config`.
static CURRENT: RwLock<Option<&'static Config>> = RwLock::new(None);

fn keep(c: Config) -> &'static Config {
    let c: &'static Config = Box::leak(Box::new(c));
    *CURRENT.write().unwrap_or_else(|e| e.into_inner()) = Some(c);
    c
}

/// Reads the config once, for the whole process; a bad file is an error that names the file and line.
pub fn init() -> Result<&'static Config> {
    if let Some(c) = *CURRENT.read().unwrap_or_else(|e| e.into_inner()) {
        return Ok(c);
    }
    Ok(keep(load(|k| std::env::var_os(k), cfg!(windows))?))
}

/// The settings in force. Unit tests get the defaults, whatever is on the machine, and what they `set` themselves.
pub fn get() -> &'static Config {
    #[cfg(test)]
    if let Some(c) = TEST.with_borrow(|t| t.as_ref().map(|(_, c)| *c)) {
        return c;
    }
    if let Some(c) = *CURRENT.read().unwrap_or_else(|e| e.into_inner()) {
        return c;
    }
    keep(if cfg!(test) { Config::default() } else { load(|k| std::env::var_os(k), cfg!(windows)).unwrap_or_default() })
}

/// The kind of value a setting takes, which decides its editor on the settings screen and how a typed value is written.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Switch,
    Choice(&'static [&'static str]),
    /// a whole number: a small step, a big one, and its unit
    Number {
        min: i64,
        max: i64,
        step: i64,
        big: i64,
        unit: &'static str,
    },
    /// "HH:MM"
    Time,
    /// any of a fixed few, kept in this order
    Many(&'static [&'static str]),
    /// lines of the user's own, in their order
    List,
    /// the stand-up's parts: which show, in what order, under what heading
    Sections,
    /// one line of text, which may be empty
    Text,
    Path,
}

/// A setting as people see it: the settings screen's rows, in this order, under their groups.
pub struct Spec {
    pub key: &'static str,
    pub group: &'static str,
    pub name: &'static str,
    pub about: &'static str,
    pub kind: Kind,
}

const fn spec(key: &'static str, group: &'static str, name: &'static str, kind: Kind, about: &'static str) -> Spec {
    Spec { key, group, name, about, kind }
}

pub const SPECS: [Spec; KEYS.len()] = [
    spec("github", "GitHub and updates", "Pull requests", Kind::Switch, "Read your pull requests with the gh CLI, to move tasks and list them in stand-ups."),
    spec("update_check", "GitHub and updates", "Check for updates", Kind::Switch, "Ask GitHub once a day whether a newer huddle is out. It sends nothing about you."),
    spec("standup_sections", "Stand-up", "Sections", Kind::Sections, "The parts of your stand-up: which ones, in what order, under what headings."),
    spec("standup_style", "Stand-up", "Written for", Kind::Choice(&STYLES), "How bold headings and bullets are written, so they paste well where you post it."),
    spec(
        "standup_include",
        "Stand-up",
        "Show",
        Kind::Many(&INCLUDE),
        "What the lines carry. Commits and pull requests that are off are summed up in one line instead of listed.",
    ),
    spec("standup_empty", "Stand-up", "Empty section says", Kind::Text, "What a section with nothing in it says."),
    spec("standup_intro", "Stand-up", "First line", Kind::Text, "A line above the sections, such as a greeting. Empty for none."),
    spec("theme", "Look", "Theme", Kind::Choice(&THEMES), "The board's colours: dark, light, or no colour at all."),
    spec("background", "Look", "Background", Kind::Choice(&BACKGROUNDS), "Paint the theme's own background, or keep the one your terminal shows."),
    spec("colors", "Look", "Colour depth", Kind::Choice(&COLORS), "How many colours to use. Auto asks the terminal."),
    spec("intro", "Look", "Greeting", Kind::Switch, "The short hello when the board opens."),
    spec("focus_minutes", "Time", "Focus length", Kind::Number { min: 1, max: 600, step: 5, big: 15, unit: "min" }, "How long a focus session lasts (f on a task)."),
    spec(
        "timer_cap_hours",
        "Time",
        "Longest timer",
        Kind::Number { min: 1, max: 24, step: 1, big: 4, unit: "h" },
        "A timer left running, overnight say, counts for at most this long.",
    ),
    spec("end_of_day", "Time", "End of the workday", Kind::Time, "The time a due date with no time means: fri is Friday at this time."),
    spec("workdays", "Time", "Work week", Kind::Many(&DAYS), "The days you work. Streaks skip the others, and weekday repeats land only on these."),
    spec("definition_of_done", "Board", "Definition of Done", Kind::List, "Criteria every new task gets. A task can't be done until each is checked."),
    spec("mcp_tools", "Board", "Tools for Claude", Kind::Choice(&MCP_TOOLS), "All the tools, or a lean set for daily work that leaves Claude more room."),
    spec("db", "Board", "Board file", Kind::Path, "Where the board is kept: an absolute path, or one starting with ~/."),
];

/// The kind of `key`; `set` refuses an unknown key itself, so here it is taken for text.
fn kind(key: &str) -> Kind {
    SPECS.iter().find(|s| s.key == key).map_or(Kind::Path, |s| s.kind)
}

/// Strings as a TOML list.
pub fn toml_list<'a>(items: impl IntoIterator<Item = &'a str>) -> String {
    format!("[{}]", items.into_iter().map(quote).collect::<Vec<_>>().join(", "))
}

fn quote(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// What someone typed, written as TOML for `key`: "true", "25", "mon, tue" (a list; definition_of_done splits on
/// ";", since a criterion may hold a comma), or any text, quoted. The file's own parser then checks the value.
pub fn toml_value(key: &str, typed: &str) -> String {
    let t = typed.trim();
    let split = |sep: &[char]| toml_list(t.split(sep).map(str::trim).filter(|x| !x.is_empty()));
    match kind(key) {
        Kind::Switch | Kind::Number { .. } => t.to_lowercase(),
        Kind::List => split(&[';', '\n']),
        Kind::Sections => split(&[';', ',', '\n']),
        Kind::Many(_) => split(&[',', ' ']),
        Kind::Choice(_) | Kind::Time | Kind::Text | Kind::Path => quote(t),
    }
}

/// Whether a line of the file sets `key`.
fn sets(line: &str, key: &str) -> bool {
    line.trim_start_matches('\u{feff}').trim_start().strip_prefix(key).is_some_and(|r| r.trim_start().starts_with('='))
}

/// `text` with `key` set to `value` (written as TOML: `true`, `25`, `"dark"`, `["mon", "tue"]`): its own line is
/// replaced, comments and the rest kept; a key the file doesn't set yet goes at the end.
pub fn set_in_text(text: &str, key: &str, value: &str) -> String {
    let line = format!("{key} = {value}");
    let mut found = false;
    let mut out: Vec<String> = text
        .lines()
        .map(|l| {
            if sets(l, key) {
                found = true;
                line.clone()
            } else {
                l.to_string()
            }
        })
        .collect();
    if !found {
        out.push(line);
    }
    out.join("\n") + "\n"
}

/// Sets one setting in the config file (making the file from the template if there's none yet), but only after
/// the whole new file reads without a mistake; then this process uses it. Other processes, like the MCP server,
/// read it when they next start.
pub fn set(key: &str, value: &str) -> Result<&'static Config> {
    if !KEYS.contains(&key) {
        return err(format!("{key} isn't a setting; they are {}", KEYS.join(", ")));
    }
    change(|text| set_in_text(text, key, value))
}

/// Puts a setting back to its default by taking its line out of the file.
pub fn reset(key: &str) -> Result<&'static Config> {
    change(|text| text.lines().filter(|l| !sets(l, key)).map(|l| format!("{l}\n")).collect())
}

/// Unit tests change settings in memory, each test (they run on a thread each) its own.
#[cfg(test)]
fn change(edit: impl FnOnce(&str) -> String) -> Result<&'static Config> {
    let new = edit(&TEST.with_borrow(|t| t.as_ref().map_or(String::new(), |(text, _)| text.clone())));
    let c = parse(&new, None)?;
    if let Some(w) = c.warnings.first() {
        return Err(Error::invalid(w.clone()));
    }
    let c: &'static Config = Box::leak(Box::new(c));
    TEST.set(Some((new, c)));
    Ok(c)
}

#[cfg(test)]
thread_local! {
    static TEST: std::cell::RefCell<Option<(String, &'static Config)>> = const { std::cell::RefCell::new(None) };
}

#[cfg(not(test))]
fn change(edit: impl FnOnce(&str) -> String) -> Result<&'static Config> {
    let file = get().file.clone();
    let text = match std::fs::read_to_string(&file) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => TEMPLATE.to_string(),
        // a file that is there but can't be read isn't replaced by the template
        Err(e) => return err(format!("can't read the config file {}: {e}", file.display())),
    };
    let new = edit(&text);
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));
    let checked = parse(&new, home.as_deref().map(Path::new))?;
    if let Some(w) = checked.warnings.first() {
        return Err(Error::invalid(w.clone()));
    }
    if let Some(dir) = file.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    // written beside it, then renamed over it, so a crash halfway never leaves half a config file
    let tmp = file.with_extension("toml.tmp");
    std::fs::write(&tmp, new)?;
    std::fs::rename(&tmp, &file)?;
    Ok(keep(load(|k| std::env::var_os(k), cfg!(windows))?))
}

/// Where the config file is: `$HUDDLE_CONFIG`; else `$XDG_CONFIG_HOME/huddle/config.toml` (when absolute); else on
/// Windows `%APPDATA%\huddle\config.toml`; else `$HOME/.config/huddle/config.toml` (`%USERPROFILE%` when HOME is unset).
pub fn path_from(var: impl Fn(&str) -> Option<OsString>, windows: bool) -> Result<(PathBuf, &'static str)> {
    let var = |k: &str| var(k).filter(|v| !v.is_empty());
    if let Some(f) = var("HUDDLE_CONFIG") {
        return Ok((PathBuf::from(f), "HUDDLE_CONFIG"));
    }
    let dir = match var("XDG_CONFIG_HOME").map(PathBuf::from).filter(|p| p.is_absolute()) {
        Some(d) => d,
        None => match (windows, var("APPDATA").map(PathBuf::from).filter(|p| p.is_absolute())) {
            (true, Some(d)) => d,
            _ => match var("HOME").or_else(|| var("USERPROFILE")) {
                Some(home) => PathBuf::from(home).join(".config"),
                None => return err("can't find the config file: set HOME (or USERPROFILE on Windows), or HUDDLE_CONFIG to the file"),
            },
        },
    };
    Ok((dir.join("huddle").join("config.toml"), "default"))
}

pub fn load(var: impl Fn(&str) -> Option<OsString>, windows: bool) -> Result<Config> {
    let (file, file_from) = path_from(&var, windows)?;
    let text = match std::fs::read_to_string(&file) {
        Ok(t) => Some(t),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return err(format!("can't read the config file {}: {e}", file.display())),
    };
    let home = var("HOME").or_else(|| var("USERPROFILE")).filter(|v| !v.is_empty());
    let mut c = match &text {
        Some(t) => parse(t, home.as_deref().map(Path::new)).map_err(|e| Error::invalid(format!("config file {}: {}", file.display(), e.0)))?,
        None => Config::default(),
    };
    c.warnings = c.warnings.iter().map(|w| format!("config file {}: {w}", file.display())).collect();
    (c.file, c.file_from, c.file_exists) = (file, file_from, text.is_some());
    Ok(c)
}

#[derive(Debug, PartialEq)]
enum Toml {
    Str(String),
    Int(i64),
    Bool(bool),
    List(Vec<String>),
    /// An unquoted word that isn't a number or true/false; each key says how to write it.
    Bare(String),
}

impl Toml {
    fn kind(&self) -> &'static str {
        match self {
            Toml::Str(_) => "a string",
            Toml::Int(_) => "a number",
            Toml::Bool(_) => "true or false",
            Toml::List(_) => "a list",
            Toml::Bare(_) => "an unquoted word",
        }
    }
}

/// The settings in a config file's text. Unknown keys, tables and repeated keys are errors, so a typo can't be
/// silently ignored.
pub fn parse(text: &str, home: Option<&Path>) -> Result<Config> {
    let mut c = Config::default();
    for (n, raw) in text.lines().enumerate() {
        let at = |m: String| Error::invalid(format!("line {}: {m}", n + 1));
        let line = raw.trim().trim_start_matches('\u{feff}');
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') {
            return Err(at("tables aren't used; write each setting as key = value at the top level".into()));
        }
        let Some((key, value)) = line.split_once('=') else { return Err(at(format!("expected key = value, got \"{line}\""))) };
        let key = key.trim().trim_matches('"');
        let Some(&key) = KEYS.iter().find(|k| **k == key) else { return Err(at(format!("unknown setting \"{key}\" (known: {})", KEYS.join(", ")))) };
        // a mistake in a setting only the terminal board reads is a warning for everything else (TUI_KEYS)
        let mut apply = || -> Result<()> {
            if c.set.contains(&key) {
                return Err(at(format!("\"{key}\" is set twice")));
            }
            let v = value_of(value.trim()).map_err(at)?;
            let want = |what: &str| at(format!("{key} must be {what}, not {}", v.kind()));
            match (key, &v) {
                ("db" | "end_of_day" | "theme" | "background" | "colors" | "mcp_tools" | "standup_style" | "standup_empty" | "standup_intro", Toml::Bare(w)) => {
                    return Err(at(format!("{key} must be a quoted string: {key} = \"{w}\"")));
                }
                ("intro" | "github" | "update_check", Toml::Bare(w)) if w.eq_ignore_ascii_case("true") || w.eq_ignore_ascii_case("false") => {
                    return Err(at(format!("{key} must be true or false in lower case: {key} = {}", w.to_lowercase())));
                }
                ("intro" | "github" | "update_check", Toml::Bare(w)) => return Err(at(format!("{key} must be true or false, not {w}"))),
                ("timer_cap_hours", Toml::Bare(w)) => return Err(at(format!("timer_cap_hours must be a whole number from 1 to 24, not {w}"))),
                ("focus_minutes", Toml::Bare(w)) => return Err(at(format!("focus_minutes must be a whole number from 1 to 600, not {w}"))),
                ("workdays", Toml::Bare(w)) => return Err(at(format!("workdays must be a list like [\"mon\", \"tue\"], not {w}"))),
                ("definition_of_done", Toml::List(items)) => {
                    c.definition_of_done = items.iter().map(|i| i.trim().to_string()).filter(|i| !i.is_empty()).collect();
                    if items.iter().any(|i| i.contains('\n')) {
                        return Err(at("each item of definition_of_done is one line".into()));
                    }
                }
                ("definition_of_done", _) => return Err(want("a list like [\"Tests pass\", \"Docs updated\"]")),
                ("db", Toml::Str(s)) => c.db = Some(board_path(s, home, cfg!(windows), "db").map_err(at)?),
                ("workdays", Toml::List(days)) => c.workdays = workdays(days).map_err(at)?,
                ("end_of_day", Toml::Str(s)) => c.end_of_day = hh_mm(s).ok_or_else(|| at(format!("end_of_day must be a time like \"18:00\", not \"{s}\"")))?,
                ("focus_minutes", Toml::Int(m)) if (1..=600).contains(m) => c.focus_minutes = *m as u64,
                ("timer_cap_hours", Toml::Int(h)) if (1..=24).contains(h) => c.timer_cap_hours = *h,
                ("timer_cap_hours", Toml::Int(h)) => return Err(at(format!("timer_cap_hours must be a whole number from 1 to 24, not {h}"))),
                ("focus_minutes", Toml::Int(m)) => return Err(at(format!("focus_minutes must be a whole number from 1 to 600, not {m}"))),
                ("theme", Toml::Str(s)) => c.theme = one_of(s, &THEMES, key).map_err(at)?,
                ("background", Toml::Str(s)) => c.background = one_of(s, &BACKGROUNDS, key).map_err(at)?,
                ("colors", Toml::Str(s)) => c.colors = one_of(s, &COLORS, key).map_err(at)?,
                ("mcp_tools", Toml::Str(s)) => c.mcp_tools = one_of(s, &MCP_TOOLS, key).map_err(at)?,
                ("standup_sections", Toml::List(items)) => c.standup_sections = sections(items).map_err(at)?,
                ("standup_sections", _) => return Err(want("a list like [\"yesterday: Done\", \"today: Doing\", \"blockers\"]")),
                ("standup_style", Toml::Str(s)) => c.standup_style = one_of(s, &STYLES, key).map_err(at)?,
                ("standup_include", Toml::List(items)) => {
                    let on = items.iter().map(|i| one_of(i, &INCLUDE, key)).collect::<std::result::Result<Vec<_>, _>>().map_err(at)?;
                    c.standup_include = INCLUDE.into_iter().filter(|i| on.contains(i)).collect();
                }
                ("standup_include", _) => return Err(want("a list like [\"ids\", \"commits\"]")),
                ("standup_empty" | "standup_intro", Toml::Str(s)) if s.contains('\n') => return Err(at(format!("{key} is one line"))),
                ("standup_empty", Toml::Str(s)) => c.standup_empty = s.trim().into(),
                ("standup_intro", Toml::Str(s)) => c.standup_intro = s.trim().into(),
                ("intro", Toml::Bool(b)) => c.intro = *b,
                ("github", Toml::Bool(b)) => c.github = *b,
                ("update_check", Toml::Bool(b)) => c.update_check = *b,
                ("db" | "end_of_day" | "theme" | "background" | "colors" | "mcp_tools" | "standup_style" | "standup_empty" | "standup_intro", _) => {
                    return Err(want("a quoted string"));
                }
                ("workdays", _) => return Err(want("a list like [\"mon\", \"tue\"]")),
                ("focus_minutes" | "timer_cap_hours", _) => return Err(want("a whole number")),
                _ => return Err(want("true or false")),
            }
            Ok(())
        };
        match apply() {
            Ok(()) => c.set.push(key),
            Err(e) if TUI_KEYS.contains(&key) => c.warnings.push(e.0),
            Err(e) => return Err(e),
        }
    }
    Ok(c)
}

/// One value: "text" or 'text', a whole number, true/false, or a one-line list of strings; then only a comment.
fn value_of(s: &str) -> std::result::Result<Toml, String> {
    let (v, rest) = if s.starts_with('"') || s.starts_with('\'') {
        let (t, rest) = string(s)?;
        (Toml::Str(t), rest)
    } else if let Some(mut rest) = s.strip_prefix('[') {
        let mut items = vec![];
        loop {
            rest = rest.trim_start();
            if let Some(r) = rest.strip_prefix(']') {
                break (Toml::List(items), r);
            }
            let (t, r) = string(rest).map_err(|_| "a list holds quoted strings and ends with ] on the same line".to_string())?;
            items.push(t);
            rest = r.trim_start();
            rest = rest.strip_prefix(',').unwrap_or(rest);
        }
    } else {
        let end = s.find('#').unwrap_or(s.len());
        let word = s[..end].trim();
        let v = match word {
            "true" => Toml::Bool(true),
            "false" => Toml::Bool(false),
            _ => word.replace('_', "").parse().map_or_else(|_| Toml::Bare(word.into()), Toml::Int),
        };
        (v, &s[end..])
    };
    let rest = rest.trim();
    if !rest.is_empty() && !rest.starts_with('#') {
        return Err(format!("unexpected \"{rest}\" after the value"));
    }
    Ok(v)
}

/// A quoted string at the start of `s` and what follows it. Double quotes take \" \\ \n \t escapes; single quotes are literal.
fn string(s: &str) -> std::result::Result<(String, &str), String> {
    let q = s.chars().next().filter(|c| *c == '"' || *c == '\'').ok_or("expected a quoted string")?;
    let mut out = String::new();
    let mut chars = s[1..].char_indices();
    while let Some((i, ch)) = chars.next() {
        match ch {
            _ if ch == q => return Ok((out, &s[1 + i + 1..])),
            '\\' if q == '"' => match chars.next().map(|(_, e)| e) {
                Some('"') => out.push('"'),
                Some('\\') => out.push('\\'),
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                e => return Err(format!("unknown escape \\{} (write a Windows path in single quotes: 'C:\\boards\\scrum.db')", e.map(String::from).unwrap_or_default())),
            },
            _ => out.push(ch),
        }
    }
    Err("a string is missing its closing quote".into())
}

/// A board file as the config's `db` or SCRUM_DB names it: absolute, or starting with `~/`. A relative path would mean a
/// different board in every folder. On Windows an absolute path has a drive letter (`C:\boards\scrum.db`) or is a
/// network path (`\\server\share\scrum.db`); a Git Bash path like `/c/boards/scrum.db` is read as `C:\boards\scrum.db`, and
/// any other path starting with `/` or `\` is refused, since Windows would put it on whichever drive is current.
pub fn board_path(s: &str, home: Option<&Path>, windows: bool, what: &str) -> std::result::Result<String, String> {
    let p: String = match s.strip_prefix("~/").or_else(|| s.strip_prefix("~\\")) {
        Some(rest) => home.ok_or(format!("{what} starts with ~ but HOME isn't set"))?.join(rest).to_string_lossy().into(),
        None => s.into(),
    };
    let relative = || format!("{what} must be an absolute path or start with ~/ (\"{s}\" would mean a different board in every folder)");
    let sep = |b: u8| b == b'/' || b == b'\\';
    let b = p.as_bytes();
    if !windows {
        return if p.starts_with('/') { Ok(p) } else { Err(relative()) };
    }
    let drive = b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && sep(b[2]);
    let network = b.len() >= 2 && sep(b[0]) && sep(b[1]);
    if drive || network {
        return Ok(p);
    }
    if b.len() >= 2 && sep(b[0]) && b[1].is_ascii_alphabetic() && (b.len() == 2 || sep(b[2])) {
        let rest = p[2..].replace('/', "\\");
        return Ok(format!("{}:{}", (b[1] as char).to_ascii_uppercase(), if rest.is_empty() { "\\" } else { &rest }));
    }
    if b.first().is_some_and(|c| sep(*c)) {
        return Err(format!(
            "on Windows {what} needs a drive letter (C:\\boards\\scrum.db), a network path (\\\\server\\share\\scrum.db) or a Git Bash path (/c/boards/scrum.db); \"{s}\" would be on whichever drive is current"
        ));
    }
    Err(relative())
}

fn workdays(days: &[String]) -> std::result::Result<[bool; 7], String> {
    const FULL: [&str; 7] = ["monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday"];
    let mut w = [false; 7];
    for d in days {
        let l = d.trim().to_lowercase();
        // three or more letters of the day's name ("mon", "tues", "thursday"), so "month" isn't Monday
        let i = FULL.iter().position(|f| l.len() >= 3 && f.starts_with(&l)).ok_or_else(|| format!("\"{d}\" isn't a day; use mon, tue, wed, thu, fri, sat, sun"))?;
        w[i] = true;
    }
    if !w.contains(&true) {
        return Err("workdays needs at least one day".into());
    }
    Ok(w)
}

/// The stand-up's parts as the file writes them: a part's name, or its name and the user's own heading for it
/// ("yesterday: Done").
fn sections(items: &[String]) -> std::result::Result<Vec<(&'static str, String)>, String> {
    let mut out: Vec<(&'static str, String)> = vec![];
    for i in items {
        let (part, heading) = i.split_once(':').map_or((i.trim(), ""), |(p, h)| (p.trim(), h.trim()));
        let Some((name, usual)) = PARTS.iter().find(|(p, _)| p.eq_ignore_ascii_case(part)) else {
            return Err(format!("\"{i}\" isn't a stand-up section; write yesterday, today or blockers, with your own heading after a colon: \"yesterday: Done\""));
        };
        if heading.contains('\n') {
            return Err("a stand-up heading is one line".into());
        }
        if out.iter().any(|(p, _)| p == name) {
            return Err(format!("standup_sections has {name} twice"));
        }
        out.push((name, if heading.is_empty() { usual.to_string() } else { heading.into() }));
    }
    if out.is_empty() { Err("standup_sections needs at least one section".into()) } else { Ok(out) }
}

/// "18:00" or "9:30" → (hour, minute).
pub fn hh_mm(s: &str) -> Option<(u32, u32)> {
    let (h, m) = s.trim().split_once(':')?;
    if h.is_empty() || h.len() > 2 || m.len() != 2 || !h.bytes().chain(m.bytes()).all(|b| b.is_ascii_digit()) {
        return None;
    }
    let (h, m) = (h.parse().ok()?, m.parse().ok()?);
    (h <= 23 && m <= 59).then_some((h, m))
}

fn one_of(s: &str, allowed: &[&'static str], key: &str) -> std::result::Result<&'static str, String> {
    allowed.iter().find(|a| a.eq_ignore_ascii_case(s.trim())).copied().ok_or_else(|| format!("{key} must be one of {}, not \"{s}\"", allowed.join(", ")))
}

impl Config {
    pub fn workday_names(&self) -> Vec<&'static str> {
        DAYS.iter().zip(self.workdays).filter(|(_, on)| *on).map(|(d, _)| *d).collect()
    }

    /// Why the terminal board won't open: the mistakes in its own settings, if any.
    pub fn tui_error(&self) -> Option<String> {
        (!self.warnings.is_empty()).then(|| self.warnings.join("\n"))
    }

    /// What the CLI, the MCP server and the hooks print on stderr for each such mistake; they go on regardless.
    pub fn warning_lines(&self) -> Vec<String> {
        self.warnings.iter().map(|w| format!("huddle: warning: {w}; only the terminal board reads it, and it won't open until this is fixed")).collect()
    }

    fn from(&self, key: &str) -> &'static str {
        if self.set.contains(&key) { "config" } else { "default" }
    }

    /// The settings in force and where each came from, for `huddle config`. `db` is the board file actually used.
    pub fn view(&self, db: Result<(String, &'static str)>) -> Value {
        let item = |v: Value, from: &str| json!({ "value": v, "from": from });
        let db = match db {
            Ok((f, from)) => item(json!(f), from),
            Err(e) => json!({ "value": null, "from": "error", "error": e.0 }),
        };
        let mut v = json!({
            "file": self.file.to_string_lossy(),
            "file_from": self.file_from,
            "file_exists": self.file_exists,
            "settings": {
                "db": db,
                "workdays": item(json!(self.workday_names()), self.from("workdays")),
                "end_of_day": item(json!(format!("{:02}:{:02}", self.end_of_day.0, self.end_of_day.1)), self.from("end_of_day")),
                "focus_minutes": item(json!(self.focus_minutes), self.from("focus_minutes")),
                "timer_cap_hours": item(json!(self.timer_cap_hours), self.from("timer_cap_hours")),
                "theme": item(json!(self.theme), self.from("theme")),
                "background": item(json!(self.background), self.from("background")),
                "colors": item(json!(self.colors), self.from("colors")),
                "intro": item(json!(self.intro), self.from("intro")),
                "github": item(json!(self.github), self.from("github")),
                "update_check": item(json!(self.update_check), self.from("update_check")),
                "definition_of_done": item(json!(self.definition_of_done), self.from("definition_of_done")),
                "mcp_tools": item(json!(self.mcp_tools), self.from("mcp_tools")),
                "standup_sections": item(self.standup_sections.iter().map(|(p, h)| json!(format!("{p}: {h}"))).collect(), self.from("standup_sections")),
                "standup_style": item(json!(self.standup_style), self.from("standup_style")),
                "standup_include": item(json!(self.standup_include), self.from("standup_include")),
                "standup_empty": item(json!(self.standup_empty), self.from("standup_empty")),
                "standup_intro": item(json!(self.standup_intro), self.from("standup_intro")),
            }
        });
        if !self.warnings.is_empty() {
            v["warnings"] = json!(self.warnings);
        }
        v
    }
}

/// What `huddle config init` writes: every setting, commented out at its default.
pub const TEMPLATE: &str = r#"# huddle settings. Every entry point reads this file: the terminal board, the CLI, the MCP server Claude uses,
# the session hook and the git commit hook. Remove the # in front of a line to change it.
# `huddle config` shows the settings in force and where each came from.

# The board file. SCRUM_DB, if set, still wins. Set it here rather than only in Claude Code's settings, so the
# git hook and the terminal board use the same board as Claude. Absolute, or starting with ~/.
# Windows paths go in single quotes and need a drive letter: db = 'C:\Users\me\boards\scrum.db'
# (a Git Bash path such as "/c/Users/me/boards/scrum.db" is read as C:\Users\me\boards\scrum.db).
# db = "~/.local/share/huddle/scrum.db"

# The days you work: streaks skip the others, and "weekdays" repeats land only on these.
# workdays = ["mon", "tue", "wed", "thu", "fri"]

# The time a date with no time means: "fri" is Friday at this time.
# end_of_day = "18:00"

# How long a focus session on the board lasts (f on a task).
# focus_minutes = 25

# A timer left running (overnight, say) counts for at most this many hours at a stretch, from 1 to 24.
# timer_cap_hours = 8

# The board's colours: "dark" (Catppuccin Mocha on near-black), "light" (Catppuccin Latte) or "mono" (no colour, like NO_COLOR).
# theme = "dark"

# What the board paints behind everything: "theme" (the theme's own near-black, or near-white in the light theme) or
# "terminal" (nothing, so your terminal's own background, transparent ones included, stays).
# background = "theme"

# Colour depth: "auto" (truecolor when COLORTERM says so or in Windows Terminal, else 256), "truecolor", "256" or "16".
# colors = "auto"

# The short greeting when the board opens.
# intro = true

# A Definition of Done: acceptance criteria every new task gets. A task can't be done until each is checked.
# definition_of_done = ["Tests pass", "Docs updated"]

# Your stand-up, written the same way by the board (s), `huddle standup` and Claude. Its sections in order, each with
# your own heading after a colon if you like, e.g. ["blockers: Stuck", "yesterday: Done", "today: Doing"]; leave one
# out to drop it.
# standup_sections = ["yesterday", "today", "blockers"]

# How headings and bullets are written: "markdown", "slack", "teams" or "plain".
# standup_style = "markdown"

# What the lines carry: "ids", "projects", "time" (tracked), "commits" and "pull_requests". Commits and pull requests
# you leave out are summed up in one line instead of listed.
# standup_include = ["commits", "pull_requests"]

# What a section with nothing in it says, and a first line above the sections ("" for none).
# standup_empty = "None"
# standup_intro = ""

# The tools Claude gets over MCP: "all", or "lean" (tasks, next task, notes and facts only; sprints, timers, projects
# and reports stay on the command line). Fewer tools leave Claude more room.
# mcp_tools = "all"

# Pull requests on GitHub, read with the `gh` CLI (installed and signed in). This is the only network call huddle
# makes, so it's off unless you turn it on. When on, `huddle sync` and the session hook read your pull requests:
# opening one that names a task (#12, or a branch like 12-fix-login) sends it to review, merging it finishes it, and
# "refs #12" only links it. Stand-ups then list pull requests opened, merged and reviewed.
# github = false

# Once a day, ask GitHub whether a newer huddle is out, and say so on the board and at session start. It sends
# nothing about you or your board; `huddle upgrade` installs the new version.
# update_check = true
"#;

/// Writes TEMPLATE to the config file unless one is already there; true when it wrote one.
pub fn init_file(file: &Path) -> Result<bool> {
    if file.exists() {
        return Ok(false);
    }
    if let Some(dir) = file.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    // create_new: never overwrite a file that appeared in the meantime
    use std::io::Write;
    match std::fs::OpenOptions::new().write(true).create_new(true).open(file) {
        Ok(mut f) => {
            f.write_all(TEMPLATE.as_bytes())?;
            Ok(true)
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
        Err(e) => Err(e.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env<'a>(vars: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<OsString> + 'a {
        move |k| vars.iter().find(|(n, _)| *n == k).map(|(_, v)| OsString::from(v))
    }

    #[test]
    fn the_file_is_found_in_one_documented_order() {
        let at = |vars: &[(&str, &str)], windows| path_from(env(vars), windows);
        let home = Path::new("/home/me");
        let xdg = if cfg!(windows) { r"C:\xdg" } else { "/xdg" };
        assert_eq!(at(&[("HUDDLE_CONFIG", "/x/h.toml"), ("XDG_CONFIG_HOME", xdg)], false).unwrap(), (PathBuf::from("/x/h.toml"), "HUDDLE_CONFIG"));
        assert_eq!(at(&[("XDG_CONFIG_HOME", xdg), ("HOME", "/home/me")], false).unwrap().0, Path::new(xdg).join("huddle").join("config.toml"));
        // a relative XDG_CONFIG_HOME doesn't count, as the XDG spec says
        assert_eq!(at(&[("XDG_CONFIG_HOME", "rel"), ("HOME", "/home/me")], false).unwrap().0, home.join(".config").join("huddle").join("config.toml"));
        let appdata = if cfg!(windows) { r"C:\Users\me\AppData\Roaming" } else { "/appdata" };
        assert_eq!(at(&[("APPDATA", appdata), ("HOME", "/home/me")], true).unwrap().0, Path::new(appdata).join("huddle").join("config.toml"));
        assert_eq!(at(&[("APPDATA", appdata), ("HOME", "/home/me")], false).unwrap().0, home.join(".config").join("huddle").join("config.toml")); // APPDATA is Windows only
        assert_eq!(at(&[("USERPROFILE", "/home/me")], false).unwrap().0, home.join(".config").join("huddle").join("config.toml"));
        assert!(at(&[], false).unwrap_err().0.contains("HUDDLE_CONFIG"));
    }

    #[test]
    fn a_missing_file_means_the_defaults() {
        let dir = std::env::temp_dir().join(format!("huddle-config-missing-{}", std::process::id()));
        let file = dir.join("nope.toml");
        let c = load(env(&[("HUDDLE_CONFIG", file.to_str().unwrap())]), false).unwrap();
        assert_eq!((c.file_exists, c.file_from, c.focus_minutes, c.theme, c.end_of_day), (false, "HUDDLE_CONFIG", 25, "dark", (18, 0)));
        assert_eq!(c.workday_names(), ["mon", "tue", "wed", "thu", "fri"]);
    }

    const HOME: &str = if cfg!(windows) { r"C:\Users\me" } else { "/home/me" };

    #[test]
    fn every_setting_reads() {
        let c = parse(
            "# mine\n\u{feff}db = \"~/boards/b.db\"  # a comment\nworkdays = [\"sun\", \"Monday\", 'tues',]\nend_of_day = \"17:30\"\nfocus_minutes = 50\ntheme = \"light\"\ncolors = '256'\nintro = false\nbackground = \"terminal\"\n",
            Some(Path::new(HOME)),
        )
        .unwrap();
        assert_eq!(c.db, Some(Path::new(HOME).join("boards/b.db").to_string_lossy().into()));
        assert_eq!(c.workday_names(), ["mon", "tue", "sun"]);
        assert_eq!((c.end_of_day, c.focus_minutes, c.theme, c.colors, c.intro), ((17, 30), 50, "light", "256", false));
        assert_eq!((c.background, c.set.len()), ("terminal", 8));
        assert_eq!(parse(TEMPLATE, None).unwrap(), Config::default()); // the template changes nothing until a line is uncommented
        let literal = if cfg!(windows) { r"D:\b\c\d.db" } else { r"/b/c\d.db" };
        assert_eq!(parse(&format!("db = '{literal}'"), None).unwrap().db.as_deref(), Some(literal)); // single quotes are literal
    }

    #[test]
    fn mistakes_name_the_line_and_the_fix() {
        // a mistake in a terminal-only setting is a warning, the others are errors; both name the line and the fix
        let fails = |text: &str, with: &str| {
            let e = match parse(text, None) {
                Err(e) => e.0,
                Ok(c) => c.warnings.join("\n"),
            };
            assert!(e.contains(with), "{text:?}: {e}");
        };
        fails("\n\nfocus_minuts = 5", "line 3: unknown setting \"focus_minuts\"");
        fails("[board]", "tables aren't used");
        fails("theme = \"blue\"", "theme must be one of dark, light, mono");
        fails("background = \"black\"", "background must be one of theme, terminal");
        fails("theme = dark", "theme must be a quoted string: theme = \"dark\"");
        fails("intro = True", "intro must be true or false in lower case: intro = true");
        fails("focus_minutes = 1.5", "focus_minutes must be a whole number from 1 to 600, not 1.5");
        fails("focus_minutes = 99999999999999999999", "whole number from 1 to 600, not 99999999999999999999");
        fails("focus_minutes = \"25\"", "focus_minutes must be a whole number, not a string");
        fails("focus_minutes = 0", "1 to 600");
        fails("timer_cap_hours = 30", "timer_cap_hours must be a whole number from 1 to 24, not 30");
        assert_eq!(parse("timer_cap_hours = 4", None).unwrap().timer_cap_hours, 4);
        fails("end_of_day = \"6pm\"", "a time like \"18:00\"");
        fails("workdays = [\"mon\", \"funday\"]", "\"funday\" isn't a day");
        fails("workdays = []", "at least one day");
        fails("workdays = [\"month\"]", "isn't a day");
        fails("db = \"boards/b.db\"", "absolute path or start with ~/");
        fails("db = \"~/b.db\"", "HOME isn't set");
        fails("db = \"C:\\boards\"", "single quotes");
        fails("intro = yes", "intro must be true or false, not yes");
        fails("intro = true false", "intro must be true or false, not true false");
        fails("theme = \"dark\" light", "unexpected \"light\" after the value");
        fails("theme = \"dark", "closing quote");
        fails("intro = true\nintro = false", "line 2: \"intro\" is set twice");
        fails("intro", "expected key = value");
    }

    #[test]
    fn a_mistake_in_a_terminal_only_setting_is_a_warning_and_keeps_its_default() {
        for text in ["theme = \"blue\"", "colors = 'x'", "intro = yes", "focus_minutes = 0", "theme = dark", "intro = true\nintro = false"] {
            let c = parse(&format!("end_of_day = \"17:00\"\n{text}"), None).unwrap_or_else(|e| panic!("{text:?}: {}", e.0));
            assert_eq!(c.end_of_day, (17, 0), "{text:?}"); // the rest of the file still counts
            assert_eq!(c.warnings.len(), 1, "{text:?}: {:?}", c.warnings);
            assert!(c.tui_error().unwrap().starts_with("line "), "{text:?}");
        }
        let c = parse("theme = \"blue\"", None).unwrap();
        assert_eq!((c.theme, c.set.len()), ("dark", 0));
        assert!(c.warning_lines()[0].contains("only the terminal board reads it"));
        assert!(c.view(Ok(("/b.db".into(), "default")))["warnings"][0].as_str().unwrap().contains("theme must be one of"));
        // a mistake anywhere else still stops everything
        for text in ["db = \"rel.db\"", "workdays = []", "end_of_day = \"6pm\"", "nope = 1", "[t]"] {
            assert!(parse(text, None).is_err(), "{text:?}");
        }
        assert_eq!(parse("intro = false", None).unwrap().tui_error(), None);
    }

    #[test]
    fn a_definition_of_done_is_a_list_of_one_line_criteria() {
        let c = parse("definition_of_done = [\"Tests pass\", \" \", 'Docs, updated']", None).unwrap();
        assert_eq!(c.definition_of_done, ["Tests pass", "Docs, updated"]); // blank items dropped
        assert_eq!(c.view(Ok(("/b.db".into(), "default")))["settings"]["definition_of_done"]["from"], "config");
        assert!(parse("definition_of_done = \"Tests pass\"", None).unwrap_err().0.contains("a list like"));
        assert!(parse("definition_of_done = [\"a\\nb\"]", None).unwrap_err().0.contains("one line"));
        assert!(Config::default().definition_of_done.is_empty());
        assert_eq!(parse("mcp_tools = \"Lean\"", None).unwrap().mcp_tools, "lean");
        assert!(parse("mcp_tools = \"some\"", None).unwrap_err().0.contains("all, lean"));
    }

    #[test]
    fn board_paths_need_a_drive_on_windows_and_git_bash_paths_are_translated() {
        let win = |s: &str| board_path(s, Some(Path::new(r"C:\Users\me")), true, "db");
        assert_eq!(win(r"C:\boards\b.db").unwrap(), r"C:\boards\b.db");
        assert_eq!(win("d:/boards/b.db").unwrap(), "d:/boards/b.db");
        assert_eq!(win(r"\\server\share\b.db").unwrap(), r"\\server\share\b.db");
        assert_eq!(win("/c/hudtest/x.db").unwrap(), r"C:\hudtest\x.db"); // Git Bash style, not <current drive>:\c\hudtest
        assert_eq!(win("~/b.db").unwrap(), Path::new(r"C:\Users\me").join("b.db").to_string_lossy());
        assert!(win("/hudtest/x.db").unwrap_err().contains("drive letter"));
        assert!(win(r"\boards\b.db").unwrap_err().contains("whichever drive is current"));
        assert!(win("C:boards").unwrap_err().contains("absolute path"));
        assert!(win("boards/b.db").unwrap_err().contains("absolute path"));
        let unix = |s: &str| board_path(s, Some(Path::new("/home/me")), false, "db");
        assert_eq!(unix("/c/hudtest/x.db").unwrap(), "/c/hudtest/x.db"); // only Windows translates
        assert!(unix(r"C:\boards\b.db").is_err());
    }

    #[test]
    fn init_writes_the_template_once_and_never_overwrites() {
        let dir = std::env::temp_dir().join(format!("huddle-config-init-{}", std::process::id()));
        let file = dir.join("sub").join("config.toml");
        let _ = std::fs::remove_dir_all(&dir);
        assert!(init_file(&file).unwrap());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), TEMPLATE);
        std::fs::write(&file, "intro = false\n").unwrap();
        assert!(!init_file(&file).unwrap());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "intro = false\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn every_setting_has_a_row_whose_editor_fits_what_the_file_accepts() {
        for key in KEYS {
            assert_eq!(SPECS.iter().filter(|s| s.key == key).count(), 1, "{key}");
        }
        for s in &SPECS {
            let ok = |v: &str| parse(&format!("{} = {v}", s.key), None).is_ok_and(|c| c.warnings.is_empty());
            match s.kind {
                Kind::Switch => assert!(ok("true") && ok("false")),
                Kind::Choice(all) => assert!(all.iter().all(|c| ok(&toml_value(s.key, c))), "{}", s.key),
                Kind::Number { min, max, .. } => {
                    assert!(ok(&min.to_string()) && ok(&max.to_string()) && !ok(&(min - 1).to_string()) && !ok(&(max + 1).to_string()), "{}", s.key)
                }
                Kind::Time => assert!(ok("\"00:00\"") && ok("\"23:59\"")),
                Kind::Many(all) => assert!(ok(&toml_list(all.iter().copied()))),
                Kind::List => assert!(ok(&toml_list(["One; two", "say \"three\""]))),
                Kind::Sections => assert!(ok(&toml_list(["blockers: Stuck: on", "today"]))),
                Kind::Text => assert!(ok("\"\"")),
                Kind::Path => {}
            }
        }
    }

    #[test]
    fn a_stand_up_format_reads_and_says_what_is_wrong_with_it() {
        let c = parse(
            "standup_sections = [\"Blockers: Stuck\", \"today\"]\nstandup_style = \"slack\"\nstandup_include = [\"commits\", \"ids\"]\nstandup_empty = \"-\"",
            None,
        )
        .unwrap();
        assert_eq!(c.standup_sections, [("blockers", "Stuck".to_string()), ("today", "Today".to_string())]);
        assert_eq!((c.standup_style, c.standup_include, c.standup_empty.as_str()), ("slack", vec!["ids", "commits"], "-"));
        let fails = |text: &str, with: &str| assert!(parse(text, None).unwrap_err().0.contains(with), "{text}");
        fails("standup_sections = [\"Done\"]", "isn't a stand-up section");
        fails("standup_sections = [\"today\", \"today: Doing\"]", "today twice");
        fails("standup_sections = []", "at least one");
        fails("standup_style = \"irc\"", "markdown, slack, teams, plain");
        fails("standup_include = [\"hashes\"]", "must be one of ids");
    }

    #[test]
    fn view_says_where_each_value_came_from() {
        let c = parse("focus_minutes = 40", None).unwrap();
        let v = c.view(Ok(("/b.db".into(), "SCRUM_DB")));
        assert_eq!(v["settings"]["focus_minutes"], json!({ "value": 40, "from": "config" }));
        assert_eq!(v["settings"]["theme"], json!({ "value": "dark", "from": "default" }));
        assert_eq!(v["settings"]["db"], json!({ "value": "/b.db", "from": "SCRUM_DB" }));
    }

    #[test]
    fn a_setting_is_written_in_place_and_read_back() {
        let file = "# mine\nintro = false  # quiet\n\n# github = false\nfocus_minutes = 25\n";
        let out = set_in_text(file, "focus_minutes", &toml_value("focus_minutes", " 50 "));
        assert_eq!(out, "# mine\nintro = false  # quiet\n\n# github = false\nfocus_minutes = 50\n");
        let out = set_in_text(&out, "github", &toml_value("github", "True"));
        assert!(out.ends_with("# github = false\nfocus_minutes = 50\ngithub = true\n"), "{out}"); // a comment isn't the setting
        let out = set_in_text(&out, "workdays", &toml_value("workdays", "mon, tue wed"));
        let out = set_in_text(&out, "definition_of_done", &toml_value("definition_of_done", "Tests pass; say \"done\", twice;"));
        // a backslash survives quoting; what counts as absolute differs on Windows
        let db = if cfg!(windows) { r"C:\boards\scrum.db" } else { r"/srv/a\b/scrum.db" };
        let out = set_in_text(&out, "db", &toml_value("db", db));
        let c = parse(&out, None).unwrap();
        assert_eq!((c.focus_minutes, c.github, c.intro, c.workdays), (50, true, false, [true, true, true, false, false, false, false]));
        assert_eq!(c.definition_of_done, ["Tests pass", "say \"done\", twice"]);
        assert_eq!(c.db.as_deref(), Some(db));
        // a board-only setting gone wrong is a warning when read, and set() refuses to save on a warning
        assert!(!parse(&set_in_text(&out, "focus_minutes", &toml_value("focus_minutes", "lots")), None).unwrap().warnings.is_empty());
        assert!(parse(&set_in_text(&out, "github", &toml_value("github", "maybe")), None).is_err());
        // reset takes the line out, so the default is back and the rest of the file stays
        set("theme", "\"light\"").unwrap();
        set("github", "true").unwrap();
        assert_eq!((get().theme, get().github), ("light", true));
        reset("theme").unwrap();
        assert_eq!((get().theme, get().github, get().set.as_slice()), ("dark", true, &["github"][..]));
        assert!(set("nope", "1").is_err());
    }
}
