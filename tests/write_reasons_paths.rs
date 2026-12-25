//! Paths and contents that stop a write.

#![cfg(feature = "write")]

mod support;

use std::{
    fs::{self, OpenOptions},
    time::{Duration, SystemTime},
};

use support::{
    Fixture,
    refusals::{bytes, commit_refuses, edited, refuses, stage_refuses},
    write::{paths, refusal, request, writer},
};
use weavatrix_git::{
    Limits, LineDiffOptions, Repository, SystemConfig,
    write::{HunkPick, Pick, Readiness, Reason, What, Writer},
};

#[test]
fn attributes_that_need_git() {
    let repo = edited();
    for (rule, config, value, reason) in [
        (
            "file filter=own",
            "filter.own.clean",
            "cat",
            Reason::CleanFilter(bytes("file")),
        ),
        (
            "file filter=own",
            "filter.own.process",
            "cat",
            Reason::CleanFilter(bytes("file")),
        ),
        (
            "file filter=own",
            "filter.own.required",
            "true",
            Reason::CleanFilter(bytes("file")),
        ),
        ("file ident", "x.y", "z", Reason::Ident(bytes("file"))),
        (
            "file working-tree-encoding=UTF-16",
            "x.y",
            "z",
            Reason::Encoding(bytes("file")),
        ),
        (
            "file text",
            "core.safecrlf",
            "true",
            Reason::SafeCrlf(bytes("file")),
        ),
    ] {
        let path = repo.path.join(".git/config");
        let before = fs::read(&path).unwrap();
        repo.write(".gitattributes", format!("{rule}\n"));
        repo.git(&["config", config, value]);
        commit_refuses(&repo, std::slice::from_ref(&reason));
        stage_refuses(&repo, &["file"], &[reason]);
        // Another file of the same repository is no trouble.
        repo.write("dir/other", "changed\n");
        let said = writer(&repo).can_stage(&[b"dir/other"]).unwrap();
        assert_eq!(said, Readiness::Ready);
        fs::write(path, before).unwrap();
    }
}

#[test]
fn flags_that_hide_a_path() {
    let repo = edited();
    repo.git(&["update-index", "--assume-unchanged", "file"]);
    commit_refuses(&repo, &[Reason::AssumeUnchanged(bytes("file"))]);
    repo.git(&["update-index", "--no-assume-unchanged", "file"]);
    repo.git(&["update-index", "--skip-worktree", "file"]);
    commit_refuses(&repo, &[Reason::SparseCheckout]);
}

#[test]
fn other_repositories_inside() {
    let repo = edited();
    repo.write("inner/kept", "x\n");
    support::git_in(&repo.path.join("inner"), &["init", "-q"]);
    for name in ["inner", "inner/"] {
        let nested = Reason::NestedRepository(bytes("inner/"));
        stage_refuses(&repo, &[name], &[nested]);
    }
    let nested = Reason::NestedRepository(bytes("inner"));
    stage_refuses(&repo, &["inner/kept"], &[nested]);

    let id = repo.text(&["rev-parse", "HEAD"]);
    repo.git(&[
        "update-index",
        "--add",
        "--cacheinfo",
        &format!("160000,{id},module"),
    ]);
    repo.git(&["commit", "-qm", "module"]);
    stage_refuses(&repo, &["module"], &[Reason::Submodule(bytes("module"))]);
    stage_refuses(&repo, &["module/x"], &[Reason::NotFound(bytes("module/x"))]);
    repo.write("module/x", "x\n");
    stage_refuses(&repo, &["module/x"], &[Reason::Submodule(bytes("module"))]);
    repo.write(".gitmodules", "");
    stage_refuses(
        &repo,
        &[".gitmodules"],
        &[Reason::Submodule(bytes(".gitmodules"))],
    );
}

#[test]
fn names_and_paths() {
    let repo = edited();
    for name in [
        ".git/config",
        "../outside",
        "dir/../file",
        "/file",
        "",
        "/",
        "dir//other",
        "a/.GIT/b",
        "git~1/x",
    ] {
        let bare = name.strip_suffix('/').unwrap_or(name);
        stage_refuses(&repo, &[name], &[Reason::UnsafeName(bytes(bare))]);
    }
    if cfg!(windows) {
        for name in ["dir\\other", "file:stream", "file ", "file.", "nul"] {
            stage_refuses(&repo, &[name], &[Reason::UnsafeName(bytes(name))]);
        }
        // Too long for git unless core.longPaths is on.
        let long = ["n"; 5].map(|name| name.repeat(60)).join("/");
        stage_refuses(&repo, &[&long], &[Reason::UnsafeName(bytes(&long))]);
    }
    stage_refuses(&repo, &["absent"], &[Reason::NotFound(bytes("absent"))]);
    repo.write(".gitignore", "*.log\nout/\n");
    repo.write("a.log", "x");
    repo.write("out/b", "x");
    for (name, about) in [("a.log", "a.log"), ("out/b", "out/b"), ("out/", "out")] {
        stage_refuses(&repo, &[name], &[Reason::IgnoredPath(bytes(about))]);
    }
    fs::create_dir(repo.path.join("empty")).unwrap();
    let empty = [Reason::NotFound(bytes("empty"))];
    refuses(&repo, &writer(&repo), &paths(&["empty/"]), &empty);
    // A folder where the file was: both sides must be named.
    repo.remove("file");
    repo.write("file/inside", "x\n");
    stage_refuses(
        &repo,
        &["file/inside"],
        &[Reason::NameClash(bytes("file/inside"))],
    );
    let done = writer(&repo).stage(&[b"file", b"file/inside"]).unwrap();
    assert_eq!(done.changed, [bytes("file"), bytes("file/inside")]);
}

