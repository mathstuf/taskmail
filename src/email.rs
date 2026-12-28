//! RFC 5322 header parsing shared by mail indexing and streaming display filters.
use anyhow::{Context as _, Result, bail, ensure};
use mailparse::MailHeaderMap as _;
use std::collections::BTreeSet;
use std::io::{BufRead, Read as _};
use std::path::Path;

/// Maximum buffered header size; a defensive resource bound, not an RFC limit.
///
/// Allow room for routing, authentication, and long reply-ancestry headers,
/// without allocating an entire attachment when the header boundary is missing.
pub const MAX_HEADER_BYTES: usize = 64 * 1024;

/// The physical blank-line convention terminating an RFC 5322 header section.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Newline {
    Unix,
    Windows,
}

impl Newline {
    /// The bytes used for one line ending.
    #[must_use]
    pub const fn bytes(self) -> &'static [u8] {
        self.text().as_bytes()
    }

    /// The text used when inserting new display-only headers.
    #[must_use]
    pub const fn text(self) -> &'static str {
        match self {
            Self::Unix => "\n",
            Self::Windows => "\r\n",
        }
    }
}

/// Buffer the complete header block for parsing and return its terminating newline style.
///
/// On error, `output` still contains everything consumed, allowing passthrough.
pub fn read_header_block(
    reader: &mut impl BufRead,
    output: &mut Vec<u8>,
) -> Result<Option<Newline>> {
    loop {
        let start = output.len();
        let remaining = MAX_HEADER_BYTES.saturating_sub(start).saturating_add(1);
        let read = reader
            .by_ref()
            .take(u64::try_from(remaining)?)
            .read_until(b'\n', output)?;
        ensure!(
            output.len() <= MAX_HEADER_BYTES,
            "message headers exceed {MAX_HEADER_BYTES} bytes"
        );
        if read == 0 {
            return Ok(None);
        }
        match output.get(start..).unwrap_or_default() {
            b"\n" => return Ok(Some(Newline::Unix)),
            b"\r\n" => return Ok(Some(Newline::Windows)),
            _ => {}
        }
    }
}

/// Metadata for one message; absent subjects remain absent rather than invented.
#[derive(Clone, Debug, serde::Serialize)]
pub struct Message {
    pub id: String,
    pub subject: Option<String>,
    pub from: Vec<String>,
    pub references: BTreeSet<String>,
    /// Mutt's private headers identify postponed mail, not a sent reply.
    pub draft: bool,
}

/// Read metadata without loading the MIME body.
pub fn read_message(path: &Path) -> Result<Message> {
    let mut reader = std::io::BufReader::new(std::fs::File::open(path)?);
    let mut headers = Vec::new();
    read_header_block(&mut reader, &mut headers)?;
    parse_message(&headers)
}

fn headers(input: &[u8]) -> Result<Vec<mailparse::MailHeader<'_>>> {
    // Mutt can include the mbox envelope separator in its rendered header block.
    let input = if input.starts_with(b"From ") {
        input
            .splitn(2, |byte| *byte == b'\n')
            .nth(1)
            .unwrap_or_default()
    } else {
        input
    };
    Ok(mailparse::parse_headers(input)?.0)
}

fn id_from_headers(headers: &[mailparse::MailHeader<'_>]) -> Result<String> {
    let mut ids = headers.get_all_values("Message-ID");
    let count = ids.len();
    let id = ids
        .pop()
        .context("expected exactly one Message-ID header, found 0")?;
    ensure!(
        ids.is_empty(),
        "expected exactly one Message-ID header, found {count}"
    );
    message_id(&id)
}

/// Extract the sole Message-ID using the same parser as ordinary metadata.
pub fn header_id(input: &[u8]) -> Result<String> {
    id_from_headers(&headers(input)?)
}

/// Parse RFC 5322 headers; mailparse stops at the first physical blank line.
pub fn parse_message(input: &[u8]) -> Result<Message> {
    let headers = headers(input)?;
    let id = id_from_headers(&headers)?;
    let mut from = Vec::new();
    for value in headers.get_all_values("From") {
        for address in mailparse::addrparse(&value)?.iter() {
            match address {
                mailparse::MailAddr::Single(address) => from.push(address.addr.clone()),
                mailparse::MailAddr::Group(group) => {
                    from.extend(group.addrs.iter().map(|address| address.addr.clone()));
                }
            }
        }
    }
    let mut references = BTreeSet::new();
    for value in headers
        .get_all_values("References")
        .into_iter()
        .chain(headers.get_all_values("In-Reply-To"))
    {
        let mut remaining = value.as_str();
        while let Some((_, after)) = remaining.split_once('<') {
            let Some((id, tail)) = after.split_once('>') else {
                break;
            };
            if let Ok(id) = message_id(id) {
                references.insert(id);
            }
            remaining = tail;
        }
    }
    Ok(Message {
        id,
        subject: headers.get_first_value("Subject"),
        from,
        references,
        draft: headers.iter().any(|header| {
            header
                .get_key_ref()
                .get(..7)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("X-Mutt-"))
        }),
    })
}

