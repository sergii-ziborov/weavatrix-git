//! Where the status gives no answer, and what it remembers.

mod support;

use support::Fixture;
use weavatrix_git::Untracked;

#[test]
fn rules_it_cannot_follow_are_undecided() {
    let repo = Fixture::new("false");
    repo.write(
        ".gitattributes",
        "*.f filter=x\n*.i ident\n*.e working-tree-encoding=UTF-16\n*.g filter=nothing\n",
    );
    repo.git(&["config", "filter.x.clean", "cat"]);
    for name in ["a.f", "a.i", "a.g"] {
        repo.write(name, "abc\n");
    }
    repo.commit_all();
    repo.write("a.f", "abd\n");
    repo.write("a.i", "abd\n");
    repo.write("a.g", "abd\n");
    let status = repo.status(Untracked::No, false);
    let undecided: Vec<_> = status.undecided().map(|entry| entry.path.clone()).collect();
    // A changed size never needs the filter: git says M without running it.
    assert!(undecided.len() == 2, "{:?}", status.entries);
    let safety = repo.open().worktree_safety().unwrap();
    assert!(safety.tracked_dirty);
}

#[test]
fn a_cache_spares_a_second_hash() {
    let repo = Fixture::new("false");
    repo.write("touched", "same\n");
    repo.commit_all();
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
    let file = std::fs::File::options()
        .write(true)
        .open(repo.path.join("touched"))
        .unwrap();
    file.set_modified(old).unwrap();
    drop(file);
    let opened = repo.open();
    let mut cache = weavatrix_git::StatusCache::default();
    let options = weavatrix_git::StatusOptions::default();
    let first = opened.work_status(&options, &mut cache).unwrap();
    let second = opened.work_status(&options, &mut cache).unwrap();
    assert_eq!((first.files_hashed, second.files_hashed), (1, 0));
    assert!(first.entries.is_empty() && second.entries.is_empty());
}
