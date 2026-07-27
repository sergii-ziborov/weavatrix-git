use std::path::{Path, PathBuf};

use weavatrix_git::{HistoryOptions, ObjectId, Repository};

pub type Error = Box<dyn std::error::Error + Send + Sync>;
pub type Result<T> = std::result::Result<T, Error>;

pub struct Engines {
    path: PathBuf,
    weavatrix: Repository,
    gix: gix::Repository,
    libgit2: git2::Repository,
    weavatrix_head: ObjectId,
    gix_head: gix::ObjectId,
    libgit2_head: git2::Oid,
}

impl Engines {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref().to_path_buf();
        let weavatrix = Repository::open(&path)?;
        let mut gix = gix::open(&path)?;
        gix.object_cache_size(Some(32 * 1024 * 1024));
        let libgit2 = git2::Repository::open(&path)?;
        let weavatrix_head = weavatrix.resolve("HEAD")?;
        let gix_head = gix.head_id()?.detach();
        let libgit2_head = libgit2.head()?.peel_to_commit()?.id();
        Ok(Self {
            path,
            weavatrix,
            gix,
            libgit2,
            weavatrix_head,
            gix_head,
            libgit2_head,
        })
    }

    pub fn assert_parity(&self, max: usize) -> Result<usize> {
        let history = self.weavatrix_history(max)?;
        assert_eq!(self.gix_history(max)?, history, "gix history differs");
        assert_eq!(
            self.libgit2_history(max)?,
            history,
            "libgit2 history differs"
        );

        let object = self.weavatrix_object()?;
        assert_eq!(self.gix_object()?, object, "gix object differs");
        assert_eq!(self.libgit2_object()?, object, "libgit2 object differs");

        let objects = self.weavatrix_objects(max)?;
        assert_eq!(self.gix_objects(max)?, objects, "gix objects differ");
        assert_eq!(
            self.libgit2_objects(max)?,
            objects,
            "libgit2 objects differ"
        );

        let index = self.weavatrix_index()?;
        assert_eq!(self.gix_index()?, index, "gix index differs");
        assert_eq!(self.libgit2_index()?, index, "libgit2 index differs");
        Ok(history.len())
    }

    pub fn weavatrix_history(&self, max: usize) -> Result<Vec<String>> {
        let options = HistoryOptions {
            max_commits: max,
            first_parent: true,
            ..HistoryOptions::default()
        };
        Ok(self
            .weavatrix
            .history_ids(self.weavatrix_head, options)?
            .into_iter()
            .map(|id| id.to_string())
            .collect())
    }

    pub fn gix_history(&self, max: usize) -> Result<Vec<String>> {
        self.gix_history_from(self.gix_head, max)
    }

    pub fn libgit2_history(&self, max: usize) -> Result<Vec<String>> {
        libgit2_history_from(&self.libgit2, self.libgit2_head, max)
    }

    pub fn weavatrix_object(&self) -> Result<Vec<u8>> {
        Ok(self.weavatrix.object(self.weavatrix_head)?.data)
    }

    pub fn gix_object(&self) -> Result<Vec<u8>> {
        Ok(self.gix.find_object(self.gix_head)?.data.clone())
    }

    pub fn libgit2_object(&self) -> Result<Vec<u8>> {
        Ok(self.libgit2.odb()?.read(self.libgit2_head)?.data().to_vec())
    }

    pub fn weavatrix_object_repeat(&self, count: usize) -> Result<usize> {
        let mut bytes = 0;
        for _ in 0..count {
            bytes += self
                .weavatrix
                .object_shared(self.weavatrix_head)?
                .data
                .len();
        }
        Ok(bytes)
    }

    pub fn gix_object_repeat(&self, count: usize) -> Result<usize> {
        let mut bytes = 0;
        for _ in 0..count {
            bytes += self.gix.find_object(self.gix_head)?.data.len();
        }
        Ok(bytes)
    }

    pub fn libgit2_object_repeat(&self, count: usize) -> Result<usize> {
        let database = self.libgit2.odb()?;
        let mut bytes = 0;
        for _ in 0..count {
            bytes += database.read(self.libgit2_head)?.data().len();
        }
        Ok(bytes)
    }

    pub fn weavatrix_objects(&self, max: usize) -> Result<Vec<Vec<u8>>> {
        let options = HistoryOptions {
            max_commits: max,
            first_parent: true,
            ..HistoryOptions::default()
        };
        self.weavatrix
            .history_ids(self.weavatrix_head, options)?
            .into_iter()
            .map(|id| Ok(self.weavatrix.object(id)?.data))
            .collect()
    }

    pub fn gix_objects(&self, max: usize) -> Result<Vec<Vec<u8>>> {
        self.gix
            .rev_walk([self.gix_head])
            .first_parent_only()
            .all()?
            .take(max)
            .map(|item| Ok(self.gix.find_object(item?.id)?.data.clone()))
            .collect()
    }

    pub fn libgit2_objects(&self, max: usize) -> Result<Vec<Vec<u8>>> {
        let database = self.libgit2.odb()?;
        let mut walk = self.libgit2.revwalk()?;
        walk.push(self.libgit2_head)?;
        walk.simplify_first_parent()?;
        walk.take(max)
            .map(|item| Ok(database.read(item?)?.data().to_vec()))
            .collect()
    }

    pub fn weavatrix_index(&self) -> Result<Vec<Vec<u8>>> {
        Ok(self
            .weavatrix
            .index_shared()?
            .entries()
            .iter()
            .map(|entry| entry.path.clone())
            .collect())
    }

    pub fn gix_index(&self) -> Result<Vec<Vec<u8>>> {
        let index = self.gix.index()?;
        Ok(index
            .entries()
            .iter()
            .map(|entry| {
                let path: &[u8] = entry.path(&index).as_ref();
                path.to_vec()
            })
            .collect())
    }

    pub fn libgit2_index(&self) -> Result<Vec<Vec<u8>>> {
        Ok(sorted(
            self.libgit2
                .index()?
                .iter()
                .map(|entry| entry.path)
                .collect(),
        ))
    }

    pub fn weavatrix_index_reopen(&self) -> Result<Vec<Vec<u8>>> {
        let repository = Repository::open(&self.path)?;
        Ok(repository
            .index_shared()?
            .entries()
            .iter()
            .map(|entry| entry.path.clone())
            .collect())
    }

    pub fn gix_index_reopen(&self) -> Result<Vec<Vec<u8>>> {
        let repository = gix::open(&self.path)?;
        let index = repository.index()?;
        Ok(index
            .entries()
            .iter()
            .map(|entry| {
                let path: &[u8] = entry.path(&index).as_ref();
                path.to_vec()
            })
            .collect())
    }

    pub fn libgit2_index_reopen(&self) -> Result<Vec<Vec<u8>>> {
        Ok(sorted(
            git2::Repository::open(&self.path)?
                .index()?
                .iter()
                .map(|entry| entry.path)
                .collect(),
        ))
    }

    pub fn weavatrix_reopen(&self, max: usize) -> Result<Vec<String>> {
        let repository = Repository::open(&self.path)?;
        let options = HistoryOptions {
            max_commits: max,
            first_parent: true,
            ..HistoryOptions::default()
        };
        Ok(repository
            .history_ids(repository.resolve("HEAD")?, options)?
            .into_iter()
            .map(|id| id.to_string())
            .collect())
    }

    pub fn gix_reopen(&self, max: usize) -> Result<Vec<String>> {
        let mut repository = gix::open(&self.path)?;
        repository.object_cache_size(Some(32 * 1024 * 1024));
        let head = repository.head_id()?.detach();
        gix_history_from(&repository, head, max)
    }

    pub fn libgit2_reopen(&self, max: usize) -> Result<Vec<String>> {
        let repository = git2::Repository::open(&self.path)?;
        let head = repository.head()?.peel_to_commit()?.id();
        libgit2_history_from(&repository, head, max)
    }

    fn gix_history_from(&self, head: gix::ObjectId, max: usize) -> Result<Vec<String>> {
        gix_history_from(&self.gix, head, max)
    }
}

pub(crate) fn gix_history_from(
    repository: &gix::Repository,
    head: gix::ObjectId,
    max: usize,
) -> Result<Vec<String>> {
    repository
        .rev_walk([head])
        .first_parent_only()
        .all()?
        .take(max)
        .map(|item| Ok(item?.id.to_string()))
        .collect()
}

pub(crate) fn libgit2_history_from(
    repository: &git2::Repository,
    head: git2::Oid,
    max: usize,
) -> Result<Vec<String>> {
    let mut walk = repository.revwalk()?;
    walk.push(head)?;
    walk.simplify_first_parent()?;
    walk.take(max).map(|item| Ok(item?.to_string())).collect()
}

fn sorted(mut paths: Vec<Vec<u8>>) -> Vec<Vec<u8>> {
    paths.sort_unstable();
    paths
}
