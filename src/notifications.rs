use anyhow::{Result, ensure};
use rusqlite::{Connection, TransactionBehavior, params};
use std::collections::{BTreeMap, BTreeSet};
use std::process::Command;

use crate::{config::Config, email::Message, identity::Identities, notmuch::Watched};

fn schema(connection: &Connection) -> Result<()> {
    connection.execute_batch(
        "CREATE TABLE IF NOT EXISTS anchor (
            task_uid TEXT NOT NULL, message_id TEXT NOT NULL,
            PRIMARY KEY(task_uid, message_id)
        ) WITHOUT ROWID;
        CREATE TABLE IF NOT EXISTS handled (
            task_uid TEXT NOT NULL, message_id TEXT NOT NULL,
            PRIMARY KEY(task_uid, message_id)
        ) WITHOUT ROWID;",
    )?;
    Ok(())
}

fn handled(connection: &Connection, uid: &str, id: &str) -> Result<bool> {
    Ok(connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM handled WHERE task_uid=?1 AND message_id=?2)",
        params![uid, id],
        |row| row.get(0),
    )?)
}

fn acknowledge(connection: &Connection, uid: &str, id: &str) -> Result<()> {
    connection.execute(
        "INSERT OR IGNORE INTO handled VALUES (?1, ?2)",
        params![uid, id],
    )?;
    Ok(())
}

fn baseline_new(connection: &Connection, config: &Config, watched: &[Watched]) -> Result<()> {
    let mut current = BTreeSet::new();
    for watch in watched {
        for id in &watch.task.message_ids {
            current.insert((watch.task.uid.clone(), id.clone()));
            let known: bool = connection.query_row(
                "SELECT EXISTS(SELECT 1 FROM anchor WHERE task_uid=?1 AND message_id=?2)",
                params![watch.task.uid, id],
                |row| row.get(0),
            )?;
            if !known {
                let ids = BTreeSet::from([id.clone()]);
                let messages =
                    crate::notmuch::messages(config, &crate::notmuch::thread_query(&ids)?)?;
                // A missing anchor may appear on a later sync. Baseline it when first indexed.
                if messages.is_empty() {
                    continue;
                }
                for message in messages {
                    acknowledge(connection, &watch.task.uid, &message.id)?;
                }
                connection.execute(
                    "INSERT INTO anchor VALUES (?1, ?2)",
                    params![watch.task.uid, id],
                )?;
            }
        }
    }
    let mut select = connection.prepare("SELECT task_uid, message_id FROM anchor")?;
    let previous: Vec<(String, String)> = select
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    drop(select);
    for (uid, id) in previous {
        if !current.contains(&(uid.clone(), id.clone())) {
            connection.execute(
                "DELETE FROM anchor WHERE task_uid=?1 AND message_id=?2",
                params![uid, id],
            )?;
        }
    }
    Ok(())
}

/// Refreshes may initialize newly watched threads, but never acknowledge new mail on old watches.
pub fn baseline(config: &Config, watched: &[Watched]) -> Result<()> {
    let mut connection = crate::state::open(&config.state)?;
    schema(&connection)?;
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    baseline_new(&transaction, config, watched)?;
    transaction.commit()?;
    Ok(())
}

fn is_own(message: &Message, identities: &Identities) -> bool {
    !message.from.is_empty()
        && message
            .from
            .iter()
            .all(|address| identities.is_own(address))
}

fn answered(
    messages: &[Message],
    identities: &Identities,
    sent: Option<&BTreeSet<String>>,
) -> BTreeSet<String> {
    let by_id: BTreeMap<_, _> = messages
        .iter()
        .map(|message| (&message.id, message))
        .collect();
    let mut answered = BTreeSet::new();
    for message in messages {
        if !message.draft
            && is_own(message, identities)
            && sent.is_none_or(|sent| sent.contains(&message.id))
        {
            let mut pending: Vec<_> = message.references.iter().cloned().collect();
            while let Some(id) = pending.pop() {
                if answered.insert(id.clone())
                    && let Some(parent) = by_id.get(&id)
                {
                    pending.extend(parent.references.iter().cloned());
                }
            }
        }
    }
    answered
}

