/// Keep untrusted email and task text from becoming terminal control sequences.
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
mod tests {
    #[test]
    fn removes_controls_without_destroying_unicode_text() {
        assert_eq!(
            super::single_line("Café\r\n\x1b]title\x07"),
            "Café   ]title "
        );
    }
}
