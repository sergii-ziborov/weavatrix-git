//! Refusals: the exact reasons, and a `.git` that stays byte for byte.

use super::{
    Fixture,
    write::{contents, paths, refusal, request, writer},
};
use weavatrix_git::write::{PartlyStaged, Readiness, Reason, What, Writer};

/// A repository with `file` committed and then edited.
pub fn edited() -> Fixture {
    let repo = Fixture::new("false");
    repo.write("file", "one\n");
    repo.write("dir/other", "other\n");
    repo.commit_all();
    repo.write("file", "one\ntwo\n");
    repo
}

pub fn bytes(name: &str) -> Vec<u8> {
    name.as_bytes().to_vec()
}

/// `commit` and `can_commit` give exactly these reasons and write nothing.
pub fn refuses(repo: &Fixture, with: &Writer, what: &What, expected: &[Reason]) {
    let before = contents(&repo.path.join(".git"));
    let mut request = request("Message", 1_700_000_000, what.clone());
    request.partly_staged = PartlyStaged::Refuse;
    assert_eq!(refusal(with.commit(&request)), expected);
    let said = with.can_commit(&request).unwrap();
    assert_eq!(said, Readiness::Reasons(expected.to_vec()));
    assert!(before == contents(&repo.path.join(".git")), "{expected:?}");
}

pub fn commit_refuses(repo: &Fixture, expected: &[Reason]) {
    refuses(repo, &writer(repo), &paths(&["file"]), expected);
}

pub fn stage_refuses(repo: &Fixture, names: &[&str], expected: &[Reason]) {
    let before = contents(&repo.path.join(".git"));
    let names: Vec<&[u8]> = names.iter().map(|name| name.as_bytes()).collect();
    let writer = writer(repo);
    assert_eq!(refusal(writer.stage(&names)), expected);
    let said = writer.can_stage(&names).unwrap();
    assert_eq!(said, Readiness::Reasons(expected.to_vec()));
    assert!(before == contents(&repo.path.join(".git")), "{expected:?}");
}

pub fn ready(repo: &Fixture) {
    let request = request("Message", 1_700_000_000, paths(&["file"]));
    let said = writer(repo).can_commit(&request).unwrap();
    assert_eq!(said, Readiness::Ready);
}
