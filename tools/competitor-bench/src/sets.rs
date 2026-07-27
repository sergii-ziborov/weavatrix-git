use std::{path::PathBuf, sync::Mutex};

use weavatrix_git::RepositorySet;

use crate::{
    engines::{Result, gix_history_from, libgit2_history_from},
    measure::{Stats, measure_three},
    set_support::{
        Histories, Manifests, Shared, gix_manifest, libgit2_manifest, normalize_weavatrix,
        open_weavatrix, options, parallel, parallel_paths, serial, shared,
    },
};

pub fn run(args: &[String]) -> Result<()> {
    if args.len() < 4 {
        return Err("usage: --cross-repo <max-count> <iterations> <repo> <repo>...".into());
    }
    let max = args[0].parse()?;
    let iterations = args[1].parse()?;
    if iterations == 0 {
        return Err("iterations must be greater than zero".into());
    }
    let engines = SetEngines::open(&args[2..])?;
    let (repositories, commits, entries) = engines.assert_parity(max)?;
    println!("engine,operation,p50_ms,p95_ms,items");
    rows(
        "set-history-serial",
        measure_three(
            iterations,
            || engines.weavatrix_histories_serial(max),
            || engines.gix_histories_serial(max),
            || engines.libgit2_histories_serial(max),
        )?,
        commits,
    );
    rows(
        "set-history-parallel",
        measure_three(
            iterations,
            || engines.weavatrix_histories(max),
            || engines.gix_histories(max),
            || engines.libgit2_histories(max),
        )?,
        commits,
    );
    rows(
        "set-history-reopen",
        measure_three(
            iterations,
            || engines.weavatrix_reopen(max),
            || engines.gix_reopen(max),
            || engines.libgit2_reopen(max),
        )?,
        commits,
    );
    rows(
        "shared-commit-correlation",
        measure_three(
            iterations,
            || engines.weavatrix_shared(max),
            || engines.gix_shared(max),
            || engines.libgit2_shared(max),
        )?,
        repositories,
    );
    rows(
        "set-snapshot-manifests",
        measure_three(
            iterations,
            || engines.weavatrix_manifests(),
            || engines.gix_manifests(),
            || engines.libgit2_manifests(),
        )?,
        entries,
    );
    Ok(())
}

struct SetEngines {
    paths: Vec<PathBuf>,
    weavatrix: RepositorySet,
    gix: Vec<Mutex<gix::Repository>>,
    libgit2: Vec<Mutex<git2::Repository>>,
}

impl SetEngines {
    fn open(paths: &[String]) -> Result<Self> {
        let paths = paths.iter().map(PathBuf::from).collect::<Vec<_>>();
        let weavatrix = open_weavatrix(&paths)?;
        let gix = paths
            .iter()
            .map(|path| {
                let mut repository = gix::open(path)?;
                repository.object_cache_size(Some(32 * 1024 * 1024));
                Ok(Mutex::new(repository))
            })
            .collect::<Result<_>>()?;
        let libgit2 = paths
            .iter()
            .map(|path| Ok(Mutex::new(git2::Repository::open(path)?)))
            .collect::<Result<_>>()?;
        Ok(Self {
            paths,
            weavatrix,
            gix,
            libgit2,
        })
    }

    fn assert_parity(&self, max: usize) -> Result<(usize, usize, usize)> {
        let histories = self.weavatrix_histories(max)?;
        assert_eq!(self.gix_histories(max)?, histories, "gix histories differ");
        assert_eq!(
            self.libgit2_histories(max)?,
            histories,
            "libgit2 histories differ"
        );
        let shared = shared(&histories);
        assert_eq!(self.weavatrix_shared(max)?, shared);
        assert_eq!(self.gix_shared(max)?, shared);
        assert_eq!(self.libgit2_shared(max)?, shared);
        let manifests = self.weavatrix_manifests()?;
        assert_eq!(self.gix_manifests()?, manifests, "gix manifests differ");
        assert_eq!(
            self.libgit2_manifests()?,
            manifests,
            "libgit2 manifests differ"
        );
        Ok((
            histories.len(),
            histories.iter().map(Vec::len).sum(),
            manifests.iter().map(Vec::len).sum(),
        ))
    }

