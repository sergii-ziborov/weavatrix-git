//! The lines of one attributes file.

/// What a line says about one attribute.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Value {
    Unspecified,
    Set,
    Unset,
    Text(String),
}

pub(super) type Assignment = (String, Value);

#[derive(Debug)]
pub(super) struct Line {
    pub pattern: Vec<u8>,
    pub name_only: bool,
    pub assignments: Vec<Assignment>,
}

#[derive(Debug, Default)]
pub(super) struct File {
    pub base: Vec<u8>,
    pub lines: Vec<Line>,
    pub macros: Vec<(String, Vec<Assignment>)>,
}

pub(super) fn file(base: &[u8], data: &[u8]) -> File {
    let data = data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(data);
    let mut out = File {
        base: base.to_vec(),
        ..File::default()
    };
    for line in data.split(|byte| *byte == b'\n') {
        let line = line.trim_ascii();
        if line.is_empty() || line.starts_with(b"#") {
            continue;
        }
        let (pattern, rest) = split_pattern(line);
        let assignments: Vec<_> = rest
            .split(u8::is_ascii_whitespace)
            .filter(|word| !word.is_empty())
            .map(assignment)
            .collect();
        if let Some(name) = pattern.strip_prefix(b"[attr]") {
            let name = String::from_utf8_lossy(name).into_owned();
            out.macros.push((name, assignments));
        } else if !pattern.starts_with(b"!") && !pattern.ends_with(b"/") {
            let name_only = !pattern.contains(&b'/');
            let pattern = pattern.strip_prefix(b"/").unwrap_or(&pattern).to_vec();
            out.lines.push(Line {
                pattern,
                name_only,
                assignments,
            });
        }
    }
    out
}

/// The pattern, which may be quoted in C style, and what follows it.
fn split_pattern(line: &[u8]) -> (Vec<u8>, &[u8]) {
    if line.first() != Some(&b'"') {
        let end = line.iter().position(u8::is_ascii_whitespace);
        let end = end.unwrap_or(line.len());
        return (line[..end].to_vec(), &line[end..]);
    }
    let mut out = Vec::new();
    let mut i = 1;
    while i < line.len() && line[i] != b'"' {
        if line[i] == b'\\' && i + 1 < line.len() {
            i += 1;
            out.push(match line[i] {
                b't' => b'\t',
                b'n' => b'\n',
                other => other,
            });
        } else {
            out.push(line[i]);
        }
        i += 1;
    }
    (out, line.get(i + 1..).unwrap_or_default())
}

fn assignment(word: &[u8]) -> Assignment {
    let text = String::from_utf8_lossy(word);
    if let Some(name) = text.strip_prefix('-') {
        (name.to_owned(), Value::Unset)
    } else if let Some(name) = text.strip_prefix('!') {
        (name.to_owned(), Value::Unspecified)
    } else if let Some((name, value)) = text.split_once('=') {
        (name.to_owned(), Value::Text(value.to_owned()))
    } else {
        (text.into_owned(), Value::Set)
    }
}