/// Read an explicit ID or an email supplied on stdin.
pub fn input_message_id(value: Option<&str>) -> Result<String> {
    Ok(input_message(value)?.id)
}

/// Consume piped input without retaining its body, so Mutt's pipe writer finishes.
pub fn input_message(value: Option<&str>) -> Result<Message> {
    if let Some(value) = value {
        return Ok(Message {
            id: message_id(value)?,
            subject: None,
            from: Vec::new(),
            references: BTreeSet::new(),
            draft: false,
        });
    }
    let mut reader = std::io::stdin().lock();
    let mut input = Vec::new();
    let result = read_header_block(&mut reader, &mut input);
    std::io::copy(&mut reader, &mut std::io::sink())?;
    result?;
    parse_message(&input)
}

/// Normalize the angle-bracket wrapper described by RFC 5322 §3.6.4.
///
/// This intentionally also accepts notmuch-generated IDs; it is not a complete
/// RFC addr-spec validator. Controls, whitespace and extra wrappers are rejected.
pub fn message_id(value: &str) -> Result<String> {
    let id = value.trim();
    let id = id
        .strip_prefix('<')
        .and_then(|id| id.strip_suffix('>'))
        .unwrap_or(id);
    if id.is_empty()
        || id.chars().any(|character| {
            character.is_control() || character.is_whitespace() || "<>".contains(character)
        })
    {
        bail!("invalid Message-ID: {value:?}");
    }
    Ok(id.to_owned())
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "Fixture operations must succeed")]
mod tests {
    use super::*;

    #[test]
    fn canonicalizes_ids_without_changing_case() {
        assert_eq!(message_id(" <Local@Example> ").unwrap(), "Local@Example");
        assert_eq!(message_id("local@example").unwrap(), "local@example");
    }

    #[test]
    fn rejects_multiple_ids_and_header_injection() {
        for value in ["", "<>", "<a> <b>", "a\nb", "<a"] {
            assert_eq!(
                message_id(value).unwrap_err().to_string(),
                format!("invalid Message-ID: {value:?}")
            );
        }
    }

    #[test]
    fn reads_unfolded_headers_and_rejects_ambiguous_ids() {
        assert_eq!(
            header_id(b"Message-ID:\n <Local@Example>\n\nbody").unwrap(),
            "Local@Example"
        );
        assert_eq!(
            header_id(b"Message-ID: <a>\nMessage-ID: <b>\n\n")
                .unwrap_err()
                .to_string(),
            "expected exactly one Message-ID header, found 2"
        );
        assert_eq!(
            header_id(b"Subject: no ID\n\n").unwrap_err().to_string(),
            "expected exactly one Message-ID header, found 0"
        );
    }

    #[test]
    fn ignores_body_headers_and_preserves_missing_subjects() {
        let message = parse_message(b"Message-ID: <a>\r\n\r\nMessage-ID: <b>\n\n").unwrap();
        assert_eq!(message.id, "a");
        assert_eq!(message.subject, None);
    }

    #[test]
    fn recognizes_private_mutt_headers_only_in_the_header_section() {
        for header in [
            "X-Mutt-Fcc: =Sent",
            "x-mUtT-ReFeReNcEs: <parent>",
            "X-Mutt-Test:",
        ] {
            let message =
                parse_message(format!("Message-ID: <a>\n{header}\n\n").as_bytes()).unwrap();
            assert!(message.draft);
        }
        for input in [
            "Message-ID: <a>\nX-Mutt: unrelated\n\n",
            "Message-ID: <a>\n\nX-Mutt-Fcc: =Sent\n",
        ] {
            assert!(!parse_message(input.as_bytes()).unwrap().draft);
        }
    }

    #[test]
    fn accepts_a_header_section_at_the_memory_limit() {
        let mut bytes = b"Message-ID: <a>\nX-Test: ".to_vec();
        bytes.resize(MAX_HEADER_BYTES.saturating_sub(2), b'x');
        bytes.extend_from_slice(b"\n\n");
        let mut reader = std::io::Cursor::new(&bytes);
        let mut consumed = Vec::new();
        assert_eq!(
            read_header_block(&mut reader, &mut consumed).unwrap(),
            Some(Newline::Unix)
        );
        assert_eq!(consumed, bytes);
    }

    #[test]
    fn bounds_header_memory_and_retains_consumed_bytes_on_error() {
        let bytes = vec![b'x'; MAX_HEADER_BYTES.saturating_add(100)];
        let mut reader = std::io::Cursor::new(&bytes);
        let mut consumed = Vec::new();
        let error = read_header_block(&mut reader, &mut consumed).unwrap_err();
        assert_eq!(
            error.to_string(),
            format!("message headers exceed {MAX_HEADER_BYTES} bytes")
        );
        assert_eq!(consumed.len(), MAX_HEADER_BYTES.saturating_add(1));
    }
}
