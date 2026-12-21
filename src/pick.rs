// What a prompt offers to pick from: rows filtered as you type, and the short forms (!high @web #bug due:fri) that a
// new task's title and a search understand. State and keys stay in tui.rs; dates and priorities are read by the same
// parsers the commands use.
use crate::board::{PRIORITIES, Task, fmt_id, parse_priority};
use crate::time::{fmt_when, parse_when};

/// The project that means no project; no real one can be called that.
pub const NONE: &str = "none";

/// One thing to pick: what is saved, what it's called, and a word on it.
#[derive(Clone, Debug, PartialEq)]
pub struct Pick {
    pub value: String,
    pub label: String,
    pub note: String,
    /// switched on, in a list that takes several
    pub on: bool,
}

impl Pick {
    pub fn new(value: impl Into<String>, label: impl Into<String>, note: impl Into<String>) -> Self {
        Pick { value: value.into(), label: label.into(), note: note.into(), on: false }
    }
}

/// What typing something that isn't in the list means.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Typed {
    /// nothing: only what's listed can be picked
    No,
    /// a new one, said in this word ("new tag")
    New(&'static str),
    Date,
    Number,
}

#[derive(Clone, Debug)]
pub enum Offer {
    /// a list, filtered by what's typed; `many` can be switched on and off, else one is picked
    List { all: Vec<Pick>, many: bool, typed: Typed },
    /// the short forms inside a longer text, completed word by word
    Words { projects: Vec<String>, tags: Vec<String> },
}

impl Offer {
    /// The rows to show for the text typed so far, whose cursor is at byte `at`.
    pub fn rows(&self, text: &str, at: usize, now: i64) -> Vec<Pick> {
        match self {
            Offer::Words { projects, tags } => word_rows(text, at, projects, tags, now),
            Offer::List { all, many, typed } => list_rows(all, *many, *typed, text.trim(), now),
        }
    }

    pub fn many(&self) -> bool {
        matches!(self, Offer::List { many: true, .. })
    }
}

fn list_rows(all: &[Pick], many: bool, typed: Typed, text: &str, now: i64) -> Vec<Pick> {
    let low = text.to_lowercase();
    let hit = |p: &&Pick| p.label.to_lowercase().contains(&low) || p.note.to_lowercase().contains(&low);
    let mut rows: Vec<Pick> = all.iter().filter(hit).cloned().collect();
    // names that start with what was typed come before those that only hold it
    rows.sort_by_key(|p| !p.label.to_lowercase().starts_with(low.trim_start_matches('#')));
    if low.is_empty() {
        return all.to_vec();
    }
    match typed {
        Typed::No => {}
        // several at once ("ui, bug") are taken as typed
        Typed::New(what) if many && low.contains(',') => return vec![Pick::new(text, text, format!("{what}s"))],
        Typed::New(what) => {
            if !all.iter().any(|p| p.value.eq_ignore_ascii_case(text)) {
                rows.push(Pick::new(text, text, what));
            }
        }
        // a quick choice named in full is itself; anything else that reads as a date comes first, with the date it means
        Typed::Date => {
            if !rows.iter().any(|p| p.label.eq_ignore_ascii_case(text))
                && let Ok(ms) = parse_when(text, now)
            {
                rows.insert(0, Pick::new(text, text, format!("→ {}", fmt_when(ms))));
            }
        }
        Typed::Number => {
            if text.parse::<u32>().is_ok() {
                rows.retain(|p| p.value != text);
                rows.insert(0, Pick::new(text, text, ""));
            }
        }
    }
    if many {
        rows.sort_by_key(|p| p.note == "new tag");
    }
    rows
}

/// The quick due dates, each with the day it means now.
pub fn dates(now: i64) -> Vec<Pick> {
    [("today", "today"), ("tomorrow", "tomorrow"), ("fri", "Friday"), ("next mon", "next week")]
        .iter()
        .filter_map(|(v, l)| Some(Pick::new(*v, *l, format!("→ {}", fmt_when(parse_when(v, now).ok()?)))))
        .collect()
}

