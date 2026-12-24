//! The packs of every object folder, as one snapshot.

use std::{collections::HashMap, fs, path::PathBuf};

use crate::{HashKind, ObjectId, Result, midx::MultiPackIndex, pack::PackIndex};

pub(super) struct MidxRoute {
    pub index: MultiPackIndex,
    pub packs: HashMap<String, usize>,
}

/// The packs found when the list was last read.
pub(super) struct Packs {
    pub names: Vec<PathBuf>,
    pub indexes: Vec<PackIndex>,
    pub midx: Vec<MidxRoute>,
}

impl Packs {
    pub(super) fn open(
        directories: &[PathBuf],
        hash: HashKind,
        delta_cache_bytes: usize,
    ) -> Result<Self> {
        let mut packs = Vec::new();
        let mut midx = Vec::new();
        let found = pack_names(directories)?;
        for (directory, paths) in directories.iter().zip(&found) {
            let mut route = HashMap::new();
            for path in paths {
                let name = path
                    .file_name()
                    .and_then(|value| value.to_str())
                    .ok_or_else(|| crate::error::invalid("pack index name is not UTF-8"))?
                    .to_owned();
                let slot = packs.len();
                packs.push(PackIndex::open(path, hash, delta_cache_bytes)?);
                route.insert(name, slot);
            }
            if let Some(index) = MultiPackIndex::open(&directory.join("pack"), hash)? {
                midx.push(MidxRoute {
                    index,
                    packs: route,
                });
            }
        }
        Ok(Self {
            names: found.concat(),
            indexes: packs,
            midx,
        })
    }

    pub(super) fn contains(&self, id: ObjectId) -> bool {
        self.midx
            .iter()
            .any(|route| route.index.find(id).is_ok_and(|value| value.is_some()))
            || self.indexes.iter().any(|pack| pack.offset(id).is_some())
    }
}

/// Per object folder, its pack index files in name order.
pub(super) fn pack_names(directories: &[PathBuf]) -> Result<Vec<Vec<PathBuf>>> {
    directories
        .iter()
        .map(|directory| {
            let entries = match fs::read_dir(directory.join("pack")) {
                Ok(entries) => entries,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    return Ok(Vec::new());
                }
                Err(error) => return Err(error.into()),
            };
            let mut paths = entries
                .filter_map(std::result::Result::ok)
                .map(|entry| entry.path())
                .filter(|path| path.extension().is_some_and(|value| value == "idx"))
                .collect::<Vec<_>>();
            paths.sort_unstable();
            Ok(paths)
        })
        .collect()
}
