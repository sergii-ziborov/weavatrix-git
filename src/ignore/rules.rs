//! The lines of one ignore file.

use crate::glob;

#[derive(Debug)]
struct Rule {
    pattern: Vec<u8>,
    negated: bool,
    folder_only: bool,
    /// No slash in the pattern: it is matched against the last name alone.
    name_only: bool,
}

/// Rules of one file, relative to `base` (empty, or a folder ending in `/`).
#[derive(Debug, Default)]
pub(crate) struct Rules {
    base: Vec<u8>,
    rules: Vec<Rule>,
}

impl Rules {
    pub(crate) fn parse(base: &[u8], data: &[u8]) -> Self {
        let data = data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(data);
        Self {
            base: base.to_vec(),
            rules: data.split(|byte| *byte == b'\n').filter_map(rule).collect(),
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    /// `Some(ignored)` from the last rule that matches, `None` if none does.
    pub(crate) fn decide(&self, path: &[u8], folder: bool, fold: bool) -> Option<bool> {
        let local = path.get(self.base.len()..)?;
        let name = local.rsplit(|byte| *byte == b'/').next().unwrap_or(local);
        self.rules
            .iter()
            .rev()
            .find(|rule| {
                let text = if rule.name_only { name } else { local };
                (folder || !rule.folder_only) && glob::matches(&rule.pattern, text, true, fold)
            })
            .map(|rule| !rule.negated)
    }
}

fn rule(line: &[u8]) -> Option<Rule> {
    let line = line.strip_suffix(b"\r").unwrap_or(line);
    let mut body = trim_spaces(line);
    if body.first() == Some(&b'#') {
        return None;
    }
    let negated = body.first() == Some(&b'!');
    if negated {
        body = &body[1..];
    }
    let folder_only = body.last() == Some(&b'/');
    if folder_only {
        body = &body[..body.len() - 1];
    }
    let name_only = !body.contains(&b'/');
    body = body.strip_prefix(b"/").unwrap_or(body);
    (!body.is_empty()).then(|| Rule {
        pattern: body.to_vec(),
        negated,
        folder_only,
        name_only,
    })
}

/// Trailing spaces go unless a backslash keeps them.
fn trim_spaces(line: &[u8]) -> &[u8] {
    let mut end = 0;
    let mut i = 0;
    while i < line.len() {
        if line[i] == b'\\' {
            i += 2;
            end = i.min(line.len());
            continue;
        }
        i += 1;
        if line[i - 1] != b' ' {
            end = i;
        }
    }
    &line[..end]
}
