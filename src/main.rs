use anyhow::Result;
use clap::{Parser, Subcommand};
use std::path::PathBuf;

mod cache;
mod config;
mod display;
mod email;
mod identity;
mod interaction;
mod navigation;
mod notifications;
mod notmuch;
mod state;
mod text;
mod vtodo;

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
    /// List tasks and their persistent UIDs from the configured directories.
    Tasks,
    /// Link an exact Message-ID to a Todoman task ID or uid:UID.
    Link {
        task: Option<String>,
        #[arg(long)]
        message_id: Option<String>,
        /// Create a task using the email subject (or --summary).
        #[arg(long, conflicts_with = "task")]
        new: bool,
        /// Todoman list for a newly created task.
        #[arg(long)]
        list: Option<String>,
        #[arg(long)]
        summary: Option<String>,
    },
    /// Remove an exact message link (other anchors may still watch its thread).
    Unlink {
        task: Option<String>,
        #[arg(long)]
        message_id: Option<String>,
        /// Remove all of this task's anchors in the selected message's thread.
        #[arg(long)]
        thread: bool,
    },
    /// Rebuild task/thread annotations outside Mutt's interactive path.
    Refresh {
        /// Print the snapshot as JSON for inspection.
        #[arg(long)]
        json: bool,
    },
    /// Open linked threads in Mutt, or a notification's triggering thread.
    Open { reference: String },
    /// Show a task in Todoman (or edit it), resolving stable notification references.
    Task {
        reference: String,
        #[arg(long)]
        edit: bool,
    },
    /// Allocate a persistent short reference for a task and message.
    Reference {
        task: String,
        #[arg(long)]
        message_id: Option<String>,
    },
    /// Refresh and notify about new, unanswered messages on watched threads.
    Notify {
        /// Preview without acknowledging notifications or updating baselines.
        #[arg(long)]
        dry_run: bool,
    },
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
        Commands::Tasks => {
            for task in vtodo::discover(&config.task_dirs)? {
                println!(
                    "{}\t{}\t{} link(s)\t{}",
                    text::single_line(&task.uid),
                    text::single_line(&task.summary),
                    task.message_ids.len(),
                    if task.active { "active" } else { "inactive" }
                );
            }
        }
        Commands::Link {
            task,
            message_id,
            new,
            list,
            summary,
        } => {
            let message = email::input_message(message_id.as_deref())?;
            let task = interaction::link_target(
                &config,
                task.as_deref(),
                new,
                list.as_deref(),
                summary.as_deref(),
                &message,
            )?;
            let _edit_lock = state::edit_lock(&config.state)?;
            let mut links = task.message_ids.clone();
            links.insert(message.id);
            vtodo::set_links(&task, &links)?;
            let watched = notmuch::refresh(&config)?;
            notifications::baseline(&config, &watched)?;
            eprintln!("Taskmail: linked email to task");
        }
        Commands::Unlink {
            task,
            message_id,
            thread,
        } => {
            let id = email::input_message_id(message_id.as_deref())?;
            let task = interaction::unlink_target(&config, task.as_deref(), &id, thread)?;
            let _edit_lock = state::edit_lock(&config.state)?;
            let mut links = task.message_ids.clone();
            if thread {
                let ids = vec![id.clone()];
                let query = notmuch::thread_query(&ids)?;
                for message in notmuch::messages(&config, &query)? {
                    links.remove(&message.id);
                }
            }
            links.remove(&id);
            vtodo::set_links(&task, &links)?;
            let watched = notmuch::refresh(&config)?;
            notifications::baseline(&config, &watched)?;
            eprintln!("Taskmail: removed task link(s)");
        }
        Commands::Refresh { json } => {
            let _edit_lock = state::edit_lock(&config.state)?;
            let watched = notmuch::refresh(&config)?;
            notifications::baseline(&config, &watched)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&watched)?);
            }
        }
        Commands::Open { reference } => navigation::open(&config, &reference)?,
        Commands::Task { reference, edit } => navigation::task(&config, &reference, edit)?,
        Commands::Reference { task, message_id } => {
            let (task, _) = navigation::resolve(&config, &task)?;
            let id = email::input_message_id(message_id.as_deref())?;
            let connection = state::open(&config.state)?;
            println!("{}", state::reference(&connection, &task.uid, &id)?);
        }
        Commands::Notify { dry_run } => notifications::run(&config, dry_run)?,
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
