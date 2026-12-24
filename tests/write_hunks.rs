//! Commits of some hunks, against `git apply --cached` of the same hunks.

#![cfg(feature = "write")]

mod support;

use std::fmt::Write;

use support::write::{Twins, dated, fsck, request, writer};
use weavatrix_git::{
    DiffBody, FileDiff, LineDiffOptions, LineEnd, LineKind,
    write::{HunkPick, Pick, Reason, What, WriteError},
};

const TIME: i64 = 1_700_000_000;

struct Random(u64);

impl Random {
    fn below(&mut self, bound: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 % bound as u64).unwrap()
    }
}

/// The chosen hunks as a patch that git can read.
fn patch(diff: &FileDiff, chosen: &[usize]) -> Vec<u8> {
    let DiffBody::Lines { hunks, .. } = &diff.body else {
        panic!("{:?}", diff.body);
    };
    let name = String::from_utf8_lossy(&diff.path).into_owned();
    let mut out = format!("--- a/{name}\n+++ b/{name}\n").into_bytes();
    let mut shift = 0_i64;
    for i in chosen {
        let hunk = &hunks[*i];
        let mut head = String::new();
        let start = i64::from(hunk.old_start) + shift;
        // An empty side is counted from the line before it.
        let start = start + i64::from(hunk.old_lines == 0) - i64::from(hunk.new_lines == 0);
        let (old, new) = (hunk.old_lines, hunk.new_lines);
        writeln!(head, "@@ -{},{old} +{start},{new} @@", hunk.old_start).unwrap();
        out.extend(head.bytes());
        shift += i64::from(new) - i64::from(old);
        for line in &hunk.lines {
            out.push(match line.kind {
                LineKind::Context => b' ',
                LineKind::Added => b'+',
                LineKind::Removed => b'-',
            });
            out.extend(&line.text);
            out.extend(match line.end {
                LineEnd::Lf => &b"\n"[..],
                LineEnd::CrLf => b"\r\n",
                LineEnd::Missing => b"\n\\ No newline at end of file\n",
            });
        }
    }
    out
}

fn text(lines: &[String], last: bool, crlf: bool) -> String {
    let end = if crlf { "\r\n" } else { "\n" };
    let mut out = lines.join(end);
    if last && !lines.is_empty() {
        out.push_str(end);
    }
    out
}

fn edit(random: &mut Random, lines: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for line in lines {
        match random.below(14) {
            0 => {}
            1 => out.push(format!("changed {}", random.below(5))),
            2 => out.extend([line.clone(), "}".to_owned()]),
            _ => out.push(line.clone()),
        }
    }
    out
}

#[test]
fn random_hunks_equal_git_apply() {
    let seeds = std::env::var("WEAVATRIX_SEEDS").ok();
    let seeds = seeds.and_then(|text| text.parse().ok()).unwrap_or(12);
    let mut partial = 0;
    for seed in 0..seeds {
        let mut random = Random(0x9E37_79B9_7F4A_7C15 ^ (seed * 2_654_435_761 + 1));
        let crlf = seed % 4 == 3;
        let twins = Twins::new("false");
        let lines: Vec<String> = (0..random.below(60) + 2)
            .map(|i| {
                if i % 5 == 0 {
                    "}".to_owned()
                } else {
                    format!("line {}", i % 17)
                }
            })
            .collect();
        twins.write("dir/f", text(&lines, random.below(3) > 0, crlf));
        twins.both(|repo| {
            repo.git(&["add", "-A"]);
            assert!(dated(&repo.path, &["commit", "-qm", "first"], TIME));
        });
        let new = edit(&mut random, &lines);
        twins.write("dir/f", text(&new, random.below(3) > 0, crlf));
        let options = LineDiffOptions {
            context: u32::try_from(random.below(4)).unwrap(),
            ..LineDiffOptions::default()
        };
        let diff = twins.ours.open().diff_work(b"dir/f", &options).unwrap();
        let DiffBody::Lines { hunks, .. } = &diff.body else {
            continue;
        };
        let chosen: Vec<usize> = (0..hunks.len()).filter(|_| random.below(2) > 0).collect();
        let Some(pick) = HunkPick::new(&diff, &chosen) else {
            assert!(chosen.is_empty());
            continue;
        };
        partial += usize::from(chosen.len() < hunks.len());
        let what = What::Only(vec![Pick::Hunks(pick)]);
        let done = writer(&twins.ours)
            .commit(&request("hunks", TIME, what))
            .unwrap();
        let patch = patch(&diff, &chosen);
        let args = [
            "apply",
            "--cached",
            "--unidiff-zero",
            "--whitespace=nowarn",
            "-",
        ];
        twins.gits.git_with_input(&args, &patch);
        assert!(dated(&twins.gits.path, &["commit", "-qm", "hunks"], TIME));
        let context = format!("seed {seed}: {}", String::from_utf8_lossy(&patch));
        assert_eq!(
            done.id.to_hex(),
            twins.gits.text(&["rev-parse", "HEAD"]),
            "{context}"
        );
        twins.assert_same(&context);
        fsck(&twins.ours.path);
    }
    assert!(partial > 0, "no seed left a hunk out");
}