/// Whether enter should finish the word being typed: a mark alone ("Ship it !") is still just text.
pub fn begun(text: &str, at: usize) -> bool {
    text[word_start(text, at)..at].len() > 1
}

/// Where the word before byte `at` starts.
fn word_start(text: &str, at: usize) -> usize {
    text[..at].rfind(char::is_whitespace).map_or(0, |i| i + text[i..].chars().next().map_or(1, char::len_utf8))
}

/// Choices for the short form being typed: nothing once it is spelled in full, so enter then goes on.
fn word_rows(text: &str, at: usize, projects: &[String], tags: &[String], now: i64) -> Vec<Pick> {
    let word = &text[word_start(text, at)..at];
    let of = |mark: &str, rest: &str, all: Vec<Pick>| -> Vec<Pick> {
        let rest = rest.to_lowercase();
        if all.iter().any(|p| p.value == format!("{mark}{rest}")) {
            return vec![];
        }
        let mut rows: Vec<Pick> = all.into_iter().filter(|p| p.value[mark.len()..].contains(&rest)).collect();
        rows.sort_by_key(|p| !p.value[mark.len()..].starts_with(&rest));
        rows
    };
    let named = |mark: &str, xs: &[String]| xs.iter().map(|x| Pick::new(format!("{mark}{x}"), format!("{mark}{x}"), "")).collect();
    if let Some(rest) = word.strip_prefix('@') {
        of("@", rest, named("@", projects))
    } else if let Some(rest) = word.strip_prefix('#').filter(|r| !r.starts_with(|c: char| c.is_ascii_digit())) {
        // a tag with a space in it can't be written as one word
        of("#", rest, named("#", &tags.iter().filter(|t| !t.contains(' ')).cloned().collect::<Vec<_>>()))
    } else if let Some(rest) = word.strip_prefix('!') {
        of("!", rest, named("!", &PRIORITIES.map(String::from)))
    } else if let Some(rest) = word.strip_prefix("due:") {
        let quick = ["today", "tomorrow", "fri", "mon", "eow", "eom", "+1w"];
        of(
            "due:",
            rest,
            quick.iter().filter_map(|d| Some(Pick::new(format!("due:{d}"), format!("due:{d}"), format!("→ {}", fmt_when(parse_when(d, now).ok()?))))).collect(),
        )
    } else {
        vec![]
    }
}

/// The text with the word being typed replaced by a picked one, and the byte the cursor goes to.
pub fn complete(text: &str, at: usize, value: &str) -> (String, usize) {
    let from = word_start(text, at);
    let rest = text[at..].trim_start();
    let head = format!("{}{value} ", &text[..from]);
    let to = head.len();
    (head + rest, to)
}

/// A new task's title with its short forms taken out, and what they mean.
#[derive(Debug, Default, PartialEq)]
pub struct Quick {
    pub title: String,
    pub project: Option<String>,
    pub priority: Option<&'static str>,
    /// as typed, and the date it means
    pub due: Option<(String, i64)>,
    pub tags: Vec<String>,
    /// words that look like a short form but aren't one, and so stay in the title
    pub notes: Vec<String>,
}

