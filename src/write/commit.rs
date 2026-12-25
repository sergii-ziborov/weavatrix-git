//! A local commit: objects, then the index, then the branch.
//!
//! The index moves before the branch. If the computer stops in between, HEAD
//! is the old commit and the chosen files are staged. git's own order leaves
//! the reverse of the commit staged instead, and the next commit undoes it.

use std::collections::HashSet;

use super::{
    checks::Purpose,
    content,
    disk::Disk,
    identity,
    lock::Lock,
    message,
    object::{self, NewObject},
    reason::{Outcome, Reason, WriteError, keep, refused},
    reflog::{self, Logs},
    refs::{self, HeadRef},
    request::{CommitDone, CommitRequest, What},
    session::{self, Session},
};
use crate::{ObjectId, ObjectKind, Repository};

/// All that will be written, worked out before the first write.
struct Plan {
    /// Blobs and trees, then the commit in `commit`.
    objects: Vec<NewObject>,
    commit: NewObject,
    tree: ObjectId,
    head: HeadRef,
    index: Vec<u8>,
    log: String,
    warnings: Vec<String>,
}

pub(super) fn look(repo: &Repository, clock: u32, request: &CommitRequest) -> Outcome<()> {
    session::with(repo, Purpose::Commit, clock, |session| {
        plan(session, request)
    })
    .map(|_| ())
}

pub(super) fn run(disk: &Disk, repo: &Repository, request: &CommitRequest) -> Outcome<CommitDone> {
    let target = repo.git_dir().join("index");
    let mut lock = Lock::take(disk, &target)?;
    let clock = lock.made_at();
    // Nothing is published in here, so all of it may run once more.
    let (plan, mut refs, mut logs) = session::again(|| {
        session::with(repo, Purpose::Commit, clock, |session| {
            let plan = plan(session, request)?;
            object::store(disk, repo, &plan.objects)?;
            object::store(disk, repo, std::slice::from_ref(&plan.commit))?;
            let refs = refs::lock(disk, repo, &plan.head, plan.commit.id)?;
            // Dropped before the locks: after an error our lines go while no
            // other program can have added its own.
            let logs = Logs::open(disk, repo, &session.rules.config, &plan.head)?;
            Ok((plan, refs, logs))
        })
    })?;
    lock.fill(&plan.index)?;
    lock.publish(&target)?;
    logs.append(&plan.log)
        .and_then(|()| refs.publish(repo, &plan.head))
        .map_err(WriteError::IndexStagedRefNotMoved)?;
    logs.keep();
    Ok(done(repo, plan))
}

fn done(repo: &Repository, plan: Plan) -> CommitDone {
    let mut warnings = plan.warnings;
    let expected = HeadRef {
        branch: plan.head.branch.clone(),
        target: Some(plan.commit.id),
    };
    if !refs::read(repo).is_ok_and(|now| now == expected) {
        warnings.push("the branch moved again right after the commit".to_owned());
    }
    let short = |name: &str| name.strip_prefix("refs/heads/").map(str::to_owned);
    CommitDone {
        id: plan.commit.id,
        tree: plan.tree,
        parent: plan.head.target,
        branch: plan.head.branch.as_deref().and_then(short),
        warnings,
    }
}

fn plan(session: &Session<'_>, request: &CommitRequest) -> Outcome<Plan> {
    let (repo, config) = (session.repo, &session.rules.config);
    let mut reasons = Vec::new();
    for held in &session.index.entries {
        let entry = &held.entry;
        let reason = Reason::Unmerged(entry.path.clone());
        if entry.stage > 0 && reasons.last() != Some(&reason) {
            reasons.push(reason);
        }
    }
    let head = keep(refs::read(repo), &mut reasons)?;
    if let Some(head) = &head {
        reasons.extend(refs::conflict(repo, head)?);
        reasons.extend(reflog::conflict(repo, config, head));
    }
    let message = keep(message::clean(&request.message, config), &mut reasons)?;
    let committer = keep(identity::committer(config, request.time), &mut reasons)?;
    let author = identity::author(&request.author, config, request.time);
    let author = keep(author, &mut reasons)?;
    let (Some(head), Some(message), Some(committer), Some(author), true) =
        (head, message, committer, author, reasons.is_empty())
    else {
        return Err(refused(reasons));
    };

    let parent_tree = match head.target {
        Some(id) => Some(repo.commit(id)?.tree),
        None => None,
    };
    let mut content = match &request.what {
        What::Staged => content::staged(session)?,
        What::Only(picks) => content::only(session, picks, request.partly_staged, parent_tree)?,
    };
    let tree = content.tree.object.id;
    let nothing = match parent_tree {
        Some(old) => content.tree.holds_the_same(repo, old)?,
        None => content.tree.object.data.is_empty(),
    };
    if nothing {
        return Err(Reason::NothingToCommit.into());
    }
    let new: HashSet<ObjectId> = content.blobs.iter().map(|blob| blob.id).collect();
    let mut objects = content.blobs;
    content
        .tree
        .take_new(repo, parent_tree, &new, &mut objects)?;

    let parent = head.target.map(|id| format!("parent {id}\n"));
    let parent = parent.unwrap_or_default();
    let data = format!("tree {tree}\n{parent}author {author}\ncommitter {committer}\n\n{message}");
    let commit = NewObject::new(ObjectKind::Commit, data.into_bytes(), repo.hash_kind());
    let old = head.target.map_or_else(|| "0".repeat(40), ObjectId::to_hex);
    let first = if head.target.is_some() {
        ""
    } else {
        " (initial)"
    };
    let subject = message::log_subject(&message);
    let log = format!(
        "{old} {} {committer}\tcommit{first}: {subject}\n",
        commit.id
    );
    Ok(Plan {
        objects,
        commit,
        tree,
        head,
        index: content.index,
        log,
        warnings: content.warnings,
    })
}
