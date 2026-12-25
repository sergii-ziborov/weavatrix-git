//! Odd repositories where a commit must be git's, or say who can make it.

#![cfg(feature = "write")]

mod support;

use std::fs;

use support::{
    Fixture,
    refusals::bytes,
    write::{Twins, commit, dated, paths, refusal, request, writer},
};
use weavatrix_git::{
    Untracked,
    write::{Reason, What},
};

const TIME: i64 = 1_700_000_000;

fn head(repo: &Fixture) -> String {
    repo.text(&["rev-parse", "HEAD"])
}

/// All that is staged, committed by both under equal ids.
fn both_commit_staged(twins: &Twins, seconds: i64) {
    let done = commit(&twins.ours, &request("Same", seconds, What::Staged));
    assert!(dated(&twins.gits.path, &["commit", "-qm", "Same"], seconds));
    assert_eq!(done.id.to_hex(), head(&twins.gits));
    twins.assert_same("staged");
}

/// `names` committed by both under equal ids.
fn both_commit(twins: &Twins, seconds: i64, names: &[&str]) {
    let done = commit(&twins.ours, &request("Same", seconds, paths(names)));
    twins.gits.git(&[&["add", "-N", "--"], names].concat());
    let args = [&["commit", "-qm", "Same", "--"], names].concat();
    assert!(dated(&twins.gits.path, &args, seconds));
    assert_eq!(done.id.to_hex(), head(&twins.gits), "{names:?}");
    twins.assert_same(&format!("{names:?}"));
}

#[test]
fn a_comment_behind_attributes() {
    for autocrlf in ["false", "true"] {
        let twins = Twins::new(autocrlf);
        let rules = "*.png binary # images\n*.sh text eol=lf # unix\n";
        twins.write(".gitattributes", rules);
        twins.write("r.sh", "a\r\nb\r\n");
        twins.write("x.png", "a\r\nb\r\n");
        both_commit(&twins, TIME, &["r.sh", "x.png"]);
    }
}

#[test]
fn a_relative_attributes_file() {
    let twins = Twins::new("true");
    twins.write("my.attributes", "*.bin -text\n*.own filter=own\n");
    twins.both(|repo| {
        repo.git(&["config", "core.attributesFile", "my.attributes"]);
        repo.git(&["config", "filter.own.clean", "sed s/a/Z/"]);
    });
    twins.write("a.bin", "a\r\n");
    twins.write("a.own", "a\n");
    let filter = Reason::CleanFilter(bytes("a.own"));
    assert_eq!(refusal(writer(&twins.ours).stage(&[b"a.own"])), [filter]);
    both_commit(&twins, TIME, &["a.bin"]);
}

#[test]
fn dots_in_a_name_stay() {
    let twins = Twins::new("false");
    let names = ["John Smith Jr.", " x.", ".", " ,.a.; "];
    for (name, seconds) in names.iter().zip(TIME..) {
        twins.both(|repo| {
            repo.git(&["config", "user.name", name]);
            repo.git(&["config", "user.email", "a@b."]);
            repo.write("file", name);
            repo.git(&["add", "file"]);
        });
        both_commit_staged(&twins, seconds);
    }
}

