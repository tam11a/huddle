//! Pull requests on GitHub, read with the `gh` CLI. This is huddle's only network call, so it runs only when the
//! config says `github = true`: from `huddle sync`, and from the session hook for the folder's own project.

use crate::board::{self, Ran, Result, err, run_for};
use crate::hooks::{Act, apply, branch_ref, project_for, refs};
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// How long all of one sync's `gh` calls may take, so a slow network can't hold up a session start.
const LIMIT: Duration = Duration::from_secs(6);

/// How a pull-request event reads in `sync` and in stand-up facts.
pub fn what(kind: &str) -> &'static str {
    match kind {
        "pr.open" => "opened",
        "pr.merge" => "merged",
        _ => "reviewed",
    }
}

fn ms(v: &Value) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(v.as_str()?).ok().map(|t| t.timestamp_millis())
}

/// Whether an event of this kind was already recorded for this pull request (and, for a review, this moment).
fn seen(db: &Connection, kind: &str, slug: &str, number: i64, at: Option<i64>) -> Result<bool> {
    Ok(db.query_row(
        "SELECT EXISTS (SELECT 1 FROM events WHERE type = ?1 AND json_extract(payload, '$.project') = ?2
             AND json_extract(payload, '$.number') = ?3 AND (?4 IS NULL OR created_at = ?4))",
        params![kind, slug, number, at],
        |r| r.get(0),
    )?)
}

/// Applies pull requests `gh pr list` gave for project `slug` to the board. Each opening, merge and review by `me`
/// since `since` is recorded once, as an event at the time it happened on GitHub, for stand-ups. Only `me`'s own
/// pull requests move tasks: opened, a task it names (#12, or a branch like 12-fix-login) goes to review (doing,
/// while a draft); merged, it's finished. "refs #12" only links it. Returns (tasks moved, pull-request events).
pub fn apply_prs(db: &Connection, slug: &str, me: &str, prs: &[Value], since: i64, now: i64) -> Result<(Vec<Value>, Vec<Value>)> {
    let (mut moved, mut events) = (vec![], vec![]);
    for pr in prs {
        let Some(number) = pr["number"].as_i64() else { continue };
        let title = pr["title"].as_str().unwrap_or_default();
        let base = json!({ "project": slug, "number": number, "title": title, "url": pr["url"] });
        let mut record = |kind: &str, at: i64, extra: Value| -> Result<bool> {
            let review_at = (kind == "pr.review").then_some(at);
            if at < since || seen(db, kind, slug, number, review_at)? {
                return Ok(false);
            }
            let mut payload = base.clone();
            if let (Some(p), Some(x)) = (payload.as_object_mut(), extra.as_object()) {
                p.extend(x.clone());
            }
            board::log_event(db, kind, None, payload.clone(), at)?;
            payload["what"] = json!(what(kind));
            events.push(payload);
            Ok(true)
        };
        for r in pr["reviews"].as_array().into_iter().flatten().filter(|r| r["author"]["login"] == me) {
            if let Some(at) = ms(&r["submittedAt"]) {
                record("pr.review", at, json!({ "state": r["state"] }))?;
            }
        }
        if pr["author"]["login"] != me {
            continue;
        }
        let opened = ms(&pr["createdAt"]).is_some_and(|at| record("pr.open", at, json!({})).unwrap_or(false));
        let merged = pr["state"] == "MERGED" && ms(&pr["mergedAt"]).is_some_and(|at| record("pr.merge", at, json!({})).unwrap_or(false));
        if !opened && !merged {
            continue;
        }
        let mut found = refs(&format!("{title}\n\n{}", pr["body"].as_str().unwrap_or_default()));
        if let Some(n) = pr["headRefName"].as_str().and_then(branch_ref)
            && !found.iter().any(|r| r.0 == n)
        {
            found.push((n, Act::Start));
        }
        // shortcut: a draft marked ready later isn't seen (no event for it); the merge still finishes its task
        let draft = pr["isDraft"] == true;
        for (id, act) in found {
            let act = match act {
                Act::Link if opened => Act::Link,
                Act::Link => continue,
                _ if merged => Act::Close,
                _ if draft => Act::Start,
                _ => Act::Review,
            };
            let source = json!({ "pr": number, "url": pr["url"] });
            moved.extend(apply(db, slug, id, act, &source, now)?);
        }
    }
    Ok((moved, events))
}

fn gh(args: &[&str], dir: Option<&str>, started: Instant) -> Result<String> {
    let mut cmd = Command::new("gh");
    cmd.args(args).stdin(Stdio::null()).env("GH_PROMPT_DISABLED", "1");
    if let Some(d) = dir {
        cmd.current_dir(d);
    }
    match run_for(&mut cmd, LIMIT.saturating_sub(started.elapsed())) {
        Ran::Out(o) => Ok(o),
        Ran::NoGit => err("gh isn't installed or isn't on PATH; install the GitHub CLI, or set github = false"),
        Ran::TimedOut => err(format!("gh took over {} s, so pull requests weren't read", LIMIT.as_secs())),
        Ran::Failed => err(format!("gh {} failed: is it signed in (gh auth login), and is this a GitHub repo?", args[..2.min(args.len())].join(" "))),
    }
}