    fn weavatrix_histories(&self, max: usize) -> Result<Histories> {
        let options = options(max);
        Ok(self
            .weavatrix
            .histories_from_parallel("HEAD", options)?
            .into_iter()
            .map(|history| history.commits.into_iter().map(|id| id.to_string()).collect())
            .collect())
    }

    fn weavatrix_histories_serial(&self, max: usize) -> Result<Histories> {
        Ok(self
            .weavatrix
            .histories_from("HEAD", options(max))?
            .into_iter()
            .map(|history| {
                history
                    .commits
                    .into_iter()
                    .map(|id| id.to_string())
                    .collect()
            })
            .collect())
    }

    fn gix_histories(&self, max: usize) -> Result<Histories> {
        parallel(&self.gix, |repository| {
            let head = repository.head_id()?.detach();
            gix_history_from(repository, head, max)
        })
    }

    fn gix_histories_serial(&self, max: usize) -> Result<Histories> {
        serial(&self.gix, |repository| {
            let head = repository.head_id()?.detach();
            gix_history_from(repository, head, max)
        })
    }

    fn libgit2_histories(&self, max: usize) -> Result<Histories> {
        parallel(&self.libgit2, |repository| {
            let head = repository.head()?.peel_to_commit()?.id();
            libgit2_history_from(repository, head, max)
        })
    }

    fn libgit2_histories_serial(&self, max: usize) -> Result<Histories> {
        serial(&self.libgit2, |repository| {
            let head = repository.head()?.peel_to_commit()?.id();
            libgit2_history_from(repository, head, max)
        })
    }

    fn weavatrix_reopen(&self, max: usize) -> Result<Histories> {
        let set = open_weavatrix(&self.paths)?;
        normalize_weavatrix(&set, max)
    }

    fn gix_reopen(&self, max: usize) -> Result<Histories> {
        parallel_paths(&self.paths, |path| {
            let mut repository = gix::open(path)?;
            repository.object_cache_size(Some(32 * 1024 * 1024));
            let head = repository.head_id()?.detach();
            gix_history_from(&repository, head, max)
        })
    }

    fn libgit2_reopen(&self, max: usize) -> Result<Histories> {
        parallel_paths(&self.paths, |path| {
            let repository = git2::Repository::open(path)?;
            let head = repository.head()?.peel_to_commit()?.id();
            libgit2_history_from(&repository, head, max)
        })
    }

    fn weavatrix_shared(&self, max: usize) -> Result<Shared> {
        Ok(self
            .weavatrix
            .shared_commits_from("HEAD", options(max))?
            .into_iter()
            .map(|item| {
                (
                    item.id.to_string(),
                    item.repositories
                        .into_iter()
                        .map(weavatrix_git::RepositoryId::index)
                        .collect(),
                )
            })
            .collect())
    }

    fn gix_shared(&self, max: usize) -> Result<Shared> {
        Ok(shared(&self.gix_histories(max)?))
    }

    fn libgit2_shared(&self, max: usize) -> Result<Shared> {
        Ok(shared(&self.libgit2_histories(max)?))
    }

    fn weavatrix_manifests(&self) -> Result<Manifests> {
        Ok(self
            .weavatrix
            .snapshots_parallel("HEAD")?
            .into_iter()
            .map(|item| {
                item.snapshot
                    .entries
                    .into_iter()
                    .map(|entry| (entry.path, entry.id.to_string()))
                    .collect()
            })
            .collect())
    }

    fn gix_manifests(&self) -> Result<Manifests> {
        parallel(&self.gix, gix_manifest)
    }

    fn libgit2_manifests(&self) -> Result<Manifests> {
        parallel(&self.libgit2, libgit2_manifest)
    }
}

fn rows(operation: &str, stats: [Stats; 3], items: usize) {
    for (engine, stats) in ["weavatrix-git", "gix", "libgit2"].into_iter().zip(stats) {
        println!(
            "{engine},{operation},{:.3},{:.3},{items}",
            stats.p50_ms(),
            stats.p95_ms()
        );
    }
}
