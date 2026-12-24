//! What stands above a path: links, other repositories, ignore rules.

use std::fs;

use super::Finder;
use crate::{
    ignore::{self, Rules},
    status::stat::{self, Kind},
    write::{reason::Reason, work_file::full_path},
};

/// What stands at each folder above a path.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Above {
    /// A plain folder, or nothing, or a file: nothing in the way.
    Open,
    Link,
    Junction,
    Repository,
}

impl Finder<'_> {
    /// git goes through no link and into no other repository.
    pub(super) fn in_the_way(&mut self, path: &[u8]) -> Option<Reason> {
        let slashes = path.iter().enumerate().filter(|(_, byte)| **byte == b'/');
        for (slash, _) in slashes {
            let folder = &path[..slash];
            let index = self.index.find(folder);
            if index.is_some_and(|i| self.index.entries[i].entry.mode == 0o160_000) {
                return Some(Reason::Submodule(folder.to_vec()));
            }
            let known = self.above.get(folder).copied();
            let above = known.unwrap_or_else(|| self.look(folder));
            self.above.insert(folder.to_vec(), above);
            match above {
                Above::Open => {}
                Above::Link => return Some(Reason::UnsafeName(path.to_vec())),
                Above::Junction => {
                    let name = String::from_utf8_lossy(folder);
                    return Some(Reason::WorkTreeUnproven(format!("{name} is a junction")));
                }
                Above::Repository => return Some(Reason::NestedRepository(folder.to_vec())),
            }
        }
        None
    }

    fn look(&self, folder: &[u8]) -> Above {
        let full = full_path(self.rules, folder);
        let Ok(metadata) = fs::symlink_metadata(&full) else {
            return Above::Open;
        };
        let kind = stat::of(&metadata, || full.clone()).kind;
        match (kind, metadata.file_type().is_symlink()) {
            (Kind::Link, _) => Above::Link,
            (Kind::Folder, true) => Above::Junction,
            (Kind::Folder, false) if fs::symlink_metadata(full.join(".git")).is_ok() => {
                Above::Repository
            }
            _ => Above::Open,
        }
    }

    pub(super) fn ignored(&self, path: &[u8], folder: bool) -> bool {
        let fold = self.rules.ignore_case;
        let mut chain = self.rules.ignore_base.clone();
        let mut start = 0;
        loop {
            let base = &path[..start];
            let file = full_path(self.rules, &[base, b".gitignore"].concat());
            let plain = fs::symlink_metadata(&file).is_ok_and(|metadata| metadata.is_file());
            if let Some(data) = plain.then(|| fs::read(&file).ok()).flatten() {
                chain = ignore::push(&chain, Rules::parse(base, &data));
            }
            let Some(slash) = path[start..].iter().position(|byte| *byte == b'/') else {
                return ignore::ignored(&chain, path, folder, fold);
            };
            if ignore::ignored(&chain, &path[..start + slash], true, fold) {
                return true;
            }
            start += slash + 1;
        }
    }
}