/// Reads pull requests for every registered project, or only the one `dir` belongs to, and applies them. The first
/// sync of a project only sets where later ones start, so old pull requests that named GitHub issues move nothing.
pub fn sync(db: &Connection, dir: Option<&Path>, now: i64) -> Result<Value> {
    if !crate::config::get().github {
        return err("GitHub is off: set github = true in the config (huddle config) to let huddle run gh");
    }
    let projects: Vec<(String, String)> = match dir {
        Some(d) => {
            let Some(slug) = project_for(db, d)? else { return Ok(json!({ "moved": [], "pull_requests": [], "warnings": [] })) };
            board::list_projects(db)?.into_iter().filter(|p| p.0 == slug).collect()
        }
        None => board::list_projects(db)?,
    };
    let started = Instant::now();
    let me = gh(&["api", "user", "--jq", ".login"], None, started)?.trim().to_string();
    let (mut moved, mut events, mut warnings) = (vec![], vec![], vec![]);
    for (slug, path) in projects {
        let since: Option<i64> =
            db.query_row("SELECT MAX(created_at) FROM events WHERE type = 'github.sync' AND json_extract(payload, '$.project') = ?1", [&slug], |r| r.get(0))?;
        let Some(since) = since else {
            board::log_event(db, "github.sync", None, json!({ "project": slug, "first": true }), now)?;
            warnings.push(format!("{slug}: first sync; pull requests from now on will move tasks"));
            continue;
        };
        let day = crate::time::iso_date(since - crate::time::DAY);
        let search = format!("involves:@me updated:>={day}");
        let fields = "number,title,body,headRefName,state,isDraft,createdAt,mergedAt,url,author,reviews";
        let out = match gh(&["pr", "list", "--state", "all", "--limit", "100", "--search", &search, "--json", fields], Some(&path), started) {
            Ok(o) => o,
            Err(e) => {
                warnings.push(format!("{slug}: {}", e.0));
                continue;
            }
        };
        let prs: Vec<Value> = serde_json::from_str(&out).unwrap_or_default();
        board::tx(db, || {
            let (m, e) = apply_prs(db, &slug, &me, &prs, since, now)?;
            moved.extend(m);
            events.extend(e);
            board::log_event(db, "github.sync", None, json!({ "project": slug }), now)
        })?;
    }
    Ok(json!({ "moved": moved, "pull_requests": events, "warnings": warnings }))
}

/// A GitHub issue's title and body for a task: its description, then its acceptance criteria as a checklist.
pub fn issue_text(t: &board::Task) -> (String, String) {
    let mut body = t.description.trim().to_string();
    if !t.criteria.is_empty() {
        let list: Vec<String> = t.criteria.iter().map(|(c, met)| format!("- [{}] {c}", if *met { "x" } else { " " })).collect();
        body = format!("{body}\n\n**Acceptance criteria**\n\n{}", list.join("\n")).trim().to_string();
    }
    (t.title.clone(), format!("{body}\n\n_From huddle task {}._", board::fmt_id(t.id)).trim().to_string())
}

