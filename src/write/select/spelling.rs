//! One file has one name, even where the system ignores case.

use std::{
    collections::{BTreeSet, HashMap, HashSet},
    fs,
};

use super::Finder;
use crate::write::{reason::Reason, work_file::full_path};

pub(in crate::write) fn fold(path: &[u8]) -> String {
    String::from_utf8_lossy(path).to_lowercase()
}

impl Finder<'_> {
    /// The index's own spelling of a file it holds, or a clash.
    pub(super) fn spelled(&mut self, path: &[u8]) -> Option<Result<Vec<u8>, Reason>> {
        if !folds() && !self.rules.ignore_case {
            return self.tracked(path).then(|| Ok(path.to_vec()));
        }
        let same = self.spellings().get(&fold(path)).cloned()?;
        let clash = || Some(Err(Reason::NameClash(path.to_vec())));
        // Two names that are one file here: only one of them can be right.
        if same.len() > 1 {
            return clash();
        }
        let held = same.into_iter().next()?;
        if held == path {
            return Some(Ok(held));
        }
        // git folds ASCII letters only, and only if told so.
        if self.rules.ignore_case && held.eq_ignore_ascii_case(path) {
            Some(Ok(held))
        } else {
            clash()
        }
    }

    /// Files under their folded name, folders under theirs with a slash.
    fn spellings(&mut self) -> &HashMap<String, BTreeSet<Vec<u8>>> {
        let index = self.index;
        self.spellings.get_or_insert_with(|| {
            let mut all: HashMap<String, BTreeSet<Vec<u8>>> = HashMap::new();
            let mut last: &[u8] = b"";
            for held in &index.entries {
                let path = held.entry.path.as_slice();
                all.entry(fold(path)).or_default().insert(path.to_vec());
                for (slash, _) in path.iter().enumerate().filter(|(_, b)| **b == b'/') {
                    let folder = &path[..=slash];
                    if !last.starts_with(folder) {
                        let name = all.entry(fold(folder)).or_default();
                        name.insert(folder.to_vec());
                    }
                }
                last = path;
            }
            all
        })
    }

    /// A new file's name: folders as the index spells them, the rest as the
    /// disk does.
    pub(super) fn on_disk(&mut self, path: &[u8]) -> Result<Vec<u8>, Reason> {
        if cfg!(target_os = "macos") && !path.is_ascii() {
            // core.precomposeUnicode would change the name.
            return Err(Reason::Encoding(path.to_vec()));
        }
        if !folds() {
            return Ok(path.to_vec());
        }
        let clash = || Reason::NameClash(path.to_vec());
        let mut out: Vec<u8> = Vec::with_capacity(path.len());
        let parts: Vec<&[u8]> = path.split(|byte| *byte == b'/').collect();
        for (i, part) in parts.iter().enumerate() {
            let last = i + 1 == parts.len();
            let asked = String::from_utf8_lossy(part).into_owned();
            let real = {
                let names = self.listing(&out);
                if names.contains(&asked) {
                    Some(asked)
                } else {
                    let mut same = names
                        .iter()
                        .filter(|name| name.eq_ignore_ascii_case(&asked));
                    same.next().cloned()
                }
            };
            let real = real.ok_or_else(|| Reason::NotFound(path.to_vec()))?;
            if real.as_bytes() != *part && !self.rules.ignore_case {
                return Err(clash());
            }
            let start = out.len();
            out.extend(real.bytes());
            if last {
                break;
            }
            out.push(b'/');
            let known = self.spellings().get(&fold(&out)).cloned();
            match known.as_ref().map(BTreeSet::len) {
                None | Some(0) => {}
                Some(1) => {
                    let known = known.into_iter().flatten().next().unwrap_or_default();
                    if known != out {
                        if !self.rules.ignore_case || !known.eq_ignore_ascii_case(&out) {
                            return Err(clash());
                        }
                        out.truncate(start);
                        out.extend(&known[start..]);
                    }
                }
                Some(_) => return Err(clash()),
            }
        }
        Ok(out)
    }

    fn listing(&mut self, folder: &[u8]) -> &HashSet<String> {
        let rules = self.rules;
        self.listings.entry(folder.to_vec()).or_insert_with(|| {
            let entries = fs::read_dir(full_path(rules, folder));
            let names = entries.into_iter().flatten().flatten();
            names
                .filter_map(|entry| entry.file_name().into_string().ok())
                .collect()
        })
    }
}

/// File names that differ only in case are one file on this system.
pub(in crate::write) const fn folds() -> bool {
    cfg!(windows) || cfg!(target_os = "macos")
}
