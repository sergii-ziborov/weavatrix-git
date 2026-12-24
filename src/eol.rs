//! git's line-end rules in the direction work file to stored blob.

use std::borrow::Cow;

use crate::attributes::{Found, Value};

/// What git does with the line ends of one path when it stores it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    Keep,
    /// CR LF becomes LF.
    Text,
    /// Like `Text`, but only for content that looks like text.
    Auto,
}

/// `autocrlf` is `None` when `core.autocrlf` is not set anywhere.
pub(crate) fn action(found: &Found, autocrlf: Option<bool>) -> Option<Action> {
    let mut declared = declared(found.get("text"));
    if declared.is_none() {
        declared = self::declared(found.get("crlf"));
    }
    let eol = matches!(found.get("eol"), Value::Text(v) if v == "lf" || v == "crlf");
    match declared {
        Some(action) => Some(action),
        None if eol => Some(Action::Text),
        None => autocrlf.map(|on| if on { Action::Auto } else { Action::Keep }),
    }
}

fn declared(value: &Value) -> Option<Action> {
    match value {
        Value::Set => Some(Action::Text),
        Value::Unset => Some(Action::Keep),
        Value::Text(text) if text == "input" => Some(Action::Text),
        Value::Text(text) if text == "auto" => Some(Action::Auto),
        _ => None,
    }
}

/// `index_has_crlf` is asked only when the answer matters: git leaves CR LF
/// alone in an auto file whose stored blob already has it.
pub(crate) fn to_stored<E>(
    data: &[u8],
    action: Action,
    index_has_crlf: impl FnOnce() -> Result<bool, E>,
) -> Result<Cow<'_, [u8]>, E> {
    if action == Action::Keep || !has_crlf(data) {
        return Ok(Cow::Borrowed(data));
    }
    if action == Action::Auto && (looks_binary(data) || index_has_crlf()?) {
        return Ok(Cow::Borrowed(data));
    }
    let mut out = Vec::with_capacity(data.len());
    for (i, byte) in data.iter().enumerate() {
        if *byte != b'\r' || data.get(i + 1) != Some(&b'\n') {
            out.push(*byte);
        }
    }
    Ok(Cow::Owned(out))
}

pub(crate) fn has_crlf(data: &[u8]) -> bool {
    data.windows(2).any(|pair| pair == b"\r\n")
}

/// Whether a stored blob is text with CR LF, which git then leaves alone.
pub(crate) fn text_with_crlf(data: &[u8]) -> bool {
    has_crlf(data) && !looks_binary(data)
}

/// git's guess for `text=auto`: a NUL, a lone CR or many control bytes.
fn looks_binary(data: &[u8]) -> bool {
    let (mut printable, mut control) = (0_usize, 0_usize);
    for (i, byte) in data.iter().enumerate() {
        match byte {
            b'\r' if data.get(i + 1) != Some(&b'\n') => return true,
            0 => return true,
            b'\r' | b'\n' => {}
            8 | 9 | 12 | 27 => printable += 1,
            0..32 | 127 => control += 1,
            _ => printable += 1,
        }
    }
    if data.last() == Some(&26) {
        control = control.saturating_sub(1);
    }
    (printable >> 7) < control
}
