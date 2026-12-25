//! What must hold for the repository as a whole before anything is written.

use std::{env, fs, path::Path};

use super::{
    hooks,
    reason::{Outcome, Reason},
};
use crate::{HashKind, Repository, config, refs, work_rules::WorkRules};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Purpose {
    Stage,
    Commit,
}

/// Any of these makes git look elsewhere, or act otherwise, than we would.
const ENVIRONMENT: [&str; 19] = [
    "GIT_DIR",
    "GIT_COMMON_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_QUARANTINE_PATH",
    "GIT_CONFIG",
    "GIT_CONFIG_COUNT",
    "GIT_CONFIG_PARAMETERS",
    "GIT_NAMESPACE",
    "GIT_GRAFT_FILE",
    "GIT_REPLACE_REF_BASE",
    "GIT_REFLOG_ACTION",
    "GIT_REFERENCE_BACKEND",
    "GIT_ATTR_SOURCE",
    "GIT_ATTR_SYSTEM",
    "GIT_ATTR_GLOBAL",
    "GIT_ATTR_NOSYSTEM",
];

/// What makes any further question pointless.
pub(super) fn unusable(repo: &Repository) -> Option<Reason> {
    if repo.work_dir().is_none() {
        Some(Reason::Bare)
    } else if repo.hash_kind() != HashKind::Sha1 {
        Some(Reason::Sha256)
    } else if repo.common_dir().join("reftable").exists() {
        Some(Reason::Reftable)
    } else {
        None
    }
}

pub(super) fn repository(
    repo: &Repository,
    rules: &WorkRules<'_>,
    purpose: Purpose,
    reasons: &mut Vec<Reason>,
) -> Outcome<()> {
    for name in ENVIRONMENT {
        if env::var_os(name).is_some() {
            reasons.push(Reason::Environment(name.to_owned()));
        }
    }
    work_tree(repo, rules, reasons);
    settings(rules, purpose, reasons);
    extensions(rules, reasons);
    alternates(repo, reasons);
    if replaced(repo)? {
        reasons.push(Reason::ReplaceRefs);
    }
    hooks::check(repo, rules, purpose, reasons);
    if purpose == Purpose::Commit {
        operations(repo, reasons);
    }
    Ok(())
}

/// The work tree must point at the repository, and the repository back at it.
fn work_tree(repo: &Repository, rules: &WorkRules<'_>, reasons: &mut Vec<Reason>) {
    let mut unproven = |why: &str| reasons.push(Reason::WorkTreeUnproven(why.to_owned()));
    let real = |path: &Path| path.canonicalize().ok();
    let git_dir = real(repo.git_dir());
    let dot_git = rules.root.join(".git");
    let linked = repo.git_dir() != repo.common_dir();
    let forward = if dot_git.is_dir() {
        real(&dot_git)
    } else {
        let text = refs::read_text(&dot_git).ok().flatten();
        text.and_then(|text| real(&rules.root.join(text.strip_prefix("gitdir: ")?)))
    };
    if git_dir.is_none() || forward != git_dir {
        return unproven("its .git does not lead to the repository");
    }
    if linked {
        let back = refs::read_text(&repo.git_dir().join("gitdir"))
            .ok()
            .flatten();
        let back = back.and_then(|text| real(&repo.git_dir().join(text)));
        if back.is_none() || back != real(&dot_git) {
            unproven("the linked work tree is not the registered one");
        }
        return;
    }
    if let Some(path) = rules.config.get("core.worktree") {
        if real(&repo.git_dir().join(path)) != real(&rules.root) {
            unproven("core.worktree names another folder");
        }
    } else if rules.config.flag("core.bare") == Some(true) {
        reasons.push(Reason::Bare);
    }
}

