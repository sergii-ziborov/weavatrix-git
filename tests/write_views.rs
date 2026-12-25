//! A `.gitattributes` that is gone from disk: git reads it from the index or
//! from HEAD. Where the copies disagree about a chosen file, git does the work.

#![cfg(feature = "write")]

mod support;

use std::{
    fs::{self, OpenOptions},
    time::{Duration, SystemTime},
};

use support::{
    Fixture,
    refusals::{bytes, refuses, stage_refuses},
    write::{paths, request, writer},
};
use weavatrix_git::write::Reason;

const CRLF: &[u8] = b"n\r\nm\r\n";
const LF: &[u8] = b"n\nm\n";

/// A time well before the next index, so that git does not read the file again:
/// what it reads first decides which attributes it keeps for the rest.
fn settle(repo: &Fixture, name: &str) {
    let old = SystemTime::now() - Duration::from_secs(60);
    let file = OpenOptions::new().write(true).open(repo.path.join(name));
    file.unwrap().set_modified(old).unwrap();
}

/// Rules in `folder` and a file they cover, both committed, the rules then
/// deleted from disk.
fn rules_deleted(autocrlf: &str, folder: &str, rules: &str) -> Fixture {
    let repo = Fixture::new(autocrlf);
    repo.write(&format!("{folder}.gitattributes"), rules);
    repo.write(&format!("{folder}a.txt"), "a\n");
    settle(&repo, &format!("{folder}.gitattributes"));
    settle(&repo, &format!("{folder}a.txt"));
    repo.commit_all();
    repo.remove(&format!("{folder}.gitattributes"));
    repo
}

/// The id git gives these bytes as they are.
fn blob(repo: &Fixture, data: &[u8]) -> String {
    let id = repo.git_with_input(&["hash-object", "--stdin", "--no-filters"], data);
    String::from_utf8(id).unwrap().trim().to_owned()
}

fn id(repo: &Fixture, name: &str) -> String {
    repo.text(&["rev-parse", name])
}

fn unsafe_ends(name: &str) -> [Reason; 1] {
    [Reason::SafeCrlf(bytes(name))]
}

#[test]
fn a_deletion_staged_with_a_new_file() {
    for (autocrlf, folder, rules, stored) in [
        ("true", "", "*.txt -text\n", LF),
        ("true", "p/", "*.txt -text\n", LF),
        ("false", "sub/", "*.txt text\n", CRLF),
    ] {
        let repo = rules_deleted(autocrlf, folder, rules);
        let new = format!("{folder}new.txt");
        repo.write(&new, CRLF);
        let attributes = format!("{folder}.gitattributes");
        stage_refuses(&repo, &[&attributes, &new], &unsafe_ends(&new));
        if !folder.is_empty() {
            stage_refuses(&repo, &[folder], &unsafe_ends(&new));
        }
        // The deletion is not chosen: the index copy counts, for git as well.
        let done = writer(&repo).stage(&[new.as_bytes()]).unwrap();
        assert_eq!(done.changed, [bytes(&new)]);
        let ours = id(&repo, &format!(":{new}"));
        repo.git(&["reset", "-q"]);
        repo.git(&["add", &new]);
        assert_eq!(id(&repo, &format!(":{new}")), ours);
        // With it, git stores other bytes than the old rules give.
        repo.git(&["reset", "-q"]);
        repo.git(&["add", &attributes, &new]);
        assert_ne!(id(&repo, &format!(":{new}")), ours);
        assert_eq!(id(&repo, &format!(":{new}")), blob(&repo, stored));
    }
}

#[test]
fn a_deletion_committed_with_a_new_file() {
    let repo = rules_deleted("true", "", "*.txt -text\n");
    repo.write("new.txt", CRLF);
    repo.git(&["add", "-N", "new.txt"]);
    let what = paths(&[".gitattributes", "new.txt"]);
    refuses(&repo, &writer(&repo), &what, &unsafe_ends("new.txt"));
    repo.git(&["commit", "-qm", "m", "--", ".gitattributes", "new.txt"]);
    assert_eq!(id(&repo, "HEAD:new.txt"), blob(&repo, LF));
}

/// `git rm .gitattributes` is staged: the index has no such file, HEAD still
/// does. For a new file `git commit -- path` goes by HEAD; for a changed one by
/// what it read first. Neither is ours to guess.
#[test]
fn rules_that_only_head_still_holds() {
    for (autocrlf, rules, name, stored) in [
        ("false", "*.txt text\n", "new.txt", Some(LF)),
        ("true", "*.txt -text\n", "new.txt", Some(CRLF)),
        ("false", "*.txt text\n", "a.txt", None),
        ("true", "*.txt -text\n", "a.txt", None),
    ] {
        let repo = Fixture::new(autocrlf);
        repo.write(".gitattributes", rules);
        repo.write("a.txt", "a\n");
        settle(&repo, ".gitattributes");
        settle(&repo, "a.txt");
        repo.commit_all();
        repo.git(&["rm", "-q", ".gitattributes"]);
        repo.write(name, CRLF);
        settle(&repo, name);
        if name == "new.txt" {
            repo.git(&["add", name]);
        }
        let what = paths(&[name]);
        refuses(&repo, &writer(&repo), &what, &unsafe_ends(name));
        repo.git(&["commit", "-qm", "m", "--", name]);
        if let Some(stored) = stored {
            // Not what the index holds, and so not what the work file was read as.
            let committed = id(&repo, &format!("HEAD:{name}"));
            assert_eq!(committed, blob(&repo, stored), "{rules}");
            assert_ne!(committed, id(&repo, &format!(":{name}")), "{rules}");
        }
    }
}

/// Where every copy gives the same bytes there is nothing to decide.
#[test]
fn a_deletion_that_changes_nothing_is_ours() {
    let repo = rules_deleted("true", "p/", "*.txt -text\n");
    repo.write("p/new.txt", LF);
    let done = writer(&repo).stage(&[b"p/"]).unwrap();
    assert_eq!(
        done.changed,
        [bytes("p/.gitattributes"), bytes("p/new.txt")]
    );
    let ours = repo.text(&["ls-files", "-s"]);
    let done = writer(&repo).commit(&request("m", 1_700_000_000, paths(&["p/"])));
    done.unwrap();
    assert_eq!(repo.text(&["ls-files", "-s"]), ours);
    assert_eq!(id(&repo, "HEAD:p/new.txt"), blob(&repo, LF));
    fs::remove_file(repo.path.join("p/new.txt")).unwrap();
    repo.git(&["reset", "-q", "--hard", "HEAD~1"]);
    repo.remove("p/.gitattributes");
    repo.write("p/new.txt", LF);
    repo.git(&["add", "-A"]);
    assert_eq!(repo.text(&["ls-files", "-s"]), ours);
}
