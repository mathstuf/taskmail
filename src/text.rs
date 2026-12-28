/// Keep untrusted email and task text from becoming terminal control sequences.
#[must_use]
pub fn single_line(text: &str) -> String {
    text.chars()
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .collect()
}

#[cfg(test)]
#[expect(
    clippy::non_ascii_literal,
    reason = "Unicode fixtures exercise display sanitization"
)]
mod tests {
    #[test]
    fn removes_controls_without_destroying_unicode_text() {
        assert_eq!(
            super::single_line("Café\r\n\x1b]title\x07"),
            "Café   ]title "
        );
    }
}
