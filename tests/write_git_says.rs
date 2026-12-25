//! Settings and attributes the second review found read otherwise than by git.

#![cfg(feature = "write")]

mod support;

use std::{fs, path::Path, process::Command};

use support::{
    Fixture,
    refusals::{bytes, commit_refuses, edited, refuses, stage_refuses},
    write::{paths, writer},
};
use weavatrix_git::{
    OpenOptions, Repository, SystemConfig, Untracked,
    write::{Reason, Writer},
};

fn blob(repo: &Fixture, data: &[u8]) -> String {
    let id = repo.git_with_input(&["hash-object", "--stdin", "--no-filters"], data);
    String::from_utf8(id).unwrap().trim().to_owned()
}

/// git in `repo` with more environment: did it work, and what did it say?
fn git_env(repo: &Path, args: &[&str], env: &[(&str, &Path)]) -> (bool, String) {
    let output = Command::new("git")
        .args(args)
        .current_dir(repo)
        .envs(env.iter().copied())
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&output.stderr).into_owned();
    (output.status.success(), said)
}

#[test]
fn an_optional_attributes_file() {
    let repo = Fixture::new("false");
    repo.write("my.attr", "*.txt filter=f\n");
    repo.git(&["config", "core.attributesFile", ":(optional)my.attr"]);
    repo.git(&["config", "filter.f.clean", "sed s/a/Z/"]);
    repo.write("n.txt", "aa\n");
    stage_refuses(&repo, &["n.txt"], &[Reason::CleanFilter(bytes("n.txt"))]);
    repo.git(&["add", "n.txt"]);
    assert_eq!(repo.text(&["rev-parse", ":n.txt"]), blob(&repo, b"Za\n"));
}

#[test]
fn an_optional_excludes_file() {
    let repo = Fixture::new("false");
    repo.write("my.ign", "x.log\nmy.ign\n");
    repo.write("x.log", "log\n");
    let key = "core.excludesFile";
    repo.git(&["config", key, ":(optional)my.ign"]);
    repo.assert_parity("an optional file that is there");
    stage_refuses(&repo, &["x.log"], &[Reason::IgnoredPath(bytes("x.log"))]);
    // A missing one unsets the key, the line before it included.
    repo.git(&["config", key, "my.ign"]);
    repo.git(&["config", "--add", key, ":(optional)absent"]);
    repo.assert_parity("an optional file that is not there");
    let status = repo.status(Untracked::All, false);
    let rows = String::from_utf8(status.porcelain_v1_z().unwrap()).unwrap();
    assert!(rows.contains("x.log"), "{rows}");
}

fn hook(repo: &Fixture, name: &str) {
    repo.write(name, "#!/bin/sh\nexit 1\n");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let path = repo.path.join(name);
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }
}

#[test]
fn an_optional_hooks_folder() {
    let stop = [Reason::Hook("pre-commit".to_owned())];
    for (value, at) in [
        (":(optional)hk", "hk/pre-commit"),
        // Not there: the usual folder counts again.
        (":(optional)absent", ".git/hooks/pre-commit"),
    ] {
        let repo = edited();
        hook(&repo, at);
        repo.git(&["config", "core.hooksPath", value]);
        commit_refuses(&repo, &stop);
        let (ok, _) = git_env(&repo.path, &["commit", "-qam", "m"], &[]);
        assert!(!ok, "git runs the hook for {value}");
    }
}