pub fn run(config: &Config, dry_run: bool) -> Result<()> {
    let identities = Identities::load(config.identity_file.as_deref())?;
    let _edit_lock = crate::state::edit_lock(&config.state)?;
    let mut connection = crate::state::open(&config.state)?;
    schema(&connection)?;
    // Serialize hook invocations before taking snapshots, not only before sending.
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let watched = crate::notmuch::refresh(config)?;
    baseline_new(&transaction, config, &watched)?;
    let sent: Option<BTreeSet<_>> = config
        .sent_query
        .as_ref()
        .map(|query| {
            ensure!(!query.trim().is_empty(), "sent_query cannot be empty");
            Ok(crate::notmuch::search(config, "messages", query)?
                .into_iter()
                .map(|id| id.strip_prefix("id:").unwrap_or(&id).to_owned())
                .collect())
        })
        .transpose()?;
    let mut failed = Vec::new();
    for watch in watched {
        let answered = answered(&watch.messages, &identities, sent.as_ref());
        for message in &watch.messages {
            if handled(&transaction, &watch.task.uid, &message.id)? {
                continue;
            }
            if message.draft || is_own(message, &identities) || answered.contains(&message.id) {
                acknowledge(&transaction, &watch.task.uid, &message.id)?;
                continue;
            }
            if dry_run {
                println!(
                    "Would notify: {} -- {}",
                    clean(&watch.task.summary),
                    clean(message.subject.as_deref().unwrap_or("(no subject)"))
                );
                continue;
            }
            let slug = crate::state::reference(&transaction, &watch.task.uid, &message.id)?;
            let title = format!("New task email: {}", clean(&watch.task.summary));
            let body = format!(
                "{}\nRef: {slug}\nProfile: {}",
                markup(&clean(message.subject.as_deref().unwrap_or("(no subject)"))),
                markup(&config.profile)
            );
            match Command::new(&config.notify_send)
                .args([
                    "--app-name=taskmail",
                    "--icon=mail-unread",
                    "--",
                    &title,
                    &body,
                ])
                .status()
            {
                Ok(status) if status.success() => {
                    acknowledge(&transaction, &watch.task.uid, &message.id)?;
                }
                result => failed.push(format!("{}: {result:?}", message.id)),
            }
        }
    }
    if dry_run {
        transaction.rollback()?;
    } else {
        // Retain successful deliveries even if a different notification failed.
        transaction.commit()?;
    }
    ensure!(
        failed.is_empty(),
        "notification delivery failed; will retry: {}",
        failed.join("; ")
    );
    Ok(())
}

fn clean(text: &str) -> String {
    crate::text::single_line(text)
}

fn markup(text: &str) -> std::borrow::Cow<'_, str> {
    quick_xml::escape::escape(text)
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "Fixture operations must succeed")]
#[expect(
    clippy::indexing_slicing,
    reason = "Test fixtures have known dimensions"
)]
mod tests {
    use super::*;

    #[test]
    fn follows_reply_ancestry_without_silencing_sibling_branches() {
        let dir = crate::test_dir();
        let identity = dir.path().join("identity");
        std::fs::write(&identity, "set from=me@example.org").unwrap();
        let identities = Identities::load(Some(&identity)).unwrap();
        let message = |id: &str, from: &str, refs: &[&str]| Message {
            id: id.into(),
            subject: Some(id.into()),
            from: vec![from.into()],
            references: refs.iter().map(|id| (*id).into()).collect(),
            draft: false,
        };
        let messages = vec![
            message("root", "other@example.org", &[]),
            message("branch-a", "other@example.org", &["root"]),
            message("branch-b", "other@example.org", &["root"]),
            message("my-reply", "me@example.org", &["branch-a"]),
            message("later", "other@example.org", &["my-reply"]),
            message("draft", "me@example.org", &["branch-b"]),
        ];
        assert_eq!(
            answered(
                &messages,
                &identities,
                Some(&BTreeSet::from(["my-reply".into()]))
            ),
            BTreeSet::from(["root".into(), "branch-a".into()])
        );
        assert!(answered(&messages, &identities, None).contains("branch-b"));
    }

    #[test]
    fn postponed_mail_does_not_acknowledge_its_ancestors_even_if_tagged_sent() {
        let dir = crate::test_dir();
        let identity = dir.path().join("identity");
        std::fs::write(&identity, "set from=me@example.org").unwrap();
        let identities = Identities::load(Some(&identity)).unwrap();
        let parent =
            crate::email::parse_message(b"Message-ID: <parent>\nFrom: other@example.org\n\n")
                .unwrap();
        let draft = crate::email::parse_message(
            b"Message-ID: <draft>\nFrom: me@example.org\nIn-Reply-To: <parent>\nX-Mutt-Fcc: =Sent\n\n",
        ).unwrap();
        let mut messages = vec![parent, draft];
        assert!(answered(&messages, &identities, None).is_empty());
        let sent = BTreeSet::from(["draft".into()]);
        assert!(answered(&messages, &identities, Some(&sent)).is_empty());
        messages[1].draft = false;
        assert_eq!(
            answered(&messages, &identities, None),
            BTreeSet::from(["parent".into()])
        );
    }

    #[test]
    fn escapes_markup_in_a_single_library_pass() {
        assert_eq!(markup("&<>\"'"), "&amp;&lt;&gt;&quot;&apos;");
        assert_eq!(clean(&"x".repeat(600)).len(), 600);
    }
}
