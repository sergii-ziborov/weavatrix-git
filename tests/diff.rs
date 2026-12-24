//! File and line diffs against git.

mod support;

use std::fmt::Write as _;

use support::Fixture;
use weavatrix_git::{DiffBody, FileDiff, LineDiffOptions, LineEnd, LineKind};

fn patch(diff: &FileDiff) -> String {
    let DiffBody::Lines { hunks, .. } = &diff.body else {
        panic!("no lines: {:?}", diff.body);
    };
    let name = String::from_utf8_lossy(&diff.path);
    let mut out = format!("--- a/{name}\n+++ b/{name}\n");
    let range = |start: u32, count: u32| {
        if count == 1 {
            start.to_string()
        } else {
            format!("{start},{count}")
        }
    };
    for hunk in hunks {
        writeln!(
            out,
            "@@ -{} +{} @@",
            range(hunk.old_start, hunk.old_lines),
            range(hunk.new_start, hunk.new_lines)
        )
        .unwrap();
        for line in &hunk.lines {
            let mark = match line.kind {
                LineKind::Context => ' ',
                LineKind::Added => '+',
                LineKind::Removed => '-',
            };
            out.push(mark);
            out.push_str(&String::from_utf8_lossy(&line.text));
            match line.end {
                LineEnd::Lf => out.push('\n'),
                LineEnd::CrLf => out.push_str("\r\n"),
                LineEnd::Missing => out.push_str("\n\\ No newline at end of file\n"),
            }
        }
    }
    out
}

/// git's hunks, without the file headers and the function names after `@@`.
fn git_hunks(repo: &Fixture, args: &[&str]) -> String {
    let text = String::from_utf8_lossy(&repo.git(args)).into_owned();
    let Some(start) = text.find("\n@@ ") else {
        return String::new();
    };
    text[start + 1..]
        .split_inclusive('\n')
        .map(|line| match line.strip_prefix("@@ ") {
            Some(rest) => format!("@@ {} @@\n", rest.split(" @@").next().unwrap()),
            None => line.to_owned(),
        })
        .collect()
}

fn ours(diff: &FileDiff) -> String {
    let text = patch(diff);
    text.find("\n@@ ")
        .map_or_else(String::new, |at| text[at + 1..].to_owned())
}

#[test]
fn hunks_are_placed_like_git_places_them() {
    let repo = Fixture::new("false");
    let body = |name: &str| format!("fn {name}() {{\n    let x = 1;\n    use_it(x);\n}}\n\n");
    let old = format!("{}{}", body("first"), body("third"));
    repo.write("code.rs", &old);
    repo.write("tail", "a\nb\nc");
    repo.write("list", "- a\n- b\n\n- c\n");
    repo.commit_all();
    repo.write(
        "code.rs",
        format!("{}{}{}", body("first"), body("second"), body("third")),
    );
    repo.write("tail", "a\nb\nc\nd");
    repo.write("list", "- a\n- b\n\n- b2\n\n- c\n");
    let opened = repo.open();
    let options = LineDiffOptions::default();
    for name in ["code.rs", "tail", "list"] {
        let diff = opened.diff_work(name.as_bytes(), &options).unwrap();
        assert_eq!(
            ours(&diff),
            git_hunks(&repo, &["diff", "--", name]),
            "{name}"
        );
    }
}