pub fn quick(text: &str, projects: &[String], now: i64) -> Quick {
    let mut q = Quick::default();
    let mut title: Vec<&str> = vec![];
    let words: Vec<&str> = text.split_whitespace().collect();
    let mut i = 0;
    while i < words.len() {
        let w = words[i];
        i += 1;
        if let Some(slug) = w.strip_prefix('@').filter(|r| !r.is_empty()) {
            match projects.iter().find(|p| p.eq_ignore_ascii_case(slug)) {
                Some(p) => q.project = Some(p.clone()),
                None => {
                    q.notes.push(format!("{w} isn't a project"));
                    title.push(w);
                }
            }
        } else if let Some(p) = w.strip_prefix('!').filter(|r| r.starts_with(char::is_alphabetic)) {
            match parse_priority(p) {
                Ok(n) => q.priority = Some(PRIORITIES[n as usize]),
                Err(_) => {
                    q.notes.push(format!("{w} isn't a priority ({})", PRIORITIES.join(", ")));
                    title.push(w);
                }
            }
        } else if let Some(d) = w.strip_prefix("due:").filter(|r| !r.is_empty()) {
            // "due:next fri" and "due:tomorrow 9:30" take the next word along
            let more = words.get(i).filter(|n| d.eq_ignore_ascii_case("next") || n.contains(':') && n.starts_with(|c: char| c.is_ascii_digit()));
            let long = more.map(|n| format!("{d} {n}")).and_then(|t| parse_when(&t, now).ok().map(|ms| (t, ms)));
            if long.is_some() {
                i += 1;
            }
            match long.or_else(|| parse_when(d, now).ok().map(|ms| (d.to_string(), ms))) {
                Some(due) => q.due = Some(due),
                None => {
                    q.notes.push(format!("{w} isn't a date"));
                    title.push(w);
                }
            }
        // #12 names a task, so it stays in the title
        } else if let Some(t) = w.strip_prefix('#').filter(|r| r.starts_with(char::is_alphabetic) && !r.contains(',')) {
            q.tags.push(t.to_lowercase());
        } else {
            title.push(w);
        }
    }
    q.title = title.join(" ");
    q
}

/// A search: words to find, and short forms that narrow it. A short form counts from its first letters, so the
/// board narrows while it is typed.
#[derive(Debug, Default, PartialEq)]
pub struct Query {
    pub text: String,
    pub projects: Vec<String>,
    pub tags: Vec<String>,
    pub priority: Option<String>,
    /// due by then, overdue included
    pub due: Option<i64>,
}

pub fn query(text: &str, now: i64) -> Query {
    let mut q = Query::default();
    let mut words: Vec<&str> = vec![];
    let low = text.to_lowercase();
    for w in low.split_whitespace() {
        if let Some(p) = w.strip_prefix('@') {
            q.projects.push(p.into());
        } else if let Some(p) = w.strip_prefix('!') {
            q.priority = Some(p.into());
        } else if let Some(d) = w.strip_prefix("due:") {
            q.due = parse_when(d, now).ok().or(q.due); // half a date narrows nothing yet
        } else if let Some(t) = w.strip_prefix('#').filter(|t| !t.starts_with(|c: char| c.is_ascii_digit())) {
            q.tags.push(t.into());
        } else {
            words.push(w);
        }
    }
    q.text = words.join(" ");
    q
}

