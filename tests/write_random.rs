//! The same random work done by `Writer` and by git, on two copies of one
//! repository. After each step both must be in the same state.
//! `WEAVATRIX_SEEDS` and `WEAVATRIX_STEPS` make it longer.

#![cfg(feature = "write")]

mod support;

use std::{collections::BTreeMap, fs, path::Path};

use support::{
    Fixture,
    write::{Twins, dated, fsck, log_of, paths, request, writer},
};
use weavatrix_git::write::{Reason, What, WriteError};

const NAMES: [&str; 14] = [
    "a",
    "b.txt",
    "c.log",
    "dir/e",
    "dir/f.txt",
    "dir/sub/g",
    "dir/sub/h.txt",
    "i/j",
    "i",
    "K.txt",
    "é.txt",
    "x/y/z",
    "a-b",
    "a.c",
];
const CONTENTS: [&[u8]; 9] = [
    b"one\ntwo\n",
    b"one\r\ntwo\r\n",
    b"one\ntwo!\n",
    b"one\r\ntwo!\r\n",
    b"",
    b"bin\0\r\n",
    b"lone\rcr\r\n",
    b"mixed\r\nends\n",
    b"seventeen bytes!\n",
];

struct Random(u64);

impl Random {
    fn below(&mut self, bound: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 % bound as u64).unwrap()
    }

    fn name(&mut self) -> &'static str {
        NAMES[self.below(NAMES.len())]
    }

    /// Mostly a name that is on disk.
    fn likely(&mut self, repo: &Fixture) -> &'static str {
        let mut name = self.name();
        for _ in 0..3 {
            if !repo.path.join(name).is_file() {
                name = self.name();
            }
        }
        name
    }
}

fn put(repo: &Fixture, name: &str, content: &[u8]) {
    let path = repo.path.join(name);
    for parent in Path::new(name).ancestors().skip(1) {
        let parent = repo.path.join(parent);
        if parent.is_file() {
            fs::remove_file(parent).unwrap();
        }
    }
    if path.is_dir() {
        fs::remove_dir_all(&path).unwrap();
    }
    repo.write(name, content);
}

/// Work files, changed the same way in both copies.
fn edit(twins: &Twins, random: &mut Random) {
    let name = random.name();
    let content = CONTENTS[random.below(CONTENTS.len())];
    match random.below(10) {
        0..=6 => twins.both(|repo| put(repo, name, content)),
        7 | 8 => twins.both(|repo| {
            let path = repo.path.join(name);
            if path.is_file() {
                fs::remove_file(path).unwrap();
            }
        }),
        _ => {
            let rules = ["*.txt -text\n", "* text=auto\n", "", "dir/** text\n"];
            let rules = rules[random.below(rules.len())];
            twins.write(".gitattributes", rules);
            // git trusts the old stat data of a file whose rules changed, or
            // not, depending on when it was staged. New times end the doubt.
            twins.both(|repo| {
                for name in NAMES {
                    if let Ok(data) = fs::read(repo.path.join(name)) {
                        repo.write(name, data);
                    }
                }
            });
        }
    }
}

/// A file, or a folder with one somewhere below.
fn holds_a_file(path: &Path) -> bool {
    path.is_file()
        || fs::read_dir(path).is_ok_and(|entries| {
            let mut entries = entries.flatten();
            entries.any(|entry| holds_a_file(&entry.path()))
        })
}

struct Run<'a> {
    twins: &'a Twins,
    refused: BTreeMap<String, usize>,
    done: usize,
    clock: i64,
}

