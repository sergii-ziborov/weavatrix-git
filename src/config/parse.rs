//! The git config file syntax: sections, subsections, quotes, escapes, line joins.

use crate::{Result, error::invalid};

/// One `key = value` pair. A key with no `=` has no value (boolean true).
pub(super) type Pair = (String, Option<String>);

pub(crate) fn parse(data: &[u8]) -> Result<Vec<Pair>> {
    let data = data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(data);
    let mut reader = Reader { data, at: 0 };
    let mut section = String::new();
    let mut pairs = Vec::new();
    while let Some(byte) = reader.next() {
        match byte {
            b' ' | b'\t' | b'\r' | b'\n' => {}
            b'#' | b';' => reader.skip_line(),
            b'[' => section = reader.section()?,
            byte if byte.is_ascii_alphabetic() && !section.is_empty() => {
                let (name, value) = reader.pair(byte)?;
                pairs.push((format!("{section}.{name}"), value));
            }
            _ => return Err(invalid("invalid config file")),
        }
    }
    Ok(pairs)
}

struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn next(&mut self) -> Option<u8> {
        let mut byte = self.data.get(self.at).copied()?;
        self.at += 1;
        if byte == b'\r' && self.data.get(self.at) == Some(&b'\n') {
            self.at += 1;
            byte = b'\n';
        }
        Some(byte)
    }

    fn skip_line(&mut self) {
        while self.next().is_some_and(|byte| byte != b'\n') {}
    }

    fn section(&mut self) -> Result<String> {
        let mut name = Vec::new();
        let broken = || invalid("invalid config section");
        loop {
            match self.next().ok_or_else(broken)? {
                b']' => break,
                b' ' | b'\t' => {
                    self.subsection(&mut name)?;
                    break;
                }
                byte if byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'.' => {
                    name.push(byte.to_ascii_lowercase());
                }
                _ => return Err(broken()),
            }
        }
        Ok(String::from_utf8_lossy(&name).into_owned())
    }

    fn subsection(&mut self, name: &mut Vec<u8>) -> Result<()> {
        let broken = || invalid("invalid config subsection");
        let mut byte = self.next().ok_or_else(broken)?;
        while byte == b' ' || byte == b'\t' {
            byte = self.next().ok_or_else(broken)?;
        }
        if byte != b'"' {
            return Err(broken());
        }
        name.push(b'.');
        loop {
            match self.next().ok_or_else(broken)? {
                b'"' => break,
                b'\n' => return Err(broken()),
                b'\\' => name.push(self.next().ok_or_else(broken)?),
                byte => name.push(byte),
            }
        }
        if self.next() == Some(b']') {
            Ok(())
        } else {
            Err(broken())
        }
    }

    fn pair(&mut self, first: u8) -> Result<(String, Option<String>)> {
        let mut name = String::from(char::from(first.to_ascii_lowercase()));
        let mut byte = self.next();
        while let Some(value) = byte.filter(|b| b.is_ascii_alphanumeric() || *b == b'-') {
            name.push(char::from(value.to_ascii_lowercase()));
            byte = self.next();
        }
        while matches!(byte, Some(b' ' | b'\t')) {
            byte = self.next();
        }
        match byte {
            None | Some(b'\n') => Ok((name, None)),
            Some(b'#' | b';') => {
                self.skip_line();
                Ok((name, None))
            }
            Some(b'=') => Ok((name, Some(self.value()?))),
            _ => Err(invalid("invalid config key")),
        }
    }

    fn value(&mut self) -> Result<String> {
        let mut value = Vec::new();
        let mut quoted = false;
        let mut kept = 0;
        while let Some(byte) = self.next() {
            match byte {
                b'\n' => break,
                b' ' | b'\t' if !quoted && value.is_empty() => continue,
                b'#' | b';' if !quoted => {
                    self.skip_line();
                    break;
                }
                b'"' => quoted = !quoted,
                b'\\' => match self.next() {
                    Some(b'\n') => continue,
                    Some(b'n') => value.push(b'\n'),
                    Some(b't') => value.push(b'\t'),
                    Some(b'b') => value.push(8),
                    Some(other @ (b'"' | b'\\')) => value.push(other),
                    _ => return Err(invalid("invalid config escape")),
                },
                other => value.push(other),
            }
            if quoted || !matches!(byte, b' ' | b'\t') {
                kept = value.len();
            }
        }
        if quoted {
            return Err(invalid("unterminated config quote"));
        }
        value.truncate(kept);
        Ok(String::from_utf8_lossy(&value).into_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::parse;

    #[test]
    fn reads_quotes_escapes_joins_and_subsections() {
        let text = b"; note\n[Core]\n\tAutoCRLF = true # why\n\tbare\n[branch \"Feat/x\"]\n merge = \" a#b \"  \r\n path = C:\\\\x\\\n y\n[a.B] c=1\n";
        let pairs = parse(text).unwrap();
        let expected = [
            ("core.autocrlf", Some("true")),
            ("core.bare", None),
            ("branch.Feat/x.merge", Some(" a#b ")),
            ("branch.Feat/x.path", Some("C:\\x y")),
            ("a.b.c", Some("1")),
        ];
        let got: Vec<_> = pairs
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_deref()))
            .collect();
        assert_eq!(got, expected);
        assert!(parse(b"[core\n").is_err());
        assert!(parse(b"key = 1\n").is_err());
    }
}
