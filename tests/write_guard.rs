//! The read-only promise, checked in the sources: only `src/write` changes
//! the disk, and no command, server or read part uses it.

use std::{
    fs,
    path::{Path, PathBuf},
};

const CHANGES: [&str; 17] = [
    "fs::write",
    "File::create",
    "OpenOptions::new()",
    ".create_new(",
    "remove_file",
    "remove_dir",
    "fs::rename",
    "fs::copy",
    "create_dir",
    "hard_link",
    "set_len",
    "set_permissions",
    "set_modified",
    "set_times",
    "::symlink_file",
    "::symlink_dir",
    "Command::new",
];

fn sources(folder: &Path, found: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            sources(&path, found);
        } else if path.extension().is_some_and(|end| end == "rs") {
            found.push(path);
        }
    }
}

/// Path below `src` with forward slashes, and the code before its tests.
fn code() -> Vec<(String, String)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut found = Vec::new();
    sources(&root, &mut found);
    let read = |path: PathBuf| {
        let name = path.strip_prefix(&root).unwrap().to_string_lossy();
        let text = fs::read_to_string(&path).unwrap();
        let code = text.split("#[cfg(test)]\nmod tests").next().unwrap();
        (name.replace('\\', "/"), code.to_owned())
    };
    found.into_iter().map(read).collect()
}

#[test]
fn only_the_write_module_changes_the_disk() {
    let mut seen = 0;
    for (name, code) in code() {
        // Within the module one file does it, and the crash tests watch that.
        let allowed = ["write/disk.rs", "write/reflog.rs"].contains(&name.as_str())
            || name.starts_with("write/crash_tests/");
        let changes = CHANGES.iter().filter(|call| code.contains(**call));
        let changes: Vec<_> = changes.collect();
        assert!(allowed || changes.is_empty(), "{name} uses {changes:?}");
        seen += 1;
    }
    assert!(seen > 80, "the sources were not found");
}

#[test]
fn nothing_else_reaches_the_write_module() {
    for (name, code) in code() {
        if name.starts_with("write/") {
            assert!(!code.contains("crate::mcp"), "{name}");
            continue;
        }
        for path in ["write::", "Writer", "crate::write"] {
            assert!(!code.contains(path), "{name} names {path}");
        }
        if name != "lib.rs" {
            assert!(!code.contains("mod write"), "{name}");
        }
    }
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    let manifest = fs::read_to_string(manifest).unwrap();
    assert!(manifest.contains("default = []"));
    assert!(manifest.contains("mcp = [\"dep:mcport\"]"));
    assert!(manifest.contains("\nwrite = []\n"));
}
