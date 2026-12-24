# Security

Please report vulnerabilities privately through GitHub Security Advisories.

`weavatrix-git` treats every repository byte as untrusted. Parsing is bounded
by explicit object-size, delta-depth, history, tree-depth, and reference-depth
limits. MIDX, commit-graph, Bloom, bitmap, index, reflog, cache, and backend
expansion are bounded too. The crate never executes hooks, filters, aliases,
credential helpers, or repository-provided commands.

## Writing

By default the crate cannot write: the code is not compiled in. The CLI, the
MCP server and the npm package never write, whatever features are on.

The Rust feature `write` adds stage, unstage and local commit. It changes only
files inside the Git folders of the repository that was opened, never a work
file. It refuses with a `Reason` where a hook, filter, signature or setting
would make git do more. It takes git's own lock files and never removes a lock
it did not make. Names are checked as git's `core.protectNTFS` and
`core.protectHFS` do, and no path is followed through a link or into another
repository.

Not covered: the `safe.directory` owner check (the caller decides which
repositories to trust), programs that ignore git's locks, and forged SHA-1
collisions; an existing object with other content is an error, not overwritten.
