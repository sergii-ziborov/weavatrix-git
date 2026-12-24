//! What is left when the work stops, or a step fails, at any point.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::Command,
};

use super::{
    Author, CommitRequest, CommitTime, PartlyStaged, Pick, What, WriteError, Writer,
    probe::{self, STOP, Step},
};
use crate::Repository;

mod power;

const PLACE: &str = "WEAVATRIX_TEST_PLACE";
const KIND: &str = "WEAVATRIX_TEST_KIND";

fn git(path: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .args(args)
        .current_dir(path)
        .env_remove(STOP)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "git {args:?}: {text}");
    String::from_utf8_lossy(&output.stdout).into_owned()
}

struct Place(PathBuf);

impl Drop for Place {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            fs::remove_dir_all(&self.0).ok();
        }
    }
}

fn place(name: &str) -> Place {
    let path = std::env::temp_dir().join(format!("weavatrix-{name}-{}", std::process::id()));
    fs::remove_dir_all(&path).ok();
    fs::create_dir_all(&path).unwrap();
    Place(path)
}

fn copy(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

fn fresh(base: &Path, path: &Path, kind: &str) {
    copy(base, path);
    if kind == "detached" {
        let main = fs::read(path.join(".git/refs/heads/main")).unwrap();
        fs::write(path.join(".git/HEAD"), main).unwrap();
    }
}

/// One commit; then one file staged, one edited, one new, one gone.
fn prepare(path: &Path) {
    fs::create_dir_all(path).unwrap();
    git(path, &["init", "-q", "-b", "main", "--template="]);
    for (key, value) in [
        ("user.name", "Test"),
        ("user.email", "test@weavatrix.local"),
        ("core.autocrlf", "false"),
        ("commit.gpgsign", "false"),
    ] {
        git(path, &["config", key, value]);
    }
    fs::create_dir_all(path.join("dir")).unwrap();
    for name in ["edited", "gone", "dir/staged", "dir/kept"] {
        fs::write(path.join(name), format!("{name}\n")).unwrap();
    }
    git(path, &["add", "-A"]);
    git(path, &["commit", "-q", "-m", "first"]);
    fs::write(path.join("dir/staged"), "staged by the owner\n").unwrap();
    git(path, &["add", "dir/staged"]);
    fs::write(path.join("edited"), "edited by the owner\n").unwrap();
    fs::write(path.join("new"), "new from the owner\n").unwrap();
    fs::remove_file(path.join("gone")).unwrap();
}

fn act(path: &Path, kind: &str) -> Result<(), WriteError> {
    let writer = Writer::new(&Repository::open(path).unwrap()).unwrap();
    let picks = ["edited", "new", "gone"].map(|name| Pick::Path(name.as_bytes().to_vec()));
    let what = match kind {
        "stage" => return writer.stage(&[b"edited", b"new", b"gone"]).map(|_| ()),
        "unstage" => return writer.unstage(&[b"dir/staged"]).map(|_| ()),
        "staged" => What::Staged,
        _ => What::Only(picks.to_vec()),
    };
    let request = CommitRequest {
        message: "second".to_owned(),
        author: Author::FromConfig,
        time: CommitTime {
            seconds: 1_700_000_000,
            offset_minutes: 0,
        },
        what,
        partly_staged: PartlyStaged::Refuse,
    };
    writer.commit(&request).map(|_| ())
}

fn locks(folder: &Path, found: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            locks(&path, found);
        } else if path.extension().is_some_and(|end| end == "lock") {
            found.push(path);
        }
    }
}

fn staged(path: &Path) -> BTreeMap<String, String> {
    let list = git(path, &["ls-files", "-s"]);
    let row = |line: &str| {
        let (id, name) = line.split_once('\t').unwrap();
        (name.to_owned(), id.to_owned())
    };
    list.lines().map(row).collect()
}

/// Nothing of the owner's may be missing, whatever moment this is.
fn check(path: &Path, before: &State, after: &State, kind: &str, context: &str) {
    let mut left = Vec::new();
    locks(&path.join(".git"), &mut left);
    for lock in left {
        fs::remove_file(lock).unwrap();
    }
    let report = Command::new("git")
        .args(["fsck", "--full", "--strict", "--no-dangling"])
        .current_dir(path)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&report.stderr).into_owned();
    assert!(report.status.success(), "{context}: {text}");
    assert!(!text.contains("error"), "{context}: {text}");

    let now = State::of(path);
    assert!(
        now.head == before.head || now.head == after.head,
        "{context}: HEAD is neither old nor new"
    );
    assert!(
        now.index == before.index || now.index == after.index,
        "{context}: the index is neither old nor new"
    );
    // The index never lags behind HEAD: that would stage the reverse.
    if now.head != before.head {
        assert_eq!(now.index, after.index, "{context}");
    }
    assert_eq!(now.files, before.files, "{context}: a work file changed");

    // The same request works again, or was done already.
    match act(path, kind) {
        Ok(()) => {}
        Err(WriteError::Refused(reasons)) if now.head == after.head => {
            let gone = super::Reason::NotFound(b"gone".to_vec());
            let done = [super::Reason::NothingToCommit, gone];
            assert!(reasons.iter().all(|r| done.contains(r)), "{context}");
        }
        Err(other) => panic!("{context}: again: {other:?}"),
    }
    let done = State::of(path);
    assert_eq!(done.head, after.head, "{context}");
    assert_eq!(done.index, after.index, "{context}");
}

