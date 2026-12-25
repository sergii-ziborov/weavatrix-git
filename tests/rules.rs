//! Settings and ignore rules from many places, as git reads them.

mod support;

use std::fs;

use support::{Fixture, git_in};
use weavatrix_git::{
    OpenOptions, Repository, State, StatusCache, StatusOptions, SystemConfig, Undecided, Untracked,
    WorktreeKind, WorktreeSafetyLevel,
};

#[test]
fn includes_and_user_named_files() {
    let repo = Fixture::new("false");
    let config = repo.path.join(".git/config");
    let inner = "[core]\n\texcludesfile = EXCLUDES\n\tattributesfile = ATTRS\n";
    let slash = |name: &str| repo.path.join(name).to_string_lossy().replace('\\', "/");
    let inner = inner
        .replace("EXCLUDES", &slash(".git/my-ignore"))
        .replace("ATTRS", &slash(".git/my-attrs"));
    repo.write(".git/inner.cfg", inner);
    repo.write(".git/branch.cfg", "[core]\n\tautocrlf = true\n");
    repo.write(".git/my-ignore", "*.tmp\n");
    repo.write(".git/my-attrs", "*.keep -text\n");
    let mut text = fs::read_to_string(&config).unwrap();
    text.push_str("[includeIf \"gitdir:**/.git\"]\n\tpath = inner.cfg\n");
    text.push_str("[includeIf \"onbranch:main\"]\n\tpath = branch.cfg\n");
    fs::write(&config, text).unwrap();
    repo.write("a.keep", "x\n");
    repo.write("a.txt", "x\n");
    repo.commit_all();
    repo.write("a.keep", "x\r\n");
    repo.write("a.txt", "x\r\n");
    repo.write("junk.tmp", "j");
    repo.assert_parity("includes");
}

#[test]
fn linked_worktree_and_core_worktree() {
    let repo = Fixture::new("false");
    repo.write("a", "a\n");
    repo.commit_all();
    repo.write(".git/info/exclude", "*.local\n");
    let linked = Fixture {
        path: repo.path.with_extension("linked"),
    };
    let target = linked.path.to_str().unwrap();
    repo.git(&["worktree", "add", "-q", target, "-b", "other"]);
    linked.write("x.local", "x");
    linked.write("seen", "x");
    linked.assert_parity("linked worktree");
    let safety = linked.open().worktree_safety().unwrap();
    assert_eq!(safety.kind, WorktreeKind::Linked);
    assert_eq!(safety.untracked_count, 1);

    let moved = Fixture::new("false");
    moved.write("tree/f", "f\n");
    moved.git(&["config", "core.worktree", "../tree"]);
    let opened = moved.open();
    assert!(opened.work_dir().unwrap().ends_with("tree"));
}

#[test]
fn a_system_file_decides_line_ends() {
    let repo = Fixture::new("false");
    repo.git(&["config", "--unset", "core.autocrlf"]);
    repo.write("a", "x\n");
    repo.git(&["-c", "core.autocrlf=false", "add", "a"]);
    repo.git(&["commit", "-q", "-m", "a"]);
    repo.write("a", "x\r\n");
    repo.write("system", "[core]\n\tautocrlf = true\n");
    repo.write("plain", "[core]\n\tautocrlf = false\n");
    let worktree = |system: SystemConfig| {
        let options = OpenOptions {
            system_config: system,
            ..OpenOptions::default()
        };
        let status = StatusOptions {
            untracked: Untracked::No,
            ..StatusOptions::default()
        };
        let repository = Repository::open_with_options(&repo.path, options).unwrap();
        let rows = repository
            .work_status(&status, &mut StatusCache::default())
            .unwrap();
        rows.entries.first().map(|entry| entry.worktree.clone())
    };
    // The size already differs, so git and the engine say M without reading.
    assert_eq!(
        worktree(SystemConfig::File(repo.path.join("system"))),
        Some(State::Modified)
    );
    repo.git(&["update-index", "--cacheinfo", &{
        let id = repo.text(&["rev-parse", "HEAD:a"]);
        format!("100644,{id},a")
    }]);
    // With no size in the index the content decides.
    assert_eq!(worktree(SystemConfig::File(repo.path.join("system"))), None);
    assert_eq!(
        worktree(SystemConfig::File(repo.path.join("plain"))),
        Some(State::Modified)
    );
    let missing = worktree(SystemConfig::File(repo.path.join("missing")));
    assert!(matches!(missing, Some(State::Undecided(_))), "{missing:?}");
    // The one this machine has, found without starting git.
    let system = String::from_utf8(git_in(
        &repo.path,
        &["config", "--get", "--default=", "core.autocrlf"],
    ))
    .unwrap();
    let expected = (system.trim() != "true").then_some(State::Modified);
    assert_eq!(worktree(SystemConfig::Detect), expected);
}

