//! Indexes, refs, layouts and locks that stop a write.

#![cfg(feature = "write")]

mod support;

use std::{fs, process::Command};

use support::{
    Fixture,
    refusals::{bytes, commit_refuses, edited, ready, refuses, stage_refuses},
    write::{paths, refusal, request, writer},
};
use weavatrix_git::{
    Repository, Untracked,
    write::{Readiness, Reason, What, Writer},
};

#[test]
fn a_real_merge_conflict() {
    let repo = edited();
    repo.git(&["commit", "-qam", "ours"]);
    repo.git(&["checkout", "-q", "-b", "side", "HEAD~1"]);
    repo.write("file", "one\nthree\n");
    repo.git(&["commit", "-qam", "theirs"]);
    let merge = Command::new("git")
        .args(["merge", "-q", "main"])
        .current_dir(&repo.path)
        .output();
    assert!(!merge.unwrap().status.success());
    commit_refuses(&repo, &[Reason::Merge]);
    stage_refuses(&repo, &["file"], &[Reason::Unmerged(bytes("file"))]);
    let unstaged = writer(&repo).unstage(&[b"file"]);
    assert_eq!(refusal(unstaged), [Reason::Unmerged(bytes("file"))]);
    // The conflict without the merge around it.
    for name in [
        "MERGE_HEAD",
        "MERGE_MSG",
        "MERGE_MODE",
        "AUTO_MERGE",
        "MERGE_RR",
    ] {
        fs::remove_file(repo.path.join(".git").join(name)).ok();
    }
    refuses(
        &repo,
        &writer(&repo),
        &What::Staged,
        &[Reason::Unmerged(bytes("file"))],
    );
}

#[test]
fn indexes_that_only_git_understands() {
    let index = |repo: &Fixture| repo.path.join(".git/index");
    let repo = edited();
    let good = fs::read(index(&repo)).unwrap();

    repo.git(&["update-index", "--split-index"]);
    commit_refuses(&repo, &[Reason::SplitIndex]);

    // Zeros at the end mean that the writer left the checksum out.
    let mut strange = good[..good.len() - 20].to_vec();
    strange.extend(b"abcd\0\0\0\x01x");
    strange.extend([0; 20]);
    fs::write(index(&repo), &strange).unwrap();
    commit_refuses(&repo, &[Reason::IndexExtension("abcd".into())]);
    stage_refuses(&repo, &["file"], &[Reason::IndexExtension("abcd".into())]);

    let mut broken = good.clone();
    broken[40] ^= 1;
    fs::write(index(&repo), &broken).unwrap();
    commit_refuses(&repo, &[Reason::IndexDamaged]);
    fs::write(index(&repo), &good[..30]).unwrap();
    commit_refuses(&repo, &[Reason::IndexDamaged]);

    // Without an index git would commit the deletion of every file.
    fs::remove_file(index(&repo)).unwrap();
    commit_refuses(&repo, &[Reason::IndexDamaged]);
    refuses(
        &repo,
        &writer(&repo),
        &What::Staged,
        &[Reason::IndexDamaged],
    );
    stage_refuses(&repo, &["file"], &[Reason::IndexDamaged]);

    fs::write(index(&repo), &good).unwrap();
    repo.git(&["sparse-checkout", "init", "--cone", "--sparse-index"]);
    commit_refuses(&repo, &[Reason::SparseCheckout]);
    fs::remove_file(repo.path.join(".git/config.worktree")).unwrap();
    commit_refuses(&repo, &[Reason::SparseIndex]);
    stage_refuses(&repo, &["file"], &[Reason::SparseIndex]);
}

