# Work tree, diffs and branches

Nothing here starts git or writes. For stage and commit see [write.md](write.md).

```rust
use weavatrix_git::{
    BranchOptions, LineDiffOptions, MarkScope, OpenOptions, Repository, StatusCache,
    StatusOptions,
};

let repository = Repository::open_with_options(".", OpenOptions::default())?;
let mut cache = StatusCache::default();
let status = repository.work_status(&StatusOptions::default(), &mut cache)?;
for row in &status.entries {
    println!("{:?} {:?} {}", row.index, row.worktree, String::from_utf8_lossy(&row.path));
    let diff = repository.diff_work(&row.path, &LineDiffOptions::default());
    println!("{:?}", diff.map(|diff| (diff.added, diff.removed)));
}
let branches = repository.branches(&BranchOptions::default())?;
let mark = repository.mark(MarkScope::GitAndWorkFiles)?;
# Ok::<_, weavatrix_git::GitError>((branches, mark == repository.mark(MarkScope::Git)?))
```

## Status

`WorkStatus::porcelain_v1_z()` gives the bytes of
`git -c status.renames=false status --porcelain=v1 -z`, with untracked paths
`No`, `Normal` or `All`, and ignored paths on request.

- Renames show as a deletion and an addition. `exact_renames()` pairs equal
  content as a hint; similar files are not matched.
- Line ends follow `core.autocrlf`, `.gitattributes` and `info/attributes`.
  `autocrlf` is often set only in git's *system* file. It is found from the
  `git` in `PATH`; a program that knows it should pass
  `SystemConfig::File` with the output of `git var GIT_CONFIG_SYSTEM`.
- The system *attributes* file is the one of the git installation
  (`/etc/gitattributes`, or `etc/gitattributes` below git's folder), wherever
  the system config is. `SystemConfig::None` reads neither.
- `:(optional)` before `core.attributesFile` or `core.excludesFile` is read as
  git does: if the file is not there, the key is unset.
- git refuses a repository of another user unless `safe.directory` names it.
  Nothing here looks at the owner.
- A row is `Undecided` where the engine cannot answer as git would: a checked
  out submodule, a clean or process filter, `ident`,
  `working-tree-encoding`, a setting that could not be read, a file over
  `max_file_bytes`, attributes taken from a tree (`attr.tree`).
  `porcelain_v1_z()` is then `None`, `status()` is an error
  and `worktree_safety()` is `Unknown`, never `Clean`.
- In a sparse checkout a file outside the patterns that is on disk counts like
  any other, as in git.
- `StatusCache` keeps content results, so a touched file is hashed once. It
  knows a file by size and times. A tool that edits a file, keeps its size and
  puts the old time back is not noticed on Windows. Start with a new cache when
  the user asks for a refresh, and before a commit.
- Stat data is trusted as git on Windows trusts it: an entry written in the
  same second as the index, or later, is read again.

## Line diff

`diff_staged` (HEAD to index), `diff_unstaged` (index to work file),
`diff_work` (HEAD to work file) and `diff_blobs`. Added and removed counts are
those of `git diff --minimal --numstat`, and runs of changed lines are placed
with git's indent rule. Where several answers are right, hunk borders may
differ from git's. `textconv` is not run.

## Branches and marks

`branches()` matches `git for-each-ref refs/heads refs/remotes` with upstream
tracking; `ahead_behind()` matches `git rev-list --left-right --count`.

`mark()` tells cheaply whether anything moved. `MarkScope::Git` looks at HEAD,
refs, index, config, packs and operation state. `GitAndWorkFiles` adds the
names, sizes and times of the work tree without reading files.
