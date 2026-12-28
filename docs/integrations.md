# Deployment adapters

## Mutt display and bindings

Adapt [`examples/taskmail.muttrc`](../examples/taskmail.muttrc):

```muttrc
unignore message-id:
set display_filter = "taskmailctl display"
set index_format = "taskmailctl mutt-index '%i'|"
```

`mutt-index` is a Mutt format-string adapter, not a generic index operation.
It prefixes linked messages with `[T]`, then defers the rest of the format to
Mutt. `display` inserts `Taskmail-Task:` lines for direct/thread associations.
These are virtual headers, not searchable stored headers. Reopen a message
after linking/unlinking to regenerate them. Compose existing filters rather
than replacing them blindly.

The example bindings are `,ta` (link), `,tn` (create), `,td` (unlink message), and
`,tD` (unlink thread). They preserve pipe options and send raw email. Interactive
selection uses the controlling terminal, separately from the message pipe;
invalid task selectors are reported and can be retried.

Thread viewing delegates view preparation to `notmuch-mutt`, which populates
the Maildir with symlinks to source messages, not copies. Starting `mutt -R`
prevents normal Mutt edits through those links and flag changes in the view.
A short reference selects its triggering thread and focuses its message.

## Profiles and folder-hook identities

Profiles let independent folder-hook setups use their own task stores, mail
indexes, identities, cache, and notification history. For example:

```muttrc
folder-hook . 'source ~/.config/mutt/personal-identities.muttrc; setenv TASKMAIL_PROFILE personal'
folder-hook work 'source ~/.config/mutt/work-identities.muttrc; setenv TASKMAIL_PROFILE work'
```

Use the same fragment as that profile's `identity_file`. A fragment can start
with `unalternates *` before adding the profile's aliases. It supports static
`set from`, `alternates`, `unalternates`, comments, quoting, and `-group` labels.
Taskmail does not execute arbitrary folder hooks: select the corresponding
profile explicitly for synchronization hooks and standalone commands.

Physical backslash-newline continuations are joined before tokenization, as in
Mutt, including within quotes and after another backslash.

Mutt's rules are not simply last-match-wins: negative patterns veto matching
positive patterns; re-adding an identical pattern removes its opposite entry.
The configured From address remains an own address. Patterns use the same
POSIX ERE engine on Unix. Windows is unsupported.

## Todoman

Numeric IDs, task creation, and frontend editing use Todoman's CLI. New tasks are
identified from the ID printed by `todo --color never new`, not by scanning for
new files. Failure diagnostics label stdout and stderr independently.

With Todoman's `repl` extra:

```text
$ todo repl
> !taskmailctl --profile work open 42
> !taskmailctl --profile work task n-a14f7c20 --edit
```

Mutt takes over the terminal and returns to the REPL on exit. The task command
resolves the current frontend ID rather than trusting one from an older cache.
Editing through `taskmailctl task --edit` refreshes annotations afterward.
When editing directly in Todoman, run `taskmailctl refresh` after saving.

## Desktop notifications and synchronization hooks

Run `taskmailctl --profile work notify` after indexing and any tagging used by
your configuration. Integrate it into your synchronizer's existing notmuch
`post-new` hook; preserve other hook operations. Each profile is checked
separately. The environment must include the desktop user's D-Bus session.

An alert contains the task summary, incoming subject, short reference, and profile.
Own-address replies never generate alerts and acknowledge their reply ancestors,
not sibling branches or later replies. Messages with any `X-Mutt-*` header
(case-insensitive), such as `X-Mutt-Fcc`, are treated as postponed drafts: they
neither trigger alerts nor acknowledge ancestors, even if `sent_query` matches.
If a draft and a sent copy share a Message-ID, the copy without those private
headers takes precedence.

`sent_query` is optional: use it if your index includes drafts from other
clients, imported mail, or other own-address material that should not count as a
sent reply. Mutt's private headers are a client-specific convention, not a
general draft indicator for every mail client. Otherwise matching your shared
identities is enough. Checks cannot anticipate a reply not yet indexed.

`notify --dry-run` previews without acknowledging messages or committing
baselines (though it may create an empty state database and refresh annotations).
New watches are baselined silently. Completed/cancelled tasks are not watched.
Failed notifications are retried; successful deliveries survive other failures.
A crash between desktop delivery and SQLite commit may duplicate an alert.

See [systemd deployment](systemd.md) for optional services and a fallback timer.
