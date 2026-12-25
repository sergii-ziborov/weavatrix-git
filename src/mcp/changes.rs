//! What changed: the work-tree status and the branches.

use mcport::{RequestContext, ToolReply, Value, json};

use super::{
    arguments,
    output::{lower_debug, page_result, path, state_name, undecided_name},
    tools::{active, message, periodic, progress, reply},
};
use crate::{
    Branch, BranchOptions, PathStatus, Repository, State, StatusCache, StatusOptions, Tracking,
    Untracked,
};

/// Commits visited for one ahead/behind count before it is `too-far`.
const MAX_WALK: usize = 10_000;
/// Characters of a commit summary in the branch list.
const MAX_SUMMARY: usize = 200;

pub fn status(context: &RequestContext, repository: &Repository, arguments: &Value) -> ToolReply {
    reply((|| {
        let page = arguments::page(arguments, 200, 1000)?;
        let choices = ["normal", "all", "no"];
        let untracked = match arguments::choice(arguments, "untracked", &choices)? {
            "all" => Untracked::All,
            "no" => Untracked::No,
            _ => Untracked::Normal,
        };
        active(context)?;
        progress(context, 0.0, "reading status")?;
        let options = StatusOptions {
            untracked,
            ..StatusOptions::default()
        };
        let status = repository
            .work_status(&options, &mut StatusCache::default())
            .map_err(message)?;
        active(context)?;
        let total = status.entries.len();
        let values = status
            .entries
            .iter()
            .skip(page.cursor)
            .take(page.limit)
            .enumerate()
            .map(|(index, entry)| {
                periodic(context, index)?;
                Ok(status_row(entry))
            })
            .collect::<Result<Vec<_>, String>>()?;
        progress(context, 1.0, "status ready")?;
        let listed = if untracked == Untracked::No {
            "tracked"
        } else {
            "worktree"
        };
        Ok(page_result(
            listed,
            values,
            page.cursor,
            total,
            true,
            "entries",
        ))
    })())
}

fn status_row(entry: &PathStatus) -> Value {
    let (path, path_hex) = path(&entry.path);
    let mut row = json!({
        "path": path,
        "pathHex": path_hex,
        "index": state_name(&entry.index),
        "worktree": state_name(&entry.worktree)
    });
    let undecided = [&entry.index, &entry.worktree]
        .into_iter()
        .find_map(|state| match state {
            State::Undecided(why) => Some(why),
            _ => None,
        });
    if let Some(why) = undecided {
        row["reason"] = Value::String(undecided_name(why).to_owned());
    }
    row
}

pub fn branches(context: &RequestContext, repository: &Repository, arguments: &Value) -> ToolReply {
    reply((|| {
        let page = arguments::page(arguments, 100, 500)?;
        let kind = arguments::choice(arguments, "kind", &["all", "local", "remote"])?;
        active(context)?;
        progress(context, 0.0, "reading branches")?;
        let head = repository.head().map_err(message)?.symbolic;
        let options = BranchOptions {
            local: kind != "remote",
            remote: kind != "local",
            tracking: true,
            max_walk: MAX_WALK,
        };
        let branches = repository.branches(&options).map_err(message)?;
        active(context)?;
        let total = branches.len();
        let values = branches
            .iter()
            .skip(page.cursor)
            .take(page.limit)
            .map(branch_row)
            .collect();
        progress(context, 1.0, "branches ready")?;
        let mut result = page_result(kind, values, page.cursor, total, true, "branches");
        result["head"] = head.map_or(Value::Null, Value::String);
        Ok(result)
    })())
}

fn branch_row(branch: &Branch) -> Value {
    let upstream = branch.upstream.as_ref().map(|upstream| {
        let (state, ahead, behind) = match upstream.tracking {
            Tracking::Counted { ahead, behind } => ("counted", Some(ahead), Some(behind)),
            Tracking::Gone => ("gone", None, None),
            Tracking::TooFar => ("too-far", None, None),
        };
        json!({
            "name": upstream.name,
            "state": state,
            "ahead": ahead,
            "behind": behind
        })
    });
    let summary = branch.last.summary_lossy();
    let cut = summary.chars().count() > MAX_SUMMARY;
    let summary: String = summary.chars().take(MAX_SUMMARY).collect();
    let time = branch.last.committer.as_ref().map(|by| by.timestamp);
    json!({
        "name": branch.name,
        "short": branch.short,
        "kind": lower_debug(branch.kind),
        "current": branch.current,
        "target": branch.target.to_string(),
        "upstream": upstream,
        "summary": summary,
        "summaryCut": cut,
        "committedAt": time
    })
}
