use anyhow::Result;
use clap::{Parser, Subcommand};
use std::path::PathBuf;

mod config;

#[cfg(test)]
fn test_dir() -> tempfile::TempDir {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tmp");
    std::fs::create_dir_all(&root).unwrap();
    tempfile::tempdir_in(root).unwrap()
}

#[derive(Parser)]
#[command(version, about)]
struct Cli {
    /// Configuration file (otherwise TASKMAIL_CONFIG or XDG_CONFIG_HOME/taskmail/config.toml).
    #[arg(long, global = true)]
    config: Option<PathBuf>,
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Validate and print the effective configuration.
    Config,
}

fn run(cli: Cli) -> Result<()> {
    let config = config::Config::load(cli.config.as_deref())?;
    match cli.command {
        Commands::Config => println!("{}", toml::to_string_pretty(&config)?),
    }
    Ok(())
}

fn main() {
    if let Err(error) = run(Cli::parse()) {
        eprintln!("taskmailctl: {error:#}");
        std::process::exit(1);
    }
}
