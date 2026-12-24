//! Power cuts, replayed from the record of a whole run.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use super::{KINDS, check, fresh, place, prepare, rehearse};
use crate::write::probe::Step;

/// A model of a power cut: renames arrive in order, as the NTFS journal keeps
/// them, but a file that was not flushed yet is empty or cut in half.
#[test]
fn a_power_cut_after_any_step_loses_nothing() {
    let folder = place("power");
    let base = folder.0.join("base");
    prepare(&base);
    for kind in KINDS {
        let (steps, before, after) = rehearse(&base, &folder.0, kind);
        let whole = folder.0.join(format!("whole-{kind}"));
        for (cut, half) in (0..=steps.len()).flat_map(|cut| [(cut, false), (cut, true)]) {
            let path = folder.0.join("replay");
            fs::remove_dir_all(&path).ok();
            fresh(&base, &path, kind);
            if !replay(&steps[..cut], &whole, &path, half) && half {
                continue;
            }
            let context = format!("{kind}: power gone after {cut} steps, half={half}");
            check(&path, &before, &after, kind, &context);
        }
    }
}

/// False if every byte had been flushed.
fn replay(steps: &[Step], whole: &Path, path: &Path, half: bool) -> bool {
    let root = whole.canonicalize().unwrap();
    let there = |from: &Path| path.join(from.strip_prefix(&root).unwrap());
    // Bytes on their way: what the file will hold once it is flushed.
    let mut waiting: BTreeMap<PathBuf, Vec<u8>> = BTreeMap::new();
    for step in steps {
        match step {
            Step::Create(file) => {
                fs::write(there(file), b"").unwrap();
                waiting.insert(there(file), Vec::new());
            }
            Step::Write(file, data) => {
                let file = there(file);
                let old = || fs::read(&file).unwrap();
                waiting.entry(file.clone()).or_insert_with(old).extend(data);
            }
            Step::Sync(file) => {
                let file = there(file);
                let data = waiting.remove(&file).unwrap();
                fs::write(file, data).unwrap();
            }
            Step::Rename(from, to) => {
                let (from, to) = (there(from), there(to));
                assert!(
                    !waiting.contains_key(&from),
                    "renamed before it was flushed"
                );
                fs::rename(from, to).unwrap();
            }
            Step::Remove(file) => fs::remove_file(there(file)).unwrap(),
            Step::Folder(folder) => fs::create_dir_all(there(folder)).unwrap(),
            Step::Cut(file, length) => {
                let file = fs::OpenOptions::new().write(true).open(there(file));
                file.unwrap().set_len(*length).unwrap();
            }
            Step::Touch => {}
        }
    }
    let open = !waiting.is_empty();
    if half {
        for (file, data) in waiting {
            fs::write(file, &data[..data.len() / 2]).unwrap();
        }
    }
    open
}
