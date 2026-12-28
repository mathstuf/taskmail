use anyhow::{Context as _, Result, bail, ensure};
#[cfg(unix)]
use std::ffi::{CStr, CString};
use std::path::Path;

struct Regex {
    expression: String,
    #[cfg(unix)]
    compiled: Box<libc::regex_t>,
}

impl Regex {
    fn new(expression: &str) -> Result<Self> {
        #[cfg(unix)]
        {
            let pattern = CString::new(expression)?;
            let mut compiled = Box::<libc::regex_t>::new_uninit();
            // SAFETY: the writable allocation fits regex_t; pattern is NUL-terminated.
            let status = unsafe {
                libc::regcomp(
                    compiled.as_mut_ptr(),
                    pattern.as_ptr(),
                    libc::REG_EXTENDED | libc::REG_ICASE | libc::REG_NOSUB,
                )
            };
            if status != 0 {
                // POSIX regerror reports the required size, including its NUL.
                // SAFETY: POSIX permits null buffers when requesting the required size.
                let length =
                    unsafe { libc::regerror(status, std::ptr::null(), std::ptr::null_mut(), 0) };
                let mut buffer: Vec<libc::c_char> = vec![0; length.max(1)];
                // SAFETY: the allocated buffer has the complete reported capacity.
                unsafe {
                    libc::regerror(status, std::ptr::null(), buffer.as_mut_ptr(), buffer.len());
                }
                // SAFETY: regerror always NUL-terminates a nonempty output buffer.
                let error = unsafe { CStr::from_ptr(buffer.as_ptr()) }.to_string_lossy();
                bail!("invalid alternates regex {expression:?}: {error}");
            }
            Ok(Self {
                expression: expression.into(),
                // SAFETY: regcomp succeeded and initialized the regex_t allocation.
                compiled: unsafe { compiled.assume_init() },
            })
        }
        #[cfg(not(unix))]
        {
            unimplemented!("Who uses mutt, notmuch, and todoman on Windows?")
        }
    }

    fn matches(&self, address: &str) -> bool {
        #[cfg(unix)]
        {
            let Ok(address) = CString::new(address) else {
                return false;
            };
            // SAFETY: this compiled regex is valid and REG_NOSUB needs no match buffer.
            unsafe {
                libc::regexec(
                    &raw const *self.compiled,
                    address.as_ptr(),
                    0,
                    std::ptr::null_mut(),
                    0,
                ) == 0
            }
        }
        #[cfg(not(unix))]
        {
            unimplemented!("Who uses mutt, notmuch, and todoman on Windows?")
        }
    }
}

#[cfg(unix)]
impl Drop for Regex {
    fn drop(&mut self) {
        // SAFETY: only successful regcomp allocations reach this owning wrapper.
        unsafe { libc::regfree(&raw mut *self.compiled) }
    }
}

pub struct Identities {
    from: Vec<String>,
    includes: Vec<Regex>,
    excludes: Vec<Regex>,
}

impl Identities {
    pub fn load(path: Option<&Path>) -> Result<Self> {
        let path = path.context(
            "notifications require identity_file: a static identity fragment also sourced by Mutt",
        )?;
        Self::parse(&std::fs::read_to_string(path)?)
            .with_context(|| format!("reading Mutt identities from {}", path.display()))
    }

    fn parse(text: &str) -> Result<Self> {
        let mut identities = Self {
            from: Vec::new(),
            includes: Vec::new(),
            excludes: Vec::new(),
        };
        for line in join_continuations(text).lines() {
            let tokens = tokens(line)?;
            let Some((command, arguments)) = tokens.split_first() else {
                continue;
            };
            match command.as_str() {
                "set" => {
                    let setting = arguments.join(" ");
                    let Some((name, value)) = setting.split_once('=') else {
                        bail!("identity file only supports set from=ADDRESS");
                    };
                    ensure!(
                        name.trim() == "from",
                        "identity file only supports set from=ADDRESS"
                    );
                    let mut addresses = Vec::new();
                    for address in mailparse::addrparse(value.trim())?.iter() {
                        let mailparse::MailAddr::Single(address) = address else {
                            bail!("from must be a single mailbox");
                        };
                        addresses.push(address.addr.clone());
                    }
                    ensure!(addresses.len() == 1, "from must be a single mailbox");
                    identities.from = addresses;
                }
                "alternates" | "unalternates" => {
                    ensure!(
                        !arguments.is_empty(),
                        "{command} requires at least one pattern"
                    );
                    let mut arguments = arguments.iter();
                    while let Some(pattern) = arguments.next() {
                        if pattern == "-group" {
                            ensure!(arguments.next().is_some(), "-group requires a name");
                            continue;
                        }
                        if command == "unalternates" && pattern == "*" {
                            identities.includes.clear();
                        } else {
                            identities
                                .includes
                                .retain(|rule| rule.expression != *pattern);
                            identities
                                .excludes
                                .retain(|rule| rule.expression != *pattern);
                            let rules = if command == "alternates" {
                                &mut identities.includes
                            } else {
                                &mut identities.excludes
                            };
                            rules.push(Regex::new(pattern)?);
                        }
                    }
                }
                _ => bail!("unsupported identity-file command: {command}"),
            }
        }
        ensure!(
            !identities.is_empty(),
            "identity file defines no own addresses"
        );
        Ok(identities)
    }

    #[must_use]
    pub fn is_own(&self, address: &str) -> bool {
        self.from
            .iter()
            .any(|from| from.eq_ignore_ascii_case(address))
            // Mutt exclusions override every positive rule, not just earlier ones.
            || (self.includes.iter().any(|rule| rule.matches(address))
                && !self.excludes.iter().any(|rule| rule.matches(address)))
    }

    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.from.is_empty() && self.includes.is_empty()
    }
}

