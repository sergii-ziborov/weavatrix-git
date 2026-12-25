//! Settings, hooks, begun work and environment that only git can follow.

#![cfg(feature = "write")]

mod support;

use std::{fs, path::Path, process::Command};

use support::{
    refusals::{commit_refuses, edited, ready, stage_refuses},
    write::{paths, refusal, request, writer},
};
use weavatrix_git::{
    Repository,
    write::{Readiness, Reason, Writer},
};

#[test]
fn a_plain_repository_is_ready() {
    let repo = edited();
    ready(&repo);
    repo.git(&["config", "core.hooksPath", "nowhere"]);
    repo.git(&["config", "commit.cleanup", "verbatim"]);
    repo.git(&["config", "i18n.commitEncoding", "UTF-8"]);
    ready(&repo);
}

#[test]
fn settings_that_only_git_can_follow() {
    let repo = edited();
    for (key, value, reason) in [
        ("commit.gpgsign", "true", Reason::SignedCommits),
        (
            "commit.cleanup",
            "strip",
            Reason::CleanupMode("strip".into()),
        ),
        (
            "i18n.commitencoding",
            "latin1",
            Reason::CommitEncoding("latin1".into()),
        ),
        ("core.sharedrepository", "group", Reason::SharedRepository),
        ("core.sparsecheckout", "true", Reason::SparseCheckout),
        (
            "attr.tree",
            "HEAD",
            Reason::ConfigIncomplete("attr.tree".into()),
        ),
        ("core.hookspath", "", Reason::HooksPathUnclear),
        (
            "hook.lint.command",
            "true",
            Reason::Hook("hook.lint.command".into()),
        ),
        ("user.name", "", Reason::NoIdentity),
        (
            "extensions.partialclone",
            "origin",
            Reason::RepositoryExtension("partialclone".into()),
        ),
        (
            "remote.origin.promisor",
            "true",
            Reason::RepositoryExtension("promisor remote".into()),
        ),
        ("extensions.refstorage", "reftable", Reason::Reftable),
        (
            "core.repositoryformatversion",
            "2",
            Reason::RepositoryExtension("format 2".into()),
        ),
        (
            "includeIf.hasconfig:remote.*.url:x.path",
            "x",
            Reason::ConfigIncomplete("includeIf condition hasconfig:remote.*.url:x".into()),
        ),
        (
            "include.path",
            "~other/x",
            Reason::ConfigIncomplete("include.path = ~other/x".into()),
        ),
        ("core.bare", "true", Reason::Bare),
    ] {
        let config = repo.path.join(".git/config");
        let before = fs::read(&config).unwrap();
        repo.git(&["config", key, value]);
        commit_refuses(&repo, std::slice::from_ref(&reason));
        fs::write(config, before).unwrap();
    }
    ready(&repo);
}

#[test]
fn hooks_are_never_skipped() {
    let repo = edited();
    for name in [
        "pre-commit",
        "prepare-commit-msg",
        "commit-msg",
        "post-commit",
        "reference-transaction",
        "post-index-change",
    ] {
        let hook = repo.path.join(".git/hooks").join(name);
        fs::write(&hook, "#!/bin/sh\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
        }
        let reason = [Reason::Hook(name.into())];
        commit_refuses(&repo, &reason);
        if name == "post-index-change" {
            stage_refuses(&repo, &["file"], &reason);
        } else {
            let said = writer(&repo).can_stage(&[b"file"]).unwrap();
            assert_eq!(said, Readiness::Ready);
        }
        fs::remove_file(hook).unwrap();
    }
    repo.write("tools/hooks/commit-msg.exe", "");
    repo.git(&["config", "core.hooksPath", "tools/hooks"]);
    if cfg!(windows) {
        commit_refuses(&repo, &[Reason::Hook("commit-msg".into())]);
    }
}

#[test]
fn work_that_git_has_begun() {
    let repo = edited();
    for (name, folder, reason) in [
        ("MERGE_HEAD", false, Reason::Merge),
        ("MERGE_MSG", false, Reason::Merge),
        ("MERGE_RR", false, Reason::Merge),
        ("AUTO_MERGE", false, Reason::Merge),
        ("SQUASH_MSG", false, Reason::SquashMessage),
        ("CHERRY_PICK_HEAD", false, Reason::CherryPick),
        ("sequencer", true, Reason::CherryPick),
        ("REVERT_HEAD", false, Reason::Revert),
        ("rebase-merge", true, Reason::Rebase),
        ("rebase-apply", true, Reason::Rebase),
        ("BISECT_LOG", false, Reason::Bisect),
    ] {
        let path = repo.path.join(".git").join(name);
        if folder {
            fs::create_dir(&path).unwrap();
        } else {
            fs::write(&path, "x\n").unwrap();
        }
        commit_refuses(&repo, &[reason]);
        if folder {
            fs::remove_dir(path).unwrap();
        } else {
            fs::remove_file(path).unwrap();
        }
    }
    ready(&repo);
}

/// Not a test of its own: runs again in a process with that environment.
#[test]
fn environment_child() {
    let (Ok(name), Ok(path)) = (std::env::var("WX_NAME"), std::env::var("WX_PATH")) else {
        return;
    };
    let writer = Writer::new(&Repository::open(Path::new(&path)).unwrap()).unwrap();
    let reasons = refusal(writer.commit(&request("x", 1, paths(&["file"]))));
    assert!(reasons.contains(&Reason::Environment(name)), "{reasons:?}");
}

#[test]
fn an_environment_that_bends_git() {
    let repo = edited();
    for name in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
        "GIT_CONFIG_COUNT",
        "GIT_CONFIG_PARAMETERS",
        "GIT_REFLOG_ACTION",
    ] {
        let child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "environment_child"])
            .env(name, "0")
            .env("WX_NAME", name)
            .env("WX_PATH", &repo.path)
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&child.stdout);
        assert!(child.status.success(), "{name}: {text}");
    }
}
