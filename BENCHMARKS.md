# Benchmarks

Benchmarks are evidence, not a permanent ranking. Storage, antivirus, CPU
power state, pack shape, and Git build affect results.

## Rules

Each harness:

1. executes the same logical operation;
2. materializes the result;
3. proves exact identifier, order, path, or status parity;
4. warms both implementations;
5. reports p50 and p95 from a release build.

`warm` reuses an opened `Repository`. `reopen` repeats discovery and index
loading while retaining normal operating-system caches. `git.exe` includes
process creation because avoiding that cost is the production purpose of this
crate. No comparison with an in-process library is claimed without an
equivalent measured contract.

## Reproduce history

```powershell
cargo run --release --example create_fixture -- `
  target\benchmark-fixture-2000 2000

cargo run --release --example benchmark -- `
  target\benchmark-fixture-2000 1000 100
```

Existing repository:

```powershell
.\scripts\benchmark.ps1 -Repository C:\path\to\repository `
  -MaxCount 500 -Iterations 100
```

Cross-repository:

```powershell
cargo run --release --example benchmark_cross_repo -- `
  1000 50 C:\repo-a C:\repo-b
```

## Reproduce storage acceleration

The repository must have a clean tracked worktree, index, and bitmap:

```powershell
git -C target\benchmark-fixture-2000 multi-pack-index write --bitmap
.\scripts\benchmark-storage.ps1 `
  -Repository target\benchmark-fixture-2000 -Iterations 50
```

The storage harness verifies bitmap reachability against
`git rev-list --objects`, index paths against `git ls-files -z`, and clean
tracked status against `git status --porcelain=v1 -uno`.

## Baseline

Measured on Windows on 2026-07-27 using Rust 1.88 and Git 2.54:

| Dataset | Engine/mode | p50 | p95 | Exact parity |
| --- | --- | ---: | ---: | --- |
| 1,000/2,000 commits | Weavatrix warm | 0.416 ms | 0.659 ms | yes |
| 1,000/2,000 commits | Weavatrix reopen | 1.546 ms | 2.753 ms | yes |
| 1,000/2,000 commits | `git.exe rev-list` | 68.145 ms | 91.208 ms | reference |

The same 2,000-commit packed fixture without a commit-graph previously measured
19.710 ms warm and 22.750 ms reopen, versus 68.613 ms for `git.exe`.

## Cross-repository baseline

Two repositories with 1,000 commits each:

| Engine/mode | p50 | p95 | Exact parity |
| --- | ---: | ---: | --- |
| Weavatrix serial | 1.679 ms | 2.027 ms | yes |
| Weavatrix parallel | 1.356 ms | 1.702 ms | yes |
| Weavatrix reopen + parallel | 4.388 ms | 5.103 ms | yes |
| two sequential `git.exe` processes | 137.451 ms | 182.361 ms | reference |

## Storage baseline

One packed repository with a classic MIDX and MIDX bitmap:

| Operation | Engine | p50 | p95 | Items |
| --- | --- | ---: | ---: | ---: |
| reachability | Weavatrix | 0.431 ms | 0.489 ms | 6,000 |
| reachability | `git.exe` | 72.656 ms | 108.678 ms | 6,000 |
| index | Weavatrix | 0.033 ms | 0.049 ms | 1 |
| index | `git.exe` | 60.758 ms | 81.199 ms | 1 |
| tracked status | Weavatrix | 0.186 ms | 0.345 ms | 0 changes |
| tracked status | `git.exe` | 72.735 ms | 104.977 ms | 0 changes |
| cached commit | Weavatrix | 0.001 ms | 0.001 ms | 1 |
| cached commit | `git.exe` | 65.267 ms | 94.163 ms | 1 |

These figures demonstrate the process-elimination contract. They do not rank
the crate against in-process `gix` or `libgit2`.