#[test]
fn content_that_is_not_what_was_asked_for() {
    let repo = edited();
    let only = paths(&["file"]);
    let mut empty = request(" \n\n", 1, only.clone());
    assert_eq!(
        refusal(writer(&repo).commit(&empty)),
        [Reason::EmptyMessage]
    );
    empty.message = "Signed-off-by: A <a@b>\n".into();
    assert_eq!(
        refusal(writer(&repo).commit(&empty)),
        [Reason::EmptyMessage]
    );
    for what in [What::Staged, What::Only(Vec::new()), paths(&["dir/other"])] {
        refuses(&repo, &writer(&repo), &what, &[Reason::NothingToCommit]);
    }
    let options = LineDiffOptions::default();
    let diff = repo.open().diff_work(b"file", &options).unwrap();
    let pick = Pick::Hunks(HunkPick::new(&diff, &[0]).unwrap());
    let hunks = What::Only(vec![pick.clone()]);
    let twice = What::Only(vec![pick, Pick::Path(bytes("file"))]);
    refuses(
        &repo,
        &writer(&repo),
        &twice,
        &[Reason::PickedTwice(bytes("file"))],
    );
    repo.git(&["add", "file"]);
    repo.write("file", "three\n");
    let partly = [Reason::PartlyStaged(bytes("file"))];
    refuses(&repo, &writer(&repo), &only, &partly);
    refuses(&repo, &writer(&repo), &hunks, &partly);
    repo.git(&["reset", "-q"]);
    let said = writer(&repo).can_commit(&request("x", 1, hunks)).unwrap();
    assert_eq!(
        said,
        Readiness::Reasons(vec![Reason::Changed(bytes("file"))])
    );

    let limits = Limits {
        max_object_bytes: 400,
        ..Limits::default()
    };
    repo.write("file", "x".repeat(401));
    let small = Repository::open_with_limits(&repo.path, limits).unwrap();
    let too_large = [Reason::TooLarge(bytes("file"))];
    refuses(&repo, &Writer::new(&small).unwrap(), &only, &too_large);

    let unknown = weavatrix_git::OpenOptions {
        system_config: SystemConfig::File("no/such/file".into()),
        ..weavatrix_git::OpenOptions::default()
    };
    let unknown = Repository::open_with_options(&repo.path, unknown).unwrap();
    let reason = Reason::ConfigIncomplete("the system config was not found".into());
    refuses(&repo, &Writer::new(&unknown).unwrap(), &only, &[reason]);
}

/// The rules changed, the file did not. `git add` then keeps the staged blob,
/// and `git commit -- file` records one content and leaves the other staged.
#[test]
fn attributes_that_changed_under_a_clean_file() {
    let repo = Fixture::new("false");
    repo.write("file", "one\r\n");
    let old = SystemTime::now() - Duration::from_secs(60);
    let file = repo.path.join("file");
    let file = OpenOptions::new().write(true).open(file).unwrap();
    file.set_modified(old).unwrap();
    drop(file);
    repo.commit_all();
    let index = repo.path.join(".git/index");
    let index = OpenOptions::new().write(true).open(index).unwrap();
    index.set_modified(old + Duration::from_secs(30)).unwrap();
    drop(index);
    repo.write(".gitattributes", "* text\n");
    let before = repo.text(&["ls-files", "-s", "file"]);
    let done = writer(&repo).stage(&[b"file"]).unwrap();
    assert!(done.changed.is_empty());
    assert_eq!(repo.text(&["ls-files", "-s", "file"]), before);
    repo.git(&["add", "file"]);
    assert_eq!(repo.text(&["ls-files", "-s", "file"]), before);
    commit_refuses(&repo, &[Reason::SafeCrlf(bytes("file"))]);
}

/// Staged with CR LF, then `text=auto`: the index keeps CR LF, a tree without
/// the file does not. git would commit one and leave the other staged.
#[test]
fn a_new_file_staged_with_other_line_ends() {
    let repo = edited();
    repo.write("fresh", "one\r\n");
    repo.git(&["add", "fresh"]);
    repo.write(".gitattributes", "* text=auto\n");
    repo.write("fresh", "one\r\ntwo\r\n");
    let mut wish = request("x", 1, paths(&["fresh"]));
    wish.partly_staged = weavatrix_git::write::PartlyStaged::TakeWorkFile;
    let reasons = refusal(writer(&repo).commit(&wish));
    assert_eq!(reasons, [Reason::SafeCrlf(bytes("fresh"))]);
    let staged = writer(&repo).stage(&[b"fresh"]).unwrap();
    assert_eq!(staged.changed, [bytes("fresh")]);
}