#[test]
fn a_pick_is_for_one_state_of_the_file() {
    let twins = Twins::new("true");
    let repo = &twins.ours;
    let old: String = (0..40).fold(String::new(), |all, i| all + &format!("{i}\r\n"));
    repo.write("f", &old);
    repo.commit_all();
    let new = old.replace("\r\n5\r\n", "\r\nfive\r\n");
    let new = new.replace("\r\n30\r\n", "\r\nthirty\r\n");
    repo.write("f", &new);
    let diff = repo
        .open()
        .diff_work(b"f", &LineDiffOptions::default())
        .unwrap();
    assert!(HunkPick::new(&diff, &[]).is_none());
    assert!(HunkPick::new(&diff, &[2]).is_none());
    let first = HunkPick::new(&diff, &[0]).unwrap();
    let what = What::Only(vec![Pick::Hunks(first)]);

    // Changed after the diff was shown: not what the user picked.
    repo.write("f", format!("{new}more\r\n"));
    let result = writer(repo).commit(&request("x", TIME, what.clone()));
    assert!(matches!(result, Err(WriteError::Stale(path)) if path == b"f"));

    repo.write("f", &new);
    writer(repo)
        .commit(&request("x", TIME, what.clone()))
        .unwrap();
    let kept = repo.text(&["show", "HEAD:f"]);
    assert!(kept.contains("\nfive\n") && kept.contains("\n30\n"));
    assert!(!kept.contains('\r'));
    // The other hunk is still there to commit, and the file was not touched.
    assert_eq!(repo.text(&["diff", "--numstat"]), "1\t1\tf");
    assert_eq!(std::fs::read(repo.path.join("f")).unwrap(), new.as_bytes());

    // HEAD moved on: the same pick is stale now.
    let again = writer(repo).commit(&request("x", TIME, what));
    assert!(matches!(again, Err(WriteError::Stale(_))), "{again:?}");

    // A new file has no hunks to choose from.
    repo.write("new", "x\n");
    let diff = repo
        .open()
        .diff_work(b"new", &LineDiffOptions::default())
        .unwrap();
    assert!(HunkPick::new(&diff, &[0]).is_none());

    repo.git(&["add", "f"]);
    let diff = repo
        .open()
        .diff_work(b"f", &LineDiffOptions::default())
        .unwrap();
    let pick = Pick::Hunks(HunkPick::new(&diff, &[0]).unwrap());
    let result = writer(repo).commit(&request("x", TIME, What::Only(vec![pick])));
    let Err(WriteError::Refused(reasons)) = result else {
        panic!("{result:?}");
    };
    assert_eq!(reasons, [Reason::PartlyStaged(b"f".to_vec())]);
}
