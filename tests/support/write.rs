//! Two copies of one repository: one changed by `Writer`, one by git.

use std::{fs, path::Path, process::Command};

use super::Fixture;
use weavatrix_git::Untracked;
use weavatrix_git::write::{
    Author, CommitDone, CommitRequest, CommitTime, PartlyStaged, Pick, Reason, What, WriteError,
    Writer,
};

pub const ZONE: i16 = 150;

pub fn request(message: &str, seconds: i64, what: What) -> CommitRequest {
    CommitRequest {
        message: message.to_owned(),
        author: Author::FromConfig,
        time: CommitTime {
            seconds,
            offset_minutes: ZONE,
        },
        what,
        partly_staged: PartlyStaged::TakeWorkFile,
    }
}

pub fn paths(names: &[&str]) -> What {
    let pick = |name: &&str| Pick::Path(name.as_bytes().to_vec());
    What::Only(names.iter().map(pick).collect())
}

pub fn writer(repo: &Fixture) -> Writer {
    Writer::new(&repo.open()).unwrap()
}

pub fn commit(repo: &Fixture, request: &CommitRequest) -> CommitDone {
    writer(repo).commit(request).unwrap()
}

pub fn refusal<T: std::fmt::Debug>(result: Result<T, WriteError>) -> Vec<Reason> {
    match result {
        Err(WriteError::Refused(reasons)) => reasons,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

/// git with the clock of `request`; false if it refuses.
pub fn dated(path: &Path, args: &[&str], seconds: i64) -> bool {
    let date = format!("@{seconds} +0230");
    let output = Command::new("git")
        .args(args)
        .current_dir(path)
        .env("GIT_AUTHOR_DATE", &date)
        .env("GIT_COMMITTER_DATE", &date)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stderr);
    if !output.status.success() && !text.contains(".lock': File exists") {
        println!("git {args:?}: {text}");
    }
    output.status.success()
}

/// All of `.git` by name and content, to see that nothing was written.
pub fn contents(folder: &Path) -> Vec<(String, Vec<u8>)> {
    let mut all = Vec::new();
    let mut waiting = vec![folder.to_owned()];
    while let Some(folder) = waiting.pop() {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                waiting.push(path.clone());
                all.push((path.display().to_string(), Vec::new()));
            } else {
                all.push((path.display().to_string(), fs::read(&path).unwrap()));
            }
        }
    }
    all.sort();
    all
}

pub fn fsck(path: &Path) {
    let output = Command::new("git")
        .args(["fsck", "--full", "--strict", "--no-dangling"])
        .current_dir(path)
        .output()
        .unwrap();
    let text = [output.stdout, output.stderr].concat();
    let text = String::from_utf8_lossy(&text);
    assert!(output.status.success(), "{}: {text}", path.display());
    for word in ["error", "missing", "invalid", "broken"] {
        assert!(!text.contains(word), "{}: {text}", path.display());
    }
}

pub struct Twins {
    pub ours: Fixture,
    pub gits: Fixture,
}

pub fn log_of(repo: &Fixture, name: &str) -> Vec<u8> {
    fs::read(repo.path.join(".git/logs").join(name)).unwrap_or_default()
}

/// What two repositories must have in common.
fn view(repo: &Fixture) -> Vec<String> {
    let lossy = |data: Vec<u8>| String::from_utf8_lossy(&data).replace('\0', "\n");
    // Not `git status`: it calls a file changed when only its line ends, and so
    // its size, differ from those staged, and that depends on the timing.
    let staged = ["diff-index", "--cached", "--no-renames", "-z", "HEAD"];
    let staged = if log_of(repo, "HEAD").is_empty() {
        Vec::new()
    } else {
        repo.git(&staged)
    };
    vec![
        lossy(staged),
        lossy(repo.git(&["ls-files", "-o", "-z", "--exclude-standard"])),
        lossy(repo.git(&["ls-files", "-s", "-z", "-t"])),
        lossy(repo.git(&["diff"])),
        lossy(log_of(repo, "HEAD")),
        lossy(log_of(repo, "refs/heads/main")),
    ]
}

impl Twins {
    pub fn new(autocrlf: &str) -> Self {
        Self {
            ours: Fixture::new(autocrlf),
            gits: Fixture::new(autocrlf),
        }
    }

    pub fn both(&self, act: impl Fn(&Fixture)) {
        act(&self.ours);
        act(&self.gits);
    }

    pub fn write(&self, name: &str, data: impl AsRef<[u8]>) {
        self.both(|repo| repo.write(name, data.as_ref()));
    }

    pub fn assert_same(&self, context: &str) {
        let (ours, gits) = std::thread::scope(|scope| {
            let ours = scope.spawn(|| view(&self.ours));
            let gits = view(&self.gits);
            (ours.join().unwrap(), gits)
        });
        for (ours, gits) in ours.iter().zip(&gits) {
            assert!(
                ours == gits,
                "{context}\n{}\n--- ours\n{ours}\n--- git\n{gits}",
                self.ours.path.display()
            );
        }
        // Our own status must agree with git's on what we wrote.
        let status = self.ours.status(Untracked::All, false);
        let expected = self.ours.git_status(Untracked::All, false);
        assert_eq!(status.porcelain_v1_z(), Some(expected), "{context}");
    }
}