#[test]
fn a_link_kept_as_a_file_is_converted_like_one() {
    let repo = Fixture::new("false");
    repo.git(&["config", "core.symlinks", "false"]);
    let target = blob(&repo, b"target");
    repo.git_with_input(&["hash-object", "-w", "--stdin"], b"target");
    let entry = format!("120000,{target},lnk");
    repo.git(&["update-index", "--add", "--cacheinfo", &entry]);
    repo.write("lnk", "target");
    repo.git(&["commit", "-qm", "link"]);
    repo.git(&["config", "filter.f.clean", "sed s/t/Z/"]);
    let changed = "t$Id: abc$her!";
    repo.write("lnk", changed);
    for (rule, reason) in [
        ("* filter=f\n", Reason::CleanFilter(bytes("lnk"))),
        ("* ident\n", Reason::Ident(bytes("lnk"))),
    ] {
        repo.write(".gitattributes", rule);
        let expected = std::slice::from_ref(&reason);
        stage_refuses(&repo, &["lnk"], expected);
        refuses(&repo, &writer(&repo), &paths(&["lnk"]), expected);
        repo.git(&["add", "lnk"]);
        let gits = repo.text(&["rev-parse", ":lnk"]);
        assert_ne!(gits, blob(&repo, changed.as_bytes()), "{rule}");
        repo.git(&["reset", "-q"]);
    }
}

#[test]
fn an_encoding_without_a_name() {
    let repo = Fixture::new("false");
    repo.write(".gitattributes", "*.txt working-tree-encoding\n");
    repo.write("b.txt", "b\n");
    stage_refuses(&repo, &["b.txt"], &[Reason::Encoding(bytes("b.txt"))]);
    let (ok, said) = git_env(&repo.path, &["add", "b.txt"], &[]);
    assert!(!ok && said.contains("working-tree-encodings"), "{said}");
    // The unset form is no error to git: the file is staged as it is.
    repo.write(".gitattributes", "*.txt -working-tree-encoding\n");
    writer(&repo).stage(&[b"b.txt"]).unwrap();
    let ours = repo.text(&["rev-parse", ":b.txt"]);
    repo.git(&["reset", "-q"]);
    repo.git(&["add", "b.txt"]);
    assert_eq!(repo.text(&["rev-parse", ":b.txt"]), ours);
}

/// git reads the attributes of its installation, wherever the system config is.
#[test]
fn no_attributes_from_beside_the_system_config() {
    let repo = Fixture::new("false");
    repo.write("elsewhere/sys.cfg", "[core]\n\tautocrlf = false\n");
    repo.write("elsewhere/gitattributes", "*.txt text\n");
    repo.write("n.txt", "q\r\n");
    let system = repo.path.join("elsewhere/sys.cfg");
    let options = OpenOptions {
        system_config: SystemConfig::File(system.clone()),
        ..OpenOptions::default()
    };
    let opened = Repository::open_with_options(&repo.path, options).unwrap();
    Writer::new(&opened).unwrap().stage(&[b"n.txt"]).unwrap();
    let ours = repo.text(&["rev-parse", ":n.txt"]);
    repo.git(&["rm", "-q", "--cached", "n.txt"]);
    let env = [("GIT_CONFIG_SYSTEM", system.as_path())];
    assert!(git_env(&repo.path, &["add", "n.txt"], &env).0);
    assert_eq!(repo.text(&["rev-parse", ":n.txt"]), ours);
    assert_eq!(ours, blob(&repo, b"q\r\n"));
}

/// The owner check needs `unsafe` or a dependency, so there is none. The docs
/// have to say so, for git refuses where the `Writer` does not.
#[test]
fn the_owner_of_a_repository_is_not_checked() {
    let repo = Fixture::new("false");
    repo.write("empty.cfg", "");
    repo.write("n.txt", "n\n");
    let empty = repo.path.join("empty.cfg");
    let env = [
        ("GIT_TEST_ASSUME_DIFFERENT_OWNER", Path::new("1")),
        ("GIT_CONFIG_GLOBAL", empty.as_path()),
        ("GIT_CONFIG_NOSYSTEM", Path::new("1")),
    ];
    let (ok, said) = git_env(&repo.path, &["add", "n.txt"], &env);
    assert!(!ok && said.contains("dubious ownership"), "{said}");
    writer(&repo).stage(&[b"n.txt"]).unwrap();
    for name in ["docs/write.md", "docs/worktree.md"] {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(name);
        let text = fs::read_to_string(path).unwrap();
        assert!(text.contains("safe.directory"), "{name}");
    }
}
