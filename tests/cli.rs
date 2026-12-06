use std::io::Write;
use std::process::{Command, Stdio};

fn huddle(args: &[&str]) -> (bool, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_huddle")).args(args).env("SCRUM_DB", ":memory:").output().unwrap();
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
fn mcp_speaks_json_rpc_over_stdio() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_huddle")).arg("mcp").env("SCRUM_DB", ":memory:").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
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
    drop(stdin); // EOF ends the server
    let out = String::from_utf8(child.wait_with_output().unwrap().stdout).unwrap();
    let replies: Vec<serde_json::Value> = out.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(replies.len(), 5); // the notification gets no reply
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
    let run = |args: &[&str]| Command::new(env!("CARGO_BIN_EXE_huddle")).args(args).env("SCRUM_DB", &db).output().unwrap();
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