impl Query {
    pub fn matches(&self, t: &Task) -> bool {
        // one project of those named, and every tag
        (self.projects.is_empty() || self.projects.iter().any(|p| t.project.as_ref().map_or(p.is_empty() || p == NONE, |x| x.starts_with(p.as_str()))))
            && self.tags.iter().all(|x| t.tags.iter().any(|g| g.starts_with(x.as_str())))
            && self.priority.as_ref().is_none_or(|p| PRIORITIES[t.priority.clamp(0, 3) as usize].starts_with(p.as_str()))
            && self.due.is_none_or(|by| t.due_at.is_some_and(|d| d <= by))
            && (self.text.is_empty() || fmt_id(t.id) == self.text || t.title.to_lowercase().contains(&self.text) || t.description.to_lowercase().contains(&self.text))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::time::at;

    #[test]
    fn a_new_task_reads_its_short_forms_and_leaves_the_rest_in_the_title() {
        let now = at("2026-12-15T10:00"); // a Tuesday
        let projects = ["web".to_string(), "api".to_string()];
        let q = quick("Fix login !high @web due:fri #bug", &projects, now);
        assert_eq!((q.title.as_str(), q.project.as_deref(), q.priority), ("Fix login", Some("web"), Some("high")));
        assert_eq!((q.due, q.tags, q.notes.len()), (Some(("fri".into(), at("2026-12-18T18:00"))), vec!["bug".to_string()], 0));
        // two words belong to the date only when they make one
        assert_eq!(quick("Call due:next fri", &projects, now).due.unwrap().1, at("2026-12-25T18:00"));
        assert_eq!(quick("Call due:tomorrow 9:30", &projects, now).due.unwrap().1, at("2026-12-16T09:30"));
        let q = quick("Order due:fri 3 chairs", &projects, now);
        assert_eq!((q.title.as_str(), q.due.unwrap().1), ("Order 3 chairs", at("2026-12-18T18:00")));
        // what isn't one stays, and is said
        let q = quick("Ship it ! see #12 @nope !soon due:someday", &projects, now);
        assert_eq!((q.title.as_str(), q.notes.len()), ("Ship it ! see #12 @nope !soon due:someday", 3));
        assert_eq!((q.project, q.priority, q.due, q.tags.len()), (None, None, None, 0));
    }

    #[test]
    fn a_short_form_is_completed_from_what_there_is() {
        let now = at("2026-12-15T10:00");
        let o = Offer::Words { projects: vec!["api".into(), "web".into(), "webhooks".into()], tags: vec!["bug".into(), "two words".into()] };
        let rows = |t: &str| o.rows(t, t.len(), now).into_iter().map(|p| p.value).collect::<Vec<_>>();
        assert_eq!(rows("Fix @"), ["@api", "@web", "@webhooks"]);
        assert_eq!(rows("Fix @we"), ["@web", "@webhooks"]);
        assert!(rows("Fix @web").is_empty()); // spelled in full
        assert_eq!(rows("Fix !"), ["!urgent", "!high", "!normal", "!low"]);
        assert_eq!(rows("Fix #"), ["#bug"]);
        assert!(rows("Fix #1").is_empty() && rows("me@web").is_empty() && rows("Fix").is_empty());
        assert_eq!(o.rows("due:tom", 7, now)[0].note, "→ Wed 16 Dec, 18:00");
        assert_eq!(complete("Fix @w login", 6, "@web"), ("Fix @web login".to_string(), 9));
    }

    #[test]
    fn a_list_filters_as_you_type_and_takes_a_date_or_a_new_name() {
        let now = at("2026-12-15T10:00");
        let labels = |o: &Offer, t: &str| o.rows(t, t.len(), now).into_iter().map(|p| p.label).collect::<Vec<_>>();
        let due = Offer::List { all: dates(now), many: false, typed: Typed::Date };
        assert_eq!(labels(&due, ""), ["today", "tomorrow", "Friday", "next week"]);
        assert_eq!(labels(&due, "+3d"), ["+3d"]);
        assert_eq!(due.rows("+3d", 3, now)[0].note, "→ Fri 18 Dec, 10:00");
        assert!(labels(&due, "frobday").is_empty());
        let tags = Offer::List { all: vec![Pick::new("debug", "debug", ""), Pick::new("bug", "bug", "")], many: true, typed: Typed::New("new tag") };
        assert_eq!(labels(&tags, "bu"), ["bug", "debug", "bu"]);
        assert_eq!(labels(&tags, "bug"), ["bug", "debug"]);
        assert_eq!(labels(&tags, "ui, x"), ["ui, x"]);
    }

    #[test]
    fn a_search_narrows_by_project_tag_priority_and_date() {
        let now = at("2026-12-15T10:00");
        let db = crate::board::open_db(":memory:").unwrap();
        crate::board::add_project(&db, "web", "/tmp/web", false).unwrap();
        let new = crate::board::NewTask { title: "Fix login", project: Some("web"), due: Some("fri"), priority: Some("high"), tags: Some("bug"), ..Default::default() };
        let t = crate::board::add_task(&db, &new, now).unwrap();
        let other = crate::board::add_task(&db, &crate::board::NewTask { title: "Fix lamp", ..Default::default() }, now).unwrap();
        let hits = |q: &str| (query(q, now).matches(&t), query(q, now).matches(&other));
        for both in ["", "fix", "FIX", "due:nonsense"] {
            assert_eq!(hits(both), (true, true), "{both}");
        }
        for one in ["@web", "@w fix", "#bug", "!high", "!h #b login", "due:fri", "#1"] {
            assert_eq!(hits(one), (true, false), "{one}");
        }
        assert_eq!(hits("@none"), (false, true));
        for none in ["@api", "due:tomorrow", "@web lamp", "#bug #ui"] {
            assert_eq!(hits(none), (false, false), "{none}");
        }
    }
}
