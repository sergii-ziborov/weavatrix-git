# Changelog

All notable changes are documented here.

## 0.4.0 - 2026-12-25

New public items, and `status()` now answers as git does.

- The repository is `sergii-ziborov/weavatrix-git`. The MCP server name is now
  `io.github.sergii-ziborov/weavatrix-git`; it was
  `io.github.Weavatrix/weavatrix-git`.
- MCP: new read-only tools `git_branches` (upstream, ahead and behind) and
  `git_file_diff` (hunks of one file: HEAD to work file, HEAD to index or index
  to work file). Output is paged and capped, and a cut is said. Ignored files
  are not served and linked folders are not followed.
- MCP: `git_status` now lists untracked paths and takes `untracked`: `normal`
  (default), `all` or `no`. Its field names are the same. What changed for a
  client: rows may say `untracked`; a path that cannot be decided is a row
  `undecided` with a `reason`, no longer an error of the whole call; a file
  replaced by a folder is `deleted`, as git says, no longer `type-changed`;
  `revision` is `worktree`, and `tracked` only with `untracked: "no"`. The other
  tools keep their names and shape and follow the fixes below.
- Add `Repository::work_status()`: the rows of `git status --porcelain=v1`,
  with untracked and ignored paths, line-end rules, stat data of the index, a
  parallel scan and a caller-kept `StatusCache`.
- Add `diff_staged`, `diff_unstaged`, `diff_work`, `diff_blobs`, `branches`,
  `ahead_behind`, `mark`, `open_with_options` and `SystemConfig`.
- Fix `status()`: `core.autocrlf` and attributes are honoured, unchanged files
  are no longer read, a conflict is one row, and intent-to-add shows as added.
  A path that cannot be decided is an error.
- Fix `worktree_safety()`: empty and ignored-only folders no longer count as
  untracked, an untracked folder counts once, a submodule is not `Linked`, and
  `info/exclude` is read in linked work trees.
- Add the feature `write`, off by default: `write::Writer` with `stage`,
  `unstage`, `commit` of the index, of paths or of hunks, and `can_stage` /
  `can_commit`. Anything only git can do right is a `Reason`, and nothing is
  written then. This ends the promise of "no write API in any surface"; the
  default build, CLI, MCP server and npm package stay read-only.
- Read trees with old file modes such as 100664 as git does. `TreeEntry::mode`
  is now always 100644 or 100755 for a file.
- Ignore rules follow git's wildmatch and `core.excludesFile`.
- Read `:(optional)` before a path setting and the system attributes file as
  git does; `working-tree-encoding` without a name is undecided.
- Read the config files with includes, honour `core.worktree`, verify the
  index checksum, find packs that appear after opening, survive a `git gc` that
  removes packs meanwhile, and no longer fail when a ref name is also a folder.

## 0.3.4 - 2026-09-02

- Raise the optional `mcp` feature's `mcport` floor from 0.3.0 to 0.5.0. A
  pre-1.0 caret requirement does not cross a minor, so the declared floor had
  pinned this crate two minors behind the published shared runtime and no
  consumer could resolve forward past it. The MCP surface and its tests are
  unchanged.

## 0.3.3 - 2026-08-25

- Spell out the read-only contract for the Rust crate, CLI, MCP, and npm
  package: no Git subprocess, no checkout, no repository mutation.
- Expose `Repository::worktree_safety()` as the read-only MCP tool
  `git_worktree_safety`.

## 0.3.2 - 2026-08-25

- Add `Repository::worktree_safety()` with untracked and ignored counts.
- Distinguish `Clean`, `IgnoredOnly`, `HasUntracked`, `DirtyTracked`, and
  `Unknown` without launching Git.
- Honor `.gitignore` and `$GIT_DIR/info/exclude`; skip `.git` and symlinks.
- Report linked versus primary versus bare worktree kind and gitlink presence.
- Keep the crate MIT and dependency-free.

## 0.3.1 - 2026-07-30

- Normalize repository and MCP modules to one idiomatic Rust module-tree form.
- Add a strict, zero-baseline modular architecture contract with 300-line
  files, 100-line functions, zero runtime cycles, and no exceptions.
- Document the library, storage, repository, workspace, MCP, and CLI
  boundaries while preserving the existing API and native package contract.

## 0.3.0 - 2026-07-29

- Add a bounded, read-only `weavatrix-git-mcp` server behind the optional
  `mcp` feature.
- Expose HEAD, history, tree diff, tracked status, and immutable snapshots as
  paginated structured MCP tools.
- Use `mcport` runtime budgets, controlled concurrency, queues, deadlines,
  cooperative cancellation checks, panic isolation, and progress reporting.
- Add fragmented-pipe and oversized-frame subprocess conformance tests.
- Add a native npm distribution for Windows, Linux, and macOS on x64 and ARM64.
- Keep the default Rust library and existing benchmark path dependency-free.

## 0.2.0 - 2026-07-27

- Add bounded immutable commit snapshots with canonical path, mode, and object evidence.
- Add revision-aware cross-repository histories, timelines, snapshots, and change sets.
- Add deterministic parallel repository opening while preserving caller order.
- Accelerate first-parent commit-graph traversal by retaining graph positions.
- Add exact-parity cross-repository benchmarks against gix and libgit2.

## 0.1.1 - 2026-07-27

- Add direct, round-robin in-process benchmarks against gix and libgit2.
- Add auto-refreshing shared index snapshots and shared object reads.
- Optimize bounded first-parent identifier traversal.
- Verify 2,000-commit history and 10,000-path index fixtures by exact parity.

## 0.1.0 - 2026-07-27

- Add dependency-free repository and worktree discovery.
- Add SHA-1 and SHA-256 object identifiers.
- Add loose and pack-v2 object database readers.
- Add bounded zlib/DEFLATE and Git delta decoders.
- Add typed commit, tree, tag, history, and tree-diff APIs.
- Add a read-only CLI, compatibility tests, and benchmarks.
- Add commit-graph accelerated metadata and identifier history.
- Add deterministic serial and parallel cross-repository analysis.
- Add configurable object and delta caches plus classic MIDX lookup.
- Add split commit-graph chains and changed-path Bloom filters.
- Add pack and MIDX reachability bitmap decoding.
- Add read-only custom object database backends and parallel object batches.
- Add lazy reusable revwalk, reflog, index v2/v3/v4, and tracked status.
- License the crate under MIT.
