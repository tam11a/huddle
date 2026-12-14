//! Updates from GitHub Releases. Once a day (unless `update_check = false`) a background thread asks GitHub for the
//! latest release, and the board, the session hook and `huddle upgrade check` say when it's newer. Updating reruns
//! the release's own installer, which picks the build for this machine and checks its SHA-256.

use crate::board::{self, Ran, Result, err, run_for};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

const LATEST: &str = "https://api.github.com/repos/tam11a/huddle/releases/latest";
const INSTALLER: &str = "https://github.com/tam11a/huddle/releases/latest/download/huddle-installer";
const DAY: i64 = 86_400_000;
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");

fn parts(v: &str) -> Option<(u64, u64, u64)> {
    let mut p = v.trim().trim_start_matches('v').split(['.', '-', '+']).map(|x| x.parse::<u64>().ok());
    Some((p.next()??, p.next()??, p.next()??))
}

/// Whether release `latest` ("v1.2.0") is newer than `current` ("1.1.3"); a tag that isn't a version never is.
pub fn newer(latest: &str, current: &str) -> bool {
    matches!((parts(latest), parts(current)), (Some(l), Some(c)) if l > c)
}

/// The latest release's version from GitHub, read with curl (on every supported system, and no HTTP client in huddle).
pub fn fetch_latest() -> Result<String> {
    let mut cmd = Command::new("curl");
    cmd.args(["-fsSL", "--max-time", "5", "-H", "Accept: application/vnd.github+json", "-H", "User-Agent: huddle", LATEST]).stdin(Stdio::null());
    let out = match run_for(&mut cmd, Duration::from_secs(6)) {
        Ran::Out(o) => o,
        Ran::NoGit => return err("curl isn't installed, so huddle can't ask GitHub for releases"),
        Ran::TimedOut => return err("GitHub didn't answer within 6 s"),
        Ran::Failed => return err("couldn't reach GitHub's releases (offline, or none published yet?)"),
    };
    let v: Value = serde_json::from_str(&out).unwrap_or_default();
    match v["tag_name"].as_str() {
        Some(t) => Ok(t.trim_start_matches('v').to_string()),
        None => err("GitHub's answer had no release version"),
    }
}

/// The last check: when, and the newest version GitHub named (from the last check that reached it).
fn last(db: &Connection) -> Result<(Option<i64>, Option<String>)> {
    let at: Option<i64> = db.query_row("SELECT MAX(created_at) FROM events WHERE type = 'update.check'", [], |r| r.get(0))?;
    let latest: Option<String> = db
        .query_row(
            "SELECT json_extract(payload, '$.latest') FROM events WHERE type = 'update.check' AND json_extract(payload, '$.latest') IS NOT NULL
             ORDER BY created_at DESC, id DESC LIMIT 1",
            [],
            |r| r.get(0),
        )
        .or_else(|e| if e == rusqlite::Error::QueryReturnedNoRows { Ok(None) } else { Err(e) })?;
    Ok((at, latest))
}

/// Records a check, failed or not, so a machine that's offline asks again tomorrow rather than at every start.
pub fn record(db: &Connection, got: &Result<String>, now: i64) -> Result<()> {
    let payload = match got {
        Ok(v) => json!({ "latest": v }),
        Err(e) => json!({ "error": e.0 }),
    };
    board::log_event(db, "update.check", None, payload, now)
}

/// A newer version than this one, as far as the last check knows.
pub fn available(db: &Connection) -> Option<String> {
    last(db).ok()?.1.filter(|l| newer(l, CURRENT))
}

/// Whether a check is due: on in the config, and none in the last day.
pub fn due(db: &Connection, now: i64) -> bool {
    crate::config::get().update_check && last(db).map(|(at, _)| at.is_none_or(|at| now - at >= DAY)).unwrap_or(false)
}

/// The daily check on its own thread with its own connection, so starting the board or the MCP server never waits
/// on the network. Leaves the old binary from a past update behind too.
pub fn check_in_background(file: String) {
    clean_old();
    // an in-memory board (the tests use one) has nowhere to remember a check, so it would ask at every start
    if file == ":memory:" {
        return;
    }
    std::thread::spawn(move || {
        let Ok(db) = board::open_db(&file) else { return };
        if due(&db, crate::time::now()) {
            let got = fetch_latest();
            let _ = record(&db, &got, crate::time::now());
        }
    });
}

/// Checks now: `huddle upgrade check`, and `c` on the board's settings screen.
pub fn check(db: &Connection, now: i64) -> Result<Value> {
    let got = fetch_latest();
    record(db, &got, now)?;
    let latest = got?;
    Ok(json!({ "current": CURRENT, "latest": latest, "newer": newer(&latest, CURRENT) }))
}

