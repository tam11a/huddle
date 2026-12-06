use std::io::Write;
use std::process::{Command, Stdio};

/// A config file that isn't there, so a developer's own settings never change what the tests see.
const NO_CONFIG: &str = "huddle-tests-no-such-config.toml";

fn huddle(args: &[&str]) -> (bool, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_huddle")).args(args).env("SCRUM_DB", ":memory:").env("HUDDLE_CONFIG", NO_CONFIG).output().unwrap();
    (o.status.success(), String::from_utf8_lossy(if o.status.success() { &o.stdout } else { &o.stderr }).into_owned())
}

#[test]
fn the_binary_prints_json_and_errors_to_stderr() {
    assert_eq!(huddle(&["list"]), (true, "[]\n".into()));
    let (ok, out) = huddle(&["add", "Write docs", "--due", "2026-11-02"]);
    assert!(ok);
    let t: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!((t["id"].as_str(), t["status"].as_str(), t["due"].as_str()), (Some("#1"), Some("todo"), Some("Mon 2 Nov, 18:00")));
    let (ok, err) = huddle(&["move", "#1"]);
    assert!(!ok && err.starts_with("Error: missing status"));
    // no command and no terminal: print the usage instead of opening the board
    assert!(huddle(&[]).1.starts_with("huddle [<command>"));
}

