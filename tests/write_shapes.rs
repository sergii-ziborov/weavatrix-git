//! Commits in every shape of repository, with the ids that git gives.

#![cfg(feature = "write")]

mod support;

use std::fs;

use support::{
    Fixture,
    write::{Twins, commit, dated, fsck, paths, request, writer},
};
use weavatrix_git::{
    Repository,
    write::{Author, CommitTime, PartlyStaged, Reason, What, WriteError, Writer},
};

const TIME: i64 = 1_700_000_000;

fn started() -> Twins {
    let twins = Twins::new("false");
    twins.write("kept", "kept\n");
    twins.write("dir/file", "one\n");
    twins.both(|repo| {
        repo.git(&["add", "-A"]);
        assert!(dated(&repo.path, &["commit", "-qm", "first"], TIME));
    });
    twins
}

/// The same paths committed by both, and compared.
fn both_commit(twins: &Twins, seconds: i64, names: &[&str]) {
    let done = commit(&twins.ours, &request("Same", seconds, paths(names)));
    for name in names {
        dated(&twins.gits.path, &["add", "-N", "--", name], seconds);
    }
    let args = [&["commit", "-qm", "Same", "--"], names].concat();
    assert!(dated(&twins.gits.path, &args, seconds));
    assert_eq!(done.id.to_hex(), twins.gits.text(&["rev-parse", "HEAD"]));
    twins.assert_same(&format!("{names:?}"));
    fsck(&twins.ours.path);
}

#[test]
fn the_first_commit_of_a_repository() {
    let twins = Twins::new("false");
    twins.write("a/b", "x\n");
    twins.write("c", "y\n");
    both_commit(&twins, TIME, &["a/b"]);
    both_commit(&twins, TIME + 1, &["c"]);
}

#[test]
fn a_detached_head_moves_alone() {
    let twins = started();
    // Dated, or the two reflogs may differ by a second.
    let detach = ["checkout", "-q", "--detach"];
    twins.both(|repo| assert!(dated(&repo.path, &detach, TIME)));
    let main = twins.ours.text(&["rev-parse", "main"]);
    twins.write("kept", "again\n");
    let done = commit(&twins.ours, &request("x", TIME, paths(&["kept"])));
    assert_eq!(done.branch, None);
    assert!(dated(&twins.gits.path, &["commit", "-qam", "x"], TIME));
    twins.assert_same("detached");
    assert_eq!(twins.ours.text(&["rev-parse", "main"]), main);
}

#[test]
fn packed_refs_and_packed_objects() {
    let twins = started();
    for round in 0..3 {
        twins.both(|repo| {
            repo.git(&["pack-refs", "--all", "--prune"]);
            repo.git(&["repack", "-adq"]);
        });
        twins.write("dir/file", format!("round {round}\n"));
        both_commit(&twins, TIME + round, &["dir/file"]);
    }
    // Content that is only in the pack comes back.
    twins.write("dir/file", "one\n");
    twins.both(|repo| drop(repo.git(&["gc", "-q"])));
    both_commit(&twins, TIME + 9, &["dir/file"]);
}

#[test]
fn a_linked_work_tree_has_its_own_index_and_log() {
    let twins = started();
    twins.both(|repo| {
        repo.git(&["worktree", "add", "-q", "-b", "team/side", "linked"]);
        fs::write(repo.path.join("linked/kept"), "from the side\n").unwrap();
    });
    let linked = Repository::open(twins.ours.path.join("linked")).unwrap();
    let writer = Writer::new(&linked).unwrap();
    let done = writer.commit(&request("side", TIME, paths(&["kept"])));
    assert_eq!(done.unwrap().branch.as_deref(), Some("team/side"));
    let args = ["commit", "-qm", "side", "--", "kept"];
    assert!(dated(&twins.gits.path.join("linked"), &args, TIME));
    let logs = ["logs/refs/heads/team/side", "worktrees/linked/logs/HEAD"];
    for file in ["refs/heads/team/side"].iter().chain(&logs) {
        let read = |repo: &Fixture| fs::read_to_string(repo.path.join(".git").join(file)).unwrap();
        // The log of the checkout holds the clock of the test run.
        let last = |text: String| text.lines().last().unwrap().to_owned();
        assert_eq!(last(read(&twins.ours)), last(read(&twins.gits)), "{file}");
    }
    let status = ["status", "--porcelain", "-uno"];
    let state = support::git_in(&twins.ours.path.join("linked"), &status);
    assert!(state.is_empty());
    fsck(&twins.ours.path);
}

#[test]
fn every_index_version_and_its_caches() {
    for version in ["2", "3", "4"] {
        let twins = started();
        twins.both(|repo| {
            repo.git(&["update-index", "--index-version", version]);
            repo.git(&["update-index", "--force-untracked-cache"]);
            repo.git(&["update-index", "--fsmonitor"]);
            repo.git(&["status", "--porcelain"]);
            if version == "3" {
                // Only an entry with more flags makes it a real version 3.
                repo.write("later", "x\n");
                repo.git(&["add", "-N", "later"]);
            }
        });
        twins.write("dir/file", "two\n");
        twins.write("dir/new", "new\n");
        both_commit(&twins, TIME, &["dir/file", "dir/new"]);
        let stays = if version == "4" { 4 } else { 2 };
        let expected = if version == "3" { 3 } else { stays };
        let index = fs::read(twins.ours.path.join(".git/index")).unwrap();
        assert_eq!(index[7], expected, "{version}");
        twins.write("loose", "untracked\n");
        twins.assert_same(version);
        twins.both(|repo| drop(repo.git(&["update-index", "--no-fsmonitor"])));
        twins.assert_same(version);
    }
}

