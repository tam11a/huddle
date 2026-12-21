// huddle: a personal scrum board for Claude Code. One binary: commands print JSON, `mcp` serves them as MCP tools,
// and no command opens the board.
mod board;
mod cli;
mod config;
mod github;
mod hooks;
mod mcp;
mod pick;
mod time;
mod tui;
mod ui;
mod update;

use std::io::IsTerminal;
use std::process::ExitCode;

/// `--help`, `-h` or `help` anywhere before `--`: usage only, without opening (or creating) a board.
fn wants_help(args: &[String]) -> bool {
    args.first().is_some_and(|a| a == "help") || args.iter().take_while(|a| *a != "--").any(|a| a == "--help" || a == "-h")
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let terminal = std::io::stdin().is_terminal() && std::io::stdout().is_terminal();
    let out = if args == ["--version"] {
        Ok(Some(cli::Out::Text(format!("huddle {}", env!("CARGO_PKG_VERSION")))))
    } else if wants_help(&args) || (args.is_empty() && !terminal) {
        // a config file with a mistake in it still gets the usage, with what's wrong on stderr
        if let Err(e) = config::init() {
            eprintln!("huddle: {e}");
        }
        Ok(Some(cli::Out::Text(cli::usage())))
    } else if args.first().is_some_and(|a| a == "config") {
        // `huddle config` must work even when the config file has a mistake in it
        cli::config(&args).map(Some)
    } else {
        match config::init() {
            Err(e) => Err(e),
            // the terminal board is the one place its own settings stop things
            Ok(c) if args.is_empty() => match c.tui_error() {
                Some(e) => Err(board::Error::invalid(e)),
                None => tui::main().map(|_| None),
            },
            Ok(c) => {
                // the CLI, the MCP server and the hooks don't read the terminal's settings: a mistake there is a warning
                for w in c.warning_lines() {
                    eprintln!("{w}");
                }
                match args.first().map(String::as_str) {
                    Some("mcp") if args.len() > 1 => Err(board::Error::invalid(format!(
                        "mcp takes no arguments, got \"{}\": run `huddle mcp` alone (Claude Code starts it for you); `huddle --help` lists the commands",
                        args[1]
                    ))),
                    Some("mcp") => board::db_file()
                        .and_then(|f| {
                            update::check_in_background(f.clone());
                            board::open_db(&f)
                        })
                        .and_then(|db| mcp::serve(&db))
                        .map(|_| None),
                    _ => board::db_file().and_then(|f| board::open_db(&f)).and_then(|db| cli::run(&args, &db)).map(Some),
                }
            }
        }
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
            // an error can quote a title or an argument; nothing in it may reach the terminal as an escape code
            eprintln!("Error: {}", board::printable(&e.0, true));
            return ExitCode::FAILURE;
        }
    }
    ExitCode::SUCCESS
}
