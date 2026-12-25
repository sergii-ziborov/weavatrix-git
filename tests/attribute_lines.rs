//! Which lines of `.gitattributes` count, with `git check-attr` as the oracle.

mod support;

use std::{collections::HashMap, fmt::Write};

use support::Fixture;
use weavatrix_git::{State, Untracked};

/// One file and one `.gitattributes` in a folder of its own for each.
fn lines() -> Vec<Vec<u8>> {
    let mut all: Vec<Vec<u8>> = [
        &b"*.txt text # keep LF"[..],
        b"*.txt -text # as it is",
        b"*.txt text // note",
        b"*.txt text;",
        b"*.txt text,eol=lf",
        b"*.txt builtin_x text",
        b"*.txt text -builtin_x",
        b"*.txt =x text",
        b"*.txt --text",
        b"*.txt text -",
        b"*.txt !!text text",
        b"*.txt text t\xc3\xa9xt",
        b"*.txt text\x0c",
        b"*.txt -text=x",
        b"*.txt !text=x text",
        b"*.txt text a.b-c_9=/,;#",
        b"\t *.txt\ttext\r",
        b"*.txt text\0 #",
        b"# *.txt text",
        b"\xef\xbb\xbf*.txt text",
        b"\"n\\056txt\" text",
        b"\"\\156.t\\170t\" -text",
        b"\"n\\56txt\" text",
        b"\"n\\456txt\" text",
        b"\"n\\.txt\" text",
        b"\"n\\\\.txt\" text",
        b"\"n.txt text",
        b"\"n.txt\"text",
        b"\"*.txt\" -text",
        b"[attr] text",
        b"[attr]own text\n*.txt own",
        b"*.txt text\n*.txt -text # no",
        b"*.txt -text\n*.txt text # no",
    ]
    .map(<[u8]>::to_vec)
    .to_vec();
    for length in [2047, 2048, 5000] {
        let mut long = b"*.txt text".to_vec();
        long.resize(length, b' ');
        all.push(long);
        let mut named = b"*.txt text ".to_vec();
        named.resize(length, b'a');
        all.push(named);
    }
    all
}

/// Macros count only at the top.
const TOP: &str = "[attr]good text\nm1/*.txt good\n\
    [attr]noted text # note\nm2/*.txt noted\n\
    [attr]builtin_own text\nm3/*.txt builtin_own\n\
    [attr]odd$ text\nm4/*.txt text\n\
    [attr]-no text\nm5/*.txt no\n\
    [attr]minus -text\nm6/*.txt minus\n\
    \"[attr]quoted\" text\nm7/*.txt quoted\n";

#[test]
fn lines_count_where_they_count_for_git() {
    let repo = Fixture::new("false");
    let id = repo.git_with_input(&["hash-object", "-w", "--stdin"], b"a\nb\n");
    let id = String::from_utf8(id).unwrap();
    let mut names = Vec::new();
    repo.write(".gitattributes", TOP);
    for i in 1..=7 {
        names.push((format!("m{i}/n.txt"), format!("macro {i}")));
    }
    for (i, line) in lines().iter().enumerate() {
        repo.write(&format!("d{i}/.gitattributes"), line);
        let line = &line[..line.len().min(60)];
        let line = String::from_utf8_lossy(line).into_owned();
        names.push((format!("d{i}/n.txt"), line));
    }
    let mut index = String::new();
    for (name, _) in &names {
        repo.write(name, "a\r\nb\r\n");
        writeln!(index, "100644 {}\t{name}", id.trim()).unwrap();
    }
    // Entries without a size: the content decides, and so do the attributes.
    repo.git_with_input(&["update-index", "--index-info"], index.as_bytes());

    let mut args = vec!["check-attr", "-z", "text", "--"];
    args.extend(names.iter().map(|(name, _)| name.as_str()));
    let said = String::from_utf8(repo.git(&args)).unwrap();
    let said: Vec<&str> = said.split('\0').collect();
    let said: HashMap<&str, &str> = said.chunks_exact(3).map(|row| (row[0], row[2])).collect();
    assert_eq!(said.len(), names.len());

    for autocrlf in ["false", "true"] {
        repo.git(&["config", "core.autocrlf", autocrlf]);
        let status = repo.status(Untracked::No, false);
        for (name, line) in &names {
            let row = status
                .entries
                .iter()
                .find(|row| row.path == name.as_bytes());
            let same = row.unwrap().worktree == State::Unmodified;
            let expected = match said[name.as_str()] {
                "unset" => false,
                "unspecified" => autocrlf == "true",
                _ => true,
            };
            assert_eq!(same, expected, "{name} {line:?} autocrlf={autocrlf}");
        }
        repo.assert_parity(autocrlf);
    }
}
