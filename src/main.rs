use clap::Parser;

/// Configures Claude Code from a declarative file.
#[derive(Parser)]
#[command(version, about, long_about = None)]
struct Cli {}

fn main() {
    Cli::parse();
}
