use anyhow::Result;
use std::io::{Read, Write};
use std::path::Path;

pub fn filter(cache: Option<&Path>) -> Result<()> {
    let mut input = Vec::new();
    std::io::stdin().read_to_end(&mut input)?;
    std::io::stdout().write_all(&annotate(&input, cache))?;
    Ok(())
}

fn annotate(input: &[u8], cache: Option<&Path>) -> Vec<u8> {
    let Some(separator) = [
        input
            .windows(2)
            .position(|bytes| bytes == b"\n\n")
            .map(|position| (position, 2)),
        {
            input
                .windows(4)
                .position(|bytes| bytes == b"\r\n\r\n")
                .map(|position| (position, 4))
        },
    ]
    .into_iter()
    .flatten()
    .min_by_key(|separator| separator.0) else {
        return input.to_vec();
    };
    let headers = String::from_utf8_lossy(&input[..separator.0]);
    let mut message_id = String::new();
    let mut in_message_id = false;
    for line in headers.lines() {
        if line.starts_with([' ', '\t']) {
            if in_message_id {
                message_id.push_str(line.trim());
            }
        } else {
            in_message_id = false;
            if let Some((name, value)) = line.split_once(':')
                && name.eq_ignore_ascii_case("message-id")
            {
                message_id = value.trim().to_string();
                in_message_id = true;
            }
        }
    }
    let tasks = cache
        .and_then(|path| crate::cache::lookup(path, &message_id).ok())
        .unwrap_or_default();
    if tasks.is_empty() {
        return input.to_vec();
    }
    let newline = if separator.1 == 4 { "\r\n" } else { "\n" };
    let mut output = input[..separator.0].to_vec();
    for task in tasks {
        output.extend_from_slice(
            format!(
                "{newline}Taskmail-Task: {} -- {} [{}]",
                crate::text::single_line(&task.task_uid),
                crate::text::single_line(&task.summary),
                if task.direct { "direct" } else { "thread" }
            )
            .as_bytes(),
        );
    }
    output.extend_from_slice(&input[separator.0..]);
    output
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cache::{Annotation, replace};

    #[test]
    fn preserves_body_bytes_and_adds_thread_annotation() {
        let dir = crate::test_dir();
        let path = dir.path().join("cache.sqlite3");
        replace(
            &path,
            &[Annotation {
                message_id: "a@example.org".into(),
                task_uid: "task-1".into(),
                summary: "Deploy\nnow".into(),
                direct: false,
            }],
        )
        .unwrap();
        let input = b"Subject: Update\r\nMessage-ID:\r\n <a@example.org>\r\n\r\nbody\xff\r\n";
        let output = annotate(input, Some(&path));
        assert!(output.ends_with(b"\r\n\r\nbody\xff\r\n"));
        assert!(
            String::from_utf8_lossy(&output)
                .contains("Taskmail-Task: task-1 -- Deploy now [thread]\r\n")
        );
    }

    #[test]
    fn unavailable_cache_is_a_byte_for_byte_passthrough() {
        let input = b"Message-ID: <a@example.org>\n\nbody\xff";
        assert_eq!(annotate(input, None), input);
    }

    #[test]
    fn body_newlines_do_not_override_a_crlf_header_boundary() {
        let dir = crate::test_dir();
        let path = dir.path().join("cache.sqlite3");
        replace(
            &path,
            &[Annotation {
                message_id: "a@example.org".into(),
                task_uid: "uid".into(),
                summary: "Task".into(),
                direct: true,
            }],
        )
        .unwrap();
        let input = b"Message-ID: <a@example.org>\r\n\r\nbody\n\nmore";
        assert_eq!(
            annotate(input, Some(&path)),
            b"Message-ID: <a@example.org>\r\nTaskmail-Task: uid -- Task [direct]\r\n\r\nbody\n\nmore"
        );
    }
}