struct State {
    head: String,
    index: BTreeMap<String, String>,
    files: Vec<(String, Vec<u8>)>,
}

impl State {
    fn of(path: &Path) -> Self {
        let names = ["edited", "new", "gone", "dir/staged", "dir/kept"];
        let files = names
            .iter()
            .filter_map(|name| Some(((*name).to_owned(), fs::read(path.join(name)).ok()?)));
        Self {
            head: git(path, &["rev-parse", "HEAD"]),
            index: staged(path),
            files: files.collect(),
        }
    }
}

/// The steps of one kind of work, with the states around it.
fn rehearse(base: &Path, folder: &Path, kind: &str) -> (Vec<Step>, State, State) {
    let whole = folder.join(format!("whole-{kind}"));
    fresh(base, &whole, kind);
    let before = State::of(&whole);
    let record = probe::watch(None);
    act(&whole, kind).unwrap();
    let after = State::of(&whole);
    let steps = record.lock().unwrap().steps.clone();
    (steps, before, after)
}

const KINDS: [&str; 5] = ["only", "staged", "detached", "stage", "unstage"];

/// Not a test of its own: the child that dies in the next one.
#[test]
fn child() {
    if let (Ok(path), Ok(kind)) = (std::env::var(PLACE), std::env::var(KIND)) {
        act(Path::new(&path), &kind).unwrap();
    }
}

#[test]
fn a_crash_at_any_step_loses_nothing() {
    let folder = place("crash");
    let base = folder.0.join("base");
    prepare(&base);
    for kind in KINDS {
        let (steps, before, after) = rehearse(&base, &folder.0, kind);
        assert!(steps.len() >= 4, "{kind}: {steps:?}");
        for stop in 0..=steps.len() {
            let path = folder.0.join(format!("{kind}-{stop}"));
            fresh(&base, &path, kind);
            let status = Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "write::crash_tests::child"])
                .env(PLACE, &path)
                .env(KIND, kind)
                .env(STOP, stop.to_string())
                .output()
                .unwrap()
                .status;
            assert_eq!(status.success(), stop == steps.len(), "{kind} {stop}");
            let context = format!("{kind}: dead before step {stop} {:?}", steps.get(stop));
            check(&path, &before, &after, kind, &context);
            fs::remove_dir_all(&path).ok();
        }
    }
}

#[test]
fn an_error_at_any_step_leaves_no_lock_and_loses_nothing() {
    let folder = place("fail");
    let base = folder.0.join("base");
    prepare(&base);
    for kind in KINDS {
        let (steps, before, after) = rehearse(&base, &folder.0, kind);
        let index = |step: &Step| matches!(step, Step::Rename(_, to) if to.ends_with("index"));
        let index = steps.iter().position(index).unwrap();
        for (fail, step) in steps.iter().enumerate() {
            let path = folder.0.join(format!("{kind}-{fail}"));
            fresh(&base, &path, kind);
            let record = probe::watch(Some(fail));
            let result = act(&path, kind);
            let context = format!("{kind}: step {fail} failed: {step:?}");
            let mut left = Vec::new();
            locks(&path.join(".git"), &mut left);
            let last = matches!(step, Step::Remove(_));
            if last {
                // Only the removal of our own HEAD.lock can fail unseen.
                assert_eq!(left.len(), 1, "{context}");
            } else {
                assert!(left.is_empty(), "{context}: {left:?}");
                match &result {
                    Err(WriteError::IndexStagedRefNotMoved(_)) if fail > index => {}
                    Err(WriteError::Git(_)) if fail <= index => {}
                    other => panic!("{context}: {other:?}"),
                }
                assert_eq!(State::of(&path).head, before.head, "{context}");
                let log = fs::read_to_string(path.join(".git/logs/HEAD")).unwrap();
                assert_eq!(log.lines().count(), 1, "{context}");
                let branch = fs::read_to_string(path.join(".git/logs/refs/heads/main")).unwrap();
                assert_eq!(branch, log, "{context}");
            }
            drop(record);
            probe::watch(None);
            check(&path, &before, &after, kind, &context);
            fs::remove_dir_all(&path).ok();
        }
    }
}
