use anyhow::Result;
use clap::{Parser, Subcommand};
use std::path::PathBuf;

use taskmail::{
    cache, config, display, email, interaction, navigation, notifications, notmuch, state, text,
    vtodo,
};

#[derive(Parser)]
#[command(version, about)]
struct Cli {
    /// Configuration file (otherwise `TASKMAIL_CONFIG` or `XDG_CONFIG_HOME/taskmail/config.toml`).
    #[arg(long, global = true)]
    config: Option<PathBuf>,
    /// Deployment profile (otherwise `TASKMAIL_PROFILE` or `default_profile`).
    #[arg(long, global = true)]
    profile: Option<String>,
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Validate and print the effective configuration.
    Config,
    /// Cache-only Mutt index formatter; always falls back to the original format.
    MuttIndex {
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
    let config = config::Config::load(cli.config.as_deref(), cli.profile.as_deref());
    match cli.command {
        Commands::MuttIndex { message_id, format } => {
            let linked = config
                .as_ref()
                .ok()
                .and_then(|config| cache::lookup(&config.cache, &message_id).ok())
                .is_some_and(|tasks| !tasks.is_empty());
            print!("{}{format}%", if linked { "[T] " } else { "" });
            config?;
        }
        Commands::Display => {
            display::filter(config.as_ref().ok().map(|config| config.cache.as_path()))?;
            config?;
        }
        Commands::Config => println!("{}", toml::to_string_pretty(&config?)?),
        Commands::Tasks => {
            let config = config?;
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
            let config = config?;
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
            edit_links(&config, &task, |links| {
                links.insert(message.id);
            })?;
            let watched = notmuch::refresh(&config)?;
            notifications::baseline(&config, &watched)?;
            eprintln!("Taskmail: linked email to task");
        }
        Commands::Unlink {
            task,
            message_id,
            thread,
        } => {
            let config = config?;
            let id = email::input_message_id(message_id.as_deref())?;
            let task = interaction::unlink_target(&config, task.as_deref(), &id, thread)?;
            let _edit_lock = state::edit_lock(&config.state)?;
            let mut removals = std::collections::BTreeSet::from([id.clone()]);
            if thread {
                let ids = vec![id];
                let query = notmuch::thread_query(&ids)?;
                for message in notmuch::messages(&config, &query)? {
                    removals.insert(message.id);
                }
            }
            edit_links(&config, &task, |links| {
                links.retain(|id| !removals.contains(id));
            })?;
            let watched = notmuch::refresh(&config)?;
            notifications::baseline(&config, &watched)?;
            eprintln!("Taskmail: removed task link(s)");
        }
        Commands::Refresh { json } => {
            refresh(&config?, json)?;
        }
        Commands::Open { reference } => navigation::open(&config?, &reference)?,
        Commands::Task { reference, edit } => {
            task_action(&config?, &reference, edit)?;
        }
        Commands::Reference { task, message_id } => {
            let config = config?;
            let (task, _) = navigation::resolve(&config, &task)?;
            let id = email::input_message_id(message_id.as_deref())?;
            let connection = state::open(&config.state)?;
            println!("{}", state::reference(&connection, &task.uid, &id)?);
        }
        Commands::Notify { dry_run } => notifications::run(&config?, dry_run)?,
    }
    Ok(())
}

fn edit_links(
    config: &config::Config,
    task: &vtodo::Task,
    update: impl FnOnce(&mut std::collections::BTreeSet<String>),
) -> Result<()> {
    let _sync_lock = taskmail::vdirsyncer::Locks::for_task(config, &task.path)?;
    let task = task.reread()?;
    let mut links = task.message_ids.clone();
    update(&mut links);
    vtodo::set_links(&task, &links)
}

fn task_action(config: &config::Config, reference: &str, edit: bool) -> Result<()> {
    let action = if edit {
        navigation::TaskAction::Edit
    } else {
        navigation::TaskAction::Show
    };
    navigation::task(config, reference, action)?;
    if edit {
        refresh(config, false)?;
    }
    Ok(())
}

fn refresh(config: &config::Config, json: bool) -> Result<()> {
    let _edit_lock = state::edit_lock(&config.state)?;
    let watched = notmuch::refresh(config)?;
    notifications::baseline(config, &watched)?;
    if json {
        println!("{}", serde_json::to_string_pretty(&watched)?);
    }
    Ok(())
}

fn main() {
    if let Err(error) = run(Cli::parse()) {
        eprintln!("taskmailctl: {error:#}");
        std::process::exit(1);
    }
}
