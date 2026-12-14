// Hooks that keep the board true without anyone asking: a git post-commit hook, and a summary for Claude Code's session start.
use crate::board::{self, Filter, Patch, Result, Task, err, fmt_id, same_path};
use crate::time::start_of_day;
use rusqlite::Connection;
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const CLOSE: [&str; 10] = ["fix", "fixes", "fixed", "close", "closes", "closed", "resolve", "resolves", "resolved", "done"];
/// Words after which a ref only links the commit to its task, moving nothing ("refs #12", "see #12").
const LINK: [&str; 6] = ["ref", "refs", "references", "see", "re", "related"];

/// What a ref in a commit, a pull request or a to-do does to its task. Later variants win when one id is named twice.
#[derive(Clone, Copy, Debug, PartialEq, PartialOrd)]
pub enum Act {
    Link,
    Start,
    /// a pull request opened for it: ready for review (refs never give this)
    Review,
    Close,
}

/// Does `act` to task `id` of project `slug`, if it is one: links it (an event naming `source`), starts it (inbox,
/// backlog or todo → doing), puts it in review, or finishes it (review instead while its acceptance criteria aren't
/// all met). A task already done, or already past where `act` would put it, stays. Returns what moved, or linked.
pub(crate) fn apply(db: &Connection, slug: &str, id: i64, act: Act, source: &Value, now: i64) -> Result<Option<Value>> {
    let f = Filter { status: Some("all"), project: Some(slug), query: Some(&id.to_string()), ..Default::default() };
    let Some(t) = board::list_tasks(db, &f, now)?.pop() else { return Ok(None) };
    let unmet = t.met() < t.criteria.len();
    let to = match (act, t.status.as_str()) {
        (_, "done") => return Ok(None),
        (Act::Link, _) => {
            board::log_event(db, "task.link", Some(id), source.clone(), now)?;
            return Ok(Some(json!({ "id": fmt_id(id), "title": t.title, "linked": source })));
        }
        (Act::Start, "inbox" | "backlog" | "todo") => "doing",
        (Act::Review | Act::Close, "review") if unmet || act == Act::Review => return Ok(None),
        (Act::Review, _) => "review",
        (Act::Close, _) if unmet => "review",
        (Act::Close, _) => "done",
        _ => return Ok(None),
    };
    board::update_task(db, &id.to_string(), &Patch { status: Some(to), ..Default::default() }, now)?;
    let mut v = json!({ "id": fmt_id(id), "title": t.title, "from": t.status, "to": to });
    if let (Some(v), Some(src)) = (v.as_object_mut(), source.as_object()) {
        v.extend(src.clone());
    }
    Ok(Some(v))
}
/// The line huddle adds to a repo's own (untracked) post-commit hook. Git for Windows runs hooks in its own sh, where
/// `huddle` finds huddle.exe but a huddle.cmd can only run through cmd.exe (with MSYS path conversion off, so `/c`
/// stays `/c`); `where /q` asks first, so a missing huddle.cmd never prints cmd.exe's "is not recognized". huddle's own
/// errors and a missing huddle show on stderr as one line; the commit stands either way.
pub const HOOK_LINE: &str = r#"if command -v huddle >/dev/null 2>&1; then huddle hook commit; elif command -v cmd.exe >/dev/null 2>&1 && MSYS_NO_PATHCONV=1 MSYS2_ARG_CONV_EXCL='*' cmd.exe /c where /q huddle.cmd >/dev/null 2>&1; then MSYS_NO_PATHCONV=1 MSYS2_ARG_CONV_EXCL='*' cmd.exe /c huddle.cmd hook commit; else false; fi || echo "huddle: no tasks moved (huddle failed or isn't on PATH)" >&2  # added by huddle: moves board tasks named in commits"#;
/// The line to add by hand to a hook the repo tracks (husky's `.husky/post-commit`), which runs on teammates' machines
/// too: where huddle isn't installed it does nothing and prints nothing; where it is, it works like HOOK_LINE.
pub const SHARED_HOOK_LINE: &str = r#"if command -v huddle >/dev/null 2>&1; then huddle hook commit; elif command -v cmd.exe >/dev/null 2>&1 && MSYS_NO_PATHCONV=1 MSYS2_ARG_CONV_EXCL='*' cmd.exe /c where /q huddle.cmd >/dev/null 2>&1; then MSYS_NO_PATHCONV=1 MSYS2_ARG_CONV_EXCL='*' cmd.exe /c huddle.cmd hook commit; fi || echo "huddle: no tasks moved (huddle failed)" >&2  # added by huddle: moves board tasks named in commits; does nothing where huddle isn't installed"#;
/// Lines earlier huddles added; installing again swaps them for HOOK_LINE. The first is 0.7's; the second ran
/// huddle.cmd without asking cmd.exe first, which printed "is not recognized" where there was none.
const OLD_HOOK_LINES: [&str; 2] = [
    "huddle hook commit || true  # added by huddle: moves board tasks named in commits",
    r#"if command -v huddle >/dev/null 2>&1; then huddle hook commit; elif command -v cmd.exe >/dev/null 2>&1; then MSYS_NO_PATHCONV=1 MSYS2_ARG_CONV_EXCL='*' cmd.exe /c huddle.cmd hook commit; else false; fi || echo "huddle: no tasks moved (huddle failed or isn't on PATH)" >&2  # added by huddle: moves board tasks named in commits"#,
];
const MARK: &str = "# added by huddle";
/// Shells whose hooks a line of sh can be added to.
const SHELLS: [&str; 4] = ["sh", "bash", "zsh", "dash"];
/// Session-start summary limits: tasks named per line, and characters in all (Claude Code files away anything over 10,000).
const PER_LINE: usize = 5;
const MAX_SUMMARY: usize = 2000;

fn git(dir: &Path, args: &[&str]) -> Option<String> {
    let o = Command::new("git").arg("-C").arg(dir).args(args).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    o.status.success().then(|| String::from_utf8_lossy(&o.stdout).trim().to_string())
}

/// A path git printed, made absolute against the folder git ran in, with the platform's separators.
fn abs(base: &Path, p: &str) -> PathBuf {
    let p = Path::new(p);
    (if p.is_absolute() { p.to_path_buf() } else { base.join(p) }).components().collect()
}

/// Where a folder sits in git: its checkout's top folder, the main checkout's folder (the same, except in a linked
/// worktree), and the shared git folder.
struct Repo {
    top: PathBuf,
    main: PathBuf,
    git_dir: PathBuf,
}

fn repo(dir: &Path) -> Option<Repo> {
    let top = abs(dir, &git(dir, &["rev-parse", "--show-toplevel"])?);
    let git_dir = abs(&top, &git(&top, &["rev-parse", "--git-common-dir"])?);
    // the main checkout holds the shared git folder as its `.git`; a separate git dir (`--separate-git-dir`) doesn't say where it is
    let main = match git_dir.parent() {
        Some(p) if git_dir.file_name().is_some_and(|n| n == ".git") => p.to_path_buf(),
        _ => top.clone(),
    };
    Some(Repo { top, main, git_dir })
}

/// Whether `p` is `base` or inside it, after resolving links; `p` need not exist yet.
fn within(p: &Path, base: &Path) -> bool {
    let Ok(base) = fs::canonicalize(base) else { return false };
    let mut rest = vec![];
    let mut at = p;
    loop {
        if let Ok(real) = fs::canonicalize(at) {
            return rest.iter().rev().fold(real, |acc: PathBuf, part| acc.join(part)).starts_with(&base);
        }
        let (Some(parent), Some(name)) = (at.parent(), at.file_name()) else { return false };
        rest.push(name.to_os_string());
        at = parent;
    }
}

