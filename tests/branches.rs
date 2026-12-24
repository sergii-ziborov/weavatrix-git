//! Branches, ahead/behind and marks against git.

mod support;

use std::fmt::Write as _;

use support::Fixture;
use weavatrix_git::{BranchKind, BranchOptions, MarkScope, Tracking};

/// The `for-each-ref` line git would print for each branch.
fn described(repo: &Fixture) -> String {
    let mut out = String::new();
    for branch in repo.open().branches(&BranchOptions::default()).unwrap() {
        let (upstream, track) = branch.upstream.map_or_else(Default::default, |up| {
            let track = match up.tracking {
                Tracking::Gone => "[gone]".to_owned(),
                Tracking::Counted { ahead, behind } => match (ahead, behind) {
                    (0, 0) => String::new(),
                    (a, 0) => format!("[ahead {a}]"),
                    (0, b) => format!("[behind {b}]"),
                    (a, b) => format!("[ahead {a}, behind {b}]"),
                },
                Tracking::TooFar => "far".to_owned(),
            };
            (up.name, track)
        });
        let head = if branch.current { "*" } else { " " };
        writeln!(
            out,
            "{head}|{}|{}|{upstream}|{track}|{}",
            branch.name,
            branch.target,
            branch.last.summary_lossy()
        )
        .unwrap();
    }
    out.trim_end().to_owned()
}

fn expected(repo: &Fixture) -> String {
    let format =
        "--format=%(HEAD)|%(refname)|%(objectname)|%(upstream)|%(upstream:track)|%(subject)";
    let text = repo.git(&["for-each-ref", format, "refs/heads", "refs/remotes"]);
    String::from_utf8(text).unwrap().trim_end().to_owned()
}

fn commit(repo: &Fixture, name: &str, date: u64) {
    repo.write(name, name);
    repo.git(&["add", "-A"]);
    let date = format!("--date=@{date} +0000");
    repo.git(&["commit", "-q", "-m", name, &date]);
}

#[test]
fn matches_for_each_ref_with_upstreams() {
    let origin = Fixture::new("false");
    commit(&origin, "base", 1_000_000_000);
    let repo = Fixture::new("false");
    repo.git(&["remote", "add", "origin", origin.path.to_str().unwrap()]);
    repo.git(&["fetch", "-q", "origin"]);
    repo.git(&["reset", "-q", "--hard", "origin/main"]);
    repo.git(&["branch", "-q", "--set-upstream-to=origin/main", "main"]);
    repo.git(&["remote", "set-head", "origin", "main"]);
    assert_eq!(described(&repo), expected(&repo));
    commit(&origin, "theirs-1", 1_000_000_100);
    commit(&origin, "theirs-2", 1_000_000_200);
    repo.git(&["fetch", "-q", "origin"]);
    commit(&repo, "ours-1", 1_000_000_050);
    repo.git(&["branch", "-q", "feat/local", "HEAD"]);
    repo.git(&["branch", "-q", "--set-upstream-to=main", "feat/local"]);
    repo.git(&["branch", "-q", "lost", "HEAD~1"]);
    repo.git(&["config", "branch.lost.remote", "origin"]);
    repo.git(&["config", "branch.lost.merge", "refs/heads/nothing"]);
    repo.git(&["checkout", "-q", "-b", "side", "HEAD~1"]);
    commit(&repo, "side-1", 999_999_000);
    repo.git(&["merge", "-q", "--no-edit", "origin/main"]);
    repo.git(&["branch", "-q", "--set-upstream-to=main", "side"]);
    assert_eq!(described(&repo), expected(&repo), "loose");
    repo.git(&["pack-refs", "--all"]);
    commit(&repo, "after-pack", 1_000_000_300);
    assert_eq!(described(&repo), expected(&repo), "packed");
    repo.git(&["commit-graph", "write", "--reachable"]);
    assert_eq!(described(&repo), expected(&repo), "commit graph");

    let opened = repo.open();
    let remote_only = BranchOptions {
        local: false,
        ..BranchOptions::default()
    };
    let branches = opened.branches(&remote_only).unwrap();
    assert!(branches.iter().all(|b| b.kind == BranchKind::Remote));
    let (a, b) = (
        opened.resolve("side").unwrap(),
        opened.resolve("main").unwrap(),
    );
    assert_eq!(opened.ahead_behind(a, b, 1).unwrap(), Tracking::TooFar);
    let counts = repo.text(&["rev-list", "--left-right", "--count", "side...main"]);
    let mut counts = counts.split_whitespace().map(|v| v.parse().unwrap());
    assert_eq!(
        opened.ahead_behind(a, b, 1000).unwrap(),
        Tracking::Counted {
            ahead: counts.next().unwrap(),
            behind: counts.next().unwrap()
        }
    );
    // A branch named like a folder of branches is simply not there.
    assert!(opened.resolve("feat").is_err());
}

#[test]
fn marks_move_only_when_something_does() {
    let repo = Fixture::new("false");
    repo.write(".gitignore", "out/\n");
    commit(&repo, "one", 1_000_000_000);
    let opened = repo.open();
    let mark = |scope| opened.mark(scope).unwrap();
    let (git, work) = (mark(MarkScope::Git), mark(MarkScope::GitAndWorkFiles));
    assert_eq!(git, mark(MarkScope::Git));
    assert_eq!(work, mark(MarkScope::GitAndWorkFiles));
    repo.write("one", "changed");
    assert_eq!(git, mark(MarkScope::Git));
    assert_ne!(work, mark(MarkScope::GitAndWorkFiles));
    repo.git(&["add", "one"]);
    assert_ne!(git, mark(MarkScope::Git));
    let git = mark(MarkScope::Git);
    repo.git(&["branch", "other"]);
    assert_ne!(git, mark(MarkScope::Git));
}

#[test]
fn packs_that_appear_later_are_found() {
    let repo = Fixture::new("false");
    commit(&repo, "one", 1_000_000_000);
    let opened = repo.open();
    commit(&repo, "two", 1_000_000_100);
    let tip = repo.text(&["rev-parse", "HEAD"]).parse().unwrap();
    repo.git(&["gc", "-q", "--prune=now"]);
    assert!(opened.contains(tip));
    assert_eq!(opened.commit(tip).unwrap().summary_lossy(), "two");
}
