//! Attributes of a path, from every source git reads, highest precedence first.

mod parse;

use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

pub(crate) use parse::Value;

use crate::glob;

/// Reads a `.gitattributes` from the index when the work file is missing.
pub(crate) type IndexCopy<'a> = &'a (dyn Fn(&[u8]) -> Option<Vec<u8>> + Sync);

pub(crate) struct Attributes<'a> {
    root: PathBuf,
    fold: bool,
    index_copy: IndexCopy<'a>,
    /// System, user, root: lowest first. Macros come from these and `info`.
    outer: Vec<parse::File>,
    info: parse::File,
    macros: HashMap<String, Vec<parse::Assignment>>,
    folders: Mutex<HashMap<Vec<u8>, Arc<parse::File>>>,
}

/// The attributes found for one path.
#[derive(Default)]
pub(crate) struct Found(HashMap<String, Value>);

impl Found {
    pub(crate) fn get(&self, name: &str) -> &Value {
        self.0.get(name).unwrap_or(&Value::Unspecified)
    }
}

impl<'a> Attributes<'a> {
    /// `outer` files are the system and user ones, lowest first.
    pub(crate) fn load(
        root: &Path,
        common_dir: &Path,
        outer_files: &[PathBuf],
        fold: bool,
        index_copy: IndexCopy<'a>,
    ) -> Self {
        let mut outer: Vec<_> = outer_files
            .iter()
            .filter_map(|path| fs::read(path).ok())
            .map(|data| parse::file(b"", &data))
            .collect();
        let top = fs::read(root.join(".gitattributes"))
            .ok()
            .or_else(|| index_copy(b".gitattributes"));
        outer.extend(top.map(|data| parse::file(b"", &data)));
        let info = fs::read(common_dir.join("info").join("attributes"))
            .map(|data| parse::file(b"", &data))
            .unwrap_or_default();
        let binary = ["diff", "merge", "text"].map(|name| (name.to_owned(), Value::Unset));
        let mut macros = HashMap::from([("binary".to_owned(), binary.to_vec())]);
        for file in outer.iter().chain([&info]) {
            macros.extend(file.macros.iter().cloned());
        }
        Self {
            root: root.to_owned(),
            fold,
            index_copy,
            outer,
            info,
            macros,
            folders: Mutex::new(HashMap::new()),
        }
    }

    pub(crate) fn of(&self, path: &[u8]) -> Found {
        let mut found = Found::default();
        self.apply(&self.info, path, &mut found);
        let slashes = path.iter().enumerate().filter(|(_, byte)| **byte == b'/');
        for (slash, _) in slashes.rev() {
            let file = self.folder(&path[..=slash]);
            self.apply(&file, path, &mut found);
        }
        for file in self.outer.iter().rev() {
            self.apply(file, path, &mut found);
        }
        found
    }

    fn folder(&self, base: &[u8]) -> Arc<parse::File> {
        let mut folders = self
            .folders
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(file) = folders.get(base) {
            return Arc::clone(file);
        }
        let mut name = base.to_vec();
        name.extend_from_slice(b".gitattributes");
        let data = std::str::from_utf8(&name)
            .ok()
            .and_then(|name| fs::read(self.root.join(name)).ok())
            .or_else(|| (self.index_copy)(&name));
        let file = Arc::new(data.map_or_else(parse::File::default, |d| parse::file(base, &d)));
        folders.insert(base.to_vec(), Arc::clone(&file));
        file
    }

    fn apply(&self, file: &parse::File, path: &[u8], found: &mut Found) {
        let Some(local) = path.get(file.base.len()..) else {
            return;
        };
        let name = local.rsplit(|byte| *byte == b'/').next().unwrap_or(local);
        for line in file.lines.iter().rev() {
            let text = if line.name_only { name } else { local };
            if glob::matches(&line.pattern, text, true, self.fold) {
                self.assign(&line.assignments, found, 0);
            }
        }
    }

    /// The first assignment seen wins, so lines and words run backwards.
    fn assign(&self, assignments: &[parse::Assignment], found: &mut Found, depth: usize) {
        for (name, value) in assignments.iter().rev() {
            if found.0.contains_key(name) {
                continue;
            }
            found.0.insert(name.clone(), value.clone());
            if *value == Value::Set
                && depth < 8
                && let Some(inner) = self.macros.get(name)
            {
                self.assign(inner, found, depth + 1);
            }
        }
    }
}