#[test]
fn shapes_of_repositories() {
    let repo = edited();
    let info = repo.path.join(".git/objects/info/alternates");
    fs::write(&info, "../../nowhere\n").unwrap();
    let writer = Writer::new(&repo.open()).unwrap();
    let reasons = refusal(writer.stage(&[b"file"]));
    assert!(
        matches!(reasons[..], [Reason::Alternates(_)]),
        "{reasons:?}"
    );
    fs::remove_file(info).unwrap();

    let head = repo.text(&["rev-parse", "HEAD"]);
    let blob = repo.text(&["rev-parse", "HEAD:file"]);
    repo.git(&[
        "replace",
        &blob,
        &repo.text(&["rev-parse", "HEAD:dir/other"]),
    ]);
    commit_refuses(&repo, &[Reason::ReplaceRefs]);
    repo.git(&["pack-refs", "--all"]);
    commit_refuses(&repo, &[Reason::ReplaceRefs]);
    repo.git(&["replace", "-d", &blob]);
    ready(&repo);

    let head_file = repo.path.join(".git/HEAD");
    repo.git(&["update-ref", "refs/remotes/origin/main", &head]);
    fs::write(&head_file, "ref: refs/remotes/origin/main\n").unwrap();
    commit_refuses(
        &repo,
        &[Reason::SymbolicBranch("refs/remotes/origin/main".into())],
    );
    repo.git(&["symbolic-ref", "refs/heads/alias", "refs/heads/main"]);
    fs::write(&head_file, "ref: refs/heads/alias\n").unwrap();
    commit_refuses(&repo, &[Reason::SymbolicBranch("refs/heads/main".into())]);
    fs::write(&head_file, "ref: refs/heads/main/sub\n").unwrap();
    commit_refuses(&repo, &[Reason::RefConflict("refs/heads/main/sub".into())]);
    if cfg!(windows) {
        repo.git(&["update-ref", "refs/heads/main", &head]);
        fs::write(&head_file, "ref: refs/heads/MAIN\n").unwrap();
        commit_refuses(&repo, &[Reason::RefConflict("refs/heads/MAIN".into())]);
    }
    fs::write(&head_file, "ref: refs/heads/main\n").unwrap();
    ready(&repo);
}

#[test]
fn formats_and_bare_repositories() {
    let repo = edited();
    for (option, reason) in [
        ("--object-format=sha256", Reason::Sha256),
        ("--ref-format=reftable", Reason::Reftable),
        ("--bare", Reason::Bare),
    ] {
        let path = repo.path.join(option.trim_matches('-').replace('=', "-"));
        support::git_in(&repo.path, &["init", "-q", option, path.to_str().unwrap()]);
        let writer = Writer::new(&Repository::open(&path).unwrap()).unwrap();
        let request = request("x", 1, What::Staged);
        assert_eq!(
            refusal(writer.commit(&request)),
            std::slice::from_ref(&reason)
        );
        let said = writer.can_stage(&[b"x"]).unwrap();
        assert_eq!(said, Readiness::Reasons(vec![reason]));
    }
}

#[test]
fn work_trees_that_do_not_match() {
    let repo = edited();
    let place = |name: &str| repo.path.join(name).display().to_string();
    repo.git(&["worktree", "add", "-q", "-b", "side", &place("linked")]);
    let linked = Repository::open(repo.path.join("linked")).unwrap();
    let linked = Writer::new(&linked).unwrap();
    fs::write(repo.path.join("linked/file"), "side\n").unwrap();
    assert_eq!(linked.can_stage(&[b"file"]).unwrap(), Readiness::Ready);
    let back = repo.path.join(".git/worktrees/linked/gitdir");
    fs::write(back, format!("{}/.git\n", place("elsewhere"))).unwrap();
    let unproven = |reasons: &[Reason]| matches!(reasons, [Reason::WorkTreeUnproven(_)]);
    assert!(unproven(&refusal(linked.stage(&[b"file"]))));

    // Opened through the folder that core.worktree names.
    let writer = writer(&repo);
    fs::create_dir(repo.path.join("away")).unwrap();
    repo.git(&["config", "core.worktree", &place("away")]);
    assert!(unproven(&refusal(writer.stage(&[b"file"]))));
}

#[test]
fn locks_of_others_are_named_and_kept() {
    let repo = edited();
    for name in ["index", "HEAD", "refs/heads/main"] {
        let lock = repo.path.join(".git").join(format!("{name}.lock"));
        fs::write(&lock, "theirs").unwrap();
        let request = request("x", 1, paths(&["file"]));
        for reasons in [
            refusal(writer(&repo).commit(&request)),
            match writer(&repo).can_commit(&request).unwrap() {
                Readiness::Reasons(reasons) => reasons,
                Readiness::Ready => panic!("{name} is locked"),
            },
        ] {
            let [Reason::Locked { path, age_seconds }] = &reasons[..] else {
                panic!("{reasons:?}");
            };
            assert_eq!(path.canonicalize().unwrap(), lock.canonicalize().unwrap());
            assert!(age_seconds.is_some_and(|age| age < 60));
            assert!(!reasons[0].git_can_do_it());
        }
        assert_eq!(fs::read(&lock).unwrap(), b"theirs");
        let status = repo.status(Untracked::No, false);
        assert_eq!(status.entries.len(), 1);
        fs::remove_file(lock).unwrap();
    }
    ready(&repo);
}
