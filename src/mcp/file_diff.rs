//! The line diff of one file, one page of lines at a time.

use mcport::{RequestContext, ToolReply, Value, json};

use super::{
    arguments,
    output::{lower_debug, path, undecided_name},
    tools::{active, message, progress, reply},
};
use crate::{
    DiffBody, DiffFile, DiffLine, FileDiff, Hunk, LineDiffOptions, LineEnd, Repository, State,
    StatusCache, StatusOptions, Untracked,
};

/// Bytes of one line that are returned.
const MAX_LINE_BYTES: usize = 2000;
/// Bytes of file text in one page. JSON escaping and the text mirror of the
/// reply can grow them about 13 times, which must stay under the frame limit.
const MAX_PAGE_BYTES: usize = 48 * 1024;

pub fn file_diff(
    context: &RequestContext,
    repository: &Repository,
    arguments: &Value,
) -> ToolReply {
    reply((|| {
        let page = arguments::page(arguments, 400, 1000)?;
        let name = arguments::file(arguments, "path")?;
        let compare = arguments::choice(arguments, "compare", &["work", "staged", "unstaged"])?;
        let context_lines = arguments::bounded(arguments, "context", 3, 20)?;
        let options = LineDiffOptions {
            context: context_lines,
            ..LineDiffOptions::default()
        };
        active(context)?;
        progress(context, 0.0, "comparing the file")?;
        let diff = read(repository, name.as_bytes(), compare, &options)?;
        active(context)?;
        let mut result = describe(&diff, compare);
        add_lines(&mut result, &diff.body, page.cursor, page.limit);
        progress(context, 1.0, "file diff ready")?;
        Ok(result)
    })())
}

/// Never reads a work file that git would not show: one that is ignored, or
/// behind a linked folder. Such a file is neither in the index nor listed as
/// untracked.
fn read(
    repository: &Repository,
    name: &[u8],
    compare: &str,
    options: &LineDiffOptions,
) -> Result<FileDiff, String> {
    // Without an index every file of HEAD would look deleted.
    if repository.work_dir().is_none() {
        return Err("a bare repository has no work tree".to_owned());
    }
    if compare == "staged" {
        return repository.diff_staged(name, options).map_err(message);
    }
    let shown = indexed(repository, name)? || untracked(repository, name)?;
    match (compare, shown) {
        ("unstaged", true) => repository.diff_unstaged(name, options).map_err(message),
        ("unstaged", false) => Err("no such tracked or untracked file".to_owned()),
        (_, true) => repository.diff_work(name, options).map_err(message),
        // Gone from the index: as in git, HEAD's file shows as deleted.
        (_, false) => repository.diff_staged(name, options).map_err(message),
    }
}

fn indexed(repository: &Repository, name: &[u8]) -> Result<bool, String> {
    let index = repository.index_or_empty().map_err(message)?;
    let at = index.entries().get(index.lower_bound(name));
    Ok(at.is_some_and(|entry| entry.path == name))
}

fn untracked(repository: &Repository, name: &[u8]) -> Result<bool, String> {
    let options = StatusOptions {
        untracked: Untracked::All,
        ..StatusOptions::default()
    };
    let status = repository
        .work_status(&options, &mut StatusCache::default())
        .map_err(message)?;
    Ok(status
        .entries
        .iter()
        .any(|entry| entry.worktree == State::Untracked && entry.path == name))
}

fn describe(diff: &FileDiff, compare: &str) -> Value {
    let (name, name_hex) = path(&diff.path);
    let (body, reason) = match &diff.body {
        DiffBody::Same => ("same", None),
        DiffBody::Binary => ("binary", None),
        DiffBody::TooLarge => ("too-large", None),
        DiffBody::Undecided(why) => ("undecided", Some(undecided_name(why))),
        DiffBody::Lines { .. } => ("lines", None),
    };
    let coarse = matches!(diff.body, DiffBody::Lines { coarse: true, .. });
    json!({
        "path": name,
        "pathHex": name_hex,
        "compare": compare,
        "old": diff.old.as_ref().map(side),
        "new": diff.new.as_ref().map(side),
        "body": body,
        "reason": reason,
        "coarse": coarse,
        "added": diff.added,
        "removed": diff.removed
    })
}

fn side(file: &DiffFile) -> Value {
    json!({
        "mode": file.mode,
        "id": file.id.to_string(),
        "bytes": file.bytes
    })
}

/// Lines `cursor..` of all hunks, at most `limit` of them and about
/// `MAX_PAGE_BYTES` of text.
fn add_lines(result: &mut Value, body: &DiffBody, cursor: usize, limit: usize) {
    let hunks: &[Hunk] = match body {
        DiffBody::Lines { hunks, .. } => hunks,
        _ => &[],
    };
    let total: usize = hunks.iter().map(|hunk| hunk.lines.len()).sum();
    let (mut skip, mut returned, mut bytes, mut cut) = (cursor, 0, 0, 0_usize);
    let mut shown = Vec::new();
    for hunk in hunks {
        if skip >= hunk.lines.len() {
            skip -= hunk.lines.len();
            continue;
        }
        let mut lines = Vec::new();
        for line in &hunk.lines[skip..] {
            if returned == limit || bytes >= MAX_PAGE_BYTES {
                break;
            }
            let (value, length, was_cut) = line_value(line);
            lines.push(value);
            returned += 1;
            bytes += length;
            cut += usize::from(was_cut);
        }
        skip = 0;
        if lines.is_empty() {
            break;
        }
        shown.push(json!({
            "oldStart": hunk.old_start,
            "oldLines": hunk.old_lines,
            "newStart": hunk.new_start,
            "newLines": hunk.new_lines,
            "lines": Value::Array(lines)
        }));
    }
    let end = cursor.saturating_add(returned);
    let next = (end < total).then_some(end);
    result["hunks"] = Value::Array(shown);
    result["cursor"] = json!(cursor);
    result["nextCursor"] = json!(next);
    result["returned"] = json!(returned);
    result["total"] = json!(total);
    result["cutLines"] = json!(cut);
    result["truncated"] = json!(next.is_some() || cut > 0);
}

/// The line, the bytes of text in it, and whether it was cut.
fn line_value(line: &DiffLine) -> (Value, usize, bool) {
    let text = String::from_utf8_lossy(&line.text);
    let mut end = text.len().min(MAX_LINE_BYTES);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let cut = end < text.len();
    let ending = match line.end {
        LineEnd::Lf => "lf",
        LineEnd::CrLf => "crlf",
        LineEnd::Missing => "none",
    };
    let mut value = json!({
        "kind": lower_debug(line.kind),
        "old": line.old,
        "new": line.new,
        "text": &text[..end],
        "end": ending
    });
    if cut {
        value["cut"] = Value::Bool(true);
    }
    // Not UTF-8: the text shown is not the bytes of the file.
    if std::str::from_utf8(&line.text).is_err() {
        value["lossy"] = Value::Bool(true);
    }
    (value, end, cut)
}
