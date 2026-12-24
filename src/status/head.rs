//! HEAD against the index, skipping folders whose cached tree id still holds.

use std::collections::HashMap;

use super::State;
use crate::{EntryKind, GitError, Index, ObjectId, Repository, Result, index::CacheTree};

/// A path staged relative to HEAD, with the blob that moved.
pub(super) struct Staged {
    pub path: Vec<u8>,
    pub state: State,
    pub id: ObjectId,
}

struct Walk<'a> {
    repo: &'a Repository,
    index: &'a Index,
    /// Index entries proven equal to HEAD.
    same: Vec<bool>,
    files: HashMap<Vec<u8>, (u32, ObjectId)>,
}

pub(super) fn staged(repo: &Repository, index: &Index) -> Result<Vec<Staged>> {
    let entries = index.entries();
    let mut walk = Walk {
        repo,
        index,
        same: vec![false; entries.len()],
        files: HashMap::new(),
    };
    if let Some(head) = repo.head()?.target {
        let root = repo.commit(head)?.tree;
        walk.tree(root, &mut Vec::new(), index.cache_tree(), 0)?;
    }
    let mut result = Vec::new();
    let mut add = |path: &[u8], state, id| {
        result.push(Staged {
            path: path.to_vec(),
            state,
            id,
        });
    };
    for (entry, same) in entries.iter().zip(&walk.same) {
        if *same {
            continue;
        }
        // An unmerged path gets its own row; drop it from the HEAD side.
        if entry.stage > 0 {
            walk.files.remove(&entry.path);
            continue;
        }
        if entry.intent_to_add {
            continue;
        }
        match walk.files.remove(&entry.path) {
            None => add(&entry.path, State::Added, entry.id),
            Some((mode, _)) if mode & 0o170_000 != entry.mode & 0o170_000 => {
                add(&entry.path, State::TypeChanged, entry.id);
            }
            Some((mode, id)) if id != entry.id || mode != entry.mode => {
                add(&entry.path, State::Modified, entry.id);
            }
            Some(_) => {}
        }
    }
    for (path, (_, id)) in walk.files {
        add(&path, State::Deleted, id);
    }
    Ok(result)
}

impl Walk<'_> {
    fn tree(
        &mut self,
        id: ObjectId,
        prefix: &mut Vec<u8>,
        cached: Option<&CacheTree>,
        depth: usize,
    ) -> Result<()> {
        if cached.is_some_and(|node| node.id == Some(id)) {
            let from = self.index.lower_bound(prefix);
            let below = self.index.entries()[from..]
                .iter()
                .take_while(|entry| entry.path.starts_with(prefix))
                .count();
            self.same[from..from + below].fill(true);
            return Ok(());
        }
        let limit = self.repo.limits().max_tree_depth;
        if depth > limit {
            return Err(GitError::LimitExceeded {
                resource: "status tree depth",
                limit,
            });
        }
        for entry in self.repo.tree(id)?.entries {
            let length = prefix.len();
            prefix.extend(&entry.name);
            if entry.kind == EntryKind::Tree {
                prefix.push(b'/');
                let child = cached.and_then(|node| node.child(&entry.name));
                self.tree(entry.id, prefix, child, depth + 1)?;
            } else {
                self.files.insert(prefix.clone(), (entry.mode, entry.id));
            }
            prefix.truncate(length);
        }
        Ok(())
    }
}
