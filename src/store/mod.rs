use std::{
    collections::{HashSet, VecDeque},
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, RwLock},
};

mod packs;

use packs::{Packs, pack_names};

use crate::{GitError, HashKind, Object, ObjectId, Repository, Result, cache::ByteCache, loose};

pub(crate) struct ObjectStore {
    directories: Vec<PathBuf>,
    hash: HashKind,
    delta_cache_bytes: usize,
    packs: RwLock<Arc<Packs>>,
    object_cache: Mutex<ByteCache<ObjectId, Arc<Object>>>,
}

impl ObjectStore {
    pub(crate) fn open(
        primary: PathBuf,
        hash: HashKind,
        object_cache_bytes: usize,
        delta_cache_bytes: usize,
    ) -> Result<Self> {
        let directories = object_directories(primary)?;
        let packs = Packs::open(&directories, hash, delta_cache_bytes)?;
        Ok(Self {
            directories,
            hash,
            delta_cache_bytes,
            packs: RwLock::new(Arc::new(packs)),
            object_cache: Mutex::new(ByteCache::new(object_cache_bytes)),
        })
    }

    fn snapshot(&self) -> Arc<Packs> {
        Arc::clone(
            &self
                .packs
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        )
    }

    /// Read the pack list again; true if it changed (a fetch or a repack).
    fn reload(&self) -> Result<bool> {
        let names = pack_names(&self.directories)?;
        if names.concat() == self.snapshot().names {
            return Ok(false);
        }
        let packs = Packs::open(&self.directories, self.hash, self.delta_cache_bytes)?;
        *self
            .packs
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Arc::new(packs);
        Ok(true)
    }

    pub(crate) fn read_shared(
        &self,
        id: ObjectId,
        max_object_bytes: usize,
        max_delta_depth: usize,
    ) -> Result<Arc<Object>> {
        if let Some(object) = self
            .object_cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(id)
        {
            return Ok(object);
        }
        let mut result =
            self.read_inner(&self.snapshot(), id, max_object_bytes, max_delta_depth, 0);
        let gone = match &result {
            Err(GitError::NotFound(_)) => true,
            Err(GitError::Io(error)) => error.kind() == std::io::ErrorKind::NotFound,
            _ => false,
        };
        if gone && self.reload()? {
            result = self.read_inner(&self.snapshot(), id, max_object_bytes, max_delta_depth, 0);
        }
        let object = result?;
        let bytes = object.data.len();
        let object = Arc::new(object);
        self.object_cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(id, Arc::clone(&object), bytes);
        Ok(object)
    }

    pub(crate) fn pack_count(&self) -> usize {
        self.snapshot().indexes.len()
    }

    pub(crate) fn multi_pack_index_count(&self) -> usize {
        self.snapshot().midx.len()
    }

    pub(crate) fn bitmap_reachable(
        &self,
        id: ObjectId,
        max_objects: usize,
    ) -> Result<Option<Vec<ObjectId>>> {
        let snapshot = self.snapshot();
        for route in &snapshot.midx {
            if let Some(objects) = route.index.bitmap_reachable(id, max_objects)? {
                return Ok(Some(objects));
            }
        }
        for pack in &snapshot.indexes {
            if let Some(objects) = pack.bitmap_reachable(id, max_objects)? {
                return Ok(Some(objects));
            }
        }
        Ok(None)
    }

    pub(crate) fn contains(&self, id: ObjectId) -> bool {
        let hex = id.to_hex();
        let loose = self
            .directories
            .iter()
            .any(|directory| directory.join(&hex[..2]).join(&hex[2..]).is_file());
        loose
            || self.snapshot().contains(id)
            || (self.reload().unwrap_or(false) && self.snapshot().contains(id))
    }

    fn read_inner(
        &self,
        snapshot: &Packs,
        id: ObjectId,
        max_object_bytes: usize,
        max_delta_depth: usize,
        depth: usize,
    ) -> Result<Object> {
        if depth > max_delta_depth {
            return Err(GitError::LimitExceeded {
                resource: "pack delta depth",
                limit: max_delta_depth,
            });
        }
        for directory in &self.directories {
            if let Some(object) = loose::read(directory, id, max_object_bytes)? {
                return Ok(object);
            }
        }
        for route in &snapshot.midx {
            let Some(location) = route.index.find(id)? else {
                continue;
            };
            let pack = route
                .packs
                .get(location.pack)
                .and_then(|slot| snapshot.indexes.get(*slot))
                .ok_or_else(|| crate::error::invalid("MIDX references a missing pack index"))?;
            let external = |base, next_depth| {
                self.read_inner(
                    snapshot,
                    base,
                    max_object_bytes,
                    max_delta_depth,
                    next_depth,
                )
            };
            return pack.read_at(
                id,
                location.offset,
                max_object_bytes,
                max_delta_depth,
                &external,
                depth,
            );
        }
        for pack in &snapshot.indexes {
            let external = |base, next_depth| {
                self.read_inner(
                    snapshot,
                    base,
                    max_object_bytes,
                    max_delta_depth,
                    next_depth,
                )
            };
            if let Some(object) =
                pack.read(id, max_object_bytes, max_delta_depth, &external, depth)?
            {
                return Ok(object);
            }
        }
        Err(GitError::NotFound(id.to_string()))
    }
}

impl Repository {
    pub fn object_shared(&self, id: ObjectId) -> Result<Arc<Object>> {
        if id.kind() != self.hash_kind() {
            return Err(crate::error::invalid(
                "object id hash kind differs from repository",
            ));
        }
        if let Some(object) =
            crate::backend::read(&self.backends, id, self.limits.max_object_bytes)?
        {
            return Ok(Arc::new(object));
        }
        self.store.read_shared(
            id,
            self.limits.max_object_bytes,
            self.limits.max_delta_depth,
        )
    }
}

fn object_directories(primary: PathBuf) -> Result<Vec<PathBuf>> {
    let mut queue = VecDeque::from([primary]);
    let mut seen = HashSet::new();
    let mut result = Vec::new();
    while let Some(directory) = queue.pop_front() {
        let identity = directory
            .canonicalize()
            .unwrap_or_else(|_| directory.clone());
        if !seen.insert(identity) {
            continue;
        }
        if result.len() >= 32 {
            return Err(GitError::LimitExceeded {
                resource: "object alternates",
                limit: 32,
            });
        }
        let alternates = directory.join("info").join("alternates");
        match fs::read_to_string(alternates) {
            Ok(value) => {
                for line in value.lines().filter(|line| !line.trim().is_empty()) {
                    let path = Path::new(line.trim());
                    queue.push_back(if path.is_absolute() {
                        path.to_owned()
                    } else {
                        directory.join(path)
                    });
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
        result.push(directory);
    }
    Ok(result)
}