/// HEAD holds modes that programs wrote long ago.
#[test]
fn trees_with_old_modes() {
    let start = || {
        let twins = Twins::new("false");
        twins.both(|repo| {
            let id = repo.git_with_input(&["hash-object", "-w", "--stdin"], b"x\n");
            let id = String::from_utf8(id).unwrap();
            let tree = |rows: &[(&str, &str)]| {
                let mut data = Vec::new();
                for (row, id) in rows {
                    data.extend(row.bytes().chain([0]));
                    let hex = |at| u8::from_str_radix(&id[at..at + 2], 16).unwrap();
                    data.extend((0..40).step_by(2).map(hex));
                }
                let made = ["hash-object", "-t", "tree", "-w", "--literally", "--stdin"];
                let made = repo.git_with_input(&made, &data);
                String::from_utf8(made).unwrap().trim().to_owned()
            };
            let inner = tree(&[("100664 in.txt", &id), ("100775 run.sh", &id)]);
            let root = tree(&[("100664 a.txt", &id), ("40000 dir", &inner)]);
            let first = ["commit-tree", &root, "-m", "old"];
            assert!(dated(
                &repo.path,
                &["config", "core.fileMode", "false"],
                TIME
            ));
            let output = std::process::Command::new("git")
                .args(first)
                .current_dir(&repo.path)
                .env("GIT_AUTHOR_DATE", format!("@{TIME} +0230"))
                .env("GIT_COMMITTER_DATE", format!("@{TIME} +0230"))
                .output()
                .unwrap();
            let id = String::from_utf8(output.stdout).unwrap();
            assert!(dated(
                &repo.path,
                &["reset", "-q", "--hard", id.trim()],
                TIME
            ));
        });
        twins
    };
    // The index knows the old trees, or not: git keeps those it knows.
    let twins = start();
    let nothing = refusal(writer(&twins.ours).commit(&request("x", TIME, What::Staged)));
    assert_eq!(nothing, [Reason::NothingToCommit]);
    twins.write("z.txt", "z\n");
    twins.both(|repo| drop(repo.git(&["add", "z.txt"])));
    twins.ours.assert_parity("old modes");
    both_commit_staged(&twins, TIME + 1);

    let twins = start();
    twins.write("dir/in.txt", "new\n");
    twins.both(|repo| drop(repo.git(&["add", "-A"])));
    twins.ours.assert_parity("old modes below");
    both_commit_staged(&twins, TIME + 1);

    let twins = start();
    twins.write("a.txt", "new\n");
    both_commit(&twins, TIME + 1, &["a.txt"]);
    twins.write("dir/in.txt", "new\n");
    both_commit(&twins, TIME + 2, &["dir/in.txt"]);

    // Staged and taken back: the index has no trees left to compare with.
    let twins = start();
    twins.write("dir/z", "z\n");
    twins.both(|repo| {
        repo.git(&["add", "dir/z"]);
        repo.git(&["rm", "-q", "-f", "--cached", "dir/z"]);
    });
    let nothing = refusal(writer(&twins.ours).commit(&request("x", TIME, What::Staged)));
    assert_eq!(nothing, [Reason::NothingToCommit]);
    assert!(!dated(&twins.gits.path, &["commit", "-qm", "x"], TIME));
}

/// Wanted: git leaves the mode out of `git commit -- file`, and staged.
#[test]
fn a_staged_mode_is_committed_with_its_path() {
    let twins = Twins::new("false");
    twins.both(|repo| drop(repo.git(&["config", "core.fileMode", "false"])));
    twins.write("run.sh", "x\n");
    twins.both(|repo| {
        repo.commit_all();
        repo.git(&["update-index", "--chmod=+x", "run.sh"]);
    });
    let mode = |repo: &Fixture| repo.text(&["ls-tree", "HEAD", "run.sh"])[..6].to_owned();
    let args = ["commit", "-qm", "x", "--", "run.sh"];
    assert!(!dated(&twins.gits.path, &args, TIME));
    assert_eq!(mode(&twins.gits), "100644");
    commit(&twins.ours, &request("x", TIME, paths(&["run.sh"])));
    assert_eq!(mode(&twins.ours), "100755");
    assert!(twins.ours.status(Untracked::All, false).entries.is_empty());
}

/// git does these, so the caller is told to run it.
#[test]
fn files_and_folders_that_changed_places() {
    let repo = Fixture::new("false");
    repo.write("file", "x\n");
    repo.write("dir/inside", "x\n");
    repo.commit_all();
    repo.remove("file");
    repo.write("file/inside", "x\n");
    repo.remove("dir/inside");
    fs::remove_dir(repo.path.join("dir")).unwrap();
    repo.write("dir", "x\n");
    for name in ["file/inside", "dir"] {
        let reasons = refusal(writer(&repo).stage(&[name.as_bytes()]));
        assert!(matches!(reasons[..], [Reason::NameClash(_)]), "{reasons:?}");
        assert!(reasons[0].git_can_do_it());
        repo.git(&["add", "--", name]);
    }
    assert_eq!(repo.text(&["ls-files"]), "dir\nfile/inside");

    // With both sides named it is done here, as git does it.
    let twins = Twins::new("false");
    twins.write("file", "x\n");
    twins.write("dir/inside", "x\n");
    twins.both(|repo| {
        repo.git(&["add", "-A"]);
        assert!(dated(&repo.path, &["commit", "-qm", "start"], TIME));
        repo.remove("file");
        repo.write("file/inside", "y\n");
        repo.remove("dir/inside");
        fs::remove_dir(repo.path.join("dir")).unwrap();
        repo.write("dir", "y\n");
    });
    let names = ["file", "file/inside", "dir", "dir/inside"];
    let chosen = names.map(str::as_bytes);
    writer(&twins.ours).stage(&chosen).unwrap();
    twins.gits.git(&[&["add", "-A", "--"][..], &names].concat());
    twins.assert_same("both sides named");
    both_commit_staged(&twins, TIME + 1);
}