/// Task refs in a commit message, in order, each with what it does: after a closing word it closes ("fixes #12,
/// #13"), after a linking word it only links ("refs #12"), otherwise it starts. Skips a GitHub squash-merge suffix
/// ("Title (#45)") on the subject line, links and code spans.
pub fn refs(msg: &str) -> Vec<(i64, Act)> {
    let mut out: Vec<(i64, Act)> = vec![];
    let mut mode = Act::Start;
    let text = without_links(&without_code(&without_squash_suffix(msg)));
    for w in text.split(|c: char| c.is_whitespace() || ",()[]".contains(c)).filter(|w| !w.is_empty()) {
        let w = w.trim_end_matches(['.', ':', ';', '!']).to_lowercase();
        match w.strip_prefix('#').and_then(|n| n.parse::<i64>().ok()) {
            Some(n) => match out.iter_mut().find(|r| r.0 == n) {
                Some(r) => r.1 = if mode > r.1 { mode } else { r.1 },
                None => out.push((n, mode)),
            },
            None if CLOSE.contains(&w.as_str()) => mode = Act::Close,
            None if LINK.contains(&w.as_str()) => mode = Act::Link,
            None if w == "and" => {}
            None => mode = Act::Start,
        }
    }
    out
}

/// The task a branch is named for: "12-fix-login" or "feat/12-fix-login" → 12 (the number that starts its last part).
pub fn branch_ref(branch: &str) -> Option<i64> {
    let last = branch.rsplit('/').next()?;
    let digits = last.len() - last.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    let rest = &last[digits..];
    (digits > 0 && (rest.is_empty() || rest.starts_with(['-', '_']))).then(|| last[..digits].parse().ok()).flatten()
}

/// The message without trailing "(#45)" on its first line: GitHub adds the pull request's number there when it squashes.
fn without_squash_suffix(msg: &str) -> String {
    let (subject, body) = msg.split_once('\n').unwrap_or((msg, ""));
    let mut s = subject.trim_end();
    while let Some(head) = s.strip_suffix(')').and_then(|h| h.rsplit_once("(#")).filter(|(_, n)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())) {
        s = head.0.trim_end();
    }
    format!("{s}\n{body}")
}

/// The message with code spans and fenced blocks blanked out.
fn without_code(msg: &str) -> String {
    let mut inside = false;
    msg.chars()
        .map(|c| {
            if c == '`' {
                inside = !inside;
            }
            if inside || c == '`' { ' ' } else { c }
        })
        .collect()
}

/// The message with URLs cut out of each word ("see https://x.dev/a#12" keeps "see").
fn without_links(msg: &str) -> String {
    msg.split_inclusive(char::is_whitespace)
        .map(|w| match w.find("://") {
            Some(i) => {
                let start = w[..i].rfind(|c: char| !(c.is_ascii_alphanumeric() || "+.-".contains(c))).map_or(0, |j| j + 1);
                format!("{} ", &w[..start])
            }
            None => w.to_string(),
        })
        .collect()
}

/// The registered project for this repo: the one whose path is this checkout's top folder or, for a linked worktree,
/// the main checkout's folder.
pub(crate) fn project_for(db: &Connection, dir: &Path) -> Result<Option<String>> {
    let Some(r) = repo(dir) else { return Ok(None) };
    let projects = board::list_projects(db)?;
    let find = |at: &Path| projects.iter().find(|(_, p)| same_path(p, &at.to_string_lossy())).map(|p| p.0.clone());
    Ok(find(&r.top).or_else(|| find(&r.main)))
}

/// Whether HEAD's last move was a new commit. Amend, rebase and cherry-pick run post-commit too, but they rewrite or
/// copy commits whose refs already moved their tasks.
fn fresh_commit(dir: &Path) -> bool {
    let how = git(dir, &["reflog", "-1", "--format=%gs"]).unwrap_or_default();
    ["commit:", "commit (initial):", "commit (merge):"].iter().any(|p| how.starts_with(p))
}

/// Runs after a commit: "#12" starts that task (inbox, backlog or todo → doing), "fixes #12" finishes it.
/// Only tasks of the project registered for this repo move, so GitHub issue numbers elsewhere touch nothing.
pub fn on_commit(db: &Connection, dir: &Path, now: i64) -> Result<Vec<Value>> {
    let Some(slug) = project_for(db, dir)? else { return Ok(vec![]) };
    if !fresh_commit(dir) {
        return Ok(vec![]);
    }
    let msg = git(dir, &["log", "-1", "--format=%B"]).unwrap_or_default();
    let hash = git(dir, &["log", "-1", "--format=%h"]).unwrap_or_default();
    let mut found = refs(&msg);
    // a branch named for a task ("12-fix-login") starts it, as "#12" in the message would
    if let Some(n) = git(dir, &["rev-parse", "--abbrev-ref", "HEAD"]).as_deref().and_then(branch_ref)
        && !found.iter().any(|r| r.0 == n)
    {
        found.push((n, Act::Start));
    }
    let mut moved = vec![];
    for (id, act) in found {
        moved.extend(apply(db, &slug, id, act, &json!({ "commit": hash }), now)?);
    }
    Ok(moved)
}

