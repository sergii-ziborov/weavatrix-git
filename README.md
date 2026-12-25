# Weavatrix Git

<img src="https://weavatrix.com/assets/weavatrix-mark.png" alt="Weavatrix" width="64" height="64">

[![CI](https://github.com/sergii-ziborov/weavatrix-git/actions/workflows/ci.yml/badge.svg)](https://github.com/sergii-ziborov/weavatrix-git/actions/workflows/ci.yml)
[![crates.io](https://img.shields.io/crates/v/weavatrix-git.svg)](https://crates.io/crates/weavatrix-git)
[![npm](https://img.shields.io/npm/v/weavatrix-git.svg)](https://www.npmjs.com/package/weavatrix-git)
[![docs.rs](https://docs.rs/weavatrix-git/badge.svg)](https://docs.rs/weavatrix-git)
[![MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

Part of the [Weavatrix ecosystem](https://weavatrix.com/ecosystem): bounded Git
evidence for AI software agents.

## What it is

`weavatrix-git` reads Git repositories in pure safe Rust: history, diffs,
work-tree status, branches and snapshots. It parses repository storage itself,
so it starts no `git` process and links no C library. It comes as a Rust
library, a diagnostic CLI, an MCP server for AI coding agents and an npm package
of that server.

## Install

### Rust

```toml
[dependencies]
weavatrix-git = "0.4"
```

The library has no dependency; Rust 1.88 or newer. The CLI and the server:

```bash
cargo install weavatrix-git --version 0.4.0
cargo install weavatrix-git --version 0.4.0 --features mcp \
  --bin weavatrix-git-mcp
```

```text
weavatrix-git [-C repository] head
weavatrix-git [-C repository] log [revision] [max-count]
weavatrix-git [-C repository] cat <object>
weavatrix-git [-C repository] diff <old-commit> <new-commit>
weavatrix-git [-C repository] safety
```

### npx

No Rust toolchain is needed:

```bash
npx -y weavatrix-git@0.4.0 --repository /absolute/path/to/repository
```

The npm package holds native binaries for Windows x64, Linux x64 and ARM64, and
macOS x64 and ARM64. Node only starts the matching one.

### MCP client

```json
{
  "mcpServers": {
    "weavatrix-git": {
      "command": "npx",
      "args": [
        "-y",
        "weavatrix-git@0.4.0",
        "--repository",
        "/absolute/path/to/repository"
      ]
    }
  }
}
```

One server serves one repository; `--help` lists the options.

## What is read only

The CLI, the MCP server, the npm package and the default build of the library
never write to a repository. They start no `git` process, run no hook or filter,
use no network and check nothing out. The server has no tool that stages or
commits. Only the Rust feature `write`, off by default, changes a repository,
and only for Rust code that calls it.

## The feature `write`

```toml
weavatrix-git = { version = "0.4", features = ["write"] }
```

It adds `write::Writer`:

- **stage** and **unstage** paths;
- **local commit** of the index, of chosen paths or of chosen hunks;
- `can_stage` and `can_commit`, which answer without writing.

It never pushes or fetches, never starts a Git process, and never changes a
work file. What only git can do right is refused with a `Reason`, and nothing is
written then: hooks, signed commits, clean filters and LFS, `ident`, other
encodings, submodules, a merge or rebase in progress, sparse or split indexes,
reftable, SHA-256, and more. `Reason::git_can_do_it()` tells "run git instead"
from "the user must act first". There is no amend, discard or branch switch.
The full list, the order of writes and what a crash leaves are in
[docs/write.md](docs/write.md).

## Rust examples

Status, as `git status --porcelain=v1` sees it ([more](docs/worktree.md)):

```rust,no_run
use weavatrix_git::{Repository, StatusCache, StatusOptions};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let repository = Repository::open(".")?;
    let mut cache = StatusCache::default();
    let status = repository.work_status(&StatusOptions::default(), &mut cache)?;
    for row in &status.entries {
        let path = String::from_utf8_lossy(&row.path);
        println!("{:?} {:?} {path}", row.index, row.worktree);
    }
    Ok(())
}
```

A commit of one path (feature `write`):

```rust,no_run
use std::time::{SystemTime, UNIX_EPOCH};

use weavatrix_git::{
    Repository,
    write::{Author, CommitRequest, CommitTime, PartlyStaged, Pick, What, WriteError, Writer},
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let repository = Repository::open(".")?;
    let writer = Writer::new(&repository)?;
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?;
    let request = CommitRequest {
        message: "Fix the parser".to_owned(),
        author: Author::FromConfig,
        // UTC here: `std` does not know the local time zone.
        time: CommitTime {
            seconds: i64::try_from(now.as_secs())?,
            offset_minutes: 0,
        },
        what: What::Only(vec![Pick::Path(b"src/parser.rs".to_vec())]),
        partly_staged: PartlyStaged::Refuse,
    };
    match writer.commit(&request) {
        Ok(done) => println!("committed {}", done.id),
        Err(WriteError::Refused(reasons)) => {
            for reason in reasons {
                println!("{reason} (git can do it: {})", reason.git_can_do_it());
            }
        }
        Err(error) => return Err(error.into()),
    }
    Ok(())
}
```

History, path Bloom filters, custom object stores and several repositories at
once:

```rust,no_run
use std::sync::Arc;
use weavatrix_git::{
    HistoryOptions, Limits, MemoryObjectBackend, PathBloom, Repository, RepositorySet,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let repository = Repository::open(".")?;
    let head = repository.resolve("HEAD")?;
    for id in repository.revwalk().push_head()?.take(100) {
        println!("{}", id?);
    }
    if repository.commit_maybe_changed_path(head, b"src/lib.rs")?
        == Some(PathBloom::DefinitelyNot)
    {
        println!("the commit did not change src/lib.rs");
    }

    let backend = Arc::new(MemoryObjectBackend::default());
    Repository::open_with_backends(".", Limits::default(), vec![backend])?;

    let set = RepositorySet::open_parallel([("service", "/code/service"), ("app", "/code/app")])?;
    let shared = set.shared_commits(HistoryOptions::default())?;
    println!("{} shared commits", shared.len());
    Ok(())
}
```

## MCP tools

| Tool | Arguments | Returns |
| --- | --- | --- |
| `git_head` | none | repository, hash kind, symbolic HEAD, target ID, pack count |
| `git_history` | `revision`, `firstParent`, `since`, `until`, `includeMessage`, page | commit IDs, trees, parents, signatures, summaries |
| `git_diff` | `old`, `new`, page | changed paths between two commits with old and new object IDs |
| `git_status` | `untracked`: `normal`, `all`, `no`; page | staged, unstaged, conflicted and untracked paths |
| `git_branches` | `kind`: `all`, `local`, `remote`; page | local and remote-tracking branches, upstream, ahead and behind |
| `git_file_diff` | `path`, `compare`: `work`, `staged`, `unstaged`; `context`; page | hunks of one file, line by line |
| `git_snapshot` | `revision`, page | path, mode, kind and object ID of every file of a commit |
| `git_worktree_safety` | none | Clean, IgnoredOnly, HasUntracked, DirtyTracked or Unknown, with counts |

A page is `limit` and `cursor`. A list says `nextCursor` and `truncated`.

- `git_status` follows `core.autocrlf`, `.gitattributes` and the ignore rules.
  A path it cannot decide as git would, such as a checked out submodule or a
  file that needs a filter, is `undecided` with a `reason`, never clean.
- `git_file_diff` compares HEAD with the work file (`work`), HEAD with the index
  (`staged`) or the index with the work file (`unstaged`). Lines are in the form
  git would store, so line ends added by `autocrlf` are not changes. It does not
  serve ignored files or follow a linked folder.
- Paths that are not UTF-8 also carry their exact bytes in `pathHex`.

## Limits

MCP server:

- 256 KiB request and 1 MiB response; four requests at once; 30 s deadline,
  checked between the steps of a tool.
- `limit` at most: history 200; diff, status, snapshot and file diff 1000;
  branches 500. History reaches 10,000 commits back.
- Ahead and behind are counted over 10,000 commits, then `too-far`. A branch
  summary is cut at 200 characters (`summaryCut`).
- File diff: a side over 2 MiB or 50,000 lines is `too-large`. A page holds
  about 48 KiB of text. A line over 2000 bytes is cut and marked `cut`;
  `cutLines` and `truncated` say so. A line that is not UTF-8 is marked `lossy`.
  `path` must be UTF-8.
- Objects up to 64 MiB; up to 500,000 index entries and entries of one tree.

The library has its own `Limits` for object, cache and tree sizes, delta, ref
and tree depth, history and bitmap expansion.

Not supported: pack index v1, reftable, incremental MIDX chains, split and
sparse index extensions, shallow and replace-object semantics, revision
expressions, filter and submodule status, network, checkout, merge, hooks,
filters and signing. Unsupported data gives a typed error, not a guess.

## Supported

| Area | Support |
| --- | --- |
| Layouts | worktree, bare, `.git` indirection, linked worktree `commondir` |
| Hashes | SHA-1 and SHA-256 object identifiers |
| Refs and objects | loose and packed, reflogs; commit, tree, blob, tag; PACK v2/v3 |
| Lookup and speed-up | alternates, MIDX, split commit-graph, path Bloom v1/v2, bitmaps |
| Index | DIRC v2/v3/v4 with checksum, custom read-only object stores |
| Queries | lazy revwalk, history, tree and line diff, branches, ahead/behind |
| Work tree | status, untracked and ignored paths, worktree safety |

## Design

The crate forbids unsafe Rust. Only the `mcp` feature adds a dependency,
[`mcport`](https://crates.io/crates/mcport). Only `src/write` changes the disk,
and no other part uses it; a test checks both. Files stay within 300 lines and
functions within 100.

The test suite makes real repositories and compares with git: object formats and
layouts, commit-graph, Bloom and bitmap answers, status, line diff, branches and
ignore rules, hostile input and limits, the MCP server over stdio, and writes,
with a crash or an error at every step on the disk. CI runs Rust 1.88 on Linux,
Windows and macOS with Clippy warnings denied, and fails below 85% line
coverage.

## Speed

Old measurements on Windows, dated 2026-07-27, with exact result parity proven
before timing. They were not measured again for 0.4.0.

Measured on 0.1.0:

| Operation, p50 | `weavatrix-git` | `git.exe` |
| --- | ---: | ---: |
| 6,000-object bitmap reachability | 0.431 ms | 72.656 ms |
| one-entry index read | 0.033 ms | 60.758 ms |
| cached commit lookup | 0.001 ms | 65.267 ms |
| 1,000-commit history, reused repository | 0.086 ms | 66.961 ms |

Measured on 0.2.0, in process, on a packed 2,000-commit fixture:

| Operation, p50 | Weavatrix | `gix` 0.86 | `git2` 0.21 |
| --- | ---: | ---: | ---: |
| 1,000-commit history, warm | 0.355 ms | 0.884 ms | 1.552 ms |
| 1,000-commit history, reopen | 2.521 ms | 3.940 ms | 10.483 ms |
| 1,000 cached object reads | 0.082 ms | 0.068 ms | 5.640 ms |
| history plus 1,000 raw objects | 0.494 ms | 0.992 ms | 1.375 ms |

Status was rewritten in 0.4.0, so its older numbers are not shown. Method and
more results: [BENCHMARKS.md](BENCHMARKS.md). Stage and commit times:
[docs/write.md](docs/write.md).

## License

MIT