/// An index cut inside the zeros behind its last name.
#[test]
fn an_index_cut_in_its_padding() {
    let repo = Fixture::new("false");
    repo.write("abc", "x\n");
    repo.commit_all();
    let index = repo.path.join(".git/index");
    let mut data = fs::read(&index).unwrap();
    // Header, one entry of 62 bytes and its name, one zero of seven, and the
    // empty checksum that `index.skipHash` writes.
    data.truncate(12 + 62 + 3 + 1);
    data.extend([0; 20]);
    fs::write(&index, data).unwrap();
    let request = request("x", TIME, What::Staged);
    let damaged = [Reason::IndexDamaged];
    assert_eq!(refusal(writer(&repo).stage(&[b"abc"])), damaged);
    assert_eq!(refusal(writer(&repo).commit(&request)), damaged);
    assert!(!repo.path.join(".git/index.lock").exists());
}

/// Names that differ only in case, on a system where they are one file.
#[cfg(windows)]
#[test]
fn names_that_differ_in_case() {
    use support::write::fsck;
    use weavatrix_git::State;

    // HEAD holds both, from a system that keeps them apart.
    let twins = Twins::new("false");
    twins.write("a.txt", "x\n");
    twins.both(|repo| {
        repo.git(&["add", "a.txt"]);
        let id = repo.text(&["hash-object", "a.txt"]);
        let rows = format!("100644 {id}\tx/A.txt\n100644 {id}\tx/a.txt\n");
        repo.git_with_input(&["update-index", "--index-info"], rows.as_bytes());
        assert!(dated(&repo.path, &["commit", "-qm", "both"], TIME));
    });
    twins.write("new.txt", "new\n");
    twins.write("x/a.txt", "changed\n");
    let done = commit(&twins.ours, &request("Same", TIME, paths(&["new.txt"])));
    twins.gits.git(&["add", "new.txt"]);
    let args = ["commit", "-qm", "Same", "--", "new.txt"];
    assert!(dated(&twins.gits.path, &args, TIME));
    assert_eq!(done.id.to_hex(), head(&twins.gits));
    fsck(&twins.ours.path);
    let reasons = refusal(writer(&twins.ours).stage(&[b"x/a.txt"]));
    assert_eq!(reasons, [Reason::NameClash(bytes("x/a.txt"))]);
    assert!(reasons[0].git_can_do_it());

    // git folds ASCII letters only, so to it this is another file.
    let repo = Fixture::new("false");
    let (old, new) = ("Отчёт.txt", "отчёт.txt");
    repo.write(old, "x\n");
    repo.commit_all();
    fs::rename(repo.path.join(old), repo.path.join(new)).unwrap();
    let reasons = refusal(writer(&repo).stage(&[new.as_bytes()]));
    assert_eq!(reasons, [Reason::NameClash(bytes(new))]);
    assert!(reasons[0].git_can_do_it());
    repo.git(&["add", "-A"]);

    // The new name alone would leave both in the commit, with git too.
    let one = request("x", TIME, paths(&[new]));
    let reasons = refusal(writer(&repo).commit(&one));
    assert_eq!(reasons, [Reason::CaseRename(bytes(new))]);
    assert!(!reasons[0].git_can_do_it());
    commit(&repo, &request("x", TIME, What::Staged));
    let listed = repo.git(&["ls-tree", "-z", "--name-only", "HEAD"]);
    assert_eq!(listed, [new.as_bytes(), b"\0"].concat());
    let status = repo.status(Untracked::All, false);
    assert!(
        status
            .entries
            .iter()
            .all(|row| row.index == State::Unmodified)
    );
}
