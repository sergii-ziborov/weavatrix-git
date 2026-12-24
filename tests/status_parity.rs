//! `work_status` against `git status` on repositories made here.

mod support;

use std::fmt::Write as _;

use support::Fixture;
use weavatrix_git::{Conflict, State, Untracked};

const LF: &str = "one\ntwo\nthree\n";
const CRLF: &str = "one\r\ntwo\r\nthree\r\n";

#[test]
fn line_ends_follow_config_and_attributes() {
    for autocrlf in ["true", "false", "input"] {
        let repo = Fixture::new(autocrlf);
        repo.write(
            ".gitattributes",
            "*.lf eol=lf\n*.crlf text eol=crlf\n*.raw -text\n*.auto text=auto\n\
             *.bin binary\n[attr]mine -text\n*.macro mine\nsub/** text\n",
        );
        let kinds = ["txt", "lf", "crlf", "raw", "auto", "bin", "macro"];
        for kind in kinds {
            repo.write(&format!("same.{kind}"), LF);
            repo.write(&format!("turned.{kind}"), LF);
            repo.write(&format!("stored.{kind}"), CRLF);
        }
        repo.write("sub/nested.raw", LF);
        repo.write("zero.txt", b"a\0\nb\n");
        repo.write("lone.txt", "a\rb\n");
        repo.commit_all();
        repo.assert_parity(&format!("clean {autocrlf}"));
        for kind in kinds {
            repo.write(&format!("turned.{kind}"), CRLF);
            repo.write(&format!("same.{kind}"), LF);
        }
        repo.write("sub/nested.raw", CRLF);
        repo.write("zero.txt", b"a\0\r\nb\r\n");
        repo.write("lone.txt", "a\rb\r\n");
        repo.assert_parity(&format!("turned {autocrlf}"));
    }
}

#[test]
fn ignore_rules_and_untracked_folders_match() {
    let repo = Fixture::new("false");
    repo.write(
        ".gitignore",
        "*.log\n!keep.log\nbuild/\n/top\ntmp?\n[ab].c\ndeep/**/x\nout/*\n!out/keep\n\\#hash\nspace\\ \n",
    );
    repo.write("src/.gitignore", "!debug.log\n/local\n*.o\n");
    repo.write("src/main.rs", "fn main() {}\n");
    repo.write("tracked/ignored.log", "kept\n");
    repo.git(&["add", "-f", "tracked/ignored.log"]);
    repo.write(".git/info/exclude", "excluded.me\n");
    repo.commit_all();
    for name in [
        "a.log",
        "keep.log",
        "build/out.o",
        "top",
        "src/top",
        "tmp1",
        "tmp12",
        "a.c",
        "d.c",
        "deep/x",
        "deep/1/2/x",
        "out/junk",
        "out/keep",
        "#hash",
        "space ",
        "src/debug.log",
        "src/local",
        "src/sub/local",
        "src/x.o",
        "excluded.me",
        "tracked/new.log",
        "tracked/new.txt",
        "tracked/more/file",
        "only/ignored/a.log",
        "mixed/a.log",
        "mixed/sub/b.txt",
        "mixed/sub/c.log",
        "mixed/only/d.log",
    ] {
        repo.write(name, "x\n");
    }
    std::fs::create_dir_all(repo.path.join("empty/inner")).unwrap();
    repo.assert_parity("rules");
}

#[test]
fn staged_work_and_index_flags_match() {
    let repo = Fixture::new("false");
    for name in [
        "edit",
        "stage",
        "both",
        "gone",
        "removed",
        "renamed_from",
        "keep",
        "assume",
        "skip",
        "ita_gone",
        "to_folder",
        "folder/inside",
        "Case.txt",
        "cached",
    ] {
        repo.write(name, format!("{name}\n"));
    }
    repo.commit_all();
    repo.write("edit", "edit changed\n");
    repo.write("stage", "staged\n");
    repo.git(&["add", "stage"]);
    repo.write("both", "one\n");
    repo.git(&["add", "both"]);
    repo.write("both", "two\n");
    repo.remove("gone");
    repo.git(&["rm", "-q", "removed"]);
    repo.git(&["mv", "renamed_from", "renamed_to"]);
    repo.write("added", "new\n");
    repo.git(&["add", "added"]);
    repo.git(&["update-index", "--assume-unchanged", "assume"]);
    repo.git(&["update-index", "--skip-worktree", "skip"]);
    repo.write("assume", "changed\n");
    repo.write("skip", "changed\n");
    repo.write("intent", "i\n");
    repo.git(&["add", "-N", "intent"]);
    repo.git(&["rm", "-q", "--cached", "cached"]);
    repo.git(&["add", "-N", "cached"]);
    repo.remove("to_folder");
    repo.write("to_folder/new", "x\n");
    std::fs::remove_dir_all(repo.path.join("folder")).unwrap();
    repo.write("folder", "now a file\n");
    std::fs::rename(repo.path.join("Case.txt"), repo.path.join("case.txt")).unwrap();
    repo.assert_parity("mixed");
    let status = repo.status(Untracked::Normal, false);
    let renames = status.exact_renames();
    assert_eq!(renames.len(), 1);
    assert_eq!(status.entries[renames[0].0].path, b"renamed_from");
    assert_eq!(status.entries[renames[0].1].path, b"renamed_to");
}

