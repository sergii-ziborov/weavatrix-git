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

/// A line of this many bytes, or a file of this many, counts for nothing.
const LINE_LIMIT: usize = 2048;
const FILE_LIMIT: usize = 100 * 1024 * 1024;

pub(super) fn file(base: &[u8], data: &[u8]) -> File {
    let mut out = File {
        base: base.to_vec(),
        ..File::default()
    };
    if data.len() >= FILE_LIMIT {
        return out;
    }
    let data = data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(data);
    for text in data.split(|byte| *byte == b'\n') {
        line(text, &mut out);
    }
    out
}

/// git drops a whole line for one bad name on it, a trailing comment included.
fn line(text: &[u8], out: &mut File) -> Option<()> {
    let text = text.split(|byte| *byte == 0).next()?;
    let text = text.strip_suffix(b"\r").unwrap_or(text);
    let start = text.iter().position(|byte| !blank(*byte))?;
    if text[start] == b'#' || text.len() >= LINE_LIMIT {
        return None;
    }
    let (pattern, rest) = split_pattern(&text[start..]);
    let assignments = words(rest).map(assignment).collect::<Option<Vec<_>>>()?;
    let own = pattern.strip_prefix(b"[attr]");
    if let Some(own) = own.filter(|own| !own.is_empty()) {
        let name = valid(words(own).next()?)?;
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
    Some(())
}

const fn blank(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\r' | b'\n')
}

fn words(text: &[u8]) -> impl Iterator<Item = &[u8]> {
    text.split(|byte| blank(*byte))
        .filter(|word| !word.is_empty())
}

/// The pattern, which may be quoted in C style, and what follows it.
fn split_pattern(line: &[u8]) -> (Vec<u8>, &[u8]) {
    unquote(line).unwrap_or_else(|| {
        let end = line
            .iter()
            .position(|byte| blank(*byte))
            .unwrap_or(line.len());
        (line[..end].to_vec(), &line[end..])
    })
}

/// `None` if the quoting is broken; the quote is then part of the pattern.
fn unquote(line: &[u8]) -> Option<(Vec<u8>, &[u8])> {
    let mut rest = line.strip_prefix(b"\"")?;
    let mut out = Vec::new();
    loop {
        let (first, after) = rest.split_first()?;
        rest = after;
        match first {
            b'"' => return Some((out, rest)),
            b'\\' => {
                let (escaped, after) = rest.split_first()?;
                rest = after;
                out.push(match escaped {
                    b'a' => 0x07,
                    b'b' => 0x08,
                    b't' => b'\t',
                    b'n' => b'\n',
                    b'v' => 0x0b,
                    b'f' => 0x0c,
                    b'r' => b'\r',
                    b'"' | b'\\' => *escaped,
                    b'0'..=b'3' => {
                        let ([tens, ones], after) = rest.split_first_chunk()?;
                        rest = after;
                        octal(*escaped)? << 6 | octal(*tens)? << 3 | octal(*ones)?
                    }
                    _ => return None,
                });
            }
            other => out.push(*other),
        }
    }
}

fn octal(digit: u8) -> Option<u8> {
    matches!(digit, b'0'..=b'7').then(|| digit - b'0')
}

fn assignment(word: &[u8]) -> Option<Assignment> {
    let (name, value) = match word.iter().position(|byte| *byte == b'=') {
        Some(at) => (&word[..at], Some(&word[at + 1..])),
        None => (word, None),
    };
    // A sign wins over a value: `-text=x` is `-text`.
    if let Some(name) = name.strip_prefix(b"-") {
        return Some((valid(name)?, Value::Unset));
    }
    if let Some(name) = name.strip_prefix(b"!") {
        return Some((valid(name)?, Value::Unspecified));
    }
    let value = value.map_or(Value::Set, |value| {
        Value::Text(String::from_utf8_lossy(value).into_owned())
    });
    Some((valid(name)?, value))
}

/// The name, if git takes it for one.
fn valid(name: &[u8]) -> Option<String> {
    let known = |byte: &u8| byte.is_ascii_alphanumeric() || b"-._".contains(byte);
    let good = !name.is_empty()
        && !name.starts_with(b"-")
        && !name.starts_with(b"builtin_")
        && name.iter().all(known);
    good.then(|| String::from_utf8_lossy(name).into_owned())
}
