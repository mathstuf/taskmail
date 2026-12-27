use anyhow::Result;
use clap::{Parser, Subcommand};
use std::path::PathBuf;

mod cache;
mod config;
mod display;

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
    /// Cache-only Mutt index formatter; always falls back to the original format.
    Index {
        message_id: String,
        #[arg(long, default_value = "%4C %Z %{%b %d} %-15.15L (%4c) %s")]
        format: String,
    },
    /// Annotate a displayed message from stdin without altering stored email.
    Display,
}

fn run(cli: Cli) -> Result<()> {
    if let Commands::Index { message_id, format } = &cli.command {
        let linked = config::Config::load(cli.config.as_deref())
            .ok()
            .and_then(|config| cache::lookup(&config.cache, message_id).ok())
            .is_some_and(|tasks| !tasks.is_empty());
        print!("{}{format}%", if linked { "[T] " } else { "" });
        return Ok(());
    }
    if let Commands::Display = cli.command {
        let config = config::Config::load(cli.config.as_deref()).ok();
        return display::filter(config.as_ref().map(|config| config.cache.as_path()));
    }
    let config = config::Config::load(cli.config.as_deref())?;
    match cli.command {
        Commands::Config => println!("{}", toml::to_string_pretty(&config)?),
        Commands::Index { .. } | Commands::Display => unreachable!(),
    }
    Ok(())
}

fn main() {
    if let Err(error) = run(Cli::parse()) {
        eprintln!("taskmailctl: {error:#}");
        std::process::exit(1);
    }
}
