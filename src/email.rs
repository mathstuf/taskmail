use anyhow::{Result, bail};
use mailparse::MailHeaderMap;
use std::collections::BTreeSet;
use std::io::Read;
use std::path::Path;

#[derive(Clone, Debug, serde::Serialize)]
pub struct Message {
    pub id: String,
    pub subject: String,
    pub from: Vec<String>,
    pub references: BTreeSet<String>,
}

pub fn read_message(path: &Path) -> Result<Message> {
    use std::io::BufRead;
    let mut reader = std::io::BufReader::new(std::fs::File::open(path)?);
    let mut headers = Vec::new();
    loop {
        let start = headers.len();
        if reader.read_until(b'\n', &mut headers)? == 0 {
            break;
        }
        if &headers[start..] == b"\n" || &headers[start..] == b"\r\n" {
            break;
        }
        if headers.len() > 1024 * 1024 {
            bail!("message headers exceed 1 MiB: {}", path.display());
        }
    }
    parse_message(&headers)
}

pub fn parse_message(input: &[u8]) -> Result<Message> {
    let id = header_id(input)?;
    let (headers, _) = mailparse::parse_headers(input)?;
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
        subject: headers
            .get_first_value("Subject")
            .unwrap_or_else(|| "(no subject)".into()),
        from,
        references,
    })
}

pub fn input_message_id(value: Option<&str>) -> Result<String> {
    Ok(input_message(value)?.id)
}

pub fn input_message(value: Option<&str>) -> Result<Message> {
    if let Some(value) = value {
        return Ok(Message {
            id: message_id(value)?,
            subject: "(no subject)".into(),
            from: Vec::new(),
            references: BTreeSet::new(),
        });
    }
    let mut input = Vec::new();
    std::io::stdin().read_to_end(&mut input)?;
    parse_message(&input)
}

fn header_id(input: &[u8]) -> Result<String> {
    let (headers, _) = mailparse::parse_headers(input)?;
    let ids = headers.get_all_values("Message-ID");
    if ids.len() != 1 {
        bail!(
            "expected exactly one Message-ID header, found {}",
            ids.len()
        );
    }
    message_id(&ids[0])
}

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
    Ok(id.to_string())
}

#[cfg(test)]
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
    }
}
