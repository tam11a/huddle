// Hooks that keep the board true without anyone asking: a git post-commit hook, and a summary for Claude Code's session start.
use crate::board::{self, Filter, Patch, Result, Task, err, fmt_id, same_path};
use crate::time::start_of_day;
use rusqlite::Connection;
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const CLOSE: [&str; 10] = ["fix", "fixes", "fixed", "close", "closes", "closed", "resolve", "resolves", "resolved", "done"];
/// The line huddle adds to a post-commit hook. Git for Windows runs hooks in its own sh, where `huddle` finds huddle.exe
/// but a huddle.cmd can only run through cmd.exe (with MSYS path conversion off, so `/c` stays `/c`). huddle's own
/// errors and a missing huddle show on stderr; the commit stands either way.
pub const HOOK_LINE: &str = r#"if command -v huddle >/dev/null 2>&1; then huddle hook commit; elif command -v cmd.exe >/dev/null 2>&1; then MSYS_NO_PATHCONV=1 MSYS2_ARG_CONV_EXCL='*' cmd.exe /c huddle.cmd hook commit; else false; fi || echo "huddle: no tasks moved (huddle failed or isn't on PATH)" >&2  # added by huddle: moves board tasks named in commits"#;
/// The line huddle 0.7 added; installing again swaps it for HOOK_LINE.
const OLD_HOOK_LINE: &str = "huddle hook commit || true  # added by huddle: moves board tasks named in commits";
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