impl Run<'_> {
    /// After our answer let git do the same; where we refuse, it does both.
    fn follow<T>(&mut self, ours: Result<T, WriteError>, git: &dyn Fn(&Path) -> bool, what: &str) {
        let state = |repo: &Fixture| (repo.git(&["ls-files", "-s"]), log_of(repo, "HEAD"));
        let before = state(&self.twins.gits);
        let gits = git(&self.twins.gits.path);
        match ours {
            Ok(_) => {
                assert!(gits, "git refused what we did: {what}");
                self.done += 1;
            }
            Err(WriteError::Refused(reasons)) => {
                for reason in &reasons {
                    let name = format!("{reason:?}");
                    let name = name.split('(').next().unwrap().to_owned();
                    *self.refused.entry(name).or_default() += 1;
                }
                if reasons.contains(&Reason::NothingToCommit) {
                    assert!(!gits, "git did what we refused: {what}: {reasons:?}");
                } else if reasons
                    .iter()
                    .any(|reason| matches!(reason, Reason::NotFound(_)))
                {
                    let after = state(&self.twins.gits);
                    assert!(before == after, "git found it: {what}: {reasons:?}");
                    git(&self.twins.ours.path);
                } else {
                    assert_eq!(git(&self.twins.ours.path), gits, "{what}: {reasons:?}");
                }
            }
            Err(other) => panic!("{what}: {other:?}"),
        }
    }

    fn step(&mut self, random: &mut Random) -> String {
        let name = random.likely(&self.twins.ours);
        let folder = ["dir/", "dir/sub/", "i/"][random.below(3)];
        let writer = writer(&self.twins.ours);
        self.clock += 60;
        let clock = self.clock;
        let message = ["Step\n\n\nbody  \n", " Fix  it ", "one\ntwo", "é: ü"][random.below(4)];
        match random.below(12) {
            0..=3 => {
                let what = format!("stage {name}");
                let ours = writer.stage(&[name.as_bytes()]);
                self.follow(
                    ours,
                    &|path| dated(path, &["add", "-A", "--", name], clock),
                    &what,
                );
                what
            }
            4 => {
                let what = format!("stage {folder}");
                let ours = writer.stage(&[folder.as_bytes()]);
                self.follow(
                    ours,
                    &|path| dated(path, &["add", "-A", "--", folder], clock),
                    &what,
                );
                what
            }
            5 | 6 => {
                let name = [name, folder][random.below(2)];
                let what = format!("unstage {name}");
                let ours = writer.unstage(&[name.as_bytes()]);
                let known = |path: &Path| {
                    let bare = name.trim_end_matches('/');
                    let list = support::git_in(path, &["ls-files", "--", bare]);
                    let head = std::process::Command::new("git")
                        .args(["ls-tree", "-r", "--name-only", "HEAD", "--", bare])
                        .current_dir(path)
                        .output()
                        .unwrap();
                    !list.is_empty() || !head.stdout.is_empty()
                };
                self.follow(
                    ours,
                    &|path| known(path) && dated(path, &["reset", "-q", "--", name], clock),
                    &what,
                );
                what
            }
            7 | 8 => {
                let what = "commit staged".to_owned();
                let ours = writer.commit(&request(message, clock, What::Staged));
                let args = ["commit", "-q", "-m", message];
                self.follow(ours, &|path| dated(path, &args, clock), &what);
                what
            }
            _ => {
                let second = random.likely(&self.twins.ours);
                let what = format!("commit {name} {second}");
                let ours = writer.commit(&request(message, clock, paths(&[name, second])));
                let git = |path: &Path| {
                    // New files first become known, as our commit does it.
                    let known = [name, second].iter().all(|name| {
                        holds_a_file(&path.join(name))
                            || dated(path, &["ls-files", "--error-unmatch", "--", name], clock)
                            || dated(path, &["cat-file", "-e", &format!("HEAD:{name}")], clock)
                    });
                    if !known {
                        return false;
                    }
                    for name in [name, second] {
                        dated(path, &["add", "-N", "--", name], clock);
                    }
                    let args = ["commit", "-q", "-m", message, "--", name, second];
                    dated(path, &args, clock)
                };
                self.follow(ours, &git, &what);
                what
            }
        }
    }
}

fn number(name: &str, otherwise: u64) -> u64 {
    let value = std::env::var(name).ok();
    value
        .and_then(|value| value.parse().ok())
        .unwrap_or(otherwise)
}

#[test]
fn random_work_ends_in_the_same_state_as_with_git() {
    let steps = number("WEAVATRIX_STEPS", 30);
    let from = number("WEAVATRIX_FROM", 0);
    let mut total = (0, BTreeMap::<String, usize>::new());
    for seed in from..from + number("WEAVATRIX_SEEDS", 3) {
        let autocrlf = ["true", "false", "input"][usize::try_from(seed % 3).unwrap()];
        let twins = Twins::new(autocrlf);
        if seed % 4 > 1 {
            let version = if seed % 4 == 2 { "4" } else { "3" };
            twins.both(|repo| {
                repo.git(&["config", "index.version", version]);
            });
        }
        let mut random = Random(0x9E37_79B9_7F4A_7C15 ^ (seed * 2_654_435_761 + 1));
        let mut run = Run {
            twins: &twins,
            refused: BTreeMap::new(),
            done: 0,
            clock: 1_700_000_000,
        };
        for step in 0..steps {
            for _ in 0..=random.below(3) {
                edit(&twins, &mut random);
            }
            let what = run.step(&mut random);
            twins.assert_same(&format!("seed {seed} step {step} {autocrlf}: {what}"));
            if step % 25 == 24 {
                fsck(&twins.ours.path);
            }
        }
        fsck(&twins.ours.path);
        total.0 += run.done;
        for (name, count) in run.refused {
            *total.1.entry(name).or_default() += count;
        }
    }
    println!("{} done, refused: {:?}", total.0, total.1);
    assert!(total.0 as u64 >= steps, "too many refusals: {total:?}");
}