/// Where the installer puts huddle: `$CARGO_HOME/bin`, or `~/.cargo/bin`.
fn install_dir() -> Option<PathBuf> {
    let home = std::env::var_os("CARGO_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(|h| PathBuf::from(h).join(".cargo")))?;
    Some(home.join("bin"))
}

/// Whether the binary at `exe` is the one the installer replaces; one built from source elsewhere isn't.
fn installed_at(exe: &Path, dir: &Path) -> bool {
    let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    exe.parent().is_some_and(|p| real(p) == real(dir))
}

fn old_copy(exe: &Path) -> PathBuf {
    exe.with_extension("old")
}

/// Removes what an update left: the old binary can't be deleted while it runs (on Windows), so it goes next time.
fn clean_old() {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::fs::remove_file(old_copy(&exe));
    }
}

/// Updates huddle to the latest release by running its installer, its output on this terminal. The running binary
/// is moved aside first (a running program can't be overwritten on Linux or Windows, but can be renamed), and put
/// back if the installer fails. Refuses a copy the installer wouldn't replace, like one built from source.
pub fn install(db: &Connection, now: i64) -> Result<String> {
    let latest = match check(db, now) {
        Ok(v) if v["newer"] == true => v["latest"].as_str().unwrap_or_default().to_string(),
        Ok(_) => return Ok(format!("huddle {CURRENT} is the latest release")),
        Err(e) => return Err(e),
    };
    let exe = std::env::current_exe()?;
    let Some(dir) = install_dir() else { return err("can't tell where the installer puts huddle (no HOME or CARGO_HOME)") };
    if !installed_at(&exe, &dir) {
        return err(format!(
            "this huddle runs from {}, but the installer puts it in {}; update it the way you installed it (cargo install, or build from source)",
            exe.display(),
            dir.display()
        ));
    }
    let old = old_copy(&exe);
    let _ = std::fs::remove_file(&old);
    std::fs::rename(&exe, &old)?;
    let status = if cfg!(windows) {
        Command::new("powershell").args(["-ExecutionPolicy", "Bypass", "-c", &format!("irm {INSTALLER}.ps1 | iex")]).status()
    } else {
        Command::new("sh").args(["-c", &format!("curl --proto '=https' --tlsv1.2 -LsSf {INSTALLER}.sh | sh")]).status()
    };
    if !status.as_ref().is_ok_and(|s| s.success()) || !exe.exists() {
        let _ = std::fs::rename(&old, &exe);
        return err(format!("the installer didn't finish, so huddle {CURRENT} stays; run it by hand: see the README's Install section"));
    }
    board::log_event(db, "update.install", None, json!({ "from": CURRENT, "to": latest }), now)?;
    Ok(format!("huddle updated from {CURRENT} to {latest}. Restart the board, and Claude Code, to use it."))
}

/// What to say about a newer release, or nothing.
pub fn notice(db: &Connection) -> Option<String> {
    available(db).map(|v| format!("huddle {v} is out (this is {CURRENT}): run `huddle upgrade`, or press , then U on the board"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_by_number() {
        assert!(newer("v1.0.1", "1.0.0") && newer("1.10.0", "1.9.9") && newer("v2.0.0", "1.99.99"));
        assert!(!newer("v1.0.0", "1.0.0") && !newer("0.9.0", "1.0.0") && !newer("nightly", "1.0.0") && !newer("v1.0", "0.1.0"));
        assert!(newer("v1.2.0-rc.1", "1.1.0"));
    }

    #[test]
    fn a_check_is_remembered_a_day_and_a_failed_one_keeps_the_last_answer() {
        let db = board::open_db(":memory:").unwrap();
        assert!(due(&db, 1000) && available(&db).is_none());
        record(&db, &Ok("99.0.0".into()), 1000).unwrap();
        assert!(!due(&db, 1000 + DAY - 1) && due(&db, 1000 + DAY));
        assert_eq!(available(&db).as_deref(), Some("99.0.0"));
        record(&db, &err("offline"), 2000).unwrap(); // offline today: still says what it knew, and waits a day
        assert_eq!(available(&db).as_deref(), Some("99.0.0"));
        assert!(!due(&db, 2000 + DAY - 1));
        record(&db, &Ok(CURRENT.into()), 3000).unwrap(); // updated since: nothing to say
        assert!(available(&db).is_none() && notice(&db).is_none());
    }

    #[test]
    fn only_a_copy_in_the_install_folder_is_replaced() {
        let dir = std::env::temp_dir().join(format!("huddle-upd-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        assert!(installed_at(&dir.join("bin/huddle"), &dir.join("bin")));
        assert!(!installed_at(&dir.join("target/release/huddle"), &dir.join("bin")));
        assert_eq!(old_copy(Path::new("/x/huddle.exe")), Path::new("/x/huddle.old"));
        let _ = std::fs::remove_dir_all(dir);
    }
}