/// What the commit hook prints: one line per moved task, with control characters (escape codes) taken out of titles.
fn commit_lines(moved: &[Value]) -> String {
    let s = |v: &Value| board::printable(v.as_str().unwrap_or(""), false);
    moved
        .iter()
        .map(|m| match m.get("to") {
            Some(to) => format!("huddle: {} {} → {}", s(&m["id"]), s(&m["title"]), s(to)),
            None => format!("huddle: {} {} linked", s(&m["id"]), s(&m["title"])),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The hook's interpreter from its `#!` line ("python3" for `#!/usr/bin/env python3`); None without one.
fn interpreter(hook: &str) -> Option<String> {
    let line = hook.lines().next()?.strip_prefix("#!")?;
    let mut words = line.split_whitespace();
    let name = |w: &str| w.rsplit(['/', '\\']).next().unwrap_or(w).trim_end_matches(".exe").to_string();
    let first = name(words.next().unwrap_or(""));
    Some(if first == "env" { words.find(|w| !w.starts_with('-') && !w.contains('=')).map(name).unwrap_or_default() } else { first })
}

/// The commands a line of sh runs, roughly: split at `;`, `&&`, `||`, `|`, `&` and `(`, with a leading `then`, `do`,
/// `else`, `{` or `!` taken off each. Quotes aren't parsed, so a word in a string can look like a command; that only
/// makes huddle more careful.
fn commands(line: &str) -> Vec<String> {
    let line = line.split(" #").next().unwrap_or(line);
    line.replace("&&", ";")
        .replace("||", ";")
        .replace(['|', '&', '('], ";")
        .split(';')
        .map(|c| {
            let mut c = c.trim();
            while let Some(rest) = ["then ", "do ", "else ", "{ ", "! "].iter().find_map(|k| c.strip_prefix(k)) {
                c = rest.trim_start();
            }
            c.to_string()
        })
        .filter(|c| !c.is_empty())
        .collect()
}

/// Whether a command is `word` with or without arguments (`exit`, `exit 1`, `exit "$status"`).
fn is(command: &str, word: &str) -> bool {
    command.strip_prefix(word).is_some_and(|rest| rest.is_empty() || rest.starts_with([' ', '\t']))
}

/// The hook with huddle's line added at the end, or before a closing `exit` of any kind (`exit`, `exit 0`, `exit $?`,
/// `exit "$status"`). When the end can't be read safely (an `exec`, an `exit` after other commands on the line, a line
/// that continues onto the next, an unfinished here-document), the hook is left alone and Err gives the exact line to
/// add by hand: a line that wouldn't run must never be reported as installed.
fn with_hook_line(hook: &str) -> std::result::Result<String, String> {
    if let Some(sh) = interpreter(hook).filter(|i| !SHELLS.contains(&i.as_str())) {
        return Err(format!(
            "runs with {}, not sh, so a line of sh can't go in it; have it run `huddle hook commit` after each commit",
            if sh.is_empty() { "an unknown program" } else { &sh }
        ));
    }
    let cant = |why: String| Err(format!("{why}, so a line added after it might never run; add this line yourself where it will run: {HOOK_LINE}"));
    let mut lines: Vec<&str> = hook.trim_end().lines().collect();
    // the lines that are commands: not blank, not comments, not inside a here-document
    let mut code = vec![];
    let mut heredoc: Option<String> = None;
    for (i, l) in lines.iter().enumerate() {
        let t = l.trim();
        if let Some(end) = &heredoc {
            if l.trim_start_matches('\t') == end {
                heredoc = None;
            }
            continue;
        }
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        code.push(i);
        if let Some(at) = t.find("<<").filter(|at| !t[at + 2..].starts_with('<')) {
            let word = t[at + 2..].trim_start_matches('-').trim_start();
            let word: String = word.chars().take_while(|c| !c.is_whitespace() && !";|&)".contains(*c)).filter(|c| *c != '\'' && *c != '"').collect();
            heredoc = (!word.is_empty()).then_some(word);
        }
    }
    if heredoc.is_some() {
        return cant("it ends inside a here-document".into());
    }
    let continues = |l: &str| {
        let l = l.split(" #").next().unwrap_or(l).trim_end();
        l.ends_with('\\') || l.ends_with("&&") || l.ends_with("||") || l.ends_with('|')
    };
    let Some(&last) = code.last() else {
        lines.push(HOOK_LINE);
        return Ok(lines.join("\n") + "\n");
    };
    let l = lines[last].trim();
    let cmds = commands(l);
    if cmds.first().is_some_and(|c| is(c, "exec")) {
        return Err(format!("ends with `exec`, so nothing after it runs; add this line before the exec: {HOOK_LINE}"));
    }
    if cmds.first().is_some_and(|c| is(c, "exit")) {
        // a closing exit: the line goes just before it, unless the command before it carries on into the exit
        if code.len() >= 2 && continues(lines[code[code.len() - 2]]) {
            return cant(format!("its closing `{l}` is part of the command before it"));
        }
        lines.insert(last, HOOK_LINE);
        return Ok(lines.join("\n") + "\n");
    }
    if let Some(c) = cmds.iter().find(|c| is(c, "exit") || is(c, "exec") || is(c, "return")) {
        return cant(format!("its last line, `{l}`, can end the hook (`{c}`)"));
    }
    if continues(l) {
        return cant(format!("its last line, `{l}`, carries on to the next"));
    }
    lines.push(HOOK_LINE);
    Ok(lines.join("\n") + "\n")
}

/// Adds the post-commit hook to a repo and says what it did. It writes only where the hook stays on this machine: the
/// repo's own `.git/hooks` (or wherever `git rev-parse --git-path hooks` says), or a `core.hooksPath` inside the git
/// folder or ignored by git. A `core.hooksPath` that git tracks or could track, such as husky's `.husky/` (its
/// generated `.husky/_` runs `.husky/post-commit`), would carry the line to every teammate, and one outside the repo is
/// shared with other repos: both are left alone, and the answer gives the line to add by hand.
pub fn install_commit_hook(dir: &Path) -> Result<String> {
    let Some(r) = repo(dir) else { return Ok("not a git repo".into()) };
    let hooks = match git(&r.top, &["config", "--type=path", "core.hooksPath"]).filter(|p| !p.is_empty()) {
        Some(p) => {
            let p = abs(&r.top, &p);
            let husky = p.file_name().is_some_and(|n| n == "_") && p.parent().and_then(Path::file_name).is_some_and(|n| n == ".husky");
            if within(&p, &r.git_dir) {
                p
            } else if !within(&p, &r.top) {
                return Ok(format!(
                    "not installed: core.hooksPath is {}, outside this repo, so other repos share it. To use it anyway, add this line to its post-commit: {HOOK_LINE}",
                    p.display()
                ));
            } else {
                let user = if husky { p.parent().map_or(p.clone(), Path::to_path_buf) } else { p.clone() };
                let file = user.join("post-commit");
                // a path git ignores (and doesn't already track) stays on this machine like .git/hooks
                let rel = file.strip_prefix(&r.top).unwrap_or(&file).to_string_lossy().replace('\\', "/");
                let ignored = !husky && git(&r.top, &["check-ignore", "-q", &rel]).is_some();
                if !ignored {
                    if fs::read_to_string(&file).is_ok_and(|s| s.contains(MARK) || s.contains("huddle hook commit")) {
                        return Ok(format!("already installed: {} (a hook this repo tracks, so it runs for everyone who clones it)", file.display()));
                    }
                    return Ok(format!(
                        "not installed: core.hooksPath is {}, inside this repo where git tracks it, so a line written there would be committed and run on \
                         every teammate's machine, and git doesn't run .git/hooks while core.hooksPath is set. To share it anyway, add this line to {} \
                         (it does nothing where huddle isn't installed): {SHARED_HOOK_LINE}",
                        p.display(),
                        file.display()
                    ));
                }
                user
            }
        }
        None => abs(&r.top, &git(&r.top, &["rev-parse", "--git-path", "hooks"]).unwrap_or(".git/hooks".into())),
    };
    let file = hooks.join("post-commit");
    let (text, said) = match fs::read_to_string(&file) {
        Ok(s) if OLD_HOOK_LINES.iter().any(|o| s.contains(o)) => {
            (OLD_HOOK_LINES.iter().fold(s, |s, o| s.replace(o, HOOK_LINE)), "updated huddle's line in the post-commit hook")
        }
        Ok(s) if s.contains(MARK) || s.contains("huddle hook commit") => return Ok("already installed".into()),
        Ok(s) => match with_hook_line(&s) {
            Ok(t) => (t, "added to the existing post-commit hook"),
            Err(why) => return Ok(format!("not changed: {} {why}", file.display())),
        },
        Err(_) => (format!("#!/bin/sh\n{HOOK_LINE}\n"), "installed"),
    };
    fs::create_dir_all(&hooks)?;
    fs::write(&file, text)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&file, fs::Permissions::from_mode(0o755))?;
    }
    Ok(format!("{said}: {}", file.display()))
}

/// Up to `PER_LINE` tasks, then "and N more".
fn capped(ts: Vec<String>) -> Vec<String> {
    let more = ts.len().saturating_sub(PER_LINE);
    let mut ts: Vec<String> = ts.into_iter().take(PER_LINE).collect();
    if more > 0 {
        ts.push(format!("and {more} more"));
    }
    ts
}

/// A few lines for Claude at session start: what's in flight, what's stuck, and which project this folder is.
/// `source` is how the session started; only a new one ("startup") gets the offer to register an unregistered repo.
pub fn session_summary(db: &Connection, dir: &Path, source: Option<&str>, now: i64) -> Result<String> {
    let open = board::list_tasks(db, &Filter { limit: Some(-1), ..Default::default() }, now)?;
    let today = start_of_day(now);
    let title = |t: &Task| {
        let clean = board::printable(&t.title, false);
        if clean.chars().count() > 80 { clean.chars().take(79).collect::<String>() + "…" } else { clean }
    };
    let name = |t: &Task| format!("{} {}", fmt_id(t.id), title(t));
    let line = |label: &str, ts: Vec<String>| (!ts.is_empty()).then(|| format!("- {label}: {}", capped(ts).join("; ")));
    let lines: Vec<String> = [
        line("doing", open.iter().filter(|t| t.status == "doing").map(name).collect()),
        line(
            "blocked",
            open.iter()
                .filter(|t| t.status == "blocked")
                .map(|t| format!("{} ({})", name(t), board::printable(t.blocked_reason.as_deref().unwrap_or(""), false)))
                .collect(),
        ),
        line("review", open.iter().filter(|t| t.status == "review").map(name).collect()),
        line("overdue", open.iter().filter(|t| t.due_at.is_some_and(|d| d < today)).map(name).collect()),
        crate::update::notice(db).map(|n| format!("- update: {n} (tell the user once)")),
        // each due reminder once; tell the user, then dismiss it when they're done with it
        line(
            "reminders due (tell the user)",
            board::fire_reminders(db, now)?
                .iter()
                .map(|r| {
                    let text = board::printable(r["text"].as_str().unwrap_or_default(), false);
                    match r["task"].as_str() {
                        Some(t) => format!("{text} (on {t}, reminder {})", r["id"]),
                        None => format!("{text} (reminder {})", r["id"]),
                    }
                })
                .collect(),
        ),
    ]
    .into_iter()
    .flatten()
    .collect();
    let here = match project_for(db, dir)? {
        Some(slug) => format!("This folder is the huddle project `{slug}`."),
        None if source == Some("startup") && repo(dir).is_some() => "This git repo isn't a huddle project yet; offer once to register it.".into(),
        None => String::new(),
    };
    if lines.is_empty() && here.is_empty() {
        return Ok(String::new());
    }
    let mut lines = lines.join("\n");
    if lines.chars().count() > MAX_SUMMARY {
        lines = lines.chars().take(MAX_SUMMARY).collect::<String>() + "…";
    }
    Ok(format!("Huddle board ({} open):\n{lines}\n{here}\nKeep it true: move a task when work on it starts, finishes or gets blocked.", open.len()).replace("\n\n", "\n"))
}

/// Registers a project at its repo's main checkout folder (the folder itself when it isn't in git) and, unless asked
/// not to, adds the commit hook. `replace` lets a slug move to a new folder.
pub fn add_project(db: &Connection, slug: &str, path: &Path, hook: bool, replace: bool) -> Result<Value> {
    let at = repo(path).map_or_else(|| path.components().collect(), |r| r.main);
    let mut p = board::add_project(db, slug, &at.to_string_lossy(), replace)?;
    p["hook"] = (if hook { install_commit_hook(&at)? } else { "skipped".into() }).into();
    Ok(p)
}

/// What Claude Code sends a hook on stdin, or null when there is none (run by hand in a terminal) or it isn't JSON.
fn hook_input() -> Value {
    use std::io::{IsTerminal, Read};
    let mut text = String::new();
    if std::io::stdin().is_terminal() || std::io::stdin().read_to_string(&mut text).is_err() {
        return Value::Null;
    }
    serde_json::from_str(&text).unwrap_or(Value::Null)
}

/// Claude Code's own task list, mirrored where it names the board (TaskCreated, TaskCompleted): a to-do naming #12
/// starts task 12 when created and finishes it when completed (review instead, while its criteria aren't all met).
/// As with commits, only tasks of this folder's project move, and a to-do naming no task changes nothing: Claude's
/// working list isn't copied onto the board, which would add tasks nobody agreed to.
pub fn on_claude_task(db: &Connection, dir: &Path, completed: bool, input: &Value, now: i64) -> Result<Vec<Value>> {
    let Some(slug) = project_for(db, dir)? else { return Ok(vec![]) };
    let text = format!("{}\n{}", input["task_subject"].as_str().unwrap_or(""), input["task_description"].as_str().unwrap_or(""));
    let mut moved = vec![];
    for (id, _) in refs(&text).into_iter().filter(|r| r.1 != Act::Link) {
        moved.extend(apply(db, &slug, id, if completed { Act::Close } else { Act::Start }, &json!({}), now)?);
    }
    Ok(moved)
}

/// Notes when a Claude Code session starts, so the Stop hook can tell what moved during it.
fn session_started(db: &Connection, dir: &Path, input: &Value, now: i64) -> Result<()> {
    if let Some(id) = input["session_id"].as_str() {
        board::log_event(db, "session.start", None, json!({ "session": id, "dir": dir.to_string_lossy() }), now)?;
    }
    Ok(())
}

/// The Stop hook's answer: once per session, in a registered repo where files changed (uncommitted, or committed
/// since the session began) while no task moved on the board, a JSON block that has Claude move the matching task
/// or say there is none. Otherwise nothing, so Claude stops as usual.
pub fn on_stop(db: &Connection, dir: &Path, input: &Value, now: i64) -> Result<String> {
    let Some(session) = input["session_id"].as_str() else { return Ok(String::new()) };
    if input["stop_hook_active"] == true || project_for(db, dir)?.is_none() {
        return Ok(String::new());
    }
    let since: Option<i64> =
        db.query_row("SELECT MIN(created_at) FROM events WHERE type = 'session.start' AND json_extract(payload, '$.session') = ?1", [session], |r| r.get(0))?;
    let Some(since) = since else { return Ok(String::new()) };
    let (moved, reminded): (bool, bool) = db.query_row(
        "SELECT EXISTS (SELECT 1 FROM events WHERE created_at >= ?1 AND type IN ('task.status', 'task.add')),
                EXISTS (SELECT 1 FROM events WHERE type = 'session.remind' AND json_extract(payload, '$.session') = ?2)",
        rusqlite::params![since, session],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    if moved || reminded {
        return Ok(String::new());
    }
    let dirty = git(dir, &["status", "--porcelain"]).is_some_and(|s| !s.trim().is_empty());
    let committed = git(dir, &["log", "-1", &format!("--since=@{}", since / 1000), "--format=%h"]).is_some_and(|s| !s.trim().is_empty());
    if !dirty && !committed {
        return Ok(String::new());
    }
    board::log_event(db, "session.remind", None, json!({ "session": session }), now)?;
    let reason = "huddle: this session changed files in a registered repo, but no task moved on the board. If the work matches a task, move it (move_task) and say so in one line; if it's new work worth tracking, offer to add it; if it matches nothing, say so in one line and stop.";
    Ok(json!({ "decision": "block", "reason": reason }).to_string())
}

/// `huddle hook commit`, `huddle hook session [startup|resume|clear|compact|fork]`, `huddle hook claude-task
/// created|completed` and `huddle hook stop`. Claude Code's hooks get its JSON on stdin.
pub fn run(db: &Connection, which: Option<&str>, source: Option<&str>, now: i64) -> Result<String> {
    let dir = std::env::current_dir()?;
    match (which, source) {
        (Some("commit"), _) => Ok(commit_lines(&on_commit(db, &dir, now)?)),
        (Some("session"), _) => {
            session_started(db, &dir, &hook_input(), now)?;
            // with github on, the folder's pull requests first, so the summary shows where they left its tasks
            let synced = match crate::config::get().github {
                true => match crate::github::sync(db, Some(&dir), now) {
                    Ok(v) => commit_lines(v["moved"].as_array().map_or(&[][..], Vec::as_slice)),
                    Err(e) => format!("huddle: pull requests weren't read: {}", e.0),
                },
                false => String::new(),
            };
            let summary = session_summary(db, &dir, source, now)?;
            Ok(if synced.is_empty() { summary } else { format!("{synced}\n{summary}") })
        }
        (Some("claude-task"), Some(w @ ("created" | "completed"))) => Ok(commit_lines(&on_claude_task(db, &dir, w == "completed", &hook_input(), now)?)),
        (Some("stop"), _) => on_stop(db, &dir, &hook_input(), now),
        _ => err("hook commit | session [source] | claude-task created|completed | stop"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::{NewTask, add_project, add_task, open_db};

    fn repo(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("huddle-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        for args in [&["init", "-q"][..], &["config", "user.email", "t@example.com"], &["config", "user.name", "T"], &["config", "commit.gpgsign", "false"]] {
            git(&dir, args).unwrap();
        }
        dir
    }
    fn commit(dir: &Path, msg: &str) {
        git(dir, &["commit", "-q", "--allow-empty", "-m", msg]).unwrap();
    }
    fn status(db: &Connection, id: &str) -> String {
        board::list_tasks(db, &Filter { status: Some("all"), query: Some(id), ..Default::default() }, 0).unwrap().remove(0).status
    }
    fn hook_file(dir: &Path) -> String {
        fs::read_to_string(dir.join(".git/hooks/post-commit")).unwrap()
    }

    #[test]
    fn refs_read_mentions_and_closing_words() {
        assert_eq!(refs("Start #3"), [(3, Act::Start)]);
        assert_eq!(refs("Fixes #12, #13 and #14; see #2."), [(12, Act::Close), (13, Act::Close), (14, Act::Close), (2, Act::Link)]);
        assert_eq!(refs("wip on #4 (closes #5)"), [(4, Act::Start), (5, Act::Close)]);
        assert_eq!(refs("PR#9 and issue 9"), []);
    }

    #[test]
    fn refs_link_and_branches_name_their_task() {
        assert_eq!(refs("Refs #3; see #4 and #5. Start #6"), [(3, Act::Link), (4, Act::Link), (5, Act::Link), (6, Act::Start)]);
        assert_eq!(refs("refs #7, fixes #7"), [(7, Act::Close)]); // the stronger word wins
        assert_eq!(branch_ref("12-fix-login"), Some(12));
        assert_eq!(branch_ref("feat/12_fix"), Some(12));
        assert_eq!(branch_ref("feat/0.9-agent-native"), None);
        assert_eq!(branch_ref("v2"), None);
        assert_eq!(branch_ref("main"), None);
    }

    #[test]
    fn refs_skip_squash_suffixes_links_and_code() {
        assert_eq!(refs("Fix the login page, fixes #12 (#45)"), [(12, Act::Close)]);
        assert_eq!(refs("Add search (#45) (#46)\n\nStarts #3"), [(3, Act::Start)]);
        assert_eq!(refs("See https://github.com/o/r/issues/1#issuecomment-2 and http://x.dev/#7, fixes #8"), [(8, Act::Close)]);
        assert_eq!(refs("Set `color: #333` and\n```\nfixes #9\n```\nfixes #10"), [(10, Act::Close)]);
        assert_eq!(refs("Start [#12](https://x.dev/t/12)"), [(12, Act::Start)]);
        assert_eq!(refs("(#4) starts here\n\nand (#5)"), [(4, Act::Start), (5, Act::Start)]); // only a suffix on the subject line goes
    }

    #[test]
    fn commits_move_only_this_repos_tasks_and_the_hook_installs_once() {
        let dir = repo("commit");
        let db = open_db(":memory:").unwrap();
        add_project(&db, "web", &dir.to_string_lossy(), false).unwrap();
        add_project(&db, "other", "/nowhere", false).unwrap();
        add_task(&db, &NewTask { title: "Login page", project: Some("web"), ..Default::default() }, 1).unwrap();
        add_task(&db, &NewTask { title: "Elsewhere", project: Some("other"), ..Default::default() }, 1).unwrap();
        add_task(&db, &NewTask { title: "No project", ..Default::default() }, 1).unwrap();

        commit(&dir, "Start the login page #1, touch #2 and #3");
        assert_eq!(on_commit(&db, &dir, 2).unwrap().len(), 1);
        assert_eq!((status(&db, "1"), status(&db, "2"), status(&db, "3")), ("doing".into(), "todo".into(), "todo".into()));
        commit(&dir, "Fixes #1");
        assert_eq!(on_commit(&db, &dir, 3).unwrap()[0]["to"], "done");
        assert_eq!(on_commit(&db, &dir, 4).unwrap().len(), 0); // already done

        assert!(install_commit_hook(&dir).unwrap().starts_with("installed"));
        assert_eq!(install_commit_hook(&dir).unwrap(), "already installed");
        assert_eq!(hook_file(&dir), format!("#!/bin/sh\n{HOOK_LINE}\n"));
        assert!(session_summary(&db, &dir, None, 5).unwrap().contains("project `web`"));
        assert_eq!(install_commit_hook(&std::env::temp_dir()).unwrap(), "not a git repo");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn registering_from_a_subfolder_uses_the_top_folder() {
        let dir = repo("subfolder");
        let sub = dir.join("src").join("deep");
        fs::create_dir_all(&sub).unwrap();
        let db = open_db(":memory:").unwrap();
        let p = super::add_project(&db, "web", &sub, true, false).unwrap();
        assert!(same_path(p["path"].as_str().unwrap(), &dir.to_string_lossy()), "{p}");
        assert!(p["hook"].as_str().unwrap().starts_with("installed"), "{p}");
        assert!(hook_file(&dir).contains(HOOK_LINE));
        assert!(!sub.join(".git").exists());

        add_task(&db, &NewTask { title: "Login page", project: Some("web"), ..Default::default() }, 1).unwrap();
        commit(&dir, "Start #1");
        assert_eq!(on_commit(&db, &sub, 2).unwrap().len(), 1); // the hook runs at the top, but any folder of the repo matches
        assert!(session_summary(&db, &sub, Some("startup"), 3).unwrap().contains("project `web`"));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn hooks_path_is_resolved_and_a_shared_or_tracked_one_left_alone() {
        let dir = repo("hookspath");
        // a hooks folder in the working tree that git tracks or could track: the line would reach every teammate (IC-4)
        git(&dir, &["config", "core.hooksPath", "githooks"]).unwrap();
        fs::create_dir_all(dir.join("src")).unwrap();
        let said = install_commit_hook(&dir.join("src")).unwrap();
        assert!(said.starts_with("not installed: core.hooksPath") && said.contains("teammate") && said.contains(SHARED_HOOK_LINE), "{said}");
        assert!(!dir.join("githooks").exists() && !dir.join("src/githooks").exists());
        // one git ignores stays on this machine, so huddle may write there
        fs::write(dir.join(".gitignore"), "local-hooks/\n").unwrap();
        git(&dir, &["config", "core.hooksPath", "local-hooks"]).unwrap();
        assert!(install_commit_hook(&dir.join("src")).unwrap().starts_with("installed"));
        assert!(fs::read_to_string(dir.join("local-hooks/post-commit")).unwrap().contains(HOOK_LINE));
        // and so does one inside the git folder
        git(&dir, &["config", "core.hooksPath", ".git/my-hooks"]).unwrap();
        assert!(install_commit_hook(&dir).unwrap().starts_with("installed"));
        assert!(dir.join(".git/my-hooks/post-commit").exists());

        let shared = std::env::temp_dir().join(format!("huddle-shared-hooks-{}", std::process::id()));
        git(&dir, &["config", "core.hooksPath", &shared.to_string_lossy()]).unwrap();
        let said = install_commit_hook(&dir).unwrap();
        assert!(said.starts_with("not installed: core.hooksPath") && said.contains(HOOK_LINE), "{said}");
        assert!(!shared.exists());

        git(&dir, &["config", "core.hooksPath", "~/huddle-never-made"]).unwrap();
        assert!(install_commit_hook(&dir).unwrap().starts_with("not installed")); // ~ is the home folder, not a folder named ~
        assert!(!dir.join("~").exists());

        // husky: .husky/_ runs the tracked .husky/post-commit, so huddle gives the line to add there and writes nothing
        fs::create_dir_all(dir.join(".husky/_")).unwrap();
        fs::write(dir.join(".husky/_/.gitignore"), "*\n").unwrap();
        fs::write(dir.join(".husky/post-commit"), "npx lint-staged\n").unwrap();
        git(&dir, &["config", "core.hooksPath", ".husky/_"]).unwrap();
        let said = install_commit_hook(&dir).unwrap();
        assert!(said.starts_with("not installed") && said.contains(&format!("{}", Path::new(".husky").join("post-commit").display())), "{said}");
        assert!(said.ends_with(SHARED_HOOK_LINE), "{said}");
        assert_eq!(fs::read_to_string(dir.join(".husky/post-commit")).unwrap(), "npx lint-staged\n");
        assert!(!dir.join(".husky/_/post-commit").exists());
        // once the user has added it, huddle says so
        fs::write(dir.join(".husky/post-commit"), format!("npx lint-staged\n{SHARED_HOOK_LINE}\n")).unwrap();
        assert!(install_commit_hook(&dir).unwrap().starts_with("already installed"));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn existing_hooks_get_the_line_only_when_it_can_run() {
        assert_eq!(with_hook_line("#!/bin/sh\nnpx lint\n").unwrap(), format!("#!/bin/sh\nnpx lint\n{HOOK_LINE}\n"));
        assert_eq!(with_hook_line("#!/usr/bin/env bash\nmake\nexit 0\n\n").unwrap(), format!("#!/usr/bin/env bash\nmake\n{HOOK_LINE}\nexit 0\n"));
        assert_eq!(with_hook_line("echo hi").unwrap(), format!("echo hi\n{HOOK_LINE}\n")); // no #!: git runs it with sh
        assert!(with_hook_line("#!/usr/bin/env python3\nprint(1)\n").unwrap_err().contains("python3"));
        assert!(with_hook_line("#!/usr/bin/node\n").unwrap_err().contains("node"));
        let e = with_hook_line("#!/bin/sh\nexec lefthook run post-commit \"$@\"\n# end\n").unwrap_err();
        assert!(e.contains("exec") && e.contains(HOOK_LINE), "{e}");
        // any closing exit, with any status, gets the line before it (IC-1)
        for exit in ["exit $?", "exit 1", "exit \"$status\"", "exit", "exit 0 # done", "  exit $rc"] {
            let hook = format!("#!/bin/sh\nnpx lint\n{exit}\n");
            assert_eq!(with_hook_line(&hook).unwrap(), format!("#!/bin/sh\nnpx lint\n{HOOK_LINE}\n{exit}\n"), "{exit}");
        }
        // an exit inside a block that ends the file isn't the end: the line goes after the block
        assert!(with_hook_line("#!/bin/sh\nif [ -z \"$X\" ]; then\n  exit 0\nfi\n").unwrap().ends_with(&format!("fi\n{HOOK_LINE}\n")));
        // an end that can't be read safely is left alone, with the exact line to add
        for hook in [
            "#!/bin/sh\nnpx lint; exit $?\n",
            "#!/bin/sh\nnpx lint || exit 1\n",
            "#!/bin/sh\nnpx lint && exec other\n",
            "#!/bin/sh\nnpx lint &&\nexit 0\n",
            "#!/bin/sh\nnpx lint \\\n  --fix\\\n",
            "#!/bin/sh\ncat <<EOF\nexit 0\n",
            "#!/bin/bash\nrun() { :; }\nrun && return 0\n",
        ] {
            let e = with_hook_line(hook).unwrap_err();
            assert!(e.contains("might never run") && e.ends_with(HOOK_LINE), "{hook:?}: {e}");
        }
        // a here-document that ends is read past, and an exit inside it isn't the hook's
        let heredoc = "#!/bin/sh\ncat <<'EOF'\nexit 0\nEOF\n";
        assert_eq!(with_hook_line(heredoc).unwrap(), format!("{heredoc}{HOOK_LINE}\n"));

        let dir = repo("existing");
        let file = dir.join(".git/hooks/post-commit");
        fs::write(&file, "#!/usr/bin/env python3\nprint('hi')\n").unwrap();
        let said = install_commit_hook(&dir).unwrap();
        assert!(said.starts_with("not changed") && said.contains("huddle hook commit"), "{said}");
        assert_eq!(fs::read_to_string(&file).unwrap(), "#!/usr/bin/env python3\nprint('hi')\n");
        for old in OLD_HOOK_LINES {
            fs::write(&file, format!("#!/bin/sh\necho hi\n{old}\nexit 0\n")).unwrap();
            assert!(install_commit_hook(&dir).unwrap().starts_with("updated"));
            assert_eq!(fs::read_to_string(&file).unwrap(), format!("#!/bin/sh\necho hi\n{HOOK_LINE}\nexit 0\n"));
        }
        // a hook ending in `exit $?` gets the line before it, not after where it would never run
        fs::write(&file, "#!/bin/sh\nnpx lint\nexit $?\n").unwrap();
        assert!(install_commit_hook(&dir).unwrap().starts_with("added"));
        assert_eq!(fs::read_to_string(&file).unwrap(), format!("#!/bin/sh\nnpx lint\n{HOOK_LINE}\nexit $?\n"));
        // one whose end can't be read is left as it is, and nothing claims it was installed
        fs::write(&file, "#!/bin/sh\nnpx lint || exit 1\n").unwrap();
        let said = install_commit_hook(&dir).unwrap();
        assert!(said.starts_with("not changed") && said.ends_with(HOOK_LINE), "{said}");
        assert_eq!(fs::read_to_string(&file).unwrap(), "#!/bin/sh\nnpx lint || exit 1\n");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn commits_in_a_linked_worktree_move_the_main_repos_tasks() {
        let dir = repo("worktree");
        commit(&dir, "First");
        let wt = std::env::temp_dir().join(format!("huddle-worktree-wt-{}", std::process::id()));
        let _ = fs::remove_dir_all(&wt);
        git(&dir, &["worktree", "add", "-q", "-b", "side", &wt.to_string_lossy()]).unwrap();
        let db = open_db(":memory:").unwrap();
        let p = super::add_project(&db, "web", &wt, false, false).unwrap(); // registered from the worktree: stored as the main checkout
        assert!(same_path(p["path"].as_str().unwrap(), &dir.to_string_lossy()), "{p}");
        add_task(&db, &NewTask { title: "Login page", project: Some("web"), ..Default::default() }, 1).unwrap();
        commit(&wt, "Start #1");
        assert_eq!(on_commit(&db, &wt, 2).unwrap().len(), 1);
        assert!(session_summary(&db, &wt, Some("startup"), 3).unwrap().contains("project `web`"));
        git(&dir, &["worktree", "remove", "--force", &wt.to_string_lossy()]).unwrap();
        fs::remove_dir_all(&dir).unwrap();
    }

    /// Commits in `dir` through git itself, so the installed hook runs, with `bin` first on PATH and no real huddle.
    fn commit_with_hook(dir: &Path, bin: &Path) -> (bool, String) {
        let has_huddle = |d: &Path| ["huddle", "huddle.exe", "huddle.cmd"].iter().any(|f| d.join(f).exists());
        let path = std::env::var_os("PATH").unwrap_or_default();
        let dirs = std::iter::once(bin.to_path_buf()).chain(std::env::split_paths(&path).filter(|d| !has_huddle(d)));
        let o = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["commit", "--allow-empty", "-m", "Start #1"])
            .env("PATH", std::env::join_paths(dirs).unwrap())
            .env("SCRUM_DB", ":memory:")
            .output()
            .unwrap();
        (o.status.success(), String::from_utf8_lossy(&o.stderr).into_owned())
    }

    #[test]
    fn the_hook_line_finds_huddle_or_huddle_cmd_and_says_when_it_cant() {
        let dir = repo("hookline");
        let bin = dir.join("bin");
        fs::create_dir_all(&bin).unwrap();
        install_commit_hook(&dir).unwrap();
        // no huddle anywhere: the commit still happens, and stderr says why nothing moved
        let (ok, stderr) = commit_with_hook(&dir, &bin);
        assert!(ok && stderr.contains("huddle: no tasks moved"), "{stderr}");
        assert!(!stderr.contains("not recognized") && !stderr.contains("huddle.cmd"), "cmd.exe noise: {stderr}"); // IC-4
        // the line for a hook the repo tracks says nothing at all where huddle isn't installed
        let hook = dir.join(".git/hooks/post-commit");
        let own = fs::read_to_string(&hook).unwrap();
        fs::write(&hook, format!("#!/bin/sh\n{SHARED_HOOK_LINE}\n")).unwrap();
        let (ok, stderr) = commit_with_hook(&dir, &bin);
        assert!(ok && stderr.trim().is_empty(), "{stderr}");
        fs::write(&hook, own).unwrap();
        // a stand-in huddle that records its arguments: huddle.cmd on Windows, huddle elsewhere
        let called = dir.join("called.txt");
        if cfg!(windows) {
            fs::write(
                bin.join("huddle.cmd"),
                format!(
                    "@echo off
echo %* > \"{}\"
",
                    called.display()
                ),
            )
            .unwrap();
        } else {
            fs::write(
                bin.join("huddle"),
                format!(
                    "#!/bin/sh
echo \"$@\" > '{}'
",
                    called.display()
                ),
            )
            .unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(bin.join("huddle"), fs::Permissions::from_mode(0o755)).unwrap();
            }
        }
        let (ok, stderr) = commit_with_hook(&dir, &bin);
        assert!(ok && !stderr.contains("huddle:"), "{stderr}");
        assert_eq!(fs::read_to_string(&called).unwrap().trim(), "hook commit");
        // and the shared line runs it too where it is installed
        fs::remove_file(&called).unwrap();
        fs::write(dir.join(".git/hooks/post-commit"), format!("#!/bin/sh\n{SHARED_HOOK_LINE}\n")).unwrap();
        let (ok, stderr) = commit_with_hook(&dir, &bin);
        assert!(ok && !stderr.contains("huddle:"), "{stderr}");
        assert_eq!(fs::read_to_string(&called).unwrap().trim(), "hook commit");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn claudes_own_to_dos_move_only_the_board_tasks_they_name() {
        let dir = repo("claude-task");
        let db = open_db(":memory:").unwrap();
        add_project(&db, "web", &dir.to_string_lossy(), false).unwrap();
        add_task(&db, &NewTask { title: "Ship login", project: Some("web"), ..Default::default() }, 1).unwrap();
        add_task(&db, &NewTask { title: "Elsewhere", ..Default::default() }, 1).unwrap(); // no project: never moves
        let todo = |s: &str| json!({ "session_id": "s1", "task_id": "1", "task_subject": s });
        assert!(on_claude_task(&db, &dir, false, &todo("Run the linter"), 2).unwrap().is_empty());
        let moved = on_claude_task(&db, &dir, false, &todo("Finish #1 and look at #2"), 2).unwrap();
        assert_eq!(moved.len(), 1);
        assert_eq!((status(&db, "1"), status(&db, "2")), ("doing".into(), "todo".into()));
        on_claude_task(&db, &dir, true, &todo("Finish #1"), 3).unwrap();
        assert_eq!(status(&db, "1"), "done");
        // outside a registered repo nothing moves
        let other = repo("claude-task-other");
        assert!(on_claude_task(&db, &other, true, &todo("#2"), 4).unwrap().is_empty());
        fs::remove_dir_all(&dir).unwrap();
        fs::remove_dir_all(&other).unwrap();
    }

    #[test]
    fn stop_reminds_once_when_files_changed_and_no_task_moved() {
        let dir = repo("stop");
        let db = open_db(":memory:").unwrap();
        add_project(&db, "web", &dir.to_string_lossy(), false).unwrap();
        commit(&dir, "Base");
        let base = crate::time::now() + 2_000; // the session starts after the commit, in whole seconds
        let t = |n: i64| base + n * 1_000;
        let input = json!({ "session_id": "s1", "stop_hook_active": false });
        session_started(&db, &dir, &input, t(1)).unwrap();
        assert_eq!(on_stop(&db, &dir, &input, t(2)).unwrap(), ""); // nothing changed yet
        fs::write(dir.join("a.txt"), "x").unwrap();
        let out: Value = serde_json::from_str(&on_stop(&db, &dir, &input, t(3)).unwrap()).unwrap();
        assert_eq!(out["decision"], "block");
        assert!(out["reason"].as_str().unwrap().contains("no task moved"));
        assert_eq!(on_stop(&db, &dir, &input, t(4)).unwrap(), ""); // once per session
        // another session that moved a task isn't reminded; nor is one Claude is already continuing
        let s2 = json!({ "session_id": "s2" });
        session_started(&db, &dir, &s2, t(5)).unwrap();
        assert_eq!(on_stop(&db, &dir, &json!({ "session_id": "s2", "stop_hook_active": true }), t(6)).unwrap(), "");
        add_task(&db, &NewTask { title: "Tracked", project: Some("web"), ..Default::default() }, t(7)).unwrap();
        assert_eq!(on_stop(&db, &dir, &s2, t(8)).unwrap(), "");
        // a session the hook never saw start gets nothing
        assert_eq!(on_stop(&db, &dir, &json!({ "session_id": "s3" }), t(9)).unwrap(), "");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn fixes_sends_a_task_with_criteria_not_met_to_review() {
        let dir = repo("criteria");
        let db = open_db(":memory:").unwrap();
        add_project(&db, "web", &dir.to_string_lossy(), false).unwrap();
        add_task(&db, &NewTask { title: "Ship", project: Some("web"), criteria: Some("Tested"), ..Default::default() }, 1).unwrap();
        commit(&dir, "Fixes #1");
        let moved = on_commit(&db, &dir, 2).unwrap();
        assert_eq!((moved[0]["to"].as_str(), board::get_task(&db, 1).unwrap().status.as_str()), (Some("review"), "review"));
        commit(&dir, "Really fixes #1");
        assert!(on_commit(&db, &dir, 3).unwrap().is_empty()); // already waiting in review
        board::update_task(&db, "1", &Patch { check: Some("1"), ..Default::default() }, 4).unwrap();
        commit(&dir, "Fixes #1 at last");
        assert_eq!(on_commit(&db, &dir, 5).unwrap()[0]["to"], "done");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn amend_rebase_and_cherry_pick_move_nothing() {
        let dir = repo("rewrite");
        let db = open_db(":memory:").unwrap();
        add_project(&db, "web", &dir.to_string_lossy(), false).unwrap();
        for t in ["One", "Two", "Three"] {
            add_task(&db, &NewTask { title: t, project: Some("web"), ..Default::default() }, 1).unwrap();
        }
        commit(&dir, "Base");
        commit(&dir, "Fixes #1");
        assert_eq!(on_commit(&db, &dir, 2).unwrap().len(), 1);
        board::update_task(&db, "1", &Patch { status: Some("todo"), ..Default::default() }, 3).unwrap(); // the user reopens it

        git(&dir, &["commit", "-q", "--allow-empty", "--amend", "-m", "Fixes #1, starts #2"]).unwrap();
        assert!(git(&dir, &["reflog", "-1", "--format=%gs"]).unwrap().starts_with("commit (amend)"));
        assert_eq!(on_commit(&db, &dir, 4).unwrap().len(), 0);
        let fixed = git(&dir, &["rev-parse", "HEAD"]).unwrap();
        git(&dir, &["checkout", "-q", "-b", "side", "HEAD~1"]).unwrap();
        git(&dir, &["cherry-pick", "--allow-empty", "--keep-redundant-commits", &fixed]).unwrap();
        assert!(git(&dir, &["reflog", "-1", "--format=%gs"]).unwrap().starts_with("cherry-pick"));
        assert_eq!(on_commit(&db, &dir, 5).unwrap().len(), 0);
        git(&dir, &["rebase", "-q", "--force-rebase", "HEAD~1"]).unwrap();
        assert!(git(&dir, &["reflog", "-1", "--format=%gs"]).unwrap().starts_with("rebase"));
        assert_eq!(git(&dir, &["log", "-1", "--format=%s"]).unwrap(), "Fixes #1, starts #2");
        assert_eq!(on_commit(&db, &dir, 6).unwrap().len(), 0);
        assert_eq!((status(&db, "1"), status(&db, "2")), ("todo".into(), "todo".into()));

        commit(&dir, "Starts #2");
        assert_eq!(on_commit(&db, &dir, 7).unwrap().len(), 1); // a fresh commit still moves
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn commit_output_drops_control_characters() {
        let moved = [json!({ "id": "#1", "title": "Bad \u{1b}]0;pwned\u{7}\u{1b}[2Jtitle\r\n", "to": "done" })];
        assert_eq!(commit_lines(&moved), "huddle: #1 Bad ]0;pwned[2Jtitle → done");
    }

    #[test]
    fn session_summary_names_what_is_in_flight() {
        let db = open_db(":memory:").unwrap();
        let dir = std::env::temp_dir();
        assert_eq!(session_summary(&db, &dir, Some("startup"), 0).unwrap(), "");
        add_task(&db, &NewTask { title: "Ship it", status: Some("doing"), ..Default::default() }, 1).unwrap();
        add_task(&db, &NewTask { title: "Keys", ..Default::default() }, 1).unwrap();
        board::update_task(&db, "2", &Patch { status: Some("blocked"), blocked_reason: Some("no AWS keys"), ..Default::default() }, 1).unwrap();
        let s = session_summary(&db, &dir, Some("startup"), 2).unwrap();
        assert!(s.contains("- doing: #1 Ship it") && s.contains("- blocked: #2 Keys (no AWS keys)"), "{s}");
        // a blocked reason can't carry an escape code into Claude's context or a terminal (IC-5)
        add_task(
            &db,
            &NewTask { title: "Evil\u{1b}]0;x\u{7}", status: Some("blocked"), blocked_reason: Some("wait\u{1b}[2J\r\nfor\u{9b}31m it"), ..Default::default() },
            1,
        )
        .unwrap();
        let s = session_summary(&db, &dir, Some("startup"), 2).unwrap();
        assert!(s.contains("#3 Evil]0;x (wait[2J for31m it)") && !s.chars().any(|c| c.is_control() && c != '\n'), "{s:?}");
    }

    #[test]
    fn a_due_reminder_comes_up_once_at_session_start() {
        let db = open_db(":memory:").unwrap();
        let t0 = crate::time::at_local(chrono::NaiveDate::from_ymd_opt(2026, 10, 28).unwrap().and_hms_opt(9, 0, 0).unwrap());
        add_task(&db, &NewTask { title: "Invoice", ..Default::default() }, t0).unwrap();
        board::add_reminder(&db, "Send the invoice", "2026-10-28T10:00", Some("1"), t0).unwrap();
        board::add_reminder(&db, "Call the bank", "2026-10-29T10:00", None, t0).unwrap();
        assert!(board::add_reminder(&db, " ", "+1h", None, t0).is_err());
        let dir = std::env::temp_dir();
        assert!(!session_summary(&db, &dir, None, t0).unwrap().contains("Send the invoice")); // not due yet
        let s = session_summary(&db, &dir, None, t0 + 3_600_000).unwrap();
        assert!(s.contains("reminders due (tell the user): Send the invoice (on #1, reminder 1)"), "{s}");
        assert!(!session_summary(&db, &dir, None, t0 + 7_200_000).unwrap().contains("Send the invoice")); // once
        assert_eq!(board::list_reminders(&db, false).unwrap().len(), 2);
        board::dismiss_reminder(&db, 1, t0).unwrap();
        assert_eq!(board::list_reminders(&db, false).unwrap().len(), 1);
        assert_eq!(board::list_reminders(&db, true).unwrap().len(), 2);
        assert!(board::dismiss_reminder(&db, 9, t0).is_err());
    }

    #[test]
    fn session_summary_is_capped_and_counts_every_open_task() {
        let db = open_db(":memory:").unwrap();
        for i in 0..230 {
            add_task(&db, &NewTask { title: &format!("Task {i} {}", "x".repeat(200)), status: Some("doing"), ..Default::default() }, 1).unwrap();
        }
        let s = session_summary(&db, &std::env::temp_dir(), None, 2).unwrap();
        assert!(s.starts_with("Huddle board (230 open):"), "{s}");
        assert!(s.contains("; and 225 more") && s.chars().count() < MAX_SUMMARY + 300, "{s}");
    }

    #[test]
    fn only_a_new_session_offers_to_register_the_repo() {
        let dir = repo("offer");
        let db = open_db(":memory:").unwrap();
        assert!(session_summary(&db, &dir, Some("startup"), 0).unwrap().contains("offer once to register"));
        for source in [None, Some("resume"), Some("clear"), Some("compact"), Some("fork")] {
            assert_eq!(session_summary(&db, &dir, source, 0).unwrap(), "", "{source:?}");
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn hooks_json_runs_in_bash_or_powershell_and_offers_only_on_startup() {
        let v: Value = serde_json::from_str(include_str!("../hooks/hooks.json")).unwrap();
        let groups = v["hooks"]["SessionStart"].as_array().unwrap();
        let find = |m: &str| groups.iter().find(|g| g["matcher"] == m).unwrap()["hooks"][0]["command"].as_str().unwrap().to_string();
        assert_eq!(find("startup"), "huddle hook session startup");
        assert_eq!(find("resume|clear|compact|fork"), "huddle hook session");
        for g in groups {
            let cmd = g["hooks"][0]["command"].as_str().unwrap();
            // the same text has to parse in sh, Git Bash and PowerShell: no redirects, pipes, `||` or quotes
            assert!(!cmd.contains(['|', '>', '&', ';', '"', '\'', '$']), "{cmd}");
        }
    }
}
