//! Names on a file system that ignores case.

#![cfg(all(windows, feature = "write"))]

mod support;

use std::fs;

use support::{
    Fixture,
    write::{Twins, refusal, writer},
};
use weavatrix_git::write::Reason;

#[test]
fn one_file_keeps_one_spelling() {
    let twins = Twins::new("false");
    twins.write("kept", "kept\n");
    twins.write("Docs/Read.md", "one\n");
    twins.both(Fixture::commit_all);
    twins.write("Docs/Read.md", "two\n");
    twins.write("Docs/new.md", "new\n");
    // `git add` passes over such names without a word, though the disk
    // finds the files. Here they are the files that are meant.
    let done = writer(&twins.ours).stage(&[b"docs/READ.md", b"docs/new.md"]);
    let expected = [b"Docs/Read.md".to_vec(), b"Docs/new.md".to_vec()];
    assert_eq!(done.unwrap().changed, expected);
    twins
        .gits
        .git(&["add", "--", "Docs/Read.md", "Docs/new.md"]);
    let list = |repo: &Fixture| repo.text(&["ls-files", "-s"]);
    assert_eq!(list(&twins.ours), list(&twins.gits));
    assert!(list(&twins.ours).contains("Docs/new.md"));

    // Renamed in case only: git keeps the old name in the index, so do we.
    twins.both(|repo| {
        fs::rename(repo.path.join("kept"), repo.path.join("KEPT")).unwrap();
        repo.write("KEPT", "changed\n");
    });
    writer(&twins.ours).stage(&[b"KEPT"]).unwrap();
    twins.gits.git(&["add", "-A"]);
    assert_eq!(list(&twins.ours), list(&twins.gits));

    // Letters outside ASCII: the disk folds them, git does not.
    twins.ours.write("\u{e9}t\u{e9}", "x\n");
    writer(&twins.ours)
        .stage(&["\u{e9}t\u{e9}".as_bytes()])
        .unwrap();
    let other = "\u{c9}t\u{e9}".as_bytes();
    let clash = refusal(writer(&twins.ours).stage(&[other]));
    assert_eq!(clash, [Reason::NameClash(other.to_vec())]);
}
