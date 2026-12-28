use anyhow::Result;
use std::io::{BufRead, Write};
use std::path::Path;

pub fn filter(cache: Option<&Path>) -> Result<()> {
    stream(
        &mut std::io::stdin().lock(),
        &mut std::io::BufWriter::new(std::io::stdout().lock()),
        cache,
    )
}

/// Buffer only the bounded header section; copy body bytes through unchanged.
pub fn stream(
    reader: &mut impl BufRead,
    output: &mut impl Write,
    cache: Option<&Path>,
) -> Result<()> {
    let mut headers = Vec::new();
    let newline_result = crate::email::read_header_block(reader, &mut headers);
    let newline = newline_result.as_ref().ok().copied().flatten();
    let tasks = newline
        .and_then(|_| crate::email::header_id(&headers).ok())
        .and_then(|id| {
            let path = cache?;
            crate::cache::lookup(path, &id).ok()
        })
        .unwrap_or_default();
    if let Some(newline) = newline.filter(|_| !tasks.is_empty()) {
        let end = headers.len().saturating_sub(newline.bytes().len());
        output.write_all(headers.get(..end).unwrap_or_default())?;
        for task in tasks {
            write!(
                output,
                "Taskmail-Task: {} -- {} [{}]{}",
                crate::text::single_line(&task.task_uid),
                crate::text::single_line(&task.summary),
                task.association.as_str(),
                newline.text()
            )?;
        }
        output.write_all(newline.bytes())?;
    } else {
        output.write_all(&headers)?;
    }
    std::io::copy(reader, output)?;
    output.flush()?;
    newline_result?;
    Ok(())
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "Fixture operations must succeed")]
mod tests {
    use super::*;
    use crate::cache::{Annotation, Association, replace};

    fn annotate(input: &[u8], cache: Option<&Path>) -> Vec<u8> {
        let mut output = Vec::new();
        stream(&mut std::io::Cursor::new(input), &mut output, cache).unwrap();
        output
    }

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
                association: Association::Thread,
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
    fn oversized_headers_pass_through_intact_before_reporting_the_limit() {
        let mut input = b"Message-ID: <a>\nX-Test: ".to_vec();
        input.resize(crate::email::MAX_HEADER_BYTES.saturating_add(1), b'x');
        input.extend_from_slice(b"\n\nbody\xff");
        let mut output = Vec::new();
        let error = stream(&mut std::io::Cursor::new(&input), &mut output, None).unwrap_err();
        assert_eq!(output, input);
        assert_eq!(
            error.to_string(),
            format!(
                "message headers exceed {} bytes",
                crate::email::MAX_HEADER_BYTES
            )
        );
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
                association: Association::Direct,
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
