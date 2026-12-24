//! Repositories made by the tests, and real git as the oracle.

#![allow(dead_code)]

#[cfg(feature = "write")]
pub mod refusals;
#[cfg(feature = "write")]
pub mod write;

use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

use weavatrix_git::{Repository, StatusCache, StatusOptions, Untracked, WorkStatus};

pub struct Fixture {
    pub path: PathBuf,
}

static SEQUENCE: AtomicU64 = AtomicU64::new(0);

impl Fixture {
    /// An empty repository; `autocrlf` is set locally so no system rule leaks in.
    pub fn new(autocrlf: &str) -> Self {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "weavatrix-{}-{unique}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&path).unwrap();
        let fixture = Self { path };
        fixture.git(&["init", "-q", "-b", "main"]);
        for (key, value) in [
            ("user.name", "Weavatrix Test"),
            ("user.email", "test@weavatrix.local"),
            ("core.autocrlf", autocrlf),
            ("core.safecrlf", "false"),
            ("commit.gpgsign", "false"),
        ] {
            fixture.git(&["config", key, value]);
        }
        fixture
    }

    pub fn write(&self, name: &str, data: impl AsRef<[u8]>) {
        let path = self.path.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, data).unwrap();
    }

    pub fn remove(&self, name: &str) {
        fs::remove_file(self.path.join(name)).unwrap();
    }

    pub fn git(&self, args: &[&str]) -> Vec<u8> {
        git_in(&self.path, args)
    }

    pub fn text(&self, args: &[&str]) -> String {
        String::from_utf8(self.git(args)).unwrap().trim().to_owned()
    }

    pub fn git_with_input(&self, args: &[&str], input: &[u8]) -> Vec<u8> {
        let mut child = Command::new("git")
            .args(args)
            .current_dir(&self.path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(input).unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success(), "git {args:?}");
        output.stdout
    }

    pub fn commit_all(&self) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "--allow-empty", "-m", "step"]);
    }

    pub fn open(&self) -> Repository {
        Repository::open(&self.path).unwrap()
    }

    pub fn status(&self, untracked: Untracked, ignored: bool) -> WorkStatus {
        let options = StatusOptions {
            untracked,
            ignored,
            ..StatusOptions::default()
        };
        self.open()
            .work_status(&options, &mut StatusCache::default())
            .unwrap()
    }

    pub fn git_status(&self, untracked: Untracked, ignored: bool) -> Vec<u8> {
        let mode = match untracked {
            Untracked::No => "-uno",
            Untracked::All => "-uall",
            _ => "-unormal",
        };
        let mut args = vec![
            "-c",
            "status.renames=false",
            "status",
            "--porcelain=v1",
            "-z",
            mode,
        ];
        if ignored {
            args.push("--ignored");
        }
        self.git(&args)
    }

    /// The engine's bytes must be git's, for every way of listing.
    pub fn assert_parity(&self, context: &str) {
        for untracked in [Untracked::No, Untracked::Normal, Untracked::All] {
            for ignored in [false, true] {
                let expected = readable(&self.git_status(untracked, ignored));
                let status = self.status(untracked, ignored);
                let actual = status.porcelain_v1_z().map_or_else(
                    || format!("undecided: {:?}", status.undecided().collect::<Vec<_>>()),
                    |bytes| readable(&bytes),
                );
                assert_eq!(
                    actual,
                    expected,
                    "{context}: {untracked:?} ignored={ignored} in {}",
                    self.path.display()
                );
            }
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        // Failing tests keep their repository for inspection.
        if !std::thread::panicking() {
            fs::remove_dir_all(&self.path).ok();
        }
    }
}

pub fn readable(porcelain: &[u8]) -> String {
    String::from_utf8_lossy(porcelain).replace('\0', "\n")
}

/// git that never refreshes the index behind our back.
pub fn git_in(path: &Path, args: &[&str]) -> Vec<u8> {
    let output = Command::new("git")
        .args(args)
        .current_dir(path)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}