#[test]
fn folders_count_once_and_empty_ones_not_at_all() {
    let repo = Fixture::new("false");
    repo.write(".gitignore", "*.o\n");
    repo.commit_all();
    repo.write("deep/er/est/file", "x");
    repo.write("only/x.o", "x");
    fs::create_dir_all(repo.path.join("hollow/inner")).unwrap();
    let safety = repo.open().worktree_safety().unwrap();
    assert_eq!((safety.untracked_count, safety.ignored_count), (1, 1));
    assert_eq!(safety.level, WorktreeSafetyLevel::HasUntracked);
}

/// The tests run in the folder of this crate, so a relative name that was read
/// from the current folder would not be found.
#[test]
fn relative_user_files_start_at_the_top_of_the_work_tree() {
    let repo = Fixture::new("true");
    repo.write("a.keep", "x\r\n");
    repo.write("a.txt", "x\r\n");
    repo.commit_all();
    repo.write("etc/my.ignore", "*.log\n");
    repo.write("etc/my.attributes", "*.keep -text\n");
    repo.git(&["config", "core.excludesFile", "etc/my.ignore"]);
    repo.git(&["config", "core.attributesFile", "etc/my.attributes"]);
    repo.write("x.log", "x");
    // Written again, so that the content is looked at.
    repo.write("a.keep", "x\r\n");
    repo.write("a.txt", "x\r\n");
    repo.assert_parity("relative names");
    let status = repo.status(Untracked::No, false);
    let changed: Vec<_> = status.entries.iter().map(|row| &row.path[..]).collect();
    assert_eq!(changed, [b"a.keep"]);
}

#[test]
fn attributes_from_a_tree_are_not_followed() {
    let repo = Fixture::new("true");
    repo.write(".gitattributes", "*.txt -text\n");
    repo.write("a.txt", "x\n");
    repo.commit_all();
    repo.git(&["config", "attr.tree", "HEAD^{tree}"]);
    repo.write("a.txt", "y\n");
    let status = repo.status(Untracked::No, false);
    let row = status.entries.iter().find(|row| row.path == b"a.txt");
    let undecided = State::Undecided(Undecided::ConfigUnknown);
    assert_eq!(row.unwrap().worktree, undecided);
    let safety = repo.open().worktree_safety().unwrap();
    assert_eq!(safety.level, WorktreeSafetyLevel::Unknown);
}

/// git lets a skip-worktree file count again once it is on disk.
#[test]
fn files_outside_a_sparse_checkout() {
    for rule in [["--cone", "in"], ["--no-cone", "/in/"]] {
        let repo = Fixture::new("false");
        for name in [
            "in/a",
            "out/b",
            "out/deep/c",
            "out/deep/d",
            "out/e",
            "gone/f",
        ] {
            repo.write(name, "one\n");
        }
        repo.commit_all();
        repo.git(&[&["sparse-checkout", "set"][..], &rule].concat());
        repo.assert_parity("left out");
        let level = |repo: &Fixture| repo.open().worktree_safety().unwrap().level;
        assert_eq!(level(&repo), WorktreeSafetyLevel::Clean);

        repo.write("out/b", "work the user would lose\n");
        repo.write("out/deep/c", "one\n");
        repo.write("out/e/now-a-folder", "x\n");
        repo.assert_parity("on disk again");
        assert_eq!(level(&repo), WorktreeSafetyLevel::DirtyTracked);

        let expect = "sparse.expectFilesOutsideOfPatterns";
        repo.git(&["config", expect, "true"]);
        repo.assert_parity("expected there");
        repo.git(&["config", "--unset", expect]);
        repo.git(&["config", "core.sparseCheckout", "false"]);
        repo.git(&["config", "--worktree", "core.sparseCheckout", "false"]);
        repo.assert_parity("flags without a sparse checkout");
    }
}
