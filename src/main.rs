mod claude_paths;
mod config;
mod doctor;
mod flow;
mod plan;

use std::io::Read;
use std::path::{Path, PathBuf};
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
    /// Show what applying tequio.toml would change, without writing anything
    Plan {
        /// The configuration file [default: ~/.config/tequio/tequio.toml]
        #[arg(long)]
        config: Option<PathBuf>,
    },
    /// Run the SDD flow for a Claude Code hook event (reads the hook JSON on stdin)
    Hook {
        #[arg(value_enum)]
        event: flow::hook::Event,
    },
}

fn main() -> ExitCode {
    match Cli::parse().command {
        Command::Doctor => run_doctor(),
        Command::Plan { config } => run_plan(config),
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

fn run_plan(config_path: Option<PathBuf>) -> ExitCode {
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
        eprintln!("✗ HOME is not set");
        return ExitCode::FAILURE;
    };
    let config_path = config_path.unwrap_or_else(|| {
        let xdg = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from);
        config::default_path(&home, xdg.as_deref())
    });

    let config = match config::load(&config_path) {
        Ok(config) => config,
        // A read error already names the file.
        Err(err @ config::ConfigError::Read { .. }) => {
            eprintln!("✗ {err}");
            return ExitCode::FAILURE;
        }
        Err(err) => {
            eprintln!("✗ {}: {err}", config_path.display());
            return ExitCode::FAILURE;
        }
    };
    let current = match plan::current::read(&claude_paths(&home)) {
        Ok(current) => current,
        Err(err) => {
            eprintln!("✗ {err}");
            return ExitCode::FAILURE;
        }
    };

    println!("✓ {} is valid\n", config_path.display());
    println!("{}", plan::build(&config, &current));
    ExitCode::SUCCESS
}

/// Claude Code's files, following `CLAUDE_CONFIG_DIR` like Claude Code does.
fn claude_paths(home: &Path) -> claude_paths::ClaudePaths {
    let config_dir = std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from);
    claude_paths::ClaudePaths::resolve(home, config_dir.as_deref())
}

fn run_doctor() -> ExitCode {
    let Some(home) = std::env::var_os("HOME") else {
        eprintln!("✗ HOME is not set");
        return ExitCode::FAILURE;
    };
    let path_var = std::env::var_os("PATH").unwrap_or_default();

    let paths = claude_paths(Path::new(&home));
    let report = doctor::run(&doctor::Environment {
        config_dir: &paths.config_dir,
        path_var: &path_var,
    });
    print!("{report}");

    if report.is_healthy() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
