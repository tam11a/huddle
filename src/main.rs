// huddle: a personal scrum board for Claude Code. One binary: commands print JSON, `mcp` serves them as MCP tools,
// and no command opens the board.
mod board;
mod cli;
mod config;
mod hooks;
mod mcp;
mod time;
mod tui;
mod ui;

use std::io::IsTerminal;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // `huddle config` must work even when the config file has a mistake in it; everything else reads it first
    let out = if args.first().is_some_and(|a| a == "config") {
        cli::config(&args).map(Some)
    } else if let Err(e) = config::init() {
        Err(e)
    } else if args.is_empty() && std::io::stdin().is_terminal() && std::io::stdout().is_terminal() {
        tui::main().map(|_| None)
    } else if args == ["mcp"] {
        board::db_file().and_then(|f| board::open_db(&f)).and_then(|db| mcp::serve(&db)).map(|_| None)
    } else {
        board::db_file().and_then(|f| board::open_db(&f)).and_then(|db| cli::run(&args, &db)).map(Some)
    };
    match out {
        Ok(None) => {}
        Ok(Some(cli::Out::Text(t))) => println!("{t}"),
        Ok(Some(cli::Out::Json(v))) => println!("{v}"),
        Ok(Some(cli::Out::JsonNote(v, note))) => {
            println!("{v}");
            eprintln!("{note}");
        }
        Err(e) => {
            eprintln!("Error: {e}");
            return ExitCode::FAILURE;
        }
    }
    ExitCode::SUCCESS
}
