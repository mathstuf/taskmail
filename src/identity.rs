use anyhow::{Context, Result, bail, ensure};
use std::ffi::{CStr, CString};
use std::path::Path;

struct Regex {
    expression: String,
    compiled: Box<libc::regex_t>,
}

impl Regex {
    fn new(expression: &str) -> Result<Self> {
        let pattern = CString::new(expression)?;
        let mut compiled = Box::<libc::regex_t>::new_uninit();
        // regcomp initializes the allocation on success; regfree owns its internals.
        let status = unsafe {
            libc::regcomp(
                compiled.as_mut_ptr(),
                pattern.as_ptr(),
                libc::REG_EXTENDED | libc::REG_ICASE | libc::REG_NOSUB,
            )
        };
        if status != 0 {
            let mut buffer = [0 as libc::c_char; 256];
            unsafe {
                libc::regerror(status, std::ptr::null(), buffer.as_mut_ptr(), buffer.len());
            }
            let error = unsafe { CStr::from_ptr(buffer.as_ptr()) }.to_string_lossy();
            bail!("invalid alternates regex {expression:?}: {error}");
        }
        Ok(Self {
            expression: expression.into(),
            compiled: unsafe { compiled.assume_init() },
        })
    }

    fn matches(&self, address: &str) -> bool {
        let Ok(address) = CString::new(address) else {
            return false;
        };
        // REG_NOSUB means no output match buffer is required.
        unsafe {
            libc::regexec(
                &*self.compiled,
                address.as_ptr(),
                0,
                std::ptr::null_mut(),
                0,
            ) == 0
        }
    }
}

impl Drop for Regex {
    fn drop(&mut self) {
        unsafe { libc::regfree(&mut *self.compiled) }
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
        for line in text.replace("\\\n", "").lines() {
            let tokens = tokens(line)?;
            let Some(command) = tokens.first().map(String::as_str) else {
                continue;
            };
            match command {
                "set" => {
                    let setting = tokens[1..].join(" ");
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
                    ensure!(tokens.len() > 1, "{command} requires at least one pattern");
                    let mut index = 1;
                    while index < tokens.len() {
                        let pattern = &tokens[index];
                        if pattern == "-group" {
                            ensure!(index + 1 < tokens.len(), "-group requires a name");
                            index += 2;
                            continue;
                        }
                        if command == "unalternates" && pattern == "*" {
                            identities.includes.clear();
                        } else if command == "alternates" {
                            identities
                                .excludes
                                .retain(|regex| regex.expression != *pattern);
                            identities
                                .includes
                                .retain(|regex| regex.expression != *pattern);
                            identities.includes.push(Regex::new(pattern)?);
                        } else {
                            identities
                                .includes
                                .retain(|regex| regex.expression != *pattern);
                            identities
                                .excludes
                                .retain(|regex| regex.expression != *pattern);
                            identities.excludes.push(Regex::new(pattern)?);
                        }
                        index += 1;
                    }
                }
                _ => bail!("unsupported identity-file command: {command}"),
            }
        }
        ensure!(
            !identities.from.is_empty() || !identities.includes.is_empty(),
            "identity file defines no own addresses"
        );
        Ok(identities)
    }

    pub fn is_own(&self, address: &str) -> bool {
        self.from
            .iter()
            .any(|from| from.eq_ignore_ascii_case(address))
            || (self.includes.iter().any(|regex| regex.matches(address))
                && !self.excludes.iter().any(|regex| regex.matches(address)))
    }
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