/// Mutt joins physical lines before tokenization, including inside quotes.
fn join_continuations(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    for physical in text.split_inclusive('\n') {
        if let Some(line) = physical.strip_suffix('\n') {
            let line = line.strip_suffix('\r').unwrap_or(line);
            if let Some(continued) = line.strip_suffix('\\') {
                result.push_str(continued);
            } else {
                result.push_str(line);
                result.push('\n');
            }
        } else {
            result.push_str(physical);
        }
    }
    result
}

/// Accept a deliberately static subset, rather than execute arbitrary Mutt configuration.
fn tokens(line: &str) -> Result<Vec<String>> {
    let mut output = Vec::new();
    let mut token = String::new();
    let mut quote = None;
    let mut characters = line.chars().peekable();
    let mut started = false;
    while let Some(character) = characters.next() {
        if character == '\\' && quote != Some('\'') {
            token.push(
                characters
                    .next()
                    .context("trailing escape in identity file")?,
            );
            started = true;
        } else if quote == Some(character) {
            quote = None;
        } else if quote.is_none() && (character == '"' || character == '\'') {
            quote = Some(character);
            started = true;
        } else if character == '`'
            || (character == '$'
                && characters.peek().is_some_and(|character| {
                    character.is_ascii_alphabetic() || "_{".contains(*character)
                }))
        {
            bail!("identity file must be static; substitutions are not supported");
        } else if quote.is_none() && character == '#' {
            break;
        } else if quote.is_none() && character == ';' {
            bail!("use one identity command per line");
        } else if quote.is_none() && character.is_whitespace() {
            if started {
                output.push(std::mem::take(&mut token));
                started = false;
            }
        } else {
            token.push(character);
            started = true;
        }
    }
    ensure!(quote.is_none(), "unterminated quote in identity file");
    if started {
        output.push(token);
    }
    Ok(output)
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "Fixture operations must succeed")]
#[expect(
    clippy::expect_used,
    reason = "Fixture rejection must produce an error"
)]
mod tests {
    use super::*;

    #[test]
    fn uses_posix_patterns_and_mutt_exclusions() {
        let identities = Identities::parse(
            "set from = 'Me <primary@example.org>'\n\
             alternates -group self '^alias[[:digit:]]+@example[.]org$' '^primary@example[.]org$'\n\
             unalternates '^alias9@example[.]org$' '^primary@example[.]org$'\n",
        )
        .unwrap();
        assert!(identities.is_own("PRIMARY@example.org"));
        assert!(identities.is_own("ALIAS12@example.org"));
        assert!(!identities.is_own("alias9@example.org"));
        assert!(!identities.is_own("not-alias12@example.org"));
    }

    #[test]
    fn readding_patterns_removes_identical_exclusions() {
        let identities =
            Identities::parse("alternates '^a@b$'\nunalternates '^a@b$'\nalternates '^a@b$'")
                .unwrap();
        assert!(identities.is_own("a@b"));
    }

    #[test]
    fn exclusions_veto_different_includes_regardless_of_command_order() {
        for config in [
            "alternates '.*@example[.]org$'\nunalternates '^blocked@example[.]org$'\n",
            "unalternates '^blocked@example[.]org$'\nalternates '.*@example[.]org$'\n",
        ] {
            let identities = Identities::parse(config).unwrap();
            assert!(identities.is_own("mine@example.org"));
            assert!(!identities.is_own("blocked@example.org"));
        }
    }

    #[test]
    fn clearing_alternates_retains_from_and_global_exclusions() {
        let identities = Identities::parse(
            "set from=primary@example.org\nalternates '^old@example[.]org$'\n\
             unalternates '^blocked@example[.]org$'\nunalternates *\n\
             alternates '^new@example[.]org$' '.*@example[.]org$'\n",
        )
        .unwrap();
        assert!(identities.is_own("primary@example.org"));
        assert!(identities.is_own("new@example.org"));
        assert!(!identities.is_own("blocked@example.org"));
        let cleared = Identities::parse(
            "set from=primary@example.org\nalternates '^old@example[.]org$'\nunalternates *",
        )
        .unwrap();
        assert!(!cleared.is_own("old@example.org"));
    }

    #[test]
    fn continuation_removes_one_backslash_even_after_another_backslash() {
        for newline in ["\n", "\r\n"] {
            let text = format!("alternates '^alias\\\\{newline}.example[.]org$'{newline}");
            assert_eq!(
                join_continuations(&text),
                "alternates '^alias\\.example[.]org$'\n"
            );
            let identities = Identities::parse(&text).unwrap();
            assert!(identities.is_own("alias.example.org"));
            assert!(!identities.is_own("aliasXexample.org"));
        }
    }

    #[test]
    fn unterminated_final_escape_is_not_discarded_as_a_continuation() {
        let text = "alternates ^a@b$\\";
        assert_eq!(join_continuations(text), text);
        let error = Identities::parse(text).err().unwrap();
        assert_eq!(error.to_string(), "trailing escape in identity file");
    }

    #[test]
    fn rejects_dynamic_configuration_instead_of_silently_misreading_it() {
        for (text, expected) in [
            (
                "source other.muttrc",
                "unsupported identity-file command: source",
            ),
            (
                "alternates `command`",
                "identity file must be static; substitutions are not supported",
            ),
            (
                "set from=$EMAIL",
                "identity file must be static; substitutions are not supported",
            ),
        ] {
            let error = Identities::parse(text)
                .err()
                .expect("configuration was accepted");
            assert_eq!(error.to_string(), expected);
        }
    }
}
