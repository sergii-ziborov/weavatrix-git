//! Several writers at once: each commit lands or its writer hears of a lock.
//! `WEAVATRIX_ROUNDS` makes it longer.

#![cfg(feature = "write")]

mod support;

use std::{
    process::Command,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use support::{
    Fixture,
    write::{dated, fsck, paths, request, writer},
};
use weavatrix_git::write::{Reason, WriteError};

const TRIES: usize = 2000;

/// The real time: `git gc` throws reflog lines of old commits away.
fn now() -> i64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    i64::try_from(since.as_secs()).unwrap()
}

fn rounds() -> usize {
    let value = std::env::var("WEAVATRIX_ROUNDS").ok();
    value.and_then(|value| value.parse().ok()).unwrap_or(15)
}

/// Commit `name` once; false if another writer was in the way.
fn ours(repo: &Fixture, name: &str) -> bool {
    match writer(repo).commit(&request(name, now(), paths(&[name]))) {
        Ok(done) => {
            assert!(done.parent.is_some());
            true
        }
        Err(WriteError::RefMoved { .. }) => false,
        Err(WriteError::Refused(reasons)) => {
            let lock = |reason: &Reason| matches!(reason, Reason::Locked { .. });
            assert!(reasons.iter().all(lock), "{name}: {reasons:?}");
            false
        }
        Err(other) => panic!("{name}: {other:?}"),
    }
}

/// The same with git.
fn gits(repo: &Fixture, name: &str) -> bool {
    let known = Command::new("git")
        .args(["ls-files", "--error-unmatch", "--", name])
        .current_dir(&repo.path)
        .output()
        .unwrap();
    (known.status.success() || dated(&repo.path, &["add", "--", name], now()))
        && dated(&repo.path, &["commit", "-qm", name, "--", name], now())
}

fn worker(repo: &Fixture, who: &str, rounds: usize, act: fn(&Fixture, &str) -> bool) {
    for round in 0..rounds {
        let name = format!("{who}/{round}");
        repo.write(&name, format!("{who} {round}\n"));
        let done = (0..TRIES).any(|_| {
            let done = act(repo, &name);
            if !done {
                std::thread::sleep(Duration::from_millis(3));
            }
            done
        });
        assert!(done, "{name} never got its turn");
    }
}

/// All commits in one line, none lost, every file there.
fn check(repo: &Fixture, writers: &[&str], rounds: usize) {
    let count = repo.text(&["rev-list", "--count", "HEAD"]);
    assert_eq!(count, (writers.len() * rounds + 1).to_string());
    assert!(repo.text(&["rev-list", "--merges", "HEAD"]).is_empty());
    let files = repo.text(&["ls-tree", "-r", "--name-only", "HEAD"]);
    for who in writers {
        for round in 0..rounds {
            let name = format!("{who}/{round}");
            assert!(files.lines().any(|file| file == name), "{name} is lost");
        }
    }
    let staged = repo.text(&["diff", "--cached", "--name-status"]);
    assert_eq!(staged, "", "something was left staged");
    assert_eq!(repo.text(&["status", "--porcelain"]), "");
    let log = repo.text(&["reflog", "show", "--format=%H", "main"]);
    assert_eq!(log, repo.text(&["rev-list", "HEAD"]), "the reflog has gaps");
    fsck(&repo.path);
}

fn started() -> Fixture {
    let repo = Fixture::new("false");
    repo.write("first", "x\n");
    repo.commit_all();
    repo.git(&["config", "gc.auto", "0"]);
    // Only the housekeeping below packs refs.
    repo.git(&["config", "maintenance.auto", "false"]);
    repo
}

#[test]
fn three_of_our_writers() {
    let (repo, rounds) = (started(), rounds() * 2);
    std::thread::scope(|scope| {
        for who in ["a", "b", "c"] {
            let repo = &repo;
            scope.spawn(move || worker(repo, who, rounds, ours));
        }
    });
    check(&repo, &["a", "b", "c"], rounds);
}

/// Housekeeping moves refs and objects away under the writers.
///
/// A new tag before each packing keeps `packed-refs` growing. On Windows git
/// takes a rewrite of the same size within the same second for the file it has
/// read, and then moves the branch over a commit made just before, git's own
/// too. That is not what is tested here.
fn housekeeping(repo: &Fixture, over: &AtomicBool) {
    for turn in 0.. {
        if over.load(Ordering::Relaxed) {
            break;
        }
        // Each may well find a lock and give up.
        let git = |args: &[&str]| dated(&repo.path, args, now());
        git(&["tag", &format!("before{turn}")]);
        git(&["pack-refs", "--all", "--prune"]);
        git(&["status", "--porcelain"]);
        git(&["tag", &format!("between{turn}")]);
        git(&["gc", "-q"]);
    }
}

#[test]
fn our_writer_beside_git() {
    let (repo, rounds) = (started(), rounds());
    let over = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let house = scope.spawn(|| housekeeping(&repo, &over));
        let ours = scope.spawn(|| worker(&repo, "ours", rounds, ours));
        let gits = scope.spawn(|| worker(&repo, "gits", rounds, gits));
        let ended = [ours.join(), gits.join()];
        over.store(true, Ordering::Relaxed);
        house.join().unwrap();
        for end in ended {
            end.unwrap();
        }
    });
    check(&repo, &["ours", "gits"], rounds);
}