fn settings(rules: &WorkRules<'_>, purpose: Purpose, reasons: &mut Vec<Reason>) {
    let config = &rules.config;
    if let Some(why) = config.missing() {
        reasons.push(Reason::ConfigIncomplete(why));
    }
    // A path form that only git itself can expand.
    let odd =
        |path: &str| path.starts_with("%(") || (path.starts_with('~') && !path.starts_with("~/"));
    for (key, value) in config.below("include") {
        if key.rsplit('.').next() == Some("path") && odd(value) {
            reasons.push(Reason::ConfigIncomplete(format!("{key} = {value}")));
        }
    }
    for key in ["core.attributesfile", "core.excludesfile"] {
        if config.get(key).is_some_and(odd) {
            reasons.push(Reason::ConfigIncomplete(key.to_owned()));
        }
    }
    if config.get("attr.tree").is_some() {
        reasons.push(Reason::ConfigIncomplete("attr.tree".to_owned()));
    }
    let on = |key: &str| config.get(key).is_some() && config.flag(key) != Some(false);
    if on("core.sparsecheckout") {
        reasons.push(Reason::SparseCheckout);
    }
    let shared = config.get("core.sharedrepository");
    if shared.is_some_and(|value| value != "umask" && config::parse_bool(value) != Some(false)) {
        reasons.push(Reason::SharedRepository);
    }
    if purpose == Purpose::Stage {
        return;
    }
    if on("commit.gpgsign") {
        reasons.push(Reason::SignedCommits);
    }
    if let Some(name) = config.get("i18n.commitencoding")
        && !["utf-8", "utf8"].contains(&name.to_ascii_lowercase().as_str())
    {
        reasons.push(Reason::CommitEncoding(name.to_owned()));
    }
    if let Some(mode) = config.get("commit.cleanup")
        && !["default", "whitespace", "verbatim"].contains(&mode)
    {
        reasons.push(Reason::CleanupMode(mode.to_owned()));
    }
}

fn extensions(rules: &WorkRules<'_>, reasons: &mut Vec<Reason>) {
    let config = &rules.config;
    let mut add = |reason: Reason| {
        if !reasons.contains(&reason) {
            reasons.push(reason);
        }
    };
    let version = config.get("core.repositoryformatversion").unwrap_or("0");
    if !["0", "1"].contains(&version) {
        add(Reason::RepositoryExtension(format!("format {version}")));
    }
    for (key, value) in config.below("extensions.") {
        match (&key["extensions.".len()..], value) {
            // SHA-256 has its own reason.
            ("refstorage", "files")
            | (
                "objectformat" | "worktreeconfig" | "noop" | "noop-v1" | "preciousobjects"
                | "relativeworktrees",
                _,
            ) => {}
            ("refstorage", "reftable") => add(Reason::Reftable),
            (name, _) => add(Reason::RepositoryExtension(name.to_owned())),
        }
    }
    // Missing objects are then fetched on demand.
    for (key, value) in config.below("remote.") {
        if key.rsplit('.').next() == Some("promisor") && config::parse_bool(value) != Some(false) {
            add(Reason::RepositoryExtension("promisor remote".to_owned()));
        }
    }
}

fn alternates(repo: &Repository, reasons: &mut Vec<Reason>) {
    let objects = repo.common_dir().join("objects");
    let list = objects.join("info").join("alternates");
    let text = match fs::read_to_string(&list) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
        Err(_) => return reasons.push(Reason::Alternates(list)),
    };
    for line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
        let path = objects.join(line);
        if line.starts_with(['#', '"']) || fs::read_dir(&path).is_err() {
            reasons.push(Reason::Alternates(path));
        }
    }
}

/// Replace refs and grafts show other objects than the ones that are stored.
fn replaced(repo: &Repository) -> Outcome<bool> {
    let common = repo.common_dir();
    if common.join("info").join("grafts").exists() {
        return Ok(true);
    }
    if fs::read_dir(common.join("refs").join("replace"))
        .is_ok_and(|mut entries| entries.next().is_some())
    {
        return Ok(true);
    }
    let packed = refs::read_text(&common.join("packed-refs"))?;
    Ok(packed.is_some_and(|text| text.contains(" refs/replace/")))
}

/// Something is under way whose commit only git knows how to finish.
fn operations(repo: &Repository, reasons: &mut Vec<Reason>) {
    let git_dir = repo.git_dir();
    let here = |name: &str| fs::symlink_metadata(git_dir.join(name)).is_ok();
    let rerere = fs::metadata(git_dir.join("MERGE_RR")).is_ok_and(|file| file.len() > 0);
    let merging = ["MERGE_HEAD", "MERGE_MSG", "MERGE_AUTOSTASH", "AUTO_MERGE"];
    if merging.into_iter().any(here) || rerere {
        reasons.push(Reason::Merge);
    }
    for (names, reason) in [
        (&["SQUASH_MSG"][..], Reason::SquashMessage),
        (&["CHERRY_PICK_HEAD", "sequencer"], Reason::CherryPick),
        (&["REVERT_HEAD"], Reason::Revert),
        (&["rebase-merge", "rebase-apply"], Reason::Rebase),
        (&["BISECT_LOG", "BISECT_START"], Reason::Bisect),
    ] {
        if names.iter().any(|name| here(name)) {
            reasons.push(reason);
        }
    }
}
