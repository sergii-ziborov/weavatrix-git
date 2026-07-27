use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Mutex,
    thread,
};

use weavatrix_git::{HistoryOptions, RepositorySet};

use crate::engines::Result;

pub type Histories = Vec<Vec<String>>;
pub type Shared = Vec<(String, Vec<usize>)>;
pub type Manifest = Vec<(Vec<u8>, String)>;
pub type Manifests = Vec<Manifest>;

pub fn open_weavatrix(paths: &[PathBuf]) -> weavatrix_git::Result<RepositorySet> {
    RepositorySet::open_parallel(
        paths
            .iter()
            .enumerate()
            .map(|(index, path)| (format!("r{index}"), path)),
    )
}

pub fn normalize_weavatrix(set: &RepositorySet, max: usize) -> Result<Histories> {
    Ok(set
        .histories_from_parallel("HEAD", options(max))?
        .into_iter()
        .map(|item| item.commits.into_iter().map(|id| id.to_string()).collect())
        .collect())
}

pub fn options(max: usize) -> HistoryOptions {
    HistoryOptions {
        max_commits: max,
        first_parent: true,
        ..HistoryOptions::default()
    }
}

pub fn shared(histories: &Histories) -> Shared {
    let mut locations = BTreeMap::<String, Vec<usize>>::new();
    for (index, history) in histories.iter().enumerate() {
        for id in history {
            locations.entry(id.clone()).or_default().push(index);
        }
    }
    locations
        .into_iter()
        .filter(|(_, repositories)| repositories.len() > 1)
        .collect()
}

pub fn gix_manifest(repository: &gix::Repository) -> Result<Manifest> {
    let tree = repository.head_commit()?.tree()?;
    let mut entries = tree
        .traverse()
        .breadthfirst
        .files()?
        .into_iter()
        .filter(|entry| !entry.mode.is_tree())
        .map(|entry| {
            let path: &[u8] = entry.filepath.as_ref();
            (path.to_vec(), entry.oid.to_string())
        })
        .collect::<Vec<_>>();
    entries.sort_unstable();
    Ok(entries)
}

pub fn libgit2_manifest(repository: &git2::Repository) -> Result<Manifest> {
    let tree = repository.head()?.peel_to_commit()?.tree()?;
    let mut entries = Vec::new();
    tree.walk(git2::TreeWalkMode::PreOrder, |root, entry| {
        if entry.kind() != Some(git2::ObjectType::Tree) {
            let mut path = root.as_bytes().to_vec();
            path.extend_from_slice(entry.name_bytes());
            entries.push((path, entry.id().to_string()));
        }
        git2::TreeWalkResult::Ok
    })?;
    entries.sort_unstable();
    Ok(entries)
}

pub fn parallel<T, R>(
    repositories: &[Mutex<T>],
    operation: impl Fn(&T) -> Result<R> + Sync,
) -> Result<Vec<R>>
where
    T: Send,
    R: Send,
{
    thread::scope(|scope| {
        repositories
            .iter()
            .map(|repository| {
                let operation = &operation;
                scope.spawn(move || operation(&repository.lock().expect("repository mutex")))
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(join)
            .collect()
    })
}

pub fn serial<T, R>(
    repositories: &[Mutex<T>],
    operation: impl Fn(&T) -> Result<R>,
) -> Result<Vec<R>> {
    repositories
        .iter()
        .map(|repository| operation(&repository.lock().expect("repository mutex")))
        .collect()
}

pub fn parallel_paths<R>(
    paths: &[PathBuf],
    operation: impl Fn(&Path) -> Result<R> + Sync,
) -> Result<Vec<R>>
where
    R: Send,
{
    thread::scope(|scope| {
        paths
            .iter()
            .map(|path| {
                let operation = &operation;
                scope.spawn(move || operation(path))
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(join)
            .collect()
    })
}

fn join<T>(handle: thread::ScopedJoinHandle<'_, Result<T>>) -> Result<T> {
    handle.join().map_err(|_| "benchmark worker panicked")?
}
