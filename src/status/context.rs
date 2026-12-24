//! What a scan knows: the index by name, and how to read one folder.

use std::{
    collections::{HashMap, HashSet},
    fs,
    path::PathBuf,
};

use super::{
    StatusCache, StatusOptions, Undecided, Untracked,
    gathered::Gathered,
    stat::{self, Kind, Stat},
};
use crate::{
    Index,
    ignore::{self, Chain, Rules},
    work_rules::WorkRules,
};

pub(super) struct Scan<'a> {
    pub rules: &'a WorkRules<'a>,
    pub index: &'a Index,
    pub options: &'a StatusOptions,
    pub untracked: Untracked,
    pub cache: &'a StatusCache,
    /// Seconds, to keep fresh files out of the cache.
    pub now: u32,
    names: HashMap<&'a [u8], usize>,
    by_lower: HashMap<Vec<u8>, usize>,
    pub(super) folders: HashSet<Vec<u8>>,
}

pub(super) struct Name {
    pub path: Vec<u8>,
    pub stat: Stat,
}

impl<'a> Scan<'a> {
    pub(super) fn new(
        rules: &'a WorkRules<'a>,
        index: &'a Index,
        options: &'a StatusOptions,
        untracked: Untracked,
        cache: &'a StatusCache,
        now: u32,
    ) -> Self {
        let entries = index.entries();
        let mut names = HashMap::with_capacity(entries.len());
        let mut by_lower = HashMap::new();
        let mut folders = HashSet::new();
        for (i, entry) in entries.iter().enumerate() {
            let path = entry.path.as_slice();
            names.entry(path).or_insert(i);
            if rules.ignore_case {
                by_lower.entry(path.to_ascii_lowercase()).or_insert(i);
            }
            let slashes = path.iter().enumerate().filter(|(_, b)| **b == b'/');
            for (slash, _) in slashes.rev() {
                let folder = &path[..slash];
                let key = if rules.ignore_case {
                    folder.to_ascii_lowercase()
                } else {
                    folder.to_vec()
                };
                if !folders.insert(key) {
                    break;
                }
            }
        }
        Self {
            rules,
            index,
            options,
            untracked,
            cache,
            now,
            names,
            by_lower,
            folders,
        }
    }

    pub(super) fn tracked(&self, path: &[u8]) -> Option<usize> {
        self.names.get(path).copied().or_else(|| {
            let folded = self.rules.ignore_case.then(|| path.to_ascii_lowercase())?;
            self.by_lower.get(&folded).copied()
        })
    }

    pub(super) fn holds_tracked(&self, path: &[u8]) -> bool {
        if self.rules.ignore_case {
            self.folders.contains(&path.to_ascii_lowercase())
        } else {
            self.folders.contains(path)
        }
    }

    pub(super) fn full(&self, path: &[u8]) -> PathBuf {
        self.rules.root.join(super::safe_text(path).as_ref())
    }

    /// The names of one folder, without `.git`.
    pub(super) fn list(&self, folder: &[u8], out: &mut Gathered) -> std::io::Result<Vec<Name>> {
        let mut names = Vec::new();
        for entry in fs::read_dir(self.full(folder))? {
            let entry = entry?;
            let raw = entry.file_name();
            if raw == ".git" {
                continue;
            }
            let mut path = folder.to_vec();
            let Some(name) = raw.to_str() else {
                path.extend(raw.to_string_lossy().bytes());
                out.odd.push((path, Undecided::NameNotUnicode));
                continue;
            };
            path.extend(name.bytes());
            let stat = stat::of(&entry.metadata()?, || entry.path());
            out.seen += 1;
            if stat.kind != Kind::Folder {
                out.digest = out.digest.wrapping_add(digest(&path, stat));
            }
            names.push(Name { path, stat });
        }
        Ok(names)
    }

    /// The chain with this folder's `.gitignore`, if it has one.
    pub(super) fn chain(&self, folder: &[u8], names: &[Name], parent: &Chain) -> Chain {
        let found = names.iter().any(|name| {
            name.stat.kind == Kind::File && &name.path[folder.len()..] == b".gitignore"
        });
        if !found {
            return parent.clone();
        }
        let mut path = folder.to_vec();
        path.extend(b".gitignore");
        fs::read(self.full(&path)).map_or_else(
            |_| parent.clone(),
            |data| ignore::push(parent, Rules::parse(folder, &data)),
        )
    }
}

fn digest(path: &[u8], stat: Stat) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hasher = DefaultHasher::new();
    (path, stat.len, stat.mtime, stat.ctime).hash(&mut hasher);
    hasher.finish()
}