/// Task refs in a commit message, in order, each with whether a closing word came first ("fixes #12, #13").
/// Skips a GitHub squash-merge suffix ("Title (#45)") on the subject line, links and code spans.
pub fn refs(msg: &str) -> Vec<(i64, bool)> {
    let mut out: Vec<(i64, bool)> = vec![];
    let mut closing = false;
    let text = without_links(&without_code(&without_squash_suffix(msg)));
    for w in text.split(|c: char| c.is_whitespace() || ",()[]".contains(c)).filter(|w| !w.is_empty()) {
        let w = w.trim_end_matches(['.', ':', ';', '!']).to_lowercase();
        match w.strip_prefix('#').and_then(|n| n.parse::<i64>().ok()) {
            Some(n) => match out.iter_mut().find(|r| r.0 == n) {
                Some(r) => r.1 |= closing,
                None => out.push((n, closing)),
            },
            None => closing = CLOSE.contains(&w.as_str()) || (closing && w == "and"),
        }
    }
    out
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
fn project_for(db: &Connection, dir: &Path) -> Result<Option<String>> {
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

/// Runs after a commit: "#12" starts that task (backlog/todo → doing), "fixes #12" finishes it.
/// Only tasks of the project registered for this repo move, so GitHub issue numbers elsewhere touch nothing.
pub fn on_commit(db: &Connection, dir: &Path, now: i64) -> Result<Vec<Value>> {
    let Some(slug) = project_for(db, dir)? else { return Ok(vec![]) };
    if !fresh_commit(dir) {
        return Ok(vec![]);
    }
    let msg = git(dir, &["log", "-1", "--format=%B"]).unwrap_or_default();
    let hash = git(dir, &["log", "-1", "--format=%h"]).unwrap_or_default();
    let mut moved = vec![];
    for (id, closes) in refs(&msg) {
        let f = Filter { status: Some("all"), project: Some(&slug), query: Some(&id.to_string()), ..Default::default() };
        let Some(t) = board::list_tasks(db, &f, now)?.pop() else { continue };
        let to = match (closes, t.status.as_str()) {
            (_, "done") => continue,
            (true, _) => "done",
            (false, "backlog" | "todo") => "doing",
            _ => continue,
        };
        board::update_task(db, &id.to_string(), &Patch { status: Some(to), ..Default::default() }, now)?;
        moved.push(json!({ "id": fmt_id(id), "title": t.title, "from": t.status, "to": to, "commit": hash }));
    }
    Ok(moved)
}

/// What the commit hook prints: one line per moved task, with control characters (escape codes) taken out of titles.
fn commit_lines(moved: &[Value]) -> String {
    let s = |v: &Value| board::printable(v.as_str().unwrap_or(""), false);
    moved.iter().map(|m| format!("huddle: {} {} → {}", s(&m["id"]), s(&m["title"]), s(&m["to"]))).collect::<Vec<_>>().join("\n")
}

/// The hook's interpreter from its `#!` line ("python3" for `#!/usr/bin/env python3`); None without one.
fn interpreter(hook: &str) -> Option<String> {
    let line = hook.lines().next()?.strip_prefix("#!")?;
    let mut words = line.split_whitespace();
    let name = |w: &str| w.rsplit(['/', '\\']).next().unwrap_or(w).trim_end_matches(".exe").to_string();
    let first = name(words.next().unwrap_or(""));
    Some(if first == "env" { words.find(|w| !w.starts_with('-') && !w.contains('=')).map(name).unwrap_or_default() } else { first })
}

/// The hook with huddle's line added at the end, or before a closing `exit 0`; Err says why it can't be added.
fn with_hook_line(hook: &str) -> std::result::Result<String, String> {
    if let Some(sh) = interpreter(hook).filter(|i| !SHELLS.contains(&i.as_str())) {
        return Err(format!(
            "runs with {}, not sh, so a line of sh can't go in it; have it run `huddle hook commit` after each commit",
            if sh.is_empty() { "an unknown program" } else { &sh }
        ));
    }
    let mut lines: Vec<&str> = hook.trim_end().lines().collect();
    let last = lines.iter().rposition(|l| !l.trim().is_empty() && !l.trim().starts_with('#'));
    match last.map(|i| (i, lines[i].trim())) {
        Some((_, l)) if l == "exec" || l.starts_with("exec ") || l.starts_with("exec\t") => {
            return Err(format!("ends with `exec`, so nothing after it runs; add this line before the exec: {HOOK_LINE}"));
        }
        Some((i, "exit 0" | "exit")) => lines.insert(i, HOOK_LINE),
        _ => lines.push(HOOK_LINE),
    }
    Ok(lines.join("\n") + "\n")
}

/// Adds the post-commit hook to a repo and says what it did. Uses `core.hooksPath` when it's inside the repo (husky's
/// generated `.husky/_` means `.husky/post-commit`); a hooks folder shared with other repos is left alone.
pub fn install_commit_hook(dir: &Path) -> Result<String> {
    let Some(r) = repo(dir) else { return Ok("not a git repo".into()) };
    let hooks = match git(&r.top, &["config", "--type=path", "core.hooksPath"]).filter(|p| !p.is_empty()) {
        Some(p) => {
            let p = abs(&r.top, &p);
            let husky = p.file_name().is_some_and(|n| n == "_") && p.parent().and_then(Path::file_name).is_some_and(|n| n == ".husky");
            if !within(&p, &r.top) && !within(&p, &r.git_dir) {
                return Ok(format!(
                    "not installed: core.hooksPath is {}, outside this repo, so other repos share it. To use it anyway, add this line to its post-commit: {HOOK_LINE}",
                    p.display()
                ));
            }
            if husky { p.parent().map_or(p.clone(), Path::to_path_buf) } else { p }
        }
        None => abs(&r.top, &git(&r.top, &["rev-parse", "--git-path", "hooks"]).unwrap_or(".git/hooks".into())),
    };
    let file = hooks.join("post-commit");
    let (text, said) = match fs::read_to_string(&file) {
        Ok(s) if s.contains(OLD_HOOK_LINE) => (s.replace(OLD_HOOK_LINE, HOOK_LINE), "updated huddle's line in the post-commit hook"),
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

/// `huddle hook commit`, or `huddle hook session [startup|resume|clear|compact|fork]`.
pub fn run(db: &Connection, which: Option<&str>, source: Option<&str>, now: i64) -> Result<String> {
    let dir = std::env::current_dir()?;
    match which {
        Some("commit") => Ok(commit_lines(&on_commit(db, &dir, now)?)),
        Some("session") => session_summary(db, &dir, source, now),
        _ => err("hook commit|session"),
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
        assert_eq!(refs("Start #3"), [(3, false)]);
        assert_eq!(refs("Fixes #12, #13 and #14; see #2."), [(12, true), (13, true), (14, true), (2, false)]);
        assert_eq!(refs("wip on #4 (closes #5)"), [(4, false), (5, true)]);
        assert_eq!(refs("PR#9 and issue 9"), []);
    }

    #[test]
    fn refs_skip_squash_suffixes_links_and_code() {
        assert_eq!(refs("Fix the login page, fixes #12 (#45)"), [(12, true)]);
        assert_eq!(refs("Add search (#45) (#46)\n\nStarts #3"), [(3, false)]);
        assert_eq!(refs("See https://github.com/o/r/issues/1#issuecomment-2 and http://x.dev/#7, fixes #8"), [(8, true)]);
        assert_eq!(refs("Set `color: #333` and\n```\nfixes #9\n```\nfixes #10"), [(10, true)]);
        assert_eq!(refs("Start [#12](https://x.dev/t/12)"), [(12, false)]);
        assert_eq!(refs("(#4) starts here\n\nand (#5)"), [(4, false), (5, false)]); // only a suffix on the subject line goes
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
    fn hooks_path_is_resolved_and_a_shared_one_left_alone() {
        let dir = repo("hookspath");
        git(&dir, &["config", "core.hooksPath", "githooks"]).unwrap();
        fs::create_dir_all(dir.join("src")).unwrap();
        assert!(install_commit_hook(&dir.join("src")).unwrap().starts_with("installed"));
        assert!(fs::read_to_string(dir.join("githooks/post-commit")).unwrap().contains(HOOK_LINE));
        assert!(!dir.join("src/githooks").exists());

        let shared = std::env::temp_dir().join(format!("huddle-shared-hooks-{}", std::process::id()));
        git(&dir, &["config", "core.hooksPath", &shared.to_string_lossy()]).unwrap();
        let said = install_commit_hook(&dir).unwrap();
        assert!(said.starts_with("not installed: core.hooksPath") && said.contains(HOOK_LINE), "{said}");
        assert!(!shared.exists());

        git(&dir, &["config", "core.hooksPath", "~/huddle-never-made"]).unwrap();
        assert!(install_commit_hook(&dir).unwrap().starts_with("not installed")); // ~ is the home folder, not a folder named ~
        assert!(!dir.join("~").exists());

        git(&dir, &["config", "core.hooksPath", ".husky/_"]).unwrap();
        assert!(install_commit_hook(&dir).unwrap().starts_with("installed"));
        assert!(fs::read_to_string(dir.join(".husky/post-commit")).unwrap().contains(HOOK_LINE));
        assert!(!dir.join(".husky/_/post-commit").exists());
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

        let dir = repo("existing");
        let file = dir.join(".git/hooks/post-commit");
        fs::write(&file, "#!/usr/bin/env python3\nprint('hi')\n").unwrap();
        let said = install_commit_hook(&dir).unwrap();
        assert!(said.starts_with("not changed") && said.contains("huddle hook commit"), "{said}");
        assert_eq!(fs::read_to_string(&file).unwrap(), "#!/usr/bin/env python3\nprint('hi')\n");
        fs::write(&file, format!("#!/bin/sh\necho hi\n{OLD_HOOK_LINE}\nexit 0\n")).unwrap();
        assert!(install_commit_hook(&dir).unwrap().starts_with("updated"));
        assert_eq!(fs::read_to_string(&file).unwrap(), format!("#!/bin/sh\necho hi\n{HOOK_LINE}\nexit 0\n"));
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
