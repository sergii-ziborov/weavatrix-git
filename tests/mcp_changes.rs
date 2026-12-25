//! `git_status`, `git_branches` and `git_file_diff` over stdio.

#![cfg(feature = "mcp")]

mod support;

use std::{
    fmt::Write as _,
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

use support::Fixture;

/// Calls the tools in one session and returns each reply, in call order,
/// without the text mirror of the structured content.
fn call(repository: &Path, calls: &[(&str, &str)]) -> Vec<String> {
    let mut input = concat!(
        "{\"jsonrpc\":\"2.0\",\"id\":0,\"method\":\"initialize\",\"params\":",
        "{\"protocolVersion\":\"2025-11-25\",\"capabilities\":{},",
        "\"clientInfo\":{\"name\":\"test\",\"version\":\"1\"}}}\n",
        "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\",\"params\":{}}\n",
    )
    .to_owned();
    for (id, (tool, arguments)) in calls.iter().enumerate() {
        writeln!(
            input,
            "{{\"jsonrpc\":\"2.0\",\"id\":{},\"method\":\"tools/call\",\"params\":\
             {{\"name\":\"{tool}\",\"arguments\":{arguments}}}}}",
            id + 1
        )
        .unwrap();
    }
    let mut child = Command::new(env!("CARGO_BIN_EXE_weavatrix-git-mcp"))
        .arg("--repository")
        .arg(repository)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8(output.stdout).unwrap();
    (1..=calls.len())
        .map(|id| {
            let mark = format!("\"id\":{id},");
            let line = stdout.lines().find(|line| line.contains(&mark));
            let line = line.unwrap_or_else(|| panic!("no reply {id}: {stdout}"));
            line.split_once("\"structuredContent\":")
                .map_or(line, |(_, structured)| structured)
                .to_owned()
        })
        .collect()
}

fn has(reply: &str, part: &str) {
    assert!(reply.contains(part), "no {part} in {reply}");
}

fn lacks(reply: &str, part: &str) {
    assert!(!reply.contains(part), "{part} in {reply}");
}

fn row(path: &str, index: &str, worktree: &str) -> String {
    format!(
        "{{\"index\":\"{index}\",\"path\":\"{path}\",\"pathHex\":null,\"worktree\":\"{worktree}\"}}"
    )
}

#[test]
fn status_reads_windows_line_ends_and_lists_untracked_files() {
    let repo = Fixture::new("true");
    repo.write(".gitignore", "secret.env\n");
    // As on Windows: CR LF on disk, LF in the repository.
    repo.write("same.txt", "one\r\ntwo\r\n");
    repo.write("changed.txt", "one\r\n");
    repo.commit_all();
    repo.write("same.txt", "one\r\ntwo\r\n");
    repo.write("changed.txt", "two\r\n");
    repo.write("new.txt", "new\n");
    repo.write("dir/deep.txt", "new\n");
    repo.write("secret.env", "TOKEN\n");

    let replies = call(
        &repo.path,
        &[
            ("git_status", "{}"),
            ("git_status", "{\"untracked\":\"no\"}"),
            ("git_status", "{\"untracked\":\"all\",\"limit\":2}"),
            ("git_status", "{\"untracked\":\"some\"}"),
        ],
    );
    has(&replies[0], &row("changed.txt", "unmodified", "modified"));
    has(&replies[0], &row("new.txt", "untracked", "untracked"));
    has(&replies[0], &row("dir/", "untracked", "untracked"));
    has(&replies[0], "\"revision\":\"worktree\"");
    has(&replies[0], "\"total\":3");
    lacks(&replies[0], "same.txt");
    lacks(&replies[0], "secret.env");
    has(&replies[1], "\"revision\":\"tracked\"");
    has(&replies[1], "\"total\":1");
    has(&replies[2], &row("dir/deep.txt", "untracked", "untracked"));
    has(&replies[2], "\"nextCursor\":2");
    has(&replies[3], "untracked must be one of normal, all, no");
}

#[test]
fn branches_show_their_upstreams_and_counts() {
    let repo = Fixture::new("false");
    repo.write("a.txt", "a\n");
    repo.commit_all();
    repo.git(&["branch", "base"]);
    repo.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
    repo.git(&["branch", "-q", "--set-upstream-to=base", "main"]);
    repo.write("a.txt", "b\n");
    repo.commit_all();

    let replies = call(
        &repo.path,
        &[
            ("git_branches", "{}"),
            ("git_branches", "{\"kind\":\"remote\"}"),
            ("git_branches", "{\"kind\":\"local\",\"limit\":1}"),
        ],
    );
    let tracked = concat!(
        "\"upstream\":{\"ahead\":1,\"behind\":0,",
        "\"name\":\"refs/heads/base\",\"state\":\"counted\"}"
    );
    has(&replies[0], "\"head\":\"refs/heads/main\"");
    has(&replies[0], "\"total\":3");
    has(&replies[0], "\"current\":true");
    has(&replies[0], tracked);
    has(&replies[0], "\"name\":\"refs/remotes/origin/main\"");
    has(&replies[0], "\"summary\":\"step\"");
    has(&replies[1], "\"total\":1");
    has(&replies[1], "\"upstream\":null");
    has(&replies[2], "\"nextCursor\":1");
    has(&replies[2], "\"short\":\"base\"");
}

#[test]
fn file_diff_gives_each_comparison_and_pages_the_lines() {
    let repo = Fixture::new("true");
    repo.write("a.txt", "one\ntwo\n");
    repo.commit_all();
    repo.write("a.txt", "one\r\nstaged\r\n");
    repo.git(&["add", "a.txt"]);
    repo.write("a.txt", "one\r\nwork\r\n");
    repo.write("new.txt", "fresh\n");
    repo.write("data.bin", [0_u8, 1, 2]);

    let replies = call(
        &repo.path,
        &[
            ("git_file_diff", "{\"path\":\"a.txt\"}"),
            (
                "git_file_diff",
                "{\"path\":\"a.txt\",\"compare\":\"staged\"}",
            ),
            (
                "git_file_diff",
                "{\"path\":\"a.txt\",\"compare\":\"unstaged\"}",
            ),
            ("git_file_diff", "{\"path\":\"a.txt\",\"limit\":2}"),
            ("git_file_diff", "{\"path\":\"a.txt\",\"cursor\":2}"),
            ("git_file_diff", "{\"path\":\"new.txt\"}"),
            ("git_file_diff", "{\"path\":\"data.bin\"}"),
            ("git_file_diff", "{\"path\":\"absent.txt\"}"),
            ("git_file_diff", "{}"),
        ],
    );
    let added =
        |text: &str| format!("\"kind\":\"added\",\"new\":2,\"old\":null,\"text\":\"{text}\"");
    let removed =
        |text: &str| format!("\"kind\":\"removed\",\"new\":null,\"old\":2,\"text\":\"{text}\"");
    // Stored form: the CR that autocrlf adds is not a change.
    has(&replies[0], "\"added\":1");
    has(&replies[0], &added("work"));
    has(&replies[0], &removed("two"));
    has(&replies[0], "\"truncated\":false");
    lacks(&replies[0], "crlf");
    has(&replies[1], &added("staged"));
    has(&replies[1], &removed("two"));
    has(&replies[2], &added("work"));
    has(&replies[2], &removed("staged"));
    has(&replies[3], "\"nextCursor\":2");
    has(&replies[3], "\"returned\":2");
    has(&replies[3], "\"truncated\":true");
    lacks(&replies[3], "\"text\":\"work\"");
    has(&replies[4], "\"nextCursor\":null");
    has(&replies[4], &added("work"));
    has(&replies[5], "\"old\":null");
    has(&replies[5], "\"text\":\"fresh\"");
    has(&replies[6], "\"body\":\"binary\"");
    has(&replies[7], "not found");
    has(&replies[8], "path is required");
}

#[test]
fn file_diff_cuts_long_lines_and_keeps_each_page_in_the_frame() {
    let repo = Fixture::new("false");
    repo.write("long.txt", "x".repeat(3000) + "\n");
    // Each byte grows to six in JSON, and the reply holds the text twice.
    repo.write("control.txt", ("\u{1}".repeat(60) + "\n").repeat(5000));
    let replies = call(
        &repo.path,
        &[
            ("git_file_diff", "{\"path\":\"long.txt\"}"),
            ("git_file_diff", "{\"path\":\"control.txt\",\"limit\":1000}"),
        ],
    );
    has(&replies[0], "\"cut\":true");
    has(&replies[0], "\"cutLines\":1");
    has(&replies[0], "\"truncated\":true");
    lacks(&replies[0], &"x".repeat(2001));
    // 48 KiB of text is 820 such lines.
    has(&replies[1], "\"returned\":820");
    has(&replies[1], "\"nextCursor\":820");
    has(&replies[1], "\"total\":5000");
}

#[test]
fn file_diff_never_reads_what_git_would_not_show() {
    let repo = Fixture::new("false");
    let outside = Fixture::new("false");
    outside.write("file.txt", "OUTSIDE-SECRET\n");
    repo.write("kept.env", "old\n");
    repo.write("folder/file.txt", "inside\n");
    repo.commit_all();
    repo.git(&["rm", "-q", "--cached", "kept.env"]);
    repo.write(".gitignore", "*.env\n");
    repo.write("kept.env", "NEW-SECRET\n");
    repo.write("local.env", "LOCAL-SECRET\n");
    fs::remove_dir_all(repo.path.join("folder")).unwrap();
    link(&outside.path, &repo.path.join("folder"));
    link(&outside.path, &repo.path.join("linked"));

    let replies = call(
        &repo.path,
        &[
            ("git_file_diff", "{\"path\":\"local.env\"}"),
            ("git_file_diff", "{\"path\":\"kept.env\"}"),
            (
                "git_file_diff",
                "{\"path\":\"kept.env\",\"compare\":\"unstaged\"}",
            ),
            ("git_file_diff", "{\"path\":\"folder/file.txt\"}"),
            ("git_file_diff", "{\"path\":\"linked/file.txt\"}"),
            ("git_file_diff", "{\"path\":\"../x\"}"),
            ("git_file_diff", "{\"path\":\".git/config\"}"),
        ],
    );
    for reply in &replies {
        lacks(reply, "SECRET");
    }
    has(&replies[0], "not found");
    // Removed from the index: HEAD's file shows as deleted, as in git.
    has(&replies[1], "\"new\":null");
    has(&replies[1], "\"text\":\"old\"");
    has(&replies[2], "no such tracked or untracked file");
    has(&replies[3], "\"new\":null");
    has(&replies[3], "\"text\":\"inside\"");
    has(&replies[4], "not found");
    has(&replies[5], "not a path inside the work tree");
    has(&replies[6], "not a path inside the work tree");
}

/// A link to a folder; on Windows a junction, which needs no privilege.
fn link(target: &Path, at: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, at).unwrap();
    #[cfg(windows)]
    assert!(
        Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(at)
            .arg(target)
            .stdout(Stdio::null())
            .status()
            .unwrap()
            .success()
    );
}