#[test]
fn help_and_version_never_open_a_board_and_mcp_names_a_stray_argument() {
    let dir = std::env::temp_dir().join(format!("huddle-cli-help-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let db = dir.join("never.db");
    let run = |args: &[&str], config: &str| {
        let o = Command::new(env!("CARGO_BIN_EXE_huddle")).args(args).env("SCRUM_DB", &db).env("HUDDLE_CONFIG", dir.join(config)).output().unwrap();
        (o.status.success(), String::from_utf8_lossy(&o.stdout).into_owned(), String::from_utf8_lossy(&o.stderr).into_owned())
    };
    for args in [&["--help"][..], &["-h"], &["help"], &[], &["add", "--help"], &["mcp", "--help"]] {
        let (ok, out, err) = run(args, NO_CONFIG);
        assert!(ok && out.starts_with("huddle [<command>"), "{args:?}: {out}{err}");
    }
    let (ok, out, _) = run(&["--version"], NO_CONFIG);
    assert_eq!((ok, out.trim()), (true, format!("huddle {}", env!("CARGO_PKG_VERSION")).as_str()));
    // a config file with a mistake in it still gets help, with the mistake on stderr
    std::fs::write(dir.join("bad.toml"), "theme = 3\n").unwrap();
    let (ok, out, _) = run(&["--help"], "bad.toml");
    assert!(ok && out.starts_with("huddle [<command>"), "{out}");
    std::fs::write(dir.join("worse.toml"), "nope = 3\n").unwrap();
    let (ok, out, err) = run(&["-h"], "worse.toml");
    assert!(ok && out.starts_with("huddle [<command>") && err.contains("unknown setting \"nope\""), "{out}{err}");
    assert!(!db.exists(), "help or --version opened the board");
    // `mcp` takes no arguments, and says which one it got rather than "unknown command"
    let (ok, _, err) = run(&["mcp", "--stdio"], NO_CONFIG);
    assert!(!ok && err.contains("mcp takes no arguments, got \"--stdio\"") && !err.contains("unknown command"), "{err}");
    assert!(!db.exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn mcp_speaks_json_rpc_over_stdio() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_huddle"))
        .arg("mcp")
        .env("SCRUM_DB", ":memory:")
        .env("HUDDLE_CONFIG", NO_CONFIG)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    for line in [
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"1"}}}"#,
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"add_task","arguments":{"title":"Write docs"}}}"#,
        r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"list_tasks","arguments":{}}}"#,
        r#"[{"jsonrpc":"2.0","id":4,"method":"ping"}]"#,
        r#"{"jsonrpc":"2.0","id":5,"method":"prompts/get","params":{"name":"standup"}}"#,
    ] {
        writeln!(stdin, "{line}").unwrap();
    }
    // a line that isn't UTF-8 gets a parse error, and the server keeps going (IC-9)
    stdin.write_all(b"{\"jsonrpc\":\"2.0\",\"id\":6,\"method\":\"ping\",\"x\":\"\xff\xfe\"}\n").unwrap();
    writeln!(stdin, r#"{{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{{"name":"update_task","arguments":{{"id":1,"state":"done"}}}}}}"#).unwrap();
    writeln!(stdin, r#"{{"jsonrpc":"2.0","id":8,"method":"ping"}}"#).unwrap();
    drop(stdin); // EOF ends the server
    let out = String::from_utf8(child.wait_with_output().unwrap().stdout).unwrap();
    let replies: Vec<serde_json::Value> = out.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(replies.len(), 8); // the notification gets no reply
    assert_eq!((replies[5]["id"].is_null(), replies[5]["error"]["code"].as_i64()), (true, Some(-32700)));
    assert_eq!(replies[6]["result"]["isError"], true); // an unknown argument (IC-2)
    assert!(replies[6]["result"]["content"][0]["text"].as_str().unwrap().contains("doesn't take the argument \"state\""), "{}", replies[6]);
    assert_eq!((replies[7]["id"].as_i64(), &replies[7]["result"]), (Some(8), &serde_json::json!({})));
    assert_eq!(replies[0]["result"]["serverInfo"]["name"], "huddle");
    assert_eq!(replies[0]["result"]["protocolVersion"], "2025-06-18");
    let listed: serde_json::Value = serde_json::from_str(replies[2]["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!((listed["tasks"][0]["title"].as_str(), listed["total"].as_i64(), listed["has_more"].as_bool()), (Some("Write docs"), Some(1), Some(false)));
    // the version agreed in initialize holds for the session: 2025-06-18 has structured content
    assert_eq!(replies[2]["result"]["structuredContent"], listed);
    assert_eq!((replies[3]["id"].is_null(), replies[3]["error"]["code"].as_i64()), (true, Some(-32600))); // no batches
    assert!(replies[4]["result"]["messages"][0]["content"]["text"].as_str().unwrap().contains("**Blockers**"));
}

#[test]
fn a_cut_off_list_says_so_on_stderr_and_stray_words_fail() {
    let db = std::env::temp_dir().join(format!("huddle-cli-page-{}.db", std::process::id()));
    let run = |args: &[&str]| Command::new(env!("CARGO_BIN_EXE_huddle")).args(args).env("SCRUM_DB", &db).env("HUDDLE_CONFIG", NO_CONFIG).output().unwrap();
    for i in 0..3 {
        assert!(run(&["add", &format!("Task {i}")]).status.success());
    }
    let o = run(&["list", "--limit", "2"]);
    let tasks: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(tasks.as_array().unwrap().len(), 2); // stdout stays a plain array
    assert!(String::from_utf8_lossy(&o.stderr).contains("showing tasks 1-2 of 3"));
    let o = run(&["add", "Fix", "the", "login"]);
    assert!(!o.status.success() && String::from_utf8_lossy(&o.stderr).contains("in quotes"));
    for ext in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{ext}", db.to_string_lossy()));
    }
}

#[test]
fn every_entry_point_reads_one_config_file() {
    let dir = std::env::temp_dir().join(format!("huddle-cli-config-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let (file, db) = (dir.join("config.toml"), dir.join("board.db"));
    std::fs::write(&file, format!("db = '{}'\nend_of_day = \"09:15\"\n", db.display())).unwrap();
    // no SCRUM_DB: the board comes from the config file, as it does for the hooks and the terminal board
    let run = |args: &[&str]| {
        let o = Command::new(env!("CARGO_BIN_EXE_huddle")).args(args).env_remove("SCRUM_DB").env("HUDDLE_CONFIG", &file).current_dir(&dir).output().unwrap();
        (o.status.success(), String::from_utf8_lossy(&o.stdout).into_owned(), String::from_utf8_lossy(&o.stderr).into_owned())
    };
    let (ok, out, _) = run(&["add", "Ship it", "--status", "doing", "--due", "2026-11-02"]);
    assert!(ok, "{out}");
    let t: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(t["due"], "Mon 2 Nov, 09:15"); // end_of_day from the config
    assert!(db.exists());
    // a repeat with no due date: its next copy is due at end_of_day too, not a hard-coded 18:00
    assert!(run(&["add", "Stretch", "--every", "daily"]).0);
    let (ok, out, err) = run(&["move", "2", "done"]);
    assert!(ok, "{err}");
    let next = serde_json::from_str::<serde_json::Value>(&out).unwrap()["next"].as_str().unwrap().to_string();
    let (_, out, _) = run(&["show", &next]);
    assert!(out.contains(", 09:15\""), "{out}");
    assert!(run(&["hook", "session"]).1.contains("Ship it")); // the session hook sees the same board
    let (_, out, _) = run(&["config"]);
    let c: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!((c["file_exists"].as_bool(), c["file_from"].as_str()), (Some(true), Some("HUDDLE_CONFIG")));
    assert_eq!((c["settings"]["db"]["value"].as_str(), c["settings"]["db"]["from"].as_str()), (Some(db.to_str().unwrap()), Some("config")));
    assert_eq!(c["settings"]["end_of_day"], serde_json::json!({ "value": "09:15", "from": "config" }));
    assert_eq!(c["settings"]["focus_minutes"], serde_json::json!({ "value": 25, "from": "default" }));
    assert_eq!(run(&["config", "path"]).1.trim(), file.to_str().unwrap());
    // a mistake in a setting only the terminal board reads is a warning for the CLI and the hooks, which go on (IC-10)
    std::fs::write(&file, format!("db = '{}'\ntheme = \"blue\"\n", db.display())).unwrap();
    let (ok, out, err) = run(&["list"]);
    assert!(ok && out.contains("Ship it"), "{out}{err}");
    assert!(err.contains("warning: config file") && err.contains("config.toml: line 2: theme must be one of dark, light, mono"), "{err}");
    let (ok, _, err) = run(&["hook", "session"]);
    assert!(ok && err.contains("theme must be one of"), "{err}");
    let (ok, out, _) = run(&["config"]);
    assert!(ok && out.contains("\"warnings\":[") && out.contains("theme must be one of"), "{out}");
    // a mistake anywhere else stops every command with the file and line, but `config path` still answers
    std::fs::write(&file, "db = \"relative.db\"\n").unwrap();
    let (ok, _, err) = run(&["list"]);
    assert!(!ok && err.contains("config.toml: line 1: db must be an absolute path"), "{err}");
    assert!(!run(&["mcp"]).0);
    assert!(run(&["config", "path"]).0);
    // init writes a commented file once, and leaves an existing one alone
    std::fs::remove_file(&file).unwrap();
    let (ok, out, _) = run(&["config", "init"]);
    assert!(ok && out.contains("\"created\":true"), "{out}");
    assert!(std::fs::read_to_string(&file).unwrap().contains("# focus_minutes = 25"));
    let (ok, out, err) = run(&["config", "init"]);
    assert!(ok && out.contains("\"created\":false") && err.contains("already exists"), "{out}{err}");
    assert!(!run(&["config", "bogus"]).0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn export_import_and_backup_round_trip_through_files() {
    let dir = std::env::temp_dir().join(format!("huddle-cli-export-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let run = |db: &str, args: &[&str]| {
        let o = Command::new(env!("CARGO_BIN_EXE_huddle")).args(args).env("SCRUM_DB", dir.join(db)).env("HUDDLE_CONFIG", NO_CONFIG).current_dir(&dir).output().unwrap();
        (o.status.success(), String::from_utf8_lossy(&o.stdout).into_owned(), String::from_utf8_lossy(&o.stderr).into_owned())
    };
    assert!(run("a.db", &["add", "Ship it", "--tags", "release"]).0);
    assert!(run("a.db", &["note", "Use semver", "--task", "1"]).0);
    let (ok, out, _) = run("a.db", &["export", "--out", "board.json"]);
    assert!(ok && out.contains("\"format\":\"json\""), "{out}");
    assert!(!run("a.db", &["export", "--out", "board.json"]).0); // never overwrites
    let (ok, out, err) = run("b.db", &["import", "board.json"]);
    assert!(ok, "{err}");
    assert!(out.contains("\"ids_kept\":true"), "{out}");
    let (_, shown, _) = run("b.db", &["show", "1"]);
    assert!(shown.contains("Ship it") && shown.contains("Use semver") && shown.contains("release"), "{shown}");
    let (ok, _, err) = run("b.db", &["import", "board.json"]);
    assert!(!ok && err.contains("--merge"), "{err}");
    // b.db already holds this export, so merging it again would double every task: refused unless forced
    let (ok, _, err) = run("b.db", &["import", "board.json", "--merge"]);
    assert!(!ok && err.contains("already imported"), "{err}");
    assert!(run("b.db", &["import", "board.json", "--merge", "--force"]).0);
    assert_eq!(run("b.db", &["list"]).1.matches("Ship it").count(), 2);
    let (_, csv, _) = run("a.db", &["export", "--format", "csv"]);
    assert!(csv.starts_with("id,title,status") && csv.contains("1,Ship it,todo,normal"), "{csv}");
    let (_, md, _) = run("a.db", &["export", "--format", "md"]);
    assert!(md.contains("- [ ] #1 Ship it (`release`)"), "{md}");
    assert!(!run("a.db", &["export", "--format", "xml"]).0);
    // escape codes in a title never reach the terminal or a file (IC-5)
    assert!(run("a.db", &["add", "Evil\u{1b}]0;pwned\u{7}\u{1b}[2J"]).0);
    for format in ["md", "csv"] {
        let (ok, out, _) = run("a.db", &["export", "--format", format]);
        assert!(ok && out.contains("Evil]0;pwned[2J") && !out.contains(['\u{1b}', '\u{7}']), "{format}: {out:?}");
        let file = format!("evil.{format}");
        assert!(run("a.db", &["export", "--format", format, "--out", &file]).0);
        assert!(!std::fs::read_to_string(dir.join(&file)).unwrap().contains('\u{1b}'));
    }
    let (ok, out, err) = run("a.db", &["backup"]);
    assert!(ok && out.contains("a-backup-") && out.contains("\"tasks\":2"), "{out}{err}");
    let (ok, _, err) = run("a.db", &["backup", "--out", "copy.db"]);
    assert!(ok && dir.join("copy.db").exists(), "{err}");
    assert_eq!(run("copy.db", &["list"]).1.matches("Ship it").count(), 1); // the copy opens as a board
    let _ = std::fs::remove_dir_all(&dir);
}
