mod doctor;
mod flow;

use std::io::Read;
use std::path::Path;
use std::process::ExitCode;

use clap::{Parser, Subcommand};

/// Configures Claude Code from a declarative file.
#[derive(Parser)]
#[command(version, about, long_about = None)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Check that Claude Code is installed and reachable
    Doctor,
    /// Run the SDD flow for a Claude Code hook event (reads the hook JSON on stdin)
    Hook {
        #[arg(value_enum)]
        event: flow::hook::Event,
    },
}

fn main() -> ExitCode {
    match Cli::parse().command {
        Command::Doctor => run_doctor(),
        Command::Hook { event } => run_hook(event),
    }
}

/// Exit 1 on errors: Claude Code treats it as non-blocking, so a broken hook
/// never locks the session.
fn run_hook(event: flow::hook::Event) -> ExitCode {
    let mut stdin = String::new();
    if let Err(err) = std::io::stdin().read_to_string(&mut stdin) {
        eprintln!("tequio hook: cannot read stdin: {err}");
        return ExitCode::FAILURE;
    }
    let project_dir = std::env::var_os("CLAUDE_PROJECT_DIR").map(std::path::PathBuf::from);
    match flow::hook::run(event, &stdin, project_dir.as_deref()) {
        Ok(output) => {
            if let Some(output) = output {
                println!("{output}");
            }
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("tequio hook: {err}");
            ExitCode::FAILURE
        }
    }
}

fn run_doctor() -> ExitCode {
    let Some(home) = std::env::var_os("HOME") else {
        eprintln!("✗ HOME is not set");
        return ExitCode::FAILURE;
    };
    let path_var = std::env::var_os("PATH").unwrap_or_default();

    let report = doctor::run(&doctor::Environment {
        home: Path::new(&home),
        path_var: &path_var,
    });
    print!("{report}");

    if report.is_healthy() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
