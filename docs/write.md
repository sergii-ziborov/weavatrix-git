# Stage, unstage and commit

Only for Rust users who turn the feature on; the CLI, the MCP server and the
npm package never write.

```toml
weavatrix-git = { version = "0.4", features = ["write"] }
```

```rust
use weavatrix_git::{Repository, write::{
    Author, CommitRequest, CommitTime, PartlyStaged, What, WriteError, Writer,
}};

let repository = Repository::open(".")?;
let writer = Writer::new(&repository)?;
writer.stage(&[b"src/lib.rs", b"docs/"])?;
let done = writer.commit(&CommitRequest {
    message: "Fix the parser\n\nIt lost the last line.".to_owned(),
    author: Author::FromConfig,
    time: CommitTime { seconds: 1_798_000_000, offset_minutes: 120 },
    what: What::Staged,
    partly_staged: PartlyStaged::Refuse,
})?;
println!("{} on {:?}", done.id, done.branch);
# Ok::<_, WriteError>(())
```

- `What::Staged` commits the index. `What::Only` commits HEAD plus the given
  paths or hunks; other staged work stays staged.
- `Pick::Path(b"dir/")` takes all changes below the folder.
- `HunkPick::new(&diff, &[0, 2])` picks hunks of a `diff_work` result. If the
  file changed since, the commit is refused as `Stale`.
- A chosen file that was staged and then changed again is refused. With
  `PartlyStaged::TakeWorkFile` the work file is committed and the staged
  version is given up.
- `std` does not know the local time zone, so the caller gives it, for example
  from `git var GIT_COMMITTER_IDENT`.
- On Windows a tracked file named in other letters (`readme.MD`) is staged
  under the name the index has; `git add` silently does nothing there.
- Where `core.fileMode` is off, a mode staged with `git update-index
  --chmod=+x` is committed with its path. `git commit -- path` leaves it staged
  and out of the commit.
- A name staged with a change of letter case only cannot be committed alone
  (`Reason::CaseRename`): the commit would hold both names. Use `What::Staged`.
- Work files are never changed.

## When git has to do it

`can_stage`, `can_commit` and the calls themselves give `Reason`s and write
nothing. `Reason::git_can_do_it()` tells "run git instead" from "the user must
act". Git's part are hooks, signing, clean filters and LFS, `ident`, other
encodings, submodules, a merge, rebase, cherry-pick, revert or bisect in
progress, split and sparse indexes, sparse checkouts, reftable, SHA-256,
replace refs, `core.sharedRepository`, and settings or environment variables
this crate does not follow, such as `attr.tree`. A file that took the place of
a folder, or the other way round, is git's as well unless both sides are named
(`Reason::NameClash`). There is no amend, discard, branch switch, or
staging by hunk. Unlike `git commit`, no automatic `gc` is started.

A link kept as a plain file (`core.symlinks=false`) is git's too where a
filter, `ident` or another encoding covers it. A `.gitattributes` that is
deleted on disk is read by git from the index or from HEAD, depending on the
command and on the order of the files. Where that changes what a chosen file is
stored as, the call gives `Reason::SafeCrlf`, or the reason of the filter.

The owner of a repository is not checked: `std` gives none on Windows, and no
user id without `unsafe`. git refuses a repository of another user unless
`safe.directory` names it; a `Writer` writes into it. In a repository you do not
know, run one git command first, such as `git rev-parse --git-dir`, and stop if
git does.

`WriteError::RefMoved` and `Reason::Locked` mean that another program was at
work: look again and retry. A lock is never removed here. Where `git gc` or
`git pack-refs` moves a file away during a call, the work is done again as long
as nothing was published.

While `git pack-refs` or `git gc` runs on Windows, `git commit` can move the
branch over a commit made just before it, one made here included; its files stay
staged. In a trace git still used the old `packed-refs`: the new one had the same
size and was written in the same second. Two git writers lose commits to each
other too (2 of 1020 in a test without this crate).

## What a crash leaves

Order: `index.lock`; objects; `HEAD.lock` and the branch lock; the index; the
reflogs; the branch. Every file is flushed before it is renamed. The index
moves **before** the branch, the other way round than in git: if the computer
stops in between, HEAD is the old commit, the chosen files are staged, and the
same commit works again. Git's order would leave the reverse of the commit
staged. After a crash old `*.lock` files may stay; delete them once no git
program runs.

Windows gives `std` no way to flush a folder, so there the order of two renames
after a power cut rests on the NTFS journal.

New objects are loose and use one fixed Huffman code, so they are somewhat
larger than git's until `git gc` packs them.

## Speed

Median of 7 on Windows with git 2.54, on a clone with 670 files, other builds
running, measured on the 0.4.0 code before its release. Opening the repository is included for `stage`, not for `commit`.

| Operation | here | git |
| --- | ---: | ---: |
| stage 1 file / 20 files | 48 / 102 ms | 61 / 458 ms |
| commit 1 path / 20 paths | 75 / 120 ms | 216 / 910 ms |

Two later runs on a busier computer were two to ten times slower for both, with
commits still three to five times faster than git's.

## How it is tested

- The same random work is done by `Writer` and by git on two copies: equal
  index, commit ids, reflogs, status and diff, and a clean `git fsck --strict`.
  `WEAVATRIX_SEEDS`, `WEAVATRIX_STEPS` and `WEAVATRIX_FROM` make it longer.
- Random hunks against `git apply --cached`.
- A process killed, an error returned, and a power cut replayed at every step
  on the disk.
- Several writers at once, and beside `git add`, `commit`, `gc`, `pack-refs`.
- Each `Reason` in a repository of its own, with `.git` byte for byte the same
  after the refusal.