#[test]
fn random_edits_count_like_git_and_apply() {
    let repo = Fixture::new("false");
    let mut seed = 99_u64;
    let mut next = move |bound: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % bound
    };
    let words = [
        "a\n", "  b\n", "\n", "c c\n", "}\n", "{\n", "    d\n", "e\r\n",
    ];
    let mut text = |count: u64| -> Vec<u8> {
        (0..count)
            .flat_map(|_| words[usize::try_from(next(8)).unwrap()].bytes())
            .collect()
    };
    let names: Vec<_> = (0..60).map(|i| format!("f{i}")).collect();
    let mut pairs = Vec::new();
    for (i, name) in names.iter().enumerate() {
        let old = text(20 + i as u64);
        let mut new = old.clone();
        let cut = new.len() / 3;
        new.splice(cut..cut + new.len() / 4, text(1 + i as u64 % 11));
        if i % 5 == 0 {
            new.pop();
        }
        repo.write(name, &old);
        pairs.push(new);
    }
    repo.commit_all();
    for (name, new) in names.iter().zip(&pairs) {
        repo.write(name, new);
    }
    let opened = repo.open();
    let options = LineDiffOptions::default();
    let mut whole = String::new();
    let mut same_borders = 0;
    for name in &names {
        let diff = opened.diff_unstaged(name.as_bytes(), &options).unwrap();
        let numstat = repo.text(&["diff", "--minimal", "--numstat", "--", name]);
        let mut fields = numstat.split_whitespace();
        let added: u32 = fields.next().map_or(0, |v| v.parse().unwrap());
        let removed: u32 = fields.next().map_or(0, |v| v.parse().unwrap());
        assert_eq!((diff.added, diff.removed), (added, removed), "{name}");
        if diff.body != DiffBody::Same {
            same_borders +=
                usize::from(ours(&diff) == git_hunks(&repo, &["diff", "--minimal", "--", name]));
            whole.push_str(&patch(&diff));
        }
    }
    repo.git_with_input(
        &["apply", "--cached", "--whitespace=nowarn"],
        whole.as_bytes(),
    );
    assert_eq!(repo.text(&["diff", "--name-only"]), "", "applied index");
    println!(
        "same hunk borders as git: {same_borders} of {}",
        names.len()
    );
    assert!(same_borders > names.len() / 2);
}

#[test]
fn three_views_of_one_path() {
    let repo = Fixture::new("true");
    repo.write("f", "1\n2\n3\n");
    repo.write("gone", "g\n");
    repo.write("zero.bin", b"a\0b");
    repo.write(".gitattributes", "*.dat binary\n*.f filter=x\n");
    repo.write("a.dat", "text\n");
    repo.write("a.f", "text\n");
    repo.git(&["config", "filter.x.clean", "cat"]);
    repo.commit_all();
    repo.write("f", "1\n2 staged\n3\n");
    repo.git(&["add", "f"]);
    repo.write("f", "1\r\n2 staged\r\n3\r\n4\r\n");
    repo.remove("gone");
    repo.write("new/file", "n\r\n");
    repo.write("zero.bin", b"a\0c");
    repo.write("a.dat", "other\n");
    repo.write("a.f", "other\n");
    let opened = repo.open();
    let options = LineDiffOptions::default();
    let counts = |diff: FileDiff| (diff.added, diff.removed);
    assert_eq!(counts(opened.diff_staged(b"f", &options).unwrap()), (1, 1));
    assert_eq!(
        counts(opened.diff_unstaged(b"f", &options).unwrap()),
        (1, 0)
    );
    let work = opened.diff_work(b"f", &options).unwrap();
    assert_eq!(
        work.new.unwrap().id.to_hex(),
        repo.text(&["hash-object", "--path=f", "f"])
    );
    assert_eq!(counts(work), (2, 1));
    let gone = opened.diff_work(b"gone", &options).unwrap();
    assert!(gone.new.is_none() && gone.removed == 1);
    let new = opened.diff_work(b"new/file", &options).unwrap();
    assert!(new.old.is_none() && new.added == 1);
    let body = |name: &[u8]| opened.diff_work(name, &options).unwrap().body;
    assert_eq!(body(b"zero.bin"), DiffBody::Binary);
    assert_eq!(body(b"a.dat"), DiffBody::Binary);
    assert!(matches!(body(b"a.f"), DiffBody::Undecided(_)));
    let small = LineDiffOptions {
        max_bytes: 2,
        ..options
    };
    assert_eq!(
        opened.diff_work(b"f", &small).unwrap().body,
        DiffBody::TooLarge
    );
    assert!(opened.diff_work(b"absent", &options).is_err());
    assert!(opened.diff_work(b"../f", &options).is_err());
    let ids = (
        opened.resolve("HEAD").unwrap(),
        opened.diff_staged(b"f", &options).unwrap(),
    );
    let (old, new) = (ids.1.old.unwrap().id, ids.1.new.unwrap().id);
    let blobs = opened.diff_blobs(Some(old), Some(new), &options).unwrap();
    assert_eq!((blobs.added, blobs.removed), (1, 1));
}
