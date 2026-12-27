use anyhow::{Result, bail};
use mailparse::MailHeaderMap;
use std::io::Read;

pub fn input_message_id(value: Option<&str>) -> Result<String> {
    if let Some(value) = value {
        return message_id(value);
    }
    let mut input = Vec::new();
    std::io::stdin().read_to_end(&mut input)?;
    header_id(&input)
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
