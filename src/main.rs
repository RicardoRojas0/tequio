mod doctor;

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
}

fn main() -> ExitCode {
    match Cli::parse().command {
        Command::Doctor => run_doctor(),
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