#[test]
fn unborn_branch_lists_everything_as_added() {
    let repo = Fixture::new("false");
    repo.assert_parity("nothing at all");
    repo.write("a", "a\n");
    repo.git(&["add", "a"]);
    repo.write("b", "b\n");
    repo.assert_parity("unborn");
}

#[test]
fn every_conflict_kind_is_one_row() {
    let repo = Fixture::new("false");
    repo.write("base", "base\n");
    repo.commit_all();
    let blob = |text: &str| {
        let output = repo.git_with_input(&["hash-object", "-w", "--stdin"], text.as_bytes());
        String::from_utf8(output).unwrap().trim().to_owned()
    };
    let ids = [blob("o\n"), blob("a\n"), blob("b\n")];
    let mut input = String::new();
    for mask in 1..8_u8 {
        for stage in 1..4_u8 {
            if mask & (1 << (stage - 1)) != 0 {
                let id = &ids[usize::from(stage - 1)];
                writeln!(input, "100644 {id} {stage}\tconflict{mask}").unwrap();
                repo.write(&format!("conflict{mask}"), "work\n");
            }
        }
    }
    repo.git_with_input(&["update-index", "--index-info"], input.as_bytes());
    repo.assert_parity("conflicts");
    let status = repo.status(Untracked::No, false);
    assert_eq!(status.entries.len(), 7);
    assert_eq!(
        status.entries[0].index,
        State::Unmerged(Conflict::BothDeleted)
    );
}

#[test]
fn long_and_non_ascii_names_match() {
    let repo = Fixture::new("true");
    repo.git(&["config", "core.longpaths", "true"]);
    let long = format!("{0}/{0}/{0}/{0}/{0}.txt", "long-name-segment-".repeat(4));
    let names = [
        long.as_str(),
        "café.txt",
        "zürich/naïve.rs",
        "Файл.md",
        "日本語/テスト",
        "with space/a b",
        "quote'[x].txt",
    ];
    for name in names {
        repo.write(name, LF);
    }
    repo.commit_all();
    repo.assert_parity("clean names");
    for name in names {
        repo.write(name, "changed\n");
        repo.write(&format!("{name}.new"), "new\n");
    }
    repo.assert_parity("changed names");
}

#[test]
fn same_size_edits_at_once_are_seen() {
    let repo = Fixture::new("false");
    for round in 0..25 {
        repo.write("racy", format!("value {:04}\n", round * 2));
        repo.git(&["add", "racy"]);
        repo.write("racy", format!("value {:04}\n", round * 2 + 1));
        let status = repo.status(Untracked::No, false);
        assert_eq!(status.entries[0].worktree, State::Modified, "round {round}");
    }
    repo.assert_parity("racy");
}

#[test]
fn nested_repositories_junctions_and_submodules() {
    let repo = Fixture::new("false");
    repo.write("a", "a\n");
    repo.write("dir/b", "b\n");
    repo.commit_all();
    let other = Fixture::new("false");
    other.write("inner", "i\n");
    other.commit_all();
    let source = other.path.to_str().unwrap();
    repo.git(&["clone", "-q", source, "nested"]);
    repo.git(&["clone", "-q", source, "dir/nested"]);
    repo.write("untracked/more/file", "x\n");
    repo.git(&["clone", "-q", source, "untracked/repo"]);
    #[cfg(windows)]
    {
        let outside = Fixture::new("false");
        outside.write("far", "f\n");
        let status = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J", "junction"])
            .arg(&outside.path)
            .current_dir(&repo.path)
            .output()
            .unwrap();
        assert!(status.status.success());
        // git lists the outside repository's `.git` as a repository.
        std::fs::remove_dir_all(outside.path.join(".git")).unwrap();
        repo.assert_parity("junction");
        std::fs::remove_dir(repo.path.join("junction")).unwrap();
    }
    repo.assert_parity("nested");
    repo.git(&[
        "-c",
        "protocol.file.allow=always",
        "submodule",
        "add",
        "-q",
        source,
        "module",
    ]);
    repo.git(&["commit", "-q", "-m", "module"]);
    let status = repo.status(Untracked::No, false);
    assert_eq!(status.porcelain_v1_z(), None);
    assert_eq!(status.undecided().count(), 1);
    assert!(repo.open().status().is_err());
    repo.git(&["submodule", "deinit", "-q", "-f", "module"]);
    repo.assert_parity("submodule not checked out");
    std::fs::remove_dir(repo.path.join("module")).unwrap();
    repo.assert_parity("submodule folder gone");
}