/// Opens a GitHub issue from a task in its project's repo (`gh issue create`), and links the task to it with a note.
/// The user's own command, one task at a time: it writes to GitHub, so it never runs on its own.
pub fn create_issue(db: &Connection, r: &str, now: i64) -> Result<Value> {
    if !crate::config::get().github {
        return err("GitHub is off: set github = true in the config (huddle config) to let huddle run gh");
    }
    let t = board::get_task(db, board::parse_id(r)?)?;
    let Some(slug) = t.project.clone() else { return err(format!("{} has no project, so huddle doesn't know which repo to open the issue in", board::fmt_id(t.id))) };
    let Some((_, path)) = board::list_projects(db)?.into_iter().find(|p| p.0 == slug) else { return err(format!("there's no project {slug}")) };
    let (title, body) = issue_text(&t);
    let url = gh(&["issue", "create", "--title", &title, "--body", &body], Some(&path), Instant::now())?.trim().to_string();
    board::add_note(db, &format!("GitHub issue: {url}"), None, Some(&t.id.to_string()), None, now)?;
    board::log_event(db, "task.link", Some(t.id), json!({ "issue": url }), now)?;
    Ok(json!({ "id": board::fmt_id(t.id), "title": t.title, "issue": url }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::{Filter, NewTask, add_project, add_task, facts, open_db};

    fn status(db: &Connection, id: &str) -> String {
        board::list_tasks(db, &Filter { status: Some("all"), query: Some(id), ..Default::default() }, 0).unwrap().remove(0).status
    }
    fn pr(number: i64, title: &str, branch: &str, state: &str, created: &str, merged: Option<&str>, author: &str) -> Value {
        json!({ "number": number, "title": title, "body": "", "headRefName": branch, "state": state, "isDraft": false,
            "createdAt": created, "mergedAt": merged, "url": format!("https://github.com/o/r/pull/{number}"),
            "author": { "login": author }, "reviews": [] })
    }

    #[test]
    fn a_pull_request_sends_its_task_to_review_and_merging_it_finishes_it() {
        let db = open_db(":memory:").unwrap();
        add_project(&db, "web", "/nowhere", false).unwrap();
        for t in ["Login page", "Search", "Linked only", "Checked", "Someone else's"] {
            let criteria = (t == "Checked").then_some("Tested on a phone");
            add_task(&db, &NewTask { title: t, project: Some("web"), criteria, ..Default::default() }, 1).unwrap();
        }
        let since = ms(&json!("2026-12-01T00:00:00Z")).unwrap();
        let now = since + 10 * crate::time::DAY;
        let open = [
            pr(41, "Add the login page", "1-login", "OPEN", "2026-12-02T10:00:00Z", None, "me"),
            json!({ "number": 42, "title": "Search", "body": "Fixes #2, refs #3", "headRefName": "search", "state": "OPEN", "isDraft": false,
                "createdAt": "2026-12-02T11:00:00Z", "mergedAt": null, "url": "u", "author": { "login": "me" }, "reviews": [] }),
            pr(43, "Old work, fixes #4", "x", "MERGED", "2026-11-01T10:00:00Z", Some("2026-11-02T10:00:00Z"), "me"), // before the sync started
            pr(44, "Theirs, fixes #5", "5-theirs", "OPEN", "2026-12-02T12:00:00Z", None, "them"),
        ];
        let (moved, events) = apply_prs(&db, "web", "me", &open, since, now).unwrap();
        assert_eq!(moved.len(), 3, "{moved:?}"); // #1 and #2 to review, #3 linked
        assert_eq!(
            (status(&db, "1"), status(&db, "2"), status(&db, "3"), status(&db, "4"), status(&db, "5")),
            ("review".into(), "review".into(), "todo".into(), "todo".into(), "todo".into())
        );
        assert_eq!(moved[2]["linked"]["pr"], 42);
        assert_eq!(events.len(), 2);
        // the same pull requests again change nothing
        assert_eq!(apply_prs(&db, "web", "me", &open, since, now).unwrap(), (vec![], vec![]));

        // merged: done, or review when its criteria aren't met; my review of someone's pull request is recorded
        let mut theirs = pr(44, "Theirs", "z", "OPEN", "2026-12-02T12:00:00Z", None, "them");
        theirs["reviews"] = json!([{ "author": { "login": "me" }, "state": "APPROVED", "submittedAt": "2026-12-03T09:00:00Z" }]);
        let merged = [
            pr(41, "Add the login page", "1-login", "MERGED", "2026-12-02T10:00:00Z", Some("2026-12-03T10:00:00Z"), "me"),
            pr(45, "Phone check, fixes #4", "y", "MERGED", "2026-12-03T08:00:00Z", Some("2026-12-03T11:00:00Z"), "me"),
            theirs,
        ];
        let (moved, events) = apply_prs(&db, "web", "me", &merged, since, now).unwrap();
        assert_eq!((status(&db, "1"), status(&db, "4")), ("done".into(), "review".into()), "{moved:?}");
        let said: Vec<&str> = events.iter().map(|e| e["what"].as_str().unwrap()).collect();
        assert_eq!(said, ["merged", "opened", "merged", "reviewed"]); // 41 merged, 45 opened and merged, my review of 44

        let f = facts(&db, "week", ms(&json!("2026-12-04T12:00:00Z")).unwrap()).unwrap();
        let prs: Vec<(String, i64)> =
            f["pull_requests"].as_array().unwrap().iter().map(|p| (p["what"].as_str().unwrap().into(), p["number"].as_i64().unwrap())).collect();
        assert!(prs.contains(&("reviewed".into(), 44)) && prs.contains(&("merged".into(), 41)) && prs.contains(&("opened".into(), 42)), "{prs:?}");
    }

    #[test]
    fn sync_and_issues_refuse_while_github_is_off() {
        let db = open_db(":memory:").unwrap();
        assert!(sync(&db, None, 0).unwrap_err().0.contains("github = true"));
        add_task(&db, &NewTask { title: "Login", ..Default::default() }, 1).unwrap();
        assert!(create_issue(&db, "1", 2).unwrap_err().0.contains("github = true"));
    }

    #[test]
    fn an_issue_carries_the_description_and_criteria() {
        let db = open_db(":memory:").unwrap();
        let nt = NewTask { title: "Login", description: Some("Email and password."), criteria: Some("Works on a phone\nHas tests"), ..Default::default() };
        add_task(&db, &nt, 1).unwrap();
        board::update_task(&db, "1", &board::Patch { check: Some("2"), ..Default::default() }, 2).unwrap();
        let (title, body) = issue_text(&board::get_task(&db, 1).unwrap());
        assert_eq!(title, "Login");
        assert_eq!(body, "Email and password.\n\n**Acceptance criteria**\n\n- [ ] Works on a phone\n- [x] Has tests\n\n_From huddle task #1._");
    }
}
