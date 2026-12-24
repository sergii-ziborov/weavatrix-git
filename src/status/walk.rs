//! One folder of a pass over the work tree: tracked names are compared,
//! others are classified.

use super::{
    State, Undecided, Untracked, compare,
    context::{Name, Scan},
    gathered::Gathered,
    queue::Task,
    stat::Kind,
    untracked,
};
use crate::{
    GitError, Result,
    ignore::{self, Chain},
};

impl Scan<'_> {
    pub(super) fn folder(
        &self,
        task: &Task,
        out: &mut Gathered,
        next: &mut Vec<Task>,
    ) -> Result<()> {
        let names = match self.list(&task.folder, out) {
            Ok(names) => names,
            Err(error) if task.folder.is_empty() => return Err(error.into()),
            Err(_) => {
                out.odd.push((task.folder.clone(), Undecided::Unreadable));
                return Ok(());
            }
        };
        let chain = self.chain(&task.folder, &names, &task.chain);
        for name in names {
            self.name(task, &chain, name, out, next)?;
        }
        Ok(())
    }

    fn name(
        &self,
        task: &Task,
        chain: &Chain,
        name: Name,
        out: &mut Gathered,
        next: &mut Vec<Task>,
    ) -> Result<()> {
        let fold = self.rules.ignore_case;
        let folder = name.stat.kind == Kind::Folder;
        let tracked = self.tracked(&name.path);
        let gitlink = |i: usize| self.index.entries()[i].mode & 0o170_000 == 0o160_000;
        // A folder stands for a tracked entry only if that entry is a gitlink.
        if let Some(i) = tracked.filter(|i| !folder || gitlink(*i)) {
            out.matched.push(i);
            if self.index.entries()[i].stage == 0 {
                let full = self.full(&name.path);
                let state = compare::entry(self, i, name.stat, &full, out);
                if state != State::Unmodified {
                    out.changed.push((i, state));
                }
            }
            return Ok(());
        }
        if name.stat.kind == Kind::Link && self.holds_tracked(&name.path) {
            out.links.push(name.path.clone());
        }
        let ignored = task.ignored || ignore::ignored(chain, &name.path, folder, fold);
        if folder && self.holds_tracked(&name.path) {
            let depth = task.depth + 1;
            let limit = self.rules.repo.limits().max_tree_depth;
            if depth > limit {
                return Err(GitError::LimitExceeded {
                    resource: "worktree depth",
                    limit,
                });
            }
            let mut path = name.path;
            path.push(b'/');
            next.push(Task {
                folder: path,
                chain: chain.clone(),
                ignored,
                depth,
            });
        } else if self.untracked != Untracked::No {
            if folder {
                untracked::folder(self, name.path, chain, ignored, task.depth + 1, out)?;
            } else if !ignored {
                out.untracked.push(name.path);
            } else if self.options.ignored {
                out.ignored.push(name.path);
            }
        }
        Ok(())
    }
}