#[test]
fn staged_work_of_other_files_stays_staged() {
    let twins = started();
    twins.write("kept", "staged\n");
    twins.write("extra", "staged too\n");
    twins.both(|repo| drop(repo.git(&["add", "kept", "extra"])));
    twins.write("kept", "and changed again\n");
    twins.write("dir/file", "two\n");
    both_commit(&twins, TIME, &["dir/file"]);
    let staged = twins.ours.text(&["diff", "--cached", "--name-only"]);
    assert_eq!(staged, "extra\nkept");
    assert_eq!(twins.ours.text(&["show", ":kept"]), "staged");

    // Staged and changed again: refused, unless the caller says otherwise.
    let mut careful = request("Same", TIME, paths(&["kept"]));
    careful.partly_staged = PartlyStaged::Refuse;
    match writer(&twins.ours).commit(&careful) {
        Err(WriteError::Refused(reasons)) => {
            assert_eq!(reasons, [Reason::PartlyStaged(b"kept".to_vec())]);
        }
        other => panic!("{other:?}"),
    }
    both_commit(&twins, TIME + 1, &["kept"]);
}

#[test]
fn reflogs_follow_their_setting() {
    for value in ["false", "always", "true"] {
        let twins = Twins::new("false");
        twins.both(|repo| drop(repo.git(&["config", "core.logAllRefUpdates", value])));
        twins.write("a", "1\n");
        both_commit(&twins, TIME, &["a"]);
        assert_eq!(
            twins.ours.path.join(".git/logs/HEAD").exists(),
            value != "false"
        );
        // A log that another program left without its last newline.
        let log = |repo: &Fixture| repo.path.join(".git/logs/HEAD");
        twins.both(|repo| {
            if log(repo).exists() {
                let text = fs::read_to_string(log(repo)).unwrap();
                fs::write(log(repo), text.trim_end()).unwrap();
            }
        });
        twins.write("a", "2\n");
        commit(&twins.ours, &request("two", TIME, paths(&["a"])));
        if value != "false" {
            let text = fs::read_to_string(log(&twins.ours)).unwrap();
            assert_eq!(text.lines().count(), 2, "{text}");
        }
    }
}

#[test]
fn names_times_and_messages() {
    let twins = started();
    twins.both(|repo| {
        repo.git(&["config", "user.name", " \"Zoë, <the> First\" "]);
        repo.git(&["config", "author.email", "author@weavatrix.local"]);
    });
    let messages = [
        "plain",
        "\n\n  indented title  \n\n\n\nbody\t\r\n\r\nend\n\n\n",
        "# not a comment\n; nor this",
        "много\u{a0}слов \n",
        "one\n\tlog\ttitle",
    ];
    for (i, message) in messages.iter().enumerate() {
        twins.write("kept", format!("{i}\n"));
        let seconds = TIME + i64::try_from(i).unwrap();
        let done = commit(&twins.ours, &request(message, seconds, paths(&["kept"])));
        assert!(dated(
            &twins.gits.path,
            &["commit", "-qam", message],
            seconds
        ));
        assert_eq!(done.id.to_hex(), twins.gits.text(&["rev-parse", "HEAD"]));
        twins.assert_same(message);
    }
    twins.write("kept", "given\n");
    let mut given = request("given", TIME, What::Only(Vec::new()));
    given.what = paths(&["kept"]);
    given.author = Author::Given {
        name: "Ada".into(),
        email: "ada@weavatrix.local".into(),
    };
    given.time = CommitTime {
        seconds: 100_000,
        offset_minutes: -570,
    };
    commit(&twins.ours, &given);
    let format = "--format=%an %ae %cn %ce %at %ai";
    let shown = twins.ours.text(&["log", "-1", format]);
    let expected = "Ada ada@weavatrix.local Zoë, the First test@weavatrix.local 100000 \
                    1970-01-01 18:16:40 -0930";
    assert_eq!(shown, expected);
    fsck(&twins.ours.path);
}

#[test]
fn git_reads_our_streams() {
    let repo = Fixture::new("false");
    let mut state = 88_172_645_463_325_252_u64;
    let mut names = Vec::new();
    for (i, length) in [0, 1, 65_535, 65_536, 70_000, 400_000].iter().enumerate() {
        for alphabet in [1, 3, 256] {
            let mut data = Vec::with_capacity(*length);
            while data.len() < *length {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                data.push((state % alphabet).to_le_bytes()[0]);
            }
            let name = format!("f{i}-{alphabet}");
            repo.write(&name, &data);
            names.push((name, data));
        }
    }
    writer(&repo)
        .stage(
            &names
                .iter()
                .map(|(name, _)| name.as_bytes())
                .collect::<Vec<_>>(),
        )
        .unwrap();
    for (name, data) in names {
        assert!(
            repo.git(&["cat-file", "blob", &format!(":{name}")]) == data,
            "{name}"
        );
    }
    fsck(&repo.path);
}

#[test]
fn a_broken_object_file_is_replaced() {
    let twins = started();
    twins.write("kept", "worth keeping\n");
    let id = twins.ours.text(&["hash-object", "-w", "kept"]);
    let file = twins
        .ours
        .path
        .join(".git/objects")
        .join(&id[..2])
        .join(&id[2..]);
    // git makes it read only.
    fs::remove_file(&file).unwrap();
    fs::write(&file, "").unwrap();
    both_commit(&twins, TIME, &["kept"]);
    assert_eq!(twins.ours.text(&["show", "HEAD:kept"]), "worth keeping");
}
