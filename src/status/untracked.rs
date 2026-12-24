//! A folder that holds nothing tracked: what git would list for it.

use super::{Undecided, Untracked, context::Scan, gathered::Gathered, stat::Kind};
use crate::{
    GitError, Result,
    ignore::{self, Chain},
};

/// The files below one folder, or the folder itself where git collapses it.
#[derive(Default)]
struct Listed {
    untracked: Vec<Vec<u8>>,
    ignored: Vec<Vec<u8>>,
}

/// `path` has no trailing slash.
pub(super) fn folder(
    scan: &Scan<'_>,
    mut path: Vec<u8>,
    chain: &Chain,
    ignored: bool,
    depth: usize,
    out: &mut Gathered,
) -> Result<()> {
    path.push(b'/');
    let want_ignored = scan.options.ignored;
    if ignored && !want_ignored {
        return Ok(());
    }
    let listed = list(scan, &path, chain, ignored, depth, out)?;
    out.untracked.extend(listed.untracked);
    out.ignored.extend(listed.ignored);
    Ok(())
}

fn list(
    scan: &Scan<'_>,
    folder: &[u8],
    parent: &Chain,
    ignored: bool,
    depth: usize,
    out: &mut Gathered,
) -> Result<Listed> {
    let limit = scan.rules.repo.limits().max_tree_depth;
    if depth > limit {
        return Err(GitError::LimitExceeded {
            resource: "worktree depth",
            limit,
        });
    }
    let mut listed = Listed::default();
    // Another repository is one row, whatever it holds.
    if repository(&scan.full(folder)) {
        side(&mut listed, ignored).push(folder.to_vec());
        return Ok(listed);
    }
    let Ok(names) = scan.list(folder, out) else {
        out.odd.push((folder.to_vec(), Undecided::Unreadable));
        return Ok(listed);
    };
    let chain = scan.chain(folder, &names, parent);
    let every = scan.untracked == Untracked::All;
    for name in names {
        let is_folder = name.stat.kind == Kind::Folder;
        let skip =
            ignored || ignore::ignored(&chain, &name.path, is_folder, scan.rules.ignore_case);
        if skip && !scan.options.ignored {
            continue;
        }
        if is_folder {
            let mut path = name.path;
            path.push(b'/');
            let inner = list(scan, &path, &chain, skip, depth + 1, out)?;
            listed.untracked.extend(inner.untracked);
            listed.ignored.extend(inner.ignored);
        } else {
            side(&mut listed, skip).push(name.path);
        }
        // A collapsed folder is settled by its first file: an ignored folder
        // by any, another by an untracked one when ignored paths are not wanted.
        let settled = (ignored && !listed.ignored.is_empty())
            || (!scan.options.ignored && !listed.untracked.is_empty());
        if !every && settled {
            break;
        }
    }
    if !every {
        collapse(&mut listed, folder);
    }
    Ok(listed)
}

/// `dir/` for a folder with untracked files (its ignored paths stay listed),
/// or for one holding only ignored ones.
fn collapse(listed: &mut Listed, folder: &[u8]) {
    if !listed.untracked.is_empty() {
        listed.untracked = vec![folder.to_vec()];
    } else if !listed.ignored.is_empty() {
        listed.ignored = vec![folder.to_vec()];
    }
}

fn side(listed: &mut Listed, ignored: bool) -> &mut Vec<Vec<u8>> {
    if ignored {
        &mut listed.ignored
    } else {
        &mut listed.untracked
    }
}

fn repository(folder: &std::path::Path) -> bool {
    let dot_git = folder.join(".git");
    dot_git.join("HEAD").is_file()
        || std::fs::read(&dot_git).is_ok_and(|text| text.starts_with(b"gitdir:"))
}
